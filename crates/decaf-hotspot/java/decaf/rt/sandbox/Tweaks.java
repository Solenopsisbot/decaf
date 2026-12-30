package decaf.rt.sandbox;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.lang.invoke.CallSite;
import java.lang.invoke.ConstantCallSite;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.jar.JarFile;
import java.util.zip.ZipEntry;

import decaf.rt.Bridge;
import decaf.rt.placeholder.PoiMapWrites;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import decaf.rt.UnknownClassCarrier;

/**
 * Realpack-r22 ("Class tweakers" in docs/hotspot/fabric.md): the pack's access wideners and
 * class tweakers, as Fabric Loader 0.20.1 reads them, and the runtime half of what Decaf does
 * about them.
 *
 * <p>Knot applies every mod's tweaker to the game's classes when it loads them
 * ({@code FabricLoaderImpl.loadClassTweakers}, then {@code ClassTweakerImpl} chains the
 * access-widener, interface-injection and enum-extension visitors). Decaf's game classes are the
 * shared shim surface, which keeps vanilla access flags, implements no injected interface and
 * has no added enum constant. A mod that relies on a tweaker would therefore get an
 * {@code IllegalAccessError}, {@code IncompatibleClassChangeError}, {@code NoSuchMethodError},
 * {@code ClassCastException} or a missing field where real Fabric runs, and a mod that
 * catches the error could end ran-clean on a wrong answer.
 *
 * <p>On a one-shot launch {@link LaunchAccess} applies a subset of access changes to the
 * generated shims. {@link TweakSites} still finds each site where the actual surface differs
 * from the requested one and counts or refuses it ({@link #counted}, {@link #checkType},
 * {@link #injected}).
 */
public final class Tweaks {
    private Tweaks() {}

    /** Access bits, as Fabric's {@code AccessWidenerVisitor.AccessType}. */
    static final int ACCESSIBLE = 1, EXTENDABLE = 2, MUTABLE = 4;

    /** What every selected mod's tweaker declares, merged as Fabric merges them. */
    public record Table(Map<String, Integer> classes, Map<String, Integer> methods, Map<String, Integer> fields,
            Map<String, Set<String>> injected, Map<String, Set<String>> enums,
            Set<String> memberNames, String digest, Map<String, String> owners) {
        public static final Table EMPTY = new Table(Map.of(), Map.of(), Map.of(), Map.of(), Map.of(), Set.of(), "", Map.of());

        public Table(Map<String, Integer> classes, Map<String, Integer> methods, Map<String, Integer> fields,
                Map<String, Set<String>> injected, Map<String, Set<String>> enums,
                Set<String> memberNames, String digest) {
            this(classes, methods, fields, injected, enums, memberNames, digest, Map.of());
        }

        boolean isEmpty() { return digest.isEmpty(); }

        public String modOf(String target, String member) {
            return owners.getOrDefault(target + "#" + member, "");
        }

        int classAccess(String name) { return classes.getOrDefault(name, 0); }
        int methodAccess(String owner, String name, String desc) {
            return methods.getOrDefault(owner + "#" + name + desc, 0);
        }
        int fieldAccess(String owner, String name, String desc) {
            return fields.getOrDefault(owner + "#" + name + ":" + desc, 0);
        }
    }

    /**
     * Read every jar's {@code fabric.mod.json} {@code accessWidener} (Fabric's metadata key for
     * the class tweaker file, either format) and merge the files. The loader uses the same table
     * for planning and the rewrite cache digest: a mod class rewritten under one table is not reused under
     * another. A file Fabric would refuse to read (bad header, missing file) is a refusal here
     * too: Knot fails the launch before any mod code runs ({@code "Failed to read classTweaker
     * file from mod"}).
     */
    public static Table read(String[] jars) {
        return read(new Builder(), jars);
    }

    /** Only a VM dedicated to one pack reserves a private game surface. The loader's
     * ordinary table and that surface must come from exactly the same reads. */
    public static Table read(String[] jars, String facts) throws IOException {
        return read(jars, facts, false);
    }

