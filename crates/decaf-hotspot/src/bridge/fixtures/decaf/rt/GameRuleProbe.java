package decaf.rt;

import static java.lang.constant.ConstantDescs.*;

import decaf.rt.sandbox.Rewrite;
import decaf.rt.sandbox.Tweaks;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.Map;
import java.util.Set;

/** Generated mod-side declarations through ModClassLoader's real transform. */
public final class GameRuleProbe extends ModClassLoader implements AutoCloseable {
    private static final String RULES = Carriers.RULE + "s";

    private GameRuleProbe(String facts, boolean widen) throws IOException {
        super(new String[0], facts, GameRuleProbe.class.getClassLoader(), "rule-test-" + widen,
                widen ? new Tweaks.Table(Map.of(RULES, 1),
                        Map.of(RULES + "#registerInteger" + Carriers.REGISTER_INTEGER, 1),
                        Map.of(), Map.of(), Map.of(), Set.of("registerInteger"), "rule-probe")
                        : Tweaks.Table.EMPTY);
    }

    @Override protected boolean hasFabricLoader() { return true; }

    public static Object[] run(String facts) throws Exception {
        var cf = ClassFile.of();
        var base = ClassDesc.ofInternalName(Carriers.RULE_BUILDER);
        var builder = ClassDesc.ofInternalName(Carriers.BOOLEAN_BUILDER);
        var category = ClassDesc.ofInternalName(Carriers.CATEGORY);
        var rules = ClassDesc.ofInternalName(RULES);
        var flag = MethodTypeDesc.ofDescriptor(Carriers.FOR_BOOLEAN);
        var number = MethodTypeDesc.ofDescriptor(Carriers.REGISTER_INTEGER);
        int flags = ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC;
        byte[] original = cf.build(ClassDesc.of("sample.Declarations"), cb -> cb.withFlags(ClassFile.ACC_PUBLIC)
                .withMethodBody("factory", MethodTypeDesc.of(CD_Object), flags, code -> code
                        .lineNumber(10).iconst_1().lineNumber(11).invokestatic(base, "forBoolean", flag)
                        .getstatic(category, "DROPS", category)
                        .invokevirtual(builder, "category", MethodTypeDesc.of(builder, category))
                        .areturn())
                .withMethodBody("computed", MethodTypeDesc.of(CD_Object, CD_boolean), flags, code -> code
                        .iload(0).invokestatic(base, "forBoolean", flag).areturn())
                .withMethodBody("join", MethodTypeDesc.of(CD_Object, CD_boolean), flags, code -> {
                    var target = code.newLabel();
                    code.iconst_0().iload(0).ifne(target).pop().iconst_1().labelBinding(target)
                            .invokestatic(base, "forBoolean", flag).areturn();
                })
                .withMethodBody("bounded", MethodTypeDesc.of(CD_Object), flags, code -> code
                        .ldc("example:radius").getstatic(category, "MISC", category)
                        .bipush(21).iconst_0().sipush(1000).invokestatic(rules, "registerInteger", number)
                        .areturn()));
        for (boolean widen : new boolean[]{false, true}) {
            try (var loader = new GameRuleProbe(facts, widen)) {
                byte[] copy = loader.transform(original);
                for (var method : cf.parse(copy).methods()) {
                    int sites = 0;
                    for (var element : method.code().orElseThrow()) {
                        if (element instanceof InvokeDynamicInstruction call
                                && call.bootstrapMethod().methodName().equals("literalRuleSite")) sites++;
                    }
                    String name = method.methodName().stringValue();
                    int expected = name.equals("factory") || widen && name.equals("bounded") ? 1 : 0;
                    if (sites != expected) throw new AssertionError(name + " has " + sites + " literal sites");
                }
                if (widen) {
                    var probe = loader.defineClass("sample.Declarations", copy, 0, copy.length);
                    return new Object[]{probe.getMethod("factory").invoke(null), probe.getMethod("bounded").invoke(null)};
                }
            } finally {
                Rewrite.localClasses(name -> false);
            }
        }
        throw new AssertionError();
    }
}
