package decaf.rt.sandbox;

import static java.lang.classfile.ClassFile.*;

import decaf.rt.Bridge;
import java.io.IOException;
import java.lang.classfile.AccessFlags;
import java.lang.classfile.AttributeMapper;
import java.lang.classfile.AttributedElement;
import java.lang.classfile.Attributes;
import java.lang.classfile.BufWriter;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.ClassReader;
import java.lang.classfile.CustomAttribute;
import java.lang.classfile.FieldModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.attribute.InnerClassInfo;
import java.lang.classfile.attribute.InnerClassesAttribute;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.net.JarURLConnection;
import java.net.URISyntaxException;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;

/**
 * Apply selected Fabric access rows to generated parent shims before definition.
 * No mod bytecode is copied. A private directory precedes the original class path
 * only in a VM dedicated to one launch. The same parent serves the resulting class
 * files to HotSpot, ClassInputs, Mixin and ShimFields. A reusable VM has no directory.
 */
final class LaunchAccess {
    private static Path reserved;
    private static Set<String> exact = Set.of();
    private static boolean started;
    /** The one launch with a private directory, for {@link #extendEnum}. */
    private static LaunchAccess current;

    /** Called only via JNI after selection in a VM dedicated to one pack. Never read a path from a mod or property. */
    private static synchronized void reserve(String directory, String[] protectedClasses) throws IOException {
        if (reserved != null || started) throw new IOException("Fabric game surface already in use");
        reserved = Path.of(directory).toRealPath();
        exact = Set.copyOf(Arrays.asList(protectedClasses));
    }

    static synchronized LaunchAccess begin(String facts) throws IOException {
        if (started && reserved != null) throw new IOException("Fabric game surface is single-use");
        started = true;
        if (reserved == null) return null;
        String header;
        try (var reader = Files.newBufferedReader(Path.of(facts))) {
            header = reader.readLine();
        }
        String prefix = "# decaf-shims 1 ";
        if (header == null || !header.startsWith(prefix)) return null;
        String digest = header.substring(prefix.length());
        if (!digest.matches("[0-9a-f]{64}")) return null;
        String source = archive("META-INF/decaf/shims/" + digest);
        if (source != null) current = new LaunchAccess(reserved, digest, source);
        return current;
    }

    private static final ClassLoader PARENT = LaunchAccess.class.getClassLoader();
    private static final ClassFile FILES = ClassFile.of();

    /** Require the resource actually chosen by the parent to be in the indexed shim jar. */
    private static String archive(String resource) throws IOException {
        URL url = PARENT.getResource(resource);
        if (url == null || !url.getProtocol().equals("jar")
                || !(url.openConnection() instanceof JarURLConnection jar)
                || !jar.getJarFileURL().getProtocol().equals("file")
                || !resource.equals(jar.getEntryName())) return null;
        return jar.getJarFileURL().toExternalForm();
    }

    private final Path root;
    private final String digest;
    private final String source;
    private final Map<String, Integer> classes = new HashMap<>();
    private record Method(String name, String descriptor) {}
    private final Map<String, Map<Method, Integer>> methods = new HashMap<>();
    private final Map<String, ClassModel> originals = new HashMap<>();
    private final Set<String> opened = new HashSet<>();
    private final Set<String> extended = new HashSet<>();
    private final Map<String, Map<Method, Integer>> changes = new HashMap<>();

    private LaunchAccess(Path root, String digest, String source) {
        this.root = root;
        this.digest = digest;
        this.source = source;
    }

    void declare(String[] row, int access) {
        String owner = row[2];
        if (!owner.startsWith("net/minecraft/") || !safeName(owner)) return;
        if (row[1].equals("class")) {
            classes.merge(owner, access, (x, y) -> x | y);
        } else if (row[1].equals("method") && (!row[3].startsWith("<") || row[3].equals("<init>"))
                && !row[3].startsWith("$decaf$") && !DecafNames.descriptorNamesDecaf(row[4])) {
            methods.computeIfAbsent(owner, k -> new HashMap<>())
                    .merge(new Method(row[3], row[4]), access, (x, y) -> x | y);
        }
    }

