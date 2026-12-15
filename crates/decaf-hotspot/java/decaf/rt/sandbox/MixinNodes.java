package decaf.rt.sandbox;

import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_int;
import static java.lang.constant.ConstantDescs.CD_void;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.SortedSet;
import java.util.TreeSet;

/**
 * An extension can publish an edited copy of a selected mixin during preApply. Never give
 * it write access to the parent's private final State.classNode. Keep the published object
 * separately, under the identity of the real State. The selection and State have the lifetime
 * of one MixinWeaver (one launch per JVM). Later targets and extensions see the same object,
 * including subsequent edits to it. A failed weave does not undo prior extension side effects.
 *
 * <p>No Mixin type in the signatures: the sandbox also builds without the optional weaver.
 */
public final class MixinNodes {
    private MixinNodes() {}

    private static final String TRANSFORMER = "org/spongepowered/asm/mixin/transformer/";
    private static final String EXTRAS = "com/llamalad7/mixinextras/utils/";
    private static final String STATE = TRANSFORMER + "MixinInfo$State";
    private static final String TARGET = TRANSFORMER + "TargetClassContext";
    private static final String INTERNALS = EXTRAS + "MixinInternals";
    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.sandbox.MixinNodes");
    private static final ClassDesc NODE = ClassDesc.of("org.objectweb.asm.tree.ClassNode");
    private static final MethodTypeDesc READ = MethodTypeDesc.of(CD_Object, CD_Object, CD_Object);

    private record Model(ClassLoader mods, Class<?> state, Class<?> copy) {}
    private static volatile Model installed;
    private static final IdentityHashMap<Object, Publication> published = new IdentityHashMap<>();
    private static final ThreadLocal<Trace> current = new ThreadLocal<>();

    private static final class Publication {
        Object node;
        boolean uncertain;
    }

    /** Isolate nested class loads and carry uncertainty to later weaves using the same edit. */
    public static final class Trace {
        private final Trace parent;
        private Scope applying;
        private boolean dispatched;
        private ArrayList<Publication> observed;

        private Trace(Trace parent) { this.parent = parent; }

        private void observe(Publication edit) {
            if (observed == null) observed = new ArrayList<>();
            if (!observed.contains(edit)) observed.add(edit);
        }

        public boolean finish(boolean countedOrFailed) {
            if (parent == null) current.remove();
            else current.set(parent);
            if (observed == null && !(dispatched && countedOrFailed)) return false;
            synchronized (published) {
                boolean inherited = false;
                if (observed != null) {
                    for (Publication edit : observed) inherited |= edit.uncertain;
                }
                if (countedOrFailed || inherited) {
                    // Extensions can retain a node (or a subtree) and change it in a
                    // later callback without reading its State again. Plain class
                    // loads that did not dispatch extensions have no such effect.
                    for (Publication edit : dispatched ? published.values() : observed) edit.uncertain = true;
                }
                return inherited;
            }
        }
    }

    public static Trace begin() {
        if (installed == null) return null;
        Trace trace = new Trace(current.get());
        current.set(trace);
        return trace;
    }

    /** Snapshot the identities before any extension can edit the set. Never call a mod comparator. */
    private static final class Scope {
        final IdentityHashMap<Object, Boolean> selected = new IdentityHashMap<>();
        final IdentityHashMap<Object, Object> copies = new IdentityHashMap<>();

        Scope(SortedSet<?> mixins) {
            if (mixins.getClass() == TreeSet.class) {
                for (Object info : mixins) selected.put(info, Boolean.TRUE);
            }
        }
    }

    /** Only called from MixinWeaver's wrapper of TargetClassContext.preApply. */
    public static void preApply(SortedSet<?> mixins, Runnable extensions) {
        Trace trace = current.get();
        if (trace == null) {
            extensions.run();
            return;
        }
        trace.dispatched = true;
        Scope prior = trace.applying;
        trace.applying = new Scope(mixins);
        try {
            extensions.run();
        } finally {
            trace.applying = prior;
        }
    }