    public static Table read(String[] jars, String facts, boolean recipeCandidate) throws IOException {
        var builder = new Builder();
        builder.launch = LaunchAccess.begin(facts);
        builder.recipeCandidate = recipeCandidate && builder.launch != null;
        var table = read(builder, jars);
        if (builder.launch == null) return table;
        if (builder.recipeCandidate) builder.launch.recipeStub(table);
        String applied = builder.launch.install();
        if (applied.isEmpty()) return table;
        return new Table(table.classes(), table.methods(), table.fields(), table.injected(),
                table.enums(), table.memberNames(), table.digest() + "\naccess\n" + applied, table.owners());
    }

    private static Table read(Builder builder, String[] jars) {
        for (String jar : jars) {
            try (var file = new JarFile(jar)) {
                ZipEntry meta = file.getEntry("fabric.mod.json");
                if (meta == null) {
                    builder.recipeCandidate = false;
                    continue;
                }
                String json;
                try (InputStream in = file.getInputStream(meta)) {
                    json = new String(in.readAllBytes(), StandardCharsets.UTF_8);
                }
                // The Loader visitor alone creates a null stub. Don't publish it
                // if a Mixin could replace it. Even when the weave is disabled,
                // reject declarations, escaped keys and alternate class sources.
                if (builder.recipeCandidate && (json.indexOf('\\') >= 0 || json.contains("\"mixins\"")
                        || json.contains("\"preLaunch\"") || file.isMultiRelease()
                        || file.getEntry(LaunchAccess.RECIPE + ".class") != null)) {
                    builder.recipeCandidate = false;
                }
                String path = topLevelString(json, "accessWidener");
                if (path == null) continue;
                String id = topLevelString(json, "id");
                String source = "mod " + (id == null ? jar : id) + ", " + path;
                ZipEntry entry = file.getEntry(path);
                if (entry == null) throw Bridge.refuse("Missing classTweaker file for " + source);
                try (var reader = new BufferedReader(new InputStreamReader(file.getInputStream(entry), StandardCharsets.UTF_8))) {
                    builder.read(reader, source, id == null ? "" : id);
                } catch (IOException e) {
                    throw Bridge.refuse("Failed to read classTweaker file for " + source + ": " + e);
                }
            } catch (IOException e) {
                throw Bridge.refuse("Failed to read classTweaker file from " + jar + ": " + e);
            }
        }
        return builder.build();
    }

    /** {@link #read} for tests and nested reads: one tweaker file's text. */
    static Table parse(String text) {
        var builder = new Builder();
        try {
            builder.read(new BufferedReader(new java.io.StringReader(text)), "<text>");
        } catch (IOException e) {
            throw new AssertionError(e);
        }
        return builder.build();
    }

    /**
     * Loader 0.20.1 adds transitive rows in accessWidener v2, interface injection in
     * classTweaker v1 and enum extension in classTweaker v2. The namespace is official
     * for an unobfuscated 26.x game. The transitive prefix only affects development tools.
     */
    static final class Builder {
        LaunchAccess launch;
        boolean recipeCandidate;
        final Map<String, Integer> classes = new HashMap<>(), methods = new HashMap<>(), fields = new HashMap<>();
        final Map<String, Set<String>> injected = new HashMap<>(), enums = new HashMap<>();
        final Map<String, String> owners = new HashMap<>();
        final Set<String> memberNames = new HashSet<>();
        final StringBuilder text = new StringBuilder();

        void read(BufferedReader reader, String source) throws IOException {
            read(reader, source, "");
        }