    /** No empty, relative, escaped, drive or URL segments can become path components. */
    private static boolean safeName(String name) {
        if (name.endsWith("/") || name.contains("//")) return false;
        for (int i = 0; i < name.length(); i++) {
            char c = name.charAt(i);
            if (!(c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9'
                    || c == '/' || c == '_' || c == '$')) return false;
        }
        return true;
    }

    private ClassModel original(String owner) throws IOException {
        if (exact.contains(owner)) return null;
        if (originals.containsKey(owner)) return originals.get(owner);
        String name = owner + ".class";
        if (Bridge.isShim(digest, owner) != 1 || !source.equals(archive(name))) return null;
        ClassModel model;
        try (var in = ClassInputs.open(PARENT.getResource(name))) {
            model = FILES.parse(in.readAllBytes());
        }
        if (!model.thisClass().asInternalName().equals(owner)) throw new IOException("wrong shim in " + name);
        originals.put(owner, model);
        return model;
    }

    private static final String MARKER = "(Ldecaf/rt/Marker;)V";

    private static boolean loadsThis(Instruction i) {
        return i instanceof LoadInstruction load && load.typeKind() == TypeKind.REFERENCE && load.slot() == 0;
    }

    private static boolean initializes(Instruction i, String owner, String desc) {
        return i instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKESPECIAL
                && call.owner().asInternalName().equals(owner) && call.name().equalsString("<init>")
                && call.type().equalsString(desc);
    }

    /** Only ShimGen's no-op marker chain, ending at Object's zero-argument constructor. */
    private static boolean marker(ClassModel model, String base) {
        boolean root = base.equals("java/lang/Object");
        for (var m : model.methods()) {
            if (!m.methodName().equalsString("<init>") || !m.methodType().equalsString(MARKER)
                    || m.flags().flagsMask() != (ACC_PROTECTED | ACC_SYNTHETIC)
                    || m.code().isEmpty() || !m.code().get().exceptionHandlers().isEmpty()) continue;
            var ins = m.code().get().elementStream().filter(Instruction.class::isInstance)
                    .map(Instruction.class::cast).toList();
            return ins.size() == (root ? 3 : 4) && loadsThis(ins.getFirst())
                    && (root || ins.get(1) instanceof LoadInstruction arg
                            && arg.typeKind() == TypeKind.REFERENCE && arg.slot() == 1)
                    && initializes(ins.get(ins.size() - 2), base, root ? "()V" : MARKER)
                    && ins.getLast().opcode() == Opcode.RETURN;
        }
        return false;
    }

    /** A new subclass must not inherit a library superclass's state or behavior. */
    private boolean ordinary(ClassModel model) throws IOException {
        return model != null && (model.flags().flagsMask() & ACC_PUBLIC) != 0
                && model.findAttribute(Attributes.permittedSubclasses()).isEmpty() && generated(model);
    }

    /** Whether ShimGen made this class and every superclass of it. */
    private boolean generated(ClassModel model) throws IOException {
        var visited = new HashSet<String>();
        while (model != null && visited.add(model.thisClass().asInternalName())) {
            if ((model.flags().flagsMask() & (ACC_INTERFACE | ACC_ENUM | ACC_SYNTHETIC)) != 0) return false;
            String base = model.superclass().orElseThrow().asInternalName();
            if (!marker(model, base)) return false;
            if (base.equals("java/lang/Object")) return true;
            if (!base.startsWith("net/minecraft/") || !safeName(base)) return false;
            model = original(base);
        }
        return false;
    }