    /** Hook the return of the real State.createClassNode. The pinned body always returns a fresh copy. */
    public static void copied(Object node, Object state, Object info, int flags) {
        if (flags != 0) return;
        Trace trace = current.get();
        if (trace != null && trace.applying != null && trace.applying.selected.containsKey(info)
                && !InlineExecutor.inTask()) trace.applying.copies.put(node, state);
    }

    static boolean models(Class<?> type, String fieldName) {
        Model model = installed;
        return model != null && type == model.state && fieldName.equals("classNode");
    }

    /** Called only for the modeled operation after the usual parent, shim and descriptor checks. */
    static boolean publish(ClassLoader caller, Field field, Object state, Object node) {
        Model model = installed;
        if (model == null || caller != model.mods || field.getDeclaringClass() != model.state
                || !field.getName().equals("classNode") || node == null || node.getClass() != model.copy
                || state == null || state.getClass() != model.state || InlineExecutor.inTask()
                || !field.canAccess(state)) return false;
        Trace trace = current.get();
        if (trace == null || trace.applying == null || trace.applying.copies.get(node) != state) return false;
        trace.applying.copies.remove(node);
        synchronized (published) {
            Publication edit = published.computeIfAbsent(state, ignored -> new Publication());
            edit.node = node;
            trace.observe(edit);
        }
        return true;
    }

    /** Every reader first does its own original access, including Java access and receiver checks. */
    public static Object read(Object original, Object state) {
        return read(original, state, false);
    }

    /** A mod can retain the mutable original even before the first publication. */
    static Object exposed(Object original, Object state) {
        return read(original, state, true);
    }

    private static Object read(Object original, Object state, boolean exposed) {
        synchronized (published) {
            Publication edit = exposed ? published.computeIfAbsent(state, ignored -> new Publication())
                    : published.get(state);
            if (edit == null) return original;
            Trace trace = current.get();
            if (trace != null) trace.observe(edit);
            return edit.node == null ? original : edit.node;
        }
    }

    /** Also cover getters obtained before the first publication, including bound handles. */
    static MethodHandle getter(MethodHandle original) throws ReflectiveOperationException {
        var read = MethodHandles.lookup().findStatic(MixinNodes.class, "exposed",
                MethodType.methodType(Object.class, Object.class, Object.class));
        return MethodHandles.foldArguments(
                read.asType(original.type().insertParameterTypes(0, original.type().returnType())), original);
    }

