package decaf.rt.mixin.impl;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandles;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.Set;

import static java.lang.constant.ConstantDescs.CD_String;
import static java.lang.constant.ConstantDescs.CD_void;

/**
 * Observe the actual Sponge config, including plugin construction, inherited implementations
 * and plugin classes used by more than one config. No wrapper around a mod class or its
 * callbacks. The pinned processor calls acceptTargets directly, outside PluginHandle.
 */
public final class SelectionHooks {
    private SelectionHooks() {}

    private static final String PREFIX = "org.spongepowered.asm.mixin.transformer.";
    private static final ClassDesc SELF = SelectionHooks.class.describeConstable().orElseThrow();
    private static final ClassDesc HANDLE = ClassDesc.of(PREFIX + "PluginHandle");
    private static final ClassDesc CONFIG = ClassDesc.of(PREFIX + "MixinConfig");
    private static final Set<String> METHODS = Set.of("<init>", "onLoad", "getRefMapperConfig",
            "shouldApplyMixin", "getMixins", "preApply", "postApply");

    static void install(Class<?> bootstrap) throws Exception {
        ClassLoader loader = bootstrap.getClassLoader();
        if (loader != SelectionHooks.class.getClassLoader()) return;
        byte[] handle = pinned(loader, "PluginHandle",
                "e537fd8388fbfb077a8f851d3bb783e65ca6424e27f2eb74329905732fbcdb43");
        byte[] processor = pinned(loader, "MixinProcessor",
                "47baebf8ef42cc3dc4099eee55197b681445014fb7eb3c19c5f9f702e9d7b5a4");
        if (handle == null || processor == null) return; // The unassigned delta stays global.
        Class<?> anchor = Class.forName(PREFIX + "IMixinTransformer", false, loader);
        if (anchor.getClassLoader() != loader || !anchor.getProtectionDomain().getCodeSource()
                .equals(bootstrap.getProtectionDomain().getCodeSource())) return;
        var host = MethodHandles.privateLookupIn(anchor, MethodHandles.lookup());
        var files = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.ofResourceParsing(loader).orElse(ClassHierarchyResolver.defaultResolver())));
        host.defineClass(instrument(files, handle, true));
        host.defineClass(instrument(files, processor, false));
    }

    private static byte[] pinned(ClassLoader loader, String name, String expected) throws Exception {
        try (var in = loader.getResourceAsStream((PREFIX + name).replace('.', '/') + ".class")) {
            if (in == null) return null;
            byte[] bytes = in.readAllBytes();
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes)).equals(expected)
                    ? bytes : null;
        }
    }

    private static byte[] instrument(ClassFile files, byte[] bytes, boolean handle) {
        return files.transformClass(files.parse(bytes), (builder, element) -> {
            if (element instanceof MethodModel method) {
                String name = method.methodName().stringValue();
                if (handle ? METHODS.contains(name) : name.equals("prepareConfigs")) {
                    builder.transformMethod(method, MethodTransform.transformingCode(
                            handle ? callback(name) : acceptTargets()));
                    return;
                }
            }
            builder.with(element);
        });
    }

    private static void begin(CodeBuilder code, String phase) {
        code.invokevirtual(CONFIG, "getName", MethodTypeDesc.of(CD_String)).ldc(phase)
                .invokestatic(SELF, "enter", MethodTypeDesc.of(CD_void, CD_String, CD_String));
    }

    private static void end(CodeBuilder code) {
        code.invokestatic(SELF, "leave", MethodTypeDesc.of(CD_void));
    }

    private static CodeTransform callback(String name) {
        return new CodeTransform() {
            @Override public void atStart(CodeBuilder code) {
                if (name.equals("<init>")) code.aload(1);
                else code.aload(0).getfield(HANDLE, "parent", CONFIG);
                begin(code, name);
            }
            @Override public void accept(CodeBuilder code, CodeElement element) {
                if (element instanceof ReturnInstruction) {
                    if (name.equals("shouldApplyMixin")) {
                        // Preserve the actual boolean and both arguments, including a veto
                        // that leaves no MixinInfo in the processor's prepared list.
                        code.dup().aload(1).aload(2).invokestatic(SELF, "decision",
                                MethodTypeDesc.of(CD_void, java.lang.constant.ConstantDescs.CD_boolean,
                                        CD_String, CD_String));
                    }
                    end(code);
                }
                code.with(element);
            }
        };
    }

    private static CodeTransform acceptTargets() {
        return new CodeTransform() {
            @Override public void accept(CodeBuilder code, CodeElement element) {
                if (element instanceof InvokeInstruction invoke && invoke.name().equalsString("acceptTargets")) {
                    // In this pinned method, local 6 supplies the plugin receiver.
                    begin(code.aload(6), "acceptTargets");
                    code.with(element);
                    end(code);
                } else code.with(element);
            }
        };
    }

    public static void enter(String path, String phase) {
        Selection trace = Selection.active.get();
        if (trace != null) trace.enter(path, phase);
    }

    public static void decision(boolean accepted, String target, String mixin) {
        Selection trace = Selection.active.get();
        if (trace != null) trace.decision(accepted, target, mixin);
    }

    public static void leave() {
        Selection trace = Selection.active.get();
        if (trace != null) trace.leave();
    }
}
