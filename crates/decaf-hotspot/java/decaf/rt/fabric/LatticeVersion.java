package decaf.rt.fabric;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;

/** Lattice 2.2.0 bundled by Axiom 6.2.0. Fold only its private world-version read. */
final class LatticeVersion {
    static final String PLUGIN = "com.moulberry.lattice.LatticeMixinConfigPlugin";
    static final String DIGEST = "9a86a14a5378e25ba1e0e528ea77e8651e658a5ef27042d15b08d02236c8b1fd";
    private static final String SOURCE = PLUGIN.replace('.', '/') + "#shouldApplyMixin";

    static boolean selected(String side, String[] rows) {
        if (!"CLIENT".equals(side)) return false;
        for (int i = 0; i < rows.length; i += 4) {
            if ("lattice".equals(rows[i]) && "lattice263.mixins.json".equals(rows[i + 1])) return true;
        }
        return false;
    }

    // javap -c -p: on the first -1 sentinel the plugin opens /version.json
    // at 35, assigns only get("world_version").getAsInt() at 92 and closes
    // both local readers. At 176 only the static int survives. Fold that
    // expression, counting the omitted resource/Gson effects. No substitute
    // resource or stream is handed to a mod. Leave the plugin's lazy guard,
    // cache and entire version-selection algorithm in the original method.
    static boolean rewrite(CodeBuilder code, String source, int offset, CodeElement element) {
        if (offset != 24 || !SOURCE.equals(source) || !(element instanceof FieldInstruction read)
                || read.opcode() != Opcode.GETSTATIC || !read.name().equalsString("dataVersion")) return false;
        var ready = code.newLabel();
        code.with(read).dup().iconst_m1().if_icmpne(ready).pop()
                .ldc(read.owner().asInternalName()).ldc("<versionResourceEffects>").ldc("()V")
                .invokestatic(ClassDesc.of("decaf.rt.sandbox.Boundary"), "countTrusted",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"))
                // 26.3 SharedConstants.WORLD_VERSION, javap -constants.
                .ldc(5023).dup().putstatic(read.owner().asSymbol(), "dataVersion", java.lang.constant.ConstantDescs.CD_int)
                .labelBinding(ready);
        return true;
    }
}