    /** Open a named member interface only when it consists solely of one abstract callback. */
    private void inspectClass(String owner, int access) throws IOException {
        int split = owner.indexOf('$');
        if (split < 0) {
            if ((access & Tweaks.EXTENDABLE) == 0) return;
            ClassModel model = original(owner);
            if (ordinary(model) && (model.flags().flagsMask() & ACC_FINAL) != 0) extended.add(owner);
            return;
        }
        if ((access & Tweaks.ACCESSIBLE) == 0 || owner.indexOf('$', split + 1) >= 0) return;
        String enclosing = owner.substring(0, split);
        if (callback(owner, enclosing, false) && ordinary(original(enclosing))) opened.add(owner);
    }

    private static boolean callbackShape(ClassModel model, boolean alreadyPublic) {
        return model != null && model.flags().flagsMask() == (ACC_ABSTRACT | ACC_INTERFACE | (alreadyPublic ? ACC_PUBLIC : 0))
                && model.interfaces().isEmpty() && model.fields().isEmpty()
                && model.findAttribute(Attributes.permittedSubclasses()).isEmpty()
                && model.methods().size() == 1
                && model.methods().getFirst().flags().flagsMask() == (ACC_PUBLIC | ACC_ABSTRACT)
                && !DecafNames.descriptorNamesDecaf(model.methods().getFirst().methodType().stringValue());
    }

    private boolean callback(String owner, String enclosing, boolean alreadyPublic) throws IOException {
        ClassModel model = original(owner);
        if (!callbackShape(model, alreadyPublic)) return false;
        ClassModel outer = original(enclosing);
        return outer != null && member(model, owner, enclosing) && member(outer, owner, enclosing);
    }

    private static boolean member(ClassModel model, String owner, String enclosing) {
        return model.findAttribute(Attributes.innerClasses()).stream().flatMap(a -> a.classes().stream())
                .anyMatch(i -> i.innerClass().asInternalName().equals(owner)
                        && i.outerClass().isPresent() && i.outerClass().get().asInternalName().equals(enclosing)
                        && i.innerName().isPresent() && (i.flagsMask() & ACC_STATIC) != 0);
    }

    private static final Method NO_ARGUMENTS = new Method("<init>", "()V");

    /**
     * Open a stateless member class such as {@code SessionSearchTrees.Key}, whose instances are
     * only identities. Both the class and its private constructor need an exact {@code accessible}
     * row. The class extends {@code Object}, declares no field, interface or other method, and its
     * constructor keeps its generated route, which still counts every construction no model answers.
     */
    private void inspectIdentity(String owner, int access) throws IOException {
        int split = owner.indexOf('$');
        if (split < 0 || owner.indexOf('$', split + 1) >= 0 || access != Tweaks.ACCESSIBLE
                || methods.getOrDefault(owner, Map.of()).getOrDefault(NO_ARGUMENTS, 0) != Tweaks.ACCESSIBLE) return;
        ClassModel model = original(owner);
        if (model == null || model.flags().flagsMask() != ACC_SUPER
                || !model.superclass().orElseThrow().asInternalName().equals("java/lang/Object")
                || !model.interfaces().isEmpty() || !model.fields().isEmpty() || model.methods().size() != 2
                || !marker(model, "java/lang/Object")) return;
        String enclosing = owner.substring(0, split);
        ClassModel outer = original(enclosing);
        if (!ordinary(outer) || !member(model, owner, enclosing) || !member(outer, owner, enclosing)) return;
        for (var method : model.methods()) {
            if (method.flags().flagsMask() != ACC_PRIVATE || !method.methodName().equalsString(NO_ARGUMENTS.name())
                    || !method.methodType().equalsString(NO_ARGUMENTS.descriptor())
                    || !routed(owner, NO_ARGUMENTS, method)) continue;
            opened.add(owner);
            changes.computeIfAbsent(owner, k -> new HashMap<>()).put(NO_ARGUMENTS, makePublic(ACC_PRIVATE));
        }
    }