        void read(BufferedReader reader, String source, String modId) throws IOException {
            String file = source + ":1";
            String header = reader.readLine();
            if (header == null) throw Bridge.refuse("Invalid access widener file header in " + file);
            String[] h = header.split("\\s+");
            // Loader's four successive formats, in ClassTweakerReaderImpl.readHeader order.
            int version = h.length != 3 ? 0 : switch (h[0] + " " + h[1]) {
                case "accessWidener v1" -> 1;
                case "accessWidener v2" -> 2;
                case "classTweaker v1" -> 3;
                case "classTweaker v2" -> 4;
                default -> 0;
            };
            if (version == 0) throw Bridge.refuse("Invalid access widener file header in " + file + ": " + header);
            if (!h[2].equals("official")) {
                throw Bridge.refuse("Namespace (" + h[2] + ") does not match current runtime namespace (official) in " + file);
            }
            text.append(header).append('\n');
            int number = 1;
            for (String line; (line = reader.readLine()) != null; ) {
                file = source + ":" + ++number;
                int hash = line.indexOf('#');
                if (hash >= 0) {
                    line = line.substring(0, hash);
                    // Only accessWidener v1 trims, and only on a line containing a comment.
                    if (version == 1) line = line.trim();
                }
                if (line.isEmpty()) continue;
                if (Character.isWhitespace(line.codePointAt(0))) {
                    throw Bridge.refuse("Leading whitespace is not allowed in " + file);
                }
                text.append(line).append('\n');
                String[] t = line.split(version == 1 ? "\\s+" : "[ \\t]+");
                String kind = version >= 2 && t[0].startsWith("transitive-")
                        ? t[0].substring("transitive-".length()) : t[0];
                if (version >= 3 && kind.equals("inject-interface")) {
                    require(t.length == 3, file, line);
                    String raw = rawType(t[2]);
                    injected.computeIfAbsent(t[1], k -> new HashSet<>()).add(raw);
                    owners.putIfAbsent(t[1] + "#" + raw, modId);
                    continue;
                }
                if (version >= 4 && kind.equals("extend-enum")) {
                    require(t.length == 3, file, line);
                    enums.computeIfAbsent(t[1], k -> new HashSet<>()).add(t[2]);
                    owners.putIfAbsent(t[1] + "#" + t[2], modId);
                    continue;
                }
                int access = switch (kind.toLowerCase(Locale.ROOT)) {
                    case "accessible" -> ACCESSIBLE;
                    case "extendable" -> EXTENDABLE;
                    case "mutable" -> MUTABLE;
                    default -> throw Bridge.refuse("Unknown access type: " + kind + " in " + file);
                };
                require(t.length >= 3, file, line);
                if (t[2].contains(".")) {
                    throw Bridge.refuse("Class-names must use '/' in " + file + ": " + t[2]);
                }
                switch (t[1]) {
                    case "class" -> require(t.length == 3 && access != MUTABLE, file, line);
                    case "method" -> {
                        require(t.length == 5 && access != MUTABLE, file, line);
                        methods.merge(t[2] + "#" + t[3] + t[4], access, (a, b) -> a | b);
                        memberNames.add(t[3]);
                    }
                    case "field" -> {
                        require(t.length == 5 && access != EXTENDABLE, file, line);
                        fields.merge(t[2] + "#" + t[3] + ":" + t[4], access, (a, b) -> a | b);
                        memberNames.add(t[3]);
                    }
                    default -> throw Bridge.refuse("Unsupported type: '" + t[1] + "' in " + file);
                }
                // Keep the actual tokens for a launch permission. A concatenated key can
                // collide with a malformed name or descriptor in an untrusted file.
                if (launch != null) launch.declare(t, access);
                // AccessWidenerImpl.applyAccess also opens the owner of a widened member.
                if (access != MUTABLE) classes.merge(t[2], access, (a, b) -> a | b);
            }
        }

        private static void require(boolean ok, String file, String line) {
            if (!ok) throw Bridge.refuse("Malformed class tweaker line in " + file + ": " + line.strip());
        }

        /** An injected interface may carry type arguments ({@code FabricTagAppender<TT;>}). */
        private static String rawType(String name) {
            int angle = name.indexOf('<');
            return angle < 0 ? name : name.substring(0, angle);
        }

