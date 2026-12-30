package decaf.rt.fabric;

import static java.lang.constant.ConstantDescs.CD_Object;
import static java.lang.constant.ConstantDescs.CD_void;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationElement;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute;
import java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

/**
 * Verifies that {@link BeaconAccessor} accepts any interface Mixin targeting
 * {@code BeaconBlockEntity} whose methods are valid static {@code @Accessor}s of
 * {@code BEACON_EFFECTS} / {@code VALID_EFFECTS}, enforces {@code siteOffset} (0 for getters,
 * 1 for static setters), and rejects invalid shapes.
 */
public final class BeaconAccessorProbe {
    private static final ClassDesc TARGET = ClassDesc.ofInternalName(BeaconAccessor.TARGET);
    private static final ClassDesc MIXIN_ANN = ClassDesc.of("org.spongepowered.asm.mixin.Mixin");
    private static final ClassDesc ACCESSOR_ANN = ClassDesc.of("org.spongepowered.asm.mixin.gen.Accessor");
    private static final ClassDesc MUTABLE_ANN = ClassDesc.of("org.spongepowered.asm.mixin.Mutable");
    private static final ClassDesc INVOKER_ANN = ClassDesc.of("org.spongepowered.asm.mixin.gen.Invoker");
    private static final ClassDesc LIST = ClassDesc.of("java.util.List");
    private static final ClassDesc SET = ClassDesc.of("java.util.Set");

    private BeaconAccessorProbe() {}

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private static Annotation mixinOf(ClassDesc... targets) {
        List<AnnotationValue> values = new ArrayList<>();
        for (ClassDesc t : targets) values.add(AnnotationValue.ofClass(t));
        return Annotation.of(MIXIN_ANN, AnnotationElement.ofArray("value", values.toArray(AnnotationValue[]::new)));
    }

    private static Annotation accessorOf(String field) {
        return field == null
                ? Annotation.of(ACCESSOR_ANN)
                : Annotation.of(ACCESSOR_ANN, AnnotationElement.ofString("value", field));
    }

    private static ClassModel parse(byte[] bytes) {
        return ClassFile.of().parse(bytes);
    }