    /**
     * Open a member class that mods extend, such as {@code DripParticle.DripHangParticle}. The real
     * widener makes the class public and no more, so a mod's subclass is defined as on Fabric. A
     * constructor opens with an {@code accessible} row of its own and keeps its generated route,
     * which counts every construction no model answers. Without that row the JVM refuses it, as on
     * Fabric. {@link TweakSites} plans every other widened member by the shim's own flags.
     */
    private void inspectBase(String owner, int access) throws IOException {
        int split = owner.indexOf('$');
        if (split < 0 || owner.indexOf('$', split + 1) >= 0 || access != Tweaks.ACCESSIBLE) return;
        ClassModel model = original(owner);
        if (model == null || (model.flags().flagsMask() & ~ACC_ABSTRACT) != ACC_SUPER
                || model.findAttribute(Attributes.permittedSubclasses()).isPresent()
                || !model.superclass().orElseThrow().asInternalName().startsWith("net/minecraft/")
                || !generated(model)) return;
        String enclosing = owner.substring(0, split);
        ClassModel outer = original(enclosing);
        if (!ordinary(outer) || !member(model, owner, enclosing) || !member(outer, owner, enclosing)) return;
        opened.add(owner);
        var permissions = methods.getOrDefault(owner, Map.of());
        for (var method : model.methods()) {
            Method key = new Method(method.methodName().stringValue(), method.methodType().stringValue());
            int flags = method.flags().flagsMask();
            if (!key.name().equals("<init>") || permissions.getOrDefault(key, 0) != Tweaks.ACCESSIBLE
                    || (flags & (ACC_PUBLIC | ACC_SYNTHETIC)) != 0 || !routed(owner, key, method)) continue;
            changes.computeIfAbsent(owner, k -> new HashMap<>()).put(key, makePublic(flags));
        }
    }

    /** Check the generated stub's own route ID against the active surface, including its descriptor. */
    private static boolean routed(String owner, Method key, MethodModel method) {
        if (method.code().isEmpty()) return false;
        int prefix = key.name().equals("<init>") ? 3 : 0;
        var ins = method.code().get().elementStream().filter(Instruction.class::isInstance)
                .map(Instruction.class::cast).limit(prefix + 2).toList();
        if (ins.size() != prefix + 2) return false;
        if (prefix != 0 && !(loadsThis(ins.get(0)) && ins.get(1).opcode() == Opcode.ACONST_NULL
                && initializes(ins.get(2), owner, MARKER))) return false;
        return ins.get(prefix) instanceof ConstantInstruction literal
                && literal.constantValue() instanceof Integer route
                && ins.get(prefix + 1) instanceof InvokeInstruction call
                && call.opcode() == Opcode.INVOKESTATIC
                && call.owner().asInternalName().equals("decaf/rt/SymbolicCall")
                && call.name().equalsString("route") && call.type().equalsString("(I)I")
                && route == Bridge.declaredRoute(owner, key.name(), key.descriptor());
    }

    private boolean takesCallback(String owner, MethodModel method, boolean constructor) throws IOException {
        for (var type : method.methodTypeSymbol().parameterList()) {
            String desc = type.descriptorString();
            if (!desc.startsWith("L" + owner + "$")) continue;
            String name = desc.substring(1, desc.length() - 1);
            if (opened.contains(name)) return true;
            if (constructor && safeName(name) && name.indexOf('$', owner.length() + 1) < 0
                    && callback(name, owner, true)) return true;
        }
        return false;
    }

    private static final Method FLAG_CONSTRUCTOR = new Method("<init>", "(Z)V");