    /**
     * As in MixinFiles, define the classes in their own loader and protection domain before boot.
     * Only the exact audited bodies in sponge-mixin 0.17.5 and MixinExtras 0.5.5 participate.
     * On different inputs retain the normal refusal. No model is enabled after a partial install.
     */
    public static void install(ClassLoader mods, Class<?> bootstrap) throws Exception {
        ClassLoader loader = bootstrap.getClassLoader();
        if (loader == null || loader != mods.getParent() || loader != MixinNodes.class.getClassLoader()) return;
        byte[] state = pinned(loader, STATE, "ace55cc9d0d0c51c288227ecf8298a66c666dc04282c4e968f755c2443e4e80e");
        byte[] target = pinned(loader, TARGET, "e15e3ddafc0b7570c94e6364e91aa78d82111dda4fdcb8dbff92b30967e456f5");
        byte[] extras = pinned(loader, INTERNALS, "f7c9dd94f50fa5bccd391062459f500f4bd307cf03bd06af22b4b24f7dda8157");
        if (state == null || target == null || extras == null) return;
        var transformer = parent(loader, TRANSFORMER + "IMixinTransformer");
        var internalField = parent(loader, EXTRAS + "InternalField");
        if (!sameSource(transformer, bootstrap)
                || !sameSource(internalField, parent(loader, "com/llamalad7/mixinextras/MixinExtrasBootstrap"))) return;
        var host = MethodHandles.privateLookupIn(transformer, MethodHandles.lookup());
        var utils = MethodHandles.privateLookupIn(internalField, MethodHandles.lookup());
        var files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.ofResourceParsing(loader).orElse(ClassHierarchyResolver.defaultResolver())));
        Class<?> stateClass = host.defineClass(instrument(files, state));
        host.defineClass(instrument(files, target));
        utils.defineClass(instrument(files, extras));
        Class<?> copy = parent(loader, TRANSFORMER + "MixinInfo$MixinClassNode");
        if (sameSource(copy, bootstrap)) installed = new Model(mods, stateClass, copy);
    }

    private static boolean sameSource(Class<?> a, Class<?> b) {
        var source = a.getProtectionDomain().getCodeSource();
        var expected = b.getProtectionDomain().getCodeSource();
        return a.getClassLoader() == b.getClassLoader() && source != null && expected != null
                && source.getLocation() != null && source.getLocation().equals(expected.getLocation());
    }

    private static Class<?> parent(ClassLoader loader, String internal) throws ClassNotFoundException {
        return Class.forName(internal.replace('/', '.'), false, loader);
    }

    private static byte[] pinned(ClassLoader loader, String name, String sha) throws IOException {
        try (var in = loader.getResourceAsStream(name + ".class")) {
            if (in == null) return null;
            byte[] bytes = in.readAllBytes();
            return Sha256.hex(bytes).equals(sha) ? bytes : null;
        }
    }

    private static byte[] instrument(ClassFile files, byte[] bytes) {
        var model = files.parse(bytes);
        String owner = model.thisClass().asInternalName();
        ClassTransform patch = (builder, element) -> {
            if (element instanceof MethodModel method) {
                CodeTransform changes = edits(owner, method.methodName().stringValue());
                if (changes != null) {
                    builder.transformMethod(method, MethodTransform.transformingCode(changes));
                    return;
                }
            }
            builder.with(element);
        };
        return files.transformClass(model, patch);
    }

    private static CodeTransform edits(String owner, String method) {
        if (owner.equals(STATE) && (method.equals("getClassNode") || method.equals("createClassNode"))) {
            return (code, element) -> {
                if (element instanceof FieldInstruction field && field.opcode() == Opcode.GETFIELD
                        && field.owner().asInternalName().equals(STATE) && field.name().equalsString("classNode")) {
                    code.with(field);
                    code.aload(0).invokestatic(SELF, "read", READ).checkcast(NODE);
                } else if (method.equals("createClassNode") && element instanceof ReturnInstruction ret
                        && ret.opcode() == Opcode.ARETURN) {
                    code.dup().aload(0).aload(0).getfield(ClassDesc.ofInternalName(STATE), "this$0",
                            ClassDesc.ofInternalName(TRANSFORMER + "MixinInfo")).iload(1);
                    code.invokestatic(SELF, "copied",
                            MethodTypeDesc.of(CD_void, CD_Object, CD_Object, CD_Object, CD_int)).areturn();
                } else code.with(element);
            };
        }
        if (owner.equals(TARGET) && method.equals("preApply")) {
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("preApply")
                        && call.owner().asInternalName().equals(TRANSFORMER + "ext/Extensions")) {
                    ClassDesc sorted = ClassDesc.of("java.util.SortedSet");
                    code.aload(0).getfield(ClassDesc.ofInternalName(TARGET), "mixins", sorted);
                    code.invokestatic(ClassDesc.of("decaf.rt.mixin.impl.MixinWeaver"), "preApply",
                            MethodTypeDesc.of(CD_void, call.owner().asSymbol(), call.typeSymbol().parameterType(0), sorted));
                } else code.with(element);
            };
        }
        if (owner.equals(INTERNALS) && method.equals("getClassNode")) {
            // MixinExtras is trusted parent code. Its reflective read does not cross Boundary.
            return (code, element) -> {
                if (element instanceof InvokeInstruction call && call.name().equalsString("get")
                        && call.owner().asInternalName().equals(EXTRAS + "InternalField")) {
                    // [field,state] -> [state,field,state] -> [state,original] -> [published or original]
                    code.dup_x1();
                    code.with(call);
                    code.swap().invokestatic(SELF, "read", READ);
                } else code.with(element);
            };
        }
        return null;
    }
}