        Table build() {
            if (text.isEmpty()) return Table.EMPTY;
            return new Table(Map.copyOf(classes), Map.copyOf(methods), Map.copyOf(fields),
                    copy(injected), copy(enums), Set.copyOf(memberNames),
                    ClassInputs.digest(text.toString().getBytes(StandardCharsets.UTF_8)),
                    Map.copyOf(owners));
        }

        private static Map<String, Set<String>> copy(Map<String, Set<String>> map) {
            var out = new HashMap<String, Set<String>>();
            map.forEach((k, v) -> out.put(k, Set.copyOf(v)));
            return Map.copyOf(out);
        }
    }

    /**
     * The string value of {@code key} in a JSON document's top-level object, or null. A small
     * scanner, not a parser: it skips nested values and string escapes, which is all
     * {@code fabric.mod.json}'s {@code accessWidener} needs, and the sandbox has no JSON library.
     */
    static String topLevelString(String json, String key) {
        int i = skip(json, 0);
        if (i >= json.length() || json.charAt(i) != '{') return null;
        i++;
        while (true) {
            i = skip(json, i);
            if (i >= json.length() || json.charAt(i) == '}') return null;
            if (json.charAt(i) == ',') { i++; continue; }
            if (json.charAt(i) != '"') return null;
            int[] end = {0};
            String name = string(json, i, end);
            i = skip(json, end[0]);
            if (i >= json.length() || json.charAt(i) != ':') return null;
            i = skip(json, i + 1);
            if (i < json.length() && json.charAt(i) == '"') {
                String value = string(json, i, end);
                if (name.equals(key)) return value;
                i = end[0];
            } else {
                if (name.equals(key)) return null;
                i = value(json, i);
            }
        }
    }

    private static int skip(String s, int i) {
        while (i < s.length() && (Character.isWhitespace(s.charAt(i)) || s.charAt(i) == '﻿')) i++;
        return i;
    }