    /**
     * A protected boolean constructor on a concrete shim such as SimpleParticleType.
     * ordinary() already checked both markers. Require a matching routed constructor
     * on the abstract base, no library or default methods and no change to the base.
     * The generated leaf constructor retains its own route and receiver.
     */
    private boolean flagConstructor(ClassModel model, int flags) throws IOException {
        if (flags != ACC_PROTECTED || (model.flags().flagsMask() & ACC_ABSTRACT) != 0) return false;
        String parent = model.superclass().orElseThrow().asInternalName();
        if (!parent.startsWith("net/minecraft/") || parent.indexOf('$') >= 0) return false;
        ClassModel base = original(parent);
        if (base == null || (base.flags().flagsMask() & (ACC_PUBLIC | ACC_ABSTRACT)) != (ACC_PUBLIC | ACC_ABSTRACT)
                || !base.superclass().orElseThrow().asInternalName().equals("java/lang/Object")
                || base.findAttribute(Attributes.permittedSubclasses()).isPresent()
                || !base.interfaces().isEmpty()) return false;
        for (var entry : model.interfaces()) {
            String name = entry.asInternalName();
            if (!name.startsWith("net/minecraft/") || !safeName(name)
                    || !callbackShape(original(name), true)) return false;
        }
        for (var method : base.methods()) {
            if (method.flags().flagsMask() == ACC_PROTECTED && method.methodName().equalsString("<init>")
                    && method.methodType().equalsString(FLAG_CONSTRUCTOR.descriptor()))
                return routed(parent, FLAG_CONSTRUCTOR, method);
        }
        return false;
    }

    private static final String POI_TYPES = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    private static final Method POI_STATES = new Method("getBlockStates",
            "(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;");

    /**
     * {@code PoiTypes.getBlockStates}, which VillagersPlus opens. The bridge models this static
     * method ({@code bridge/poi_types.rs}), but a site {@link TweakSites} counts never enters its
     * route. The opened stub keeps that route, which still counts every call the model declines.
     * No other method follows from this one: each needs a model of its own.
     */
    private static boolean poiStates(String owner, Method key, int flags) {
        return owner.equals(POI_TYPES) && key.equals(POI_STATES) && flags == (ACC_PRIVATE | ACC_STATIC);
    }

    private void inspectMethods(String owner, Map<Method, Integer> permissions) throws IOException {
        if (owner.indexOf('$') >= 0) return;
        String nested = "L" + owner + "$";
        if (!permissions.containsKey(FLAG_CONSTRUCTOR)
                && !(owner.equals(POI_TYPES) && permissions.containsKey(POI_STATES))
                && permissions.entrySet().stream().noneMatch(e -> (e.getValue() & Tweaks.EXTENDABLE) != 0
                        || e.getKey().descriptor().contains(nested))) return;
        ClassModel model = original(owner);
        if (!ordinary(model)) return;
        for (var method : model.methods()) {
            Method key = new Method(method.methodName().stringValue(), method.methodType().stringValue());
            int access = permissions.getOrDefault(key, 0);
            int flags = method.flags().flagsMask();
            if (access == 0 || (flags & (ACC_SYNTHETIC | ACC_BRIDGE | ACC_NATIVE | ACC_ABSTRACT)) != 0) continue;
            int result;
            boolean constructor = key.name().equals("<init>");
            if (constructor || (flags & ACC_STATIC) != 0) {
                if (access != Tweaks.ACCESSIBLE || (flags & ACC_PUBLIC) != 0) continue;
                if (key.equals(FLAG_CONSTRUCTOR)) {
                    if (!flagConstructor(model, flags)) continue;
                } else if (!poiStates(owner, key, flags)
                        && (constructor && !model.superclass().orElseThrow().asInternalName().equals("java/lang/Object")
                        || !takesCallback(owner, method, constructor))) continue;
                result = makePublic(flags);
            } else {
                // No change to virtual dispatch for private or package-private methods.
                // A non-final method can implicitly open a final owner. Require the
                // full declaration and its route even if only the class flag changes.
                if ((access & Tweaks.EXTENDABLE) == 0 || ((flags | model.flags().flagsMask()) & ACC_FINAL) == 0
                        || (flags & (ACC_PUBLIC | ACC_PROTECTED)) == 0) continue;
                result = flags & ~ACC_FINAL;
                if ((access & Tweaks.ACCESSIBLE) != 0) result = makePublic(result);
            }
            boolean extendOwner = (access & Tweaks.EXTENDABLE) != 0 && (model.flags().flagsMask() & ACC_FINAL) != 0;
            if ((!extendOwner && result == flags) || !routed(owner, key, method)) continue;
            if (result != flags) changes.computeIfAbsent(owner, k -> new HashMap<>()).put(key, result);
            if (extendOwner) extended.add(owner);
        }
    }