    private static byte[] buildCustomAccessor(String name) {
        return ClassFile.of().build(ClassDesc.ofInternalName(name), cb -> {
            cb.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
              .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
              .withMethod("readEffects", MethodTypeDesc.of(LIST),
                      ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                              .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("BEACON_EFFECTS")))
                              .withCode(code -> code.aconst_null().areturn()))
              .withMethod("writeEffects", MethodTypeDesc.of(CD_void, LIST),
                      ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                              .with(RuntimeVisibleAnnotationsAttribute.of(
                                      Annotation.of(MUTABLE_ANN), accessorOf("BEACON_EFFECTS")))
                              .withCode(code -> code.return_()))
              .withMethod("getVALID_EFFECTS", MethodTypeDesc.of(SET),
                      ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                              .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf(null)))
                              .withCode(code -> code.aconst_null().areturn()))
              .withMethod("setVALID_EFFECTS", MethodTypeDesc.of(CD_void, SET),
                      ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                              .with(RuntimeVisibleAnnotationsAttribute.of(
                                      Annotation.of(MUTABLE_ANN), accessorOf(null)))
                              .withCode(code -> code.return_()));
        });
    }

    private static byte[] buildProxy(String owner, String methodName, MethodTypeDesc desc,
            String syntheticTargetName, int padNops) {
        return ClassFile.of().build(ClassDesc.ofInternalName(owner), cb -> {
            cb.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
              .withMethod(methodName, desc, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb.withCode(code -> {
                  for (int i = 0; i < padNops; i++) code.nop();
                  if (desc.parameterCount() == 1) code.aload(0);
                  code.invokestatic(TARGET, syntheticTargetName, desc);
                  if (desc.returnType().equals(CD_void)) code.return_();
                  else code.areturn();
              }));
        });
    }

    private static List<String> rewriteProxy(byte[] proxyBytes, Map<String, BeaconAccessor> accessors) {
        ClassModel cm = parse(proxyBytes);
        String cls = cm.thisClass().asInternalName();
        List<String> emittedCalls = new ArrayList<>();
        boolean[] replacedAny = {false};
        byte[] out = ClassFile.of().transformClass(cm, (clb, ce) -> {
            if (ce instanceof MethodModel mm) {
                String source = cls + "#" + mm.methodName().stringValue();
                int[] offset = {0};
                clb.transformMethod(mm, (mb, me) -> {
                    if (me instanceof java.lang.classfile.CodeModel code) {
                        mb.withCode(cob -> {
                            for (CodeElement elem : code) {
                                int at = offset[0];
                                if (elem instanceof Instruction ins) {
                                    offset[0] = at + ins.sizeInBytes();
                                }
                                if (elem instanceof InvokeInstruction call && BeaconAccessor.proxyCall(call)) {
                                    BeaconAccessor acc = accessors.get(
                                            BeaconAccessor.key(source, call.type().stringValue()));
                                    if (acc != null && acc.emit(cob, call, source, at)) {
                                        replacedAny[0] = true;
                                        continue;
                                    }
                                }
                                cob.with(elem);
                            }
                        });
                    } else {
                        mb.with(me);
                    }
                });
            } else {
                clb.with(ce);
            }
        });
        if (!replacedAny[0]) return List.of();
        ClassModel rewritten = parse(out);
        for (MethodModel mm : rewritten.methods()) {
            mm.code().ifPresent(code -> {
                for (CodeElement e : code) {
                    if (e instanceof InvokeInstruction inv) {
                        emittedCalls.add(inv.owner().asInternalName() + "#" + inv.name().stringValue()
                                + inv.type().stringValue());
                    }
                }
            });
        }
        return emittedCalls;
    }

    public static void main(String[] args) {
        // 1. General arbitrary mod accessor interface (no Friends & Foes name or digest).
        String custom = "demo/any/CustomBeaconAccessor";
        Map<String, BeaconAccessor> map = BeaconAccessor.read(parse(buildCustomAccessor(custom)));
        check(map.size() == 4, "expected 4 accessors, got " + map.size());

        // Getter at siteOffset == 0 succeeds; shifted (siteOffset == 1) is rejected.
        List<String> getValidOk = rewriteProxy(
                buildProxy(custom, "getVALID_EFFECTS", MethodTypeDesc.of(SET), "demo$getValid_$md$abc$0", 0), map);
        check(getValidOk.equals(List.of("decaf/rt/Bridge#validBeaconEffects()Ljava/lang/Object;")),
                "getVALID_EFFECTS: " + getValidOk);
        List<String> getValidBadOffset = rewriteProxy(
                buildProxy(custom, "getVALID_EFFECTS", MethodTypeDesc.of(SET), "demo$getValid_$md$abc$0", 1), map);
        check(getValidBadOffset.isEmpty(), "getter with pad nop must not rewrite: " + getValidBadOffset);

        List<String> getEffectsOk = rewriteProxy(
                buildProxy(custom, "readEffects", MethodTypeDesc.of(LIST), "demo$getEffects_$md$abc$0", 0), map);
        check(getEffectsOk.equals(List.of(BeaconAccessor.TARGET + "#$decaf$get$BEACON_EFFECTS()Ljava/util/List;")),
                "readEffects: " + getEffectsOk);
        List<String> getEffectsBadOffset = rewriteProxy(
                buildProxy(custom, "readEffects", MethodTypeDesc.of(LIST), "demo$getEffects_$md$abc$0", 1), map);
        check(getEffectsBadOffset.isEmpty(), "readEffects with pad nop must not rewrite");

        // Setter at siteOffset == 1 (after aload_0) succeeds; shifted (siteOffset == 2) is rejected.
        List<String> setEffectsOk = rewriteProxy(
                buildProxy(custom, "writeEffects", MethodTypeDesc.of(CD_void, LIST), "demo$setEffects_$md$abc$0", 0), map);
        check(setEffectsOk.equals(List.of("decaf/rt/Bridge#putBeaconEffects(Ljava/lang/Object;ZLjava/lang/String;)V")),
                "writeEffects: " + setEffectsOk);
        List<String> setEffectsBadOffset = rewriteProxy(
                buildProxy(custom, "writeEffects", MethodTypeDesc.of(CD_void, LIST), "demo$setEffects_$md$abc$0", 1), map);
        check(setEffectsBadOffset.isEmpty(), "setter with pad nop must not rewrite: " + setEffectsBadOffset);

        List<String> setValidOk = rewriteProxy(
                buildProxy(custom, "setVALID_EFFECTS", MethodTypeDesc.of(CD_void, SET), "demo$setValid_$md$abc$0", 0), map);
        check(setValidOk.equals(List.of("decaf/rt/Bridge#putBeaconEffects(Ljava/lang/Object;ZLjava/lang/String;)V")),
                "setVALID_EFFECTS: " + setValidOk);
        List<String> setValidBadOffset = rewriteProxy(
                buildProxy(custom, "setVALID_EFFECTS", MethodTypeDesc.of(CD_void, SET), "demo$setValid_$md$abc$0", 1), map);
        check(setValidBadOffset.isEmpty(), "setVALID_EFFECTS with pad nop must not rewrite");

        // Non-proxy call (no _$md$) is rejected.
        List<String> nonProxy = rewriteProxy(
                buildProxy(custom, "getVALID_EFFECTS", MethodTypeDesc.of(SET), "plainStaticMethod", 0), map);
        check(nonProxy.isEmpty(), "non-proxy call must not rewrite");

        // 2. Negative twins for read():
        // Setter without @Mutable must be rejected (fields are final in 26.3).
        byte[] missingMutable = ClassFile.of().build(ClassDesc.ofInternalName("demo/NoMutable"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
                .withMethod("set", MethodTypeDesc.of(CD_void, LIST),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("BEACON_EFFECTS")))
                                .withCode(code -> code.return_())));
        check(BeaconAccessor.read(parse(missingMutable)).isEmpty(), "missing @Mutable");

        // Wrong field name must be rejected.
        byte[] wrongField = ClassFile.of().build(ClassDesc.ofInternalName("demo/WrongField"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
                .withMethod("get", MethodTypeDesc.of(SET),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("OTHER_FIELD")))
                                .withCode(code -> code.aconst_null().areturn())));
        check(BeaconAccessor.read(parse(wrongField)).isEmpty(), "wrong field");

        // Wrong target class must be rejected.
        byte[] wrongTarget = ClassFile.of().build(ClassDesc.ofInternalName("demo/WrongTarget"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(CD_Object)))
                .withMethod("get", MethodTypeDesc.of(SET),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("VALID_EFFECTS")))
                                .withCode(code -> code.aconst_null().areturn())));
        check(BeaconAccessor.read(parse(wrongTarget)).isEmpty(), "wrong target");

        // Non-static accessor method must be rejected.
        byte[] instanceMethod = ClassFile.of().build(ClassDesc.ofInternalName("demo/InstanceMethod"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
                .withMethod("get", MethodTypeDesc.of(SET),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_ABSTRACT, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("VALID_EFFECTS")))));
        check(BeaconAccessor.read(parse(instanceMethod)).isEmpty(), "instance method");

        // Extra @Invoker annotation must be rejected.
        byte[] extraAnn = ClassFile.of().build(ClassDesc.ofInternalName("demo/ExtraAnn"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
                .withMethod("get", MethodTypeDesc.of(SET),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(
                                        accessorOf("VALID_EFFECTS"), Annotation.of(INVOKER_ANN)))
                                .withCode(code -> code.aconst_null().areturn())));
        check(BeaconAccessor.read(parse(extraAnn)).isEmpty(), "extra Mixin annotation");

        // Wrong descriptor (returns Object instead of Set) must be rejected.
        byte[] wrongDesc = ClassFile.of().build(ClassDesc.ofInternalName("demo/WrongDesc"), cb -> cb
                .withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .with(RuntimeInvisibleAnnotationsAttribute.of(mixinOf(TARGET)))
                .withMethod("get", MethodTypeDesc.of(CD_Object),
                        ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> mb
                                .with(RuntimeVisibleAnnotationsAttribute.of(accessorOf("VALID_EFFECTS")))
                                .withCode(code -> code.aconst_null().areturn())));
        check(BeaconAccessor.read(parse(wrongDesc)).isEmpty(), "wrong descriptor");

        System.out.println("beacon accessor checked");
    }
}