    private static String string(String s, int i, int[] end) {
        var out = new StringBuilder();
        for (i++; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '"') { end[0] = i + 1; return out.toString(); }
            if (c == '\\' && i + 1 < s.length()) {
                char e = s.charAt(++i);
                switch (e) {
                    case 'n' -> out.append('\n');
                    case 't' -> out.append('\t');
                    case 'r' -> out.append('\r');
                    case 'b' -> out.append('\b');
                    case 'f' -> out.append('\f');
                    case 'u' -> {
                        if (i + 4 < s.length()) out.append((char) Integer.parseInt(s.substring(i + 1, i + 5), 16));
                        i += 4;
                    }
                    default -> out.append(e);
                }
            } else {
                out.append(c);
            }
        }
        end[0] = s.length();
        return out.toString();
    }

    /** The index after the JSON value at {@code i} (object, array or bare literal). */
    private static int value(String s, int i) {
        int depth = 0;
        for (; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '"') {
                int[] end = {0};
                string(s, i, end);
                i = end[0] - 1;
            } else if (c == '{' || c == '[') {
                depth++;
            } else if (c == '}' || c == ']') {
                if (depth == 0) return i;
                if (--depth == 0) return i + 1;
            } else if (c == ',' && depth == 0) {
                return i;
            }
        }
        return i;
    }

    // ---- Runtime half: what a planned site runs. ----

    private static final MethodHandle COUNTED;
    private static final MethodHandle REQUIRE_RECEIVER;
    private static final MethodHandle BUILDER_WRITE;
    private static final MethodHandle BLOCK_DROPS;
    private static final MethodHandle VALID_BLOCKS;
    private static final MethodHandle PUT_VALID_BLOCKS;

    static {
        try {
            var lookup = MethodHandles.lookup();
            COUNTED = lookup.findStatic(Tweaks.class, "answer",
                    MethodType.methodType(Object.class, String.class, String.class, String.class, Class.class));
            REQUIRE_RECEIVER = lookup.findStatic(Objects.class, "requireNonNull",
                    MethodType.methodType(Object.class, Object.class));
            BUILDER_WRITE = lookup.findStatic(Boundary.class, "countBuilderWrite",
                    MethodType.methodType(void.class, Object.class, Object.class, String.class, String.class, String.class));
            BLOCK_DROPS = lookup.findStatic(Tweaks.class, "blockDrops",
                    MethodType.methodType(Object.class, Object.class, String.class, String.class, String.class, Class.class));
            VALID_BLOCKS = lookup.findStatic(Tweaks.class, "validBlocks",
                    MethodType.methodType(Object.class, Object.class, String.class, String.class, String.class, Class.class));
            PUT_VALID_BLOCKS = lookup.findStatic(Tweaks.class, "putValidBlocks",
                    MethodType.methodType(void.class, Object.class, Object.class, String.class, String.class, String.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /**
     * Bootstrap of a counted site: a call or field access on a game member only a class tweaker
     * makes reachable. It counts {@code owner#name desc} on each execution and answers what any
     * counted call answers (a placeholder that refuses on use, a zero, or nothing), never the
     * member's real value: Decaf's surface does not have the widened member.
     *
     * <p>The host models an entity builder's size and loot table and a block builder's map color, so
     * a write of one of these fields also names its builder ({@link Boundary#countBuilderWrite}). The
     * emitted site is the same as before. The map color's site may name a mod's subclass as its owner,
     * so its owner is not compared: the host finds the builder itself.
     *
     * <p>A read of a block builder's {@code drops} is answered while the builder still holds what its
     * constructor stored ({@link Bridge#blockDrops}), and counted like any other from then on.
     *
     * <p>A read or a write of a {@code BlockEntityType}'s {@code validBlocks} asks the bridge first, which
     * keeps the set of {@code BEEHIVE} alone ({@link Bridge#validBlocks}, {@link Bridge#putValidBlocks}).
     *
     * <p>A read of {@code PoiTypes.TYPE_BY_STATE} is counted like any other, and its placeholder also
     * takes the writes the bridge can keep ({@link PoiMapWrites}). A read that is proved to go into such
     * a write and nowhere else has {@link #poiMapReceiver} in place of this site.
     */
    public static CallSite counted(MethodHandles.Lookup caller, String ignored, MethodType type,
            String owner, String name, String desc, int instance) {
        Class<?> result = type.returnType();
        if (instance != 0 && result == void.class && ((name + desc).equals("mapColor:Ljava/util/function/Function;")
                || owner.equals("net/minecraft/world/entity/EntityType$Builder")
                        && ((name + desc).equals("dimensions:Lnet/minecraft/world/entity/EntityDimensions;")
                                || (name + desc).equals("lootTable:Lnet/minecraft/resources/DependantName;")))) {
            MethodHandle write = MethodHandles.insertArguments(BUILDER_WRITE, 2, owner, name, desc);
            return new ConstantCallSite(MethodHandles.filterArguments(write, 0, REQUIRE_RECEIVER).asType(type));
        }
        if (instance != 0 && result != void.class
                && owner.equals("net/minecraft/world/level/block/state/BlockBehaviour$Properties")
                && (name + desc).equals("drops:Lnet/minecraft/resources/DependantName;")) {
            MethodHandle read = MethodHandles.insertArguments(BLOCK_DROPS, 1, owner, name, desc, result);
            return new ConstantCallSite(MethodHandles.filterArguments(read, 0, REQUIRE_RECEIVER).asType(type));
        }
        if (instance != 0 && owner.equals("net/minecraft/world/level/block/entity/BlockEntityType")
                && (name + desc).equals("validBlocks:Ljava/util/Set;")) {
            MethodHandle access = result == void.class
                    ? MethodHandles.insertArguments(PUT_VALID_BLOCKS, 2, owner, name, desc)
                    : MethodHandles.insertArguments(VALID_BLOCKS, 1, owner, name, desc, result);
            return new ConstantCallSite(MethodHandles.filterArguments(access, 0, REQUIRE_RECEIVER).asType(type));
        }
        MethodHandle answer = MethodHandles.insertArguments(COUNTED, 0, owner, name, desc, result)
                .asType(MethodType.methodType(result));
        answer = MethodHandles.dropArguments(answer, 0, type.parameterList());
        // Counted instance sites take an Object receiver, even when its symbolic class
        // is inaccessible. A null receiver throws before any count. Static arguments may be null.
        if (instance != 0) answer = MethodHandles.filterArguments(answer, 0, REQUIRE_RECEIVER);
        return new ConstantCallSite(answer);
    }

    private static Object blockDrops(Object builder, String owner, String name, String desc, Class<?> result) {
        Object drops = Placeholders.isPlaceholder(builder) ? null : Bridge.blockDrops(builder);
        return drops != null ? drops : answer(owner, name, desc, result);
    }

    // The bridge sees a counted call's placeholder as null, an operand it does not know.
    private static Object validBlocks(Object type, String owner, String name, String desc, Class<?> result) {
        Object set = Bridge.validBlocks(Placeholders.isPlaceholder(type) ? null : type);
        return set != null ? set : answer(owner, name, desc, result);
    }

    private static void putValidBlocks(Object type, Object set, String owner, String name, String desc) {
        if (!Bridge.putValidBlocks(Placeholders.isPlaceholder(type) ? null : type,
                Placeholders.isPlaceholder(set) ? null : set)) {
            answer(owner, name, desc, void.class);
        }
    }

    /**
     * A read of {@code PoiTypes.TYPE_BY_STATE} whose value is only the receiver of a {@code Map.put} with
     * a dropped result: {@code ModClassLoader} emits this where it proved that. It is counted
     * when that put is not answered ({@link PoiMapWrites#receiver}), or here, as any other read is,
     * when the bridge cannot keep a put now.
     */
    public static Map<?, ?> poiMapReceiver() {
        Object map = PoiMapWrites.receiver(Rewrite.GUARDED);
        return (Map<?, ?>) (map != null ? map
                : answer(PoiMapWrites.OWNER, PoiMapWrites.FIELD, PoiMapWrites.DESC, Map.class));
    }

    private static Object answer(String owner, String name, String desc, Class<?> result) {
        // Field keys include a ':' separator. The host cannot infer a reference result from
        // ":L..." or ":[..." as it can from a JVM method descriptor. Use the site's actual
        // return type here. A put has a void result even when the field holds a reference.
        if (desc.startsWith(":") && !result.isPrimitive()) {
            Boundary.count(owner, name, desc);
            Object counted = decaf.rt.Placeholders.forCall(result, owner, name, desc);
            // Without the guards a mod could test an unknown previous holder unseen.
            return PoiMapWrites.field(owner, name, desc) ? PoiMapWrites.wrap(counted, Rewrite.GUARDED) : counted;
        }
        Object answer = Boundary.counted(owner, name, desc, result);
        if (PoiMapWrites.field(owner, name, desc)) Bridge.exposePoiMap(true);
        return answer;
    }

    /** Only a class override below the symbolic owner can supersede the changed
     * default here. Leave invocation to the original instruction and its usual policy. */
    public static boolean classOverride(Object value, Class<?> owner, String name, String desc) {
        if (value == null || value instanceof UnknownClassCarrier || Placeholders.isPlaceholder(value)) return false;
        try {
            for (Class<?> c = value.getClass(); c != null && c != owner; c = c.getSuperclass()) {
                for (var method : c.getDeclaredMethods()) {
                    int flags = method.getModifiers();
                    if (Modifier.isStatic(flags) || Modifier.isPrivate(flags) || !method.getName().equals(name)) continue;
                    if (MethodType.methodType(method.getReturnType(), method.getParameterTypes()).descriptorString().equals(desc))
                        return Modifier.isPublic(flags) && !Modifier.isAbstract(flags);
                }
            }
        } catch (LinkageError unavailable) {
            // An unrelated signature can be missing. Keep the count if the override is unproven.
        }
        return false;
    }

    /** A runtime Class query sees the table of its caller, even when the target is a JDK type. */
    public static void checkType(Class<?> target, Object value, Class<?> caller, boolean fromClass) {
        if (target == null || value == null || value instanceof UnknownClassCarrier || Placeholders.isPlaceholder(value)) return;
        Class<?> source = fromClass ? (Class<?>) value : value.getClass();
        if (target.isAssignableFrom(source)) return;
        decaf.rt.GameMixins.observe("isAssignableFrom", target, source);
        while (target.isArray() && source.isArray()) {
            target = target.componentType();
            source = source.componentType();
        }
        if (!target.isInterface() || source.isArray() || source.isPrimitive()) return;
        String iface = target.getName().replace('.', '/');
        String targets = ((ModClassLoader) caller.getClassLoader()).missingInjection(iface);
        if (targets != null) checkInjection(source, iface, targets);
    }

    /** For a direct call or type check, the planner already knows the target interface. */
    public static void injected(Object value, String iface, String targets, int dimensions) {
        if (value == null || value instanceof UnknownClassCarrier || Placeholders.isPlaceholder(value)) return;
        Class<?> source = value.getClass();
        for (int i = 0; i < dimensions; i++) {
            if (!source.isArray()) return;
            source = source.componentType();
        }
        if (!source.isArray() && !source.isPrimitive()) {
            decaf.rt.GameMixins.checkName(source, iface);
            checkInjection(source, iface, targets);
        }
    }

    /** A subclass may already implement the interface even if a base lacks it. */
    private static void checkInjection(Class<?> source, String iface, String targets) {
        boolean target = false;
        String dotted = iface.replace('/', '.');
        List<Class<?>> pending = new ArrayList<>();
        Set<Class<?>> seen = new HashSet<>();
        pending.add(source);
        while (!pending.isEmpty()) {
            Class<?> c = pending.removeLast();
            if (c == null || !seen.add(c)) continue;
            if (c.getName().equals(dotted)) return;
            if (targets.contains(";" + c.getName() + ";")) target = true;
            pending.add(c.getSuperclass());
            pending.addAll(List.of(c.getInterfaces()));
        }
        if (target) throw Bridge.refuse("class tweaker inject-interface " + iface + " on "
                + source.getName().replace('.', '/') + ": Decaf's game class does not implement it");
    }

    /** Constant-specific subclasses inherit the enum's public fields. A public
     * declaration on the subclass wins a named lookup, but getFields lists both. */
    public static void checkPublicEnumField(Class<?> type, String field, String missing) {
        if (type == null || field == null) return;
        checkEnumField(type, field, missing);
        Class<?> parent = type.getSuperclass();
        if (parent == null || !parent.isEnum() || !missing.contains(";" + parent.getName() + "." + field + ";")) return;
        try {
            if (java.lang.reflect.Modifier.isPublic(type.getDeclaredField(field).getModifiers())) return;
        } catch (NoSuchFieldException absent) {
            // The lookup continues on the enum itself.
        }
        checkEnumField(parent, field, missing);
    }

    public static void checkPublicEnumFields(Class<?> type, String missing) {
        checkEnum(type, missing);
        if (type != null) checkEnum(type.getSuperclass(), missing);
    }

    /** The stub field itself is visible even if no transformer initializes the constant. */
    public static void checkEnumField(Class<?> type, String field, String missing) {
        if (type != null && field != null && field.indexOf(';') < 0 && field.indexOf('.') < 0
                && missing.contains(";" + type.getName() + "." + field + ";")) {
            throw Bridge.refuse("class tweaker extend-enum " + type.getName().replace('.', '/') + ": missing field " + field);
        }
    }

    /** The receiver of Class.getEnumConstants or the class argument of Enum.valueOf. */
    public static void checkEnum(Class<?> type, String missing) {
        if (type != null && missing.contains(";" + type.getName() + ";")) {
            throw Bridge.refuse("class tweaker extend-enum " + type.getName().replace('.', '/')
                    + ": Decaf's enum is missing constants");
        }
    }
}