    private static int makePublic(int flags) {
        return flags & ~(ACC_PRIVATE | ACC_PROTECTED) | ACC_PUBLIC;
    }

    private InnerClassInfo inner(InnerClassInfo info) {
        if (!opened.contains(info.innerClass().asInternalName())) return info;
        return InnerClassInfo.of(info.innerClass(), info.outerClass(), info.innerName(), makePublic(info.flagsMask()));
    }

    static final String RECIPE = "net/minecraft/world/inventory/RecipeBookType";
    private String recipeField;

    /** Loader 0.20.1's EnumExtensionClassVisitor queues the other fields until
     * after the constants and stubs. No constructor call or $VALUES update.
     * One new field avoids inferring the visitation order of multiple mods. */
    void recipeStub(Tweaks.Table table) throws IOException {
        Set<String> names = table.enums().get(RECIPE);
        if (names == null || names.size() != 1 || table.injected().containsKey(RECIPE)
                || classes.containsKey(RECIPE) || methods.containsKey(RECIPE)) return;
        String name = names.iterator().next();
        if (!name.matches("[A-Za-z_][A-Za-z_0-9]{0,254}")) return;
        ClassModel model = original(RECIPE);
        if (model == null || model.fields().stream().anyMatch(f -> f.fieldName().equalsString(name))) return;
        try (var in = ClassInputs.open(PARENT.getResource(RECIPE + ".class"))) {
            if (!AsyncFiles.digest(in.readAllBytes()).equals(
                    "5e3587969cbc6fc37eea1dbb08d83e97c5baefcd2740bf0c6f3719747d6619e8")) return;
        }
        recipeField = name;
    }

    private static final class StubEnumConstant extends CustomAttribute<StubEnumConstant> {
        private static final AttributeMapper<StubEnumConstant> MAPPER = new AttributeMapper<>() {
            public String name() { return "org.spongepowered.asm.mixin.StubEnumConstant"; }
            public AttributeStability stability() { return AttributeStability.STATELESS; }
            public StubEnumConstant readAttribute(AttributedElement owner, ClassReader reader, int pos) {
                return new StubEnumConstant();
            }
            public void writeAttribute(BufWriter out, StubEnumConstant attr) {
                out.writeIndex(attr.attributeName());
                out.writeInt(0);
            }
        };

        StubEnumConstant() { super(MAPPER); }
    }

    private byte[] transform(String owner) {
        Map<Method, Integer> changed = changes.getOrDefault(owner, Map.of());
        return FILES.transformClass(originals.get(owner), (builder, element) -> {
            if (element instanceof AccessFlags flags) {
                int bits = flags.flagsMask();
                if (extended.contains(owner)) bits &= ~ACC_FINAL;
                if (opened.contains(owner)) bits = makePublic(bits);
                builder.withFlags(bits);
            } else if (element instanceof InnerClassesAttribute attribute) {
                builder.with(InnerClassesAttribute.of(attribute.classes().stream().map(this::inner).toList()));
            } else if (recipeField != null && owner.equals(RECIPE) && element instanceof FieldModel field
                    && field.fieldName().equalsString("SMOKER")) {
                builder.with(field);
                builder.withField(recipeField, field.fieldTypeSymbol(), f ->
                        f.withFlags(ACC_PUBLIC | ACC_STATIC | ACC_FINAL | ACC_ENUM).with(new StubEnumConstant()));
            } else if (element instanceof MethodModel method) {
                Method key = new Method(method.methodName().stringValue(), method.methodType().stringValue());
                Integer bits = changed.get(key);
                if (bits == null) builder.with(method);
                else builder.transformMethod(method, (mb, me) -> {
                    if (me instanceof AccessFlags) mb.withFlags(bits);
                    else mb.with(me);
                });
            } else builder.with(element);
        });
    }

