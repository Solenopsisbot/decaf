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
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.jar.JarFile;
import java.util.zip.ZipEntry;

import decaf.rt.Bridge;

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
 * {@code ClassCastException} or a short {@code values()} where real Fabric runs, and a mod that
 * catches the error could end ran-clean on a wrong answer.
 *
 * <p>{@link TweakSites} finds each such site in a mod class from the table here; the site is then
 * counted or refused instead ({@link #counted}, {@link #guarded}, {@link #injected}). Applying
 * the tweakers to the surface itself, so the widened member behaves as it does on Fabric, is
 * separate work.
 */
public final class Tweaks {
    private Tweaks() {}

    /** Access bits, as Fabric's {@code AccessWidenerVisitor.AccessType}. */
    static final int ACCESSIBLE = 1, EXTENDABLE = 2, MUTABLE = 4;

    /** The pack's table. Empty until {@link #read}; one mod set per JVM, like Knot. */
    static volatile Table table = Table.EMPTY;

    /** What every selected mod's tweaker declares, merged as Fabric merges them. */
    record Table(Map<String, Integer> classes, Map<String, Integer> methods, Map<String, Integer> fields,
            Map<String, Set<String>> injected, Set<String> injectedInterfaces,
            Map<String, Set<String>> enums, Set<String> memberNames, String digest) {
        static final Table EMPTY = new Table(Map.of(), Map.of(), Map.of(), Map.of(), Set.of(), Map.of(), Set.of(), "");

        boolean isEmpty() { return digest.isEmpty(); }

        int classAccess(String name) { return classes.getOrDefault(name, 0); }
        int methodAccess(String owner, String name, String desc) {
            return methods.getOrDefault(owner + "#" + name + desc, 0);
        }
        int fieldAccess(String owner, String name, String desc) {
            return fields.getOrDefault(owner + "#" + name + ":" + desc, 0);
        }
    }

    /** Whether any selected mod declared a tweaker entry. */
    public static boolean active() { return !table.isEmpty(); }

    /**
     * Read every jar's {@code fabric.mod.json} {@code accessWidener} (Fabric's metadata key for
     * the class tweaker file, either format) and merge the files. Returns a digest of the table
     * for the rewrite cache's context: a mod class rewritten under one table is not reused under
     * another. A file Fabric would refuse to read (bad header, missing file) is a refusal here
     * too: Knot fails the launch before any mod code runs ({@code "Failed to read classTweaker
     * file from mod"}).
     */
    public static String read(String[] jars) {
        var builder = new Builder();
        for (String jar : jars) {
            try (var file = new JarFile(jar)) {
                ZipEntry meta = file.getEntry("fabric.mod.json");
                if (meta == null) continue;
                String json;
                try (InputStream in = file.getInputStream(meta)) {
                    json = new String(in.readAllBytes(), StandardCharsets.UTF_8);
                }
                String path = topLevelString(json, "accessWidener");
                if (path == null) continue;
                ZipEntry entry = file.getEntry(path);
                if (entry == null) throw Bridge.refuse("Missing classTweaker file " + path + " from mod in " + jar);
                try (var reader = new BufferedReader(new InputStreamReader(file.getInputStream(entry), StandardCharsets.UTF_8))) {
                    builder.read(reader, path);
                }
            } catch (IOException e) {
                throw Bridge.refuse("Failed to read classTweaker file from " + jar + ": " + e);
            }
        }
        table = builder.build();
        return table.digest;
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
     * Fabric's {@code ClassTweakerReaderImpl} rules: a header {@code accessWidener v1|v2 <ns>} or
     * {@code classTweaker v1|v2 <ns>}; {@code #} comments; no leading whitespace; tokens split
     * on spaces and tabs; {@code [transitive-]accessible|extendable|mutable class|method|field},
     * {@code [transitive-]inject-interface <class> <interface>} and
     * {@code [transitive-]extend-enum <class> <constant>}. The namespace must be the runtime's,
     * {@code official} for an unobfuscated 26.x game. {@code transitive-} only matters to
     * development environments; the runtime applies the entry the same way.
     */
    static final class Builder {
        final Map<String, Integer> classes = new HashMap<>(), methods = new HashMap<>(), fields = new HashMap<>();
        final Map<String, Set<String>> injected = new HashMap<>(), enums = new HashMap<>();
        final Set<String> memberNames = new HashSet<>();
        final StringBuilder text = new StringBuilder();

        void read(BufferedReader reader, String file) throws IOException {
            String header = reader.readLine();
            if (header == null) throw Bridge.refuse("Invalid access widener file header in " + file);
            String[] h = header.trim().split("\\s+");
            if (h.length != 3 || !(h[0].equals("accessWidener") || h[0].equals("classTweaker"))
                    || !(h[1].equals("v1") || h[1].equals("v2"))) {
                throw Bridge.refuse("Invalid access widener file header in " + file + ": " + header);
            }
            if (!h[2].equals("official")) {
                throw Bridge.refuse("Namespace (" + h[2] + ") does not match current runtime namespace (official) in " + file);
            }
            text.append(file).append('\n');
            for (String line; (line = reader.readLine()) != null; ) {
                int hash = line.indexOf('#');
                if (hash >= 0) line = line.substring(0, hash);
                if (line.isBlank()) continue;
                text.append(line.strip()).append('\n');
                String[] t = line.strip().split("[ \\t]+");
                String kind = t[0].startsWith("transitive-") ? t[0].substring("transitive-".length()) : t[0];
                switch (kind) {
                    case "inject-interface" -> {
                        require(t.length == 3, file, line);
                        injected.computeIfAbsent(t[1], k -> new HashSet<>()).add(rawType(t[2]));
                    }
                    case "extend-enum" -> {
                        require(t.length >= 3, file, line);
                        enums.computeIfAbsent(t[1], k -> new HashSet<>()).add(t[2]);
                    }
                    case "accessible", "extendable", "mutable" -> {
                        int access = switch (kind) {
                            case "accessible" -> ACCESSIBLE;
                            case "extendable" -> EXTENDABLE;
                            default -> MUTABLE;
                        };
                        require(t.length >= 3, file, line);
                        switch (t[1]) {
                            case "class" -> {
                                require(t.length == 3 && access != MUTABLE, file, line);
                                classes.merge(t[2], access, (a, b) -> a | b);
                            }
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
                    }
                    default -> throw Bridge.refuse("Unknown access type: " + t[0] + " in " + file);
                }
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
            Set<String> interfaces = new HashSet<>();
            injected.values().forEach(interfaces::addAll);
            return new Table(Map.copyOf(classes), Map.copyOf(methods), Map.copyOf(fields),
                    copy(injected), Set.copyOf(interfaces), copy(enums), Set.copyOf(memberNames),
                    ClassInputs.digest(text.toString().getBytes(StandardCharsets.UTF_8)));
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
    private static final MethodHandle LACKS;
    private static final MethodHandle REFUSE_LACKING;

    static {
        try {
            var lookup = MethodHandles.lookup();
            COUNTED = lookup.findStatic(Tweaks.class, "answer",
                    MethodType.methodType(Object.class, String.class, String.class, String.class, Class.class));
            LACKS = lookup.findStatic(Tweaks.class, "lacks", MethodType.methodType(boolean.class, Object.class, String.class));
            REFUSE_LACKING = lookup.findStatic(Tweaks.class, "refuseLacking",
                    MethodType.methodType(Object.class, Object.class, String.class));
        } catch (ReflectiveOperationException e) {
            throw new ExceptionInInitializerError(e);
        }
    }

    /**
     * Bootstrap of a counted site: a call or field access on a game member only a class tweaker
     * makes reachable. It counts {@code owner#name desc} on each execution and answers what any
     * counted call answers (a placeholder that refuses on use, a zero, or nothing), never the
     * member's real value: Decaf's surface does not have the widened member.
     */
    public static CallSite counted(MethodHandles.Lookup caller, String ignored, MethodType type,
            String owner, String name, String desc) {
        Class<?> result = type.returnType();
        MethodHandle answer = MethodHandles.insertArguments(COUNTED, 0, owner, name, desc, result)
                .asType(MethodType.methodType(result));
        return new ConstantCallSite(MethodHandles.dropArguments(answer, 0, type.parameterList()));
    }

    private static Object answer(String owner, String name, String desc, Class<?> result) {
        // Field keys include a ':' separator. The host cannot infer a reference result from
        // ":L..." or ":[..." as it can from a JVM method descriptor. Use the site's actual
        // return type here. A put has a void result even when the field holds a reference.
        if (desc.startsWith(":") && !result.isPrimitive()) {
            Boundary.count(owner, name, desc);
            return decaf.rt.Placeholders.forCall(result, owner, name, desc);
        }
        return Boundary.counted(owner, name, desc, result);
    }

    /**
     * Bootstrap of a call through an interface some class tweaker injects into a game class
     * ({@code transitive-inject-interface net/minecraft/world/item/Item …/FabricItem}). The call
     * runs as written unless the receiver is a game object that lacks the interface Fabric would
     * have given its class; then it is refused, not an {@code IncompatibleClassChangeError}.
     */
    public static CallSite guarded(MethodHandles.Lookup caller, String name, MethodType type,
            String owner, String desc) throws ReflectiveOperationException {
        Class<?> iface = Class.forName(owner.replace('/', '.'), false, caller.lookupClass().getClassLoader());
        MethodType member = MethodType.fromMethodDescriptorString(desc, caller.lookupClass().getClassLoader());
        MethodHandle call = caller.findVirtual(iface, name, member).asType(type);
        List<Class<?>> rest = type.parameterList().subList(1, type.parameterCount());
        MethodHandle refuse = MethodHandles.dropArguments(MethodHandles.insertArguments(REFUSE_LACKING, 1, owner), 1, rest)
                .asType(type);
        MethodHandle test = MethodHandles.dropArguments(MethodHandles.insertArguments(LACKS, 1, owner), 1, rest)
                .asType(type.changeReturnType(boolean.class));
        return new ConstantCallSite(MethodHandles.guardWithTest(test, refuse, call));
    }

    /**
     * Before a {@code checkcast} or {@code instanceof} of an injected interface: refuse a game
     * object whose class Fabric would have given the interface but Decaf's does not.
     */
    public static void injected(Object value, String iface) {
        if (lacks(value, iface)) refuseLacking(value, iface);
    }

    /**
     * Whether {@code value}'s class, or a superclass or superinterface, is a game class a tweaker
     * injects {@code iface} into, while the class does not implement it. Names only: nothing
     * is loaded.
     */
    static boolean lacks(Object value, String iface) {
        if (value == null) return false;
        Table t = table;
        boolean target = false;
        String dotted = iface.replace('/', '.');
        List<Class<?>> pending = new ArrayList<>();
        Set<Class<?>> seen = new HashSet<>();
        pending.add(value.getClass());
        while (!pending.isEmpty()) {
            Class<?> c = pending.removeLast();
            if (c == null || !seen.add(c)) continue;
            if (c.getName().equals(dotted)) return false;
            Set<String> into = t.injected.get(c.getName().replace('.', '/'));
            if (into != null && into.contains(iface)) target = true;
            pending.add(c.getSuperclass());
            pending.addAll(List.of(c.getInterfaces()));
        }
        return target;
    }

    /** Always throws; typed to return so a guarded site of any result type can use it. */
    private static Object refuseLacking(Object value, String iface) {
        throw Bridge.refuse("class tweaker inject-interface " + iface + " on "
                + value.getClass().getName().replace('.', '/') + ": Decaf's game class does not implement it");
    }

}