    private static boolean resolvesTo(URL url, Path expected) throws IOException {
        if (url == null || !url.getProtocol().equals("file")) return false;
        try {
            return expected.equals(Path.of(url.toURI()));
        } catch (URISyntaxException | IllegalArgumentException e) {
            throw new IOException("invalid local shim URL", e);
        }
    }

    String install() throws IOException {
        for (var row : classes.entrySet()) inspectClass(row.getKey(), row.getValue());
        for (var group : methods.entrySet()) inspectMethods(group.getKey(), group.getValue());
        // After the methods: neither of these is a callback, so it must not open a static
        // method that takes one (takesCallback reads the same set).
        for (var row : classes.entrySet()) {
            inspectIdentity(row.getKey(), row.getValue());
            inspectBase(row.getKey(), row.getValue());
        }
        var targets = new HashSet<>(changes.keySet());
        targets.addAll(extended);
        if (recipeField != null) targets.add(RECIPE);
        for (String owner : opened) {
            targets.add(owner);
            targets.add(owner.substring(0, owner.indexOf('$')));
        }
        if (targets.isEmpty()) return "";
        var emitted = new TreeMap<String, byte[]>();
        for (String owner : targets) emitted.put(owner, transform(owner));
        // Write the entire set before resolving even a superclass. A failure stops this VM's launch.
        for (var entry : emitted.entrySet()) {
            Path path = root.resolve(entry.getKey() + ".class");
            Files.createDirectories(path.getParent());
            Files.write(path, entry.getValue(), StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
        }
        var fingerprint = new Sha256();
        for (var entry : emitted.entrySet()) {
            String owner = entry.getKey();
            define(owner, entry.getValue());
            fingerprint.update(owner + " " + Sha256.hex(entry.getValue()) + "\n");
        }
        return fingerprint.hex();
    }
    /** Define {@code owner} from the bytes just written, without initializing it. */
    private void define(String owner, byte[] bytes) throws IOException {
        String resource = owner + ".class";
        URL chosen = PARENT.getResource(resource);
        if (!resolvesTo(chosen, root.resolve(resource)))
            throw new IOException("game shim overlay was shadowed: " + owner);
        try (var in = ClassInputs.open(chosen)) {
            if (!Arrays.equals(in.readAllBytes(), bytes))
                throw new IOException("game shim overlay bytes changed: " + owner);
        }
        try {
            Class<?> type = Class.forName(owner.replace('/', '.'), false, PARENT);
            var code = type.getProtectionDomain().getCodeSource();
            if (type.getClassLoader() != PARENT || code == null || !resolvesTo(code.getLocation(), root)) {
                throw new IOException("game shim was already loaded outside this launch: " + owner);
            }
        } catch (ClassNotFoundException | LinkageError e) {
            throw new IOException("loading game shim overlay " + owner, e);
        }
    }

    /**
     * Called only via JNI, once Mixin has selected and before any entrypoint, for the constants a
     * proven enum Mixin adds ({@code mixin::game::extend_categories}). As sponge-mixin's enum
     * applicator does, they follow the enum's own, which keep their order and ordinals. Answers a
     * digest of the class, or null when this launch has no private directory, the shim is not the
     * generated one or the enum was already defined. Then the shared shim stays in use.
     */
    private static synchronized String extendEnum(String owner, String[] added) throws IOException {
        return current == null ? null : current.extend(owner, added);
    }

    private String extend(String owner, String[] added) throws IOException {
        if (!owner.startsWith("net/minecraft/") || !safeName(owner)) return null;
        ClassModel model = original(owner);
        Path path = root.resolve(owner + ".class");
        if (model == null || Files.exists(path)) return null;
        byte[] bytes = withConstants(model, added);
        if (bytes == null) return null;
        Files.createDirectories(path.getParent());
        boolean defined = false;
        try {
            Files.write(path, bytes, StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
            define(owner, bytes);
            defined = true;
            return Sha256.hex(bytes);
        } catch (IOException e) {
            // The JVM has the shared class. Its resource must be the shared one again.
            return null;
        } finally {
            if (!defined) Files.deleteIfExists(path);
        }
    }

    private static final MethodTypeDesc ENUM_MARKER = MethodTypeDesc.of(ConstantDescs.CD_void,
            ConstantDescs.CD_String, ConstantDescs.CD_int, ClassDesc.ofInternalName("decaf/rt/Marker"));

    /** {@code model} with {@code added} after its constants, or null unless ShimGen made its initializer. */
    private static byte[] withConstants(ClassModel model, String[] added) {
        ClassDesc self = model.thisClass().asSymbol();
        var names = new ArrayList<String>();
        var fields = new HashSet<String>();
        boolean backed = false;
        for (var field : model.fields()) {
            String name = field.fieldName().stringValue();
            fields.add(name);
            if ((field.flags().flagsMask() & ACC_ENUM) != 0) {
                if (!field.fieldTypeSymbol().equals(self)) return null;
                names.add(name);
            } else if (name.equals("$VALUES")) {
                backed = field.fieldTypeSymbol().equals(self.arrayType());
            }
        }
        if (!backed || names.isEmpty() || added.length == 0) return null;
        // The initializer for the original constants must be the shim's own, byte for byte. The
        // two classes share a constant pool, so equal code has equal operands.
        byte[] original = initializer(model);
        if (original == null
                || !Arrays.equals(original, initializer(FILES.parse(initialize(model, names, names.size())))))
            return null;
        int count = names.size();
        for (String name : added) {
            if (!name.matches("[A-Za-z_][A-Za-z_0-9]{0,254}") || !fields.add(name)) return null;
            names.add(name);
        }
        return initialize(model, names, count);
    }

    private static byte[] initializer(ClassModel model) {
        for (var method : model.methods()) {
            if (!method.methodName().equalsString("<clinit>")) continue;
            return method.findAttribute(Attributes.code()).filter(c -> c.exceptionHandlers().isEmpty())
                    .map(CodeAttribute::codeArray).orElse(null);
        }
        return null;
    }

    /** ShimGen's enum initializer for {@code names}, with a field for each from {@code count} on. */
    private static byte[] initialize(ClassModel model, List<String> names, int count) {
        ClassDesc self = model.thisClass().asSymbol();
        ClassDesc array = self.arrayType();
        String last = names.get(count - 1);
        return FILES.transformClass(model, (builder, element) -> {
            if (element instanceof FieldModel field && field.fieldName().equalsString(last)) {
                builder.with(field);
                for (String name : names.subList(count, names.size()))
                    builder.withField(name, self, ACC_PUBLIC | ACC_STATIC | ACC_FINAL | ACC_ENUM);
            } else if (element instanceof MethodModel method && method.methodName().equalsString("<clinit>")) {
                builder.withMethodBody("<clinit>", ConstantDescs.MTD_void, method.flags().flagsMask(), code -> {
                    for (int i = 0; i < names.size(); i++) {
                        code.new_(self).dup().ldc(names.get(i)).loadConstant(i).aconst_null()
                                .invokespecial(self, "<init>", ENUM_MARKER).putstatic(self, names.get(i), self);
                    }
                    code.loadConstant(names.size()).anewarray(self);
                    for (int i = 0; i < names.size(); i++)
                        code.dup().loadConstant(i).getstatic(self, names.get(i), self).aastore();
                    code.putstatic(self, "$VALUES", array).return_();
                });
            } else builder.with(element);
        });
    }
}
