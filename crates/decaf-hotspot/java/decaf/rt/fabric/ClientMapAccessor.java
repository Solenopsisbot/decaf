package decaf.rt.fabric;

import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;

/**
 * Two 26.3 client launch accessors whose targets live in the parent. Let Mixin
 * select them (including the plugin veto) and generate its real static proxy.
 * The parent shim cannot acquire the synthetic target method. Only that
 * proxy's call can be lowered to the corresponding private static field read.
 *
 * <p>P8 (w1220): CreativeCore's accessor is in its common config, so a dedicated server
 * selects it too ({@link #named(String, boolean)}). On both sides its counted read is wrapped in
 * {@link decaf.rt.placeholder.ByClassWrites}, which answers only a {@code put} with a {@code Class} key.
 * On a client, Sodium can also issue a counted write with an {@code Identifier} key.
 */
record ClientMapAccessor(String mod, String config, String name, String digest,
                         String method, String target, String field) {
    private static final ClientMapAccessor ARGUMENTS = new ClientMapAccessor(
            "creativecore", "creativecore.fabric.mixins.json",
            "team.creative.creativecore.mixin.ArgumentTypeInfosAccessor",
            "ecf2c1d6ef64b782520fe45b686f5aed56b4bccac47ad77b39a17007ba8f1cb7",
            "getByClass", "net/minecraft/commands/synchronization/ArgumentTypeInfos", "BY_CLASS");
    private static final ClientMapAccessor DEBUG = new ClientMapAccessor(
            "sodium", "sodium-common.mixins.json",
            "net.caffeinemc.mods.sodium.mixin.features.gui.hooks.debug.DebugScreenEntriesAccessor",
            "5beabbf14cdaa07d3ed44539495b39051429f6d11843f90ce89748bc5d22007d",
            "sodium$getEntries", "net/minecraft/client/gui/components/debug/DebugScreenEntries", "ENTRIES_BY_ID");

    /** The pinned accessor binary-named {@code name} on a client, or on a server ({@code client} false). */
    static ClientMapAccessor named(String name, boolean client) {
        if (ARGUMENTS.name.equals(name)) return ARGUMENTS;
        // Sodium's debug screen map exists only on the client.
        return client && DEBUG.name.equals(name) ? DEBUG : null;
    }

    static boolean proxyCall(InvokeInstruction call) {
        if (call.opcode() != Opcode.INVOKESTATIC || !call.type().equalsString("()Ljava/util/Map;")) return false;
        String owner = call.owner().asInternalName();
        return owner.equals(ARGUMENTS.target) || owner.equals(DEBUG.target);
    }

    String source() {
        return name.replace('.', '/') + "#" + method;
    }

    void emit(CodeBuilder code) {
        // Both maps contain vanilla registrations before the hook. Neither
        // populated object graph is available. Count at invocation, and let
        // the wrapper refuse any use other than a reviewed write.
        code.ldc(target).ldc(field).ldc("Ljava/util/Map;")
                .invokestatic(ClassDesc.of("decaf.rt.sandbox.Boundary"), "countedField",
                        MethodTypeDesc.ofDescriptor("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;"));
        if (this == ARGUMENTS) {
            // P8: the same counted placeholder also takes a Class-keyed put.
            code.invokestatic(ClassDesc.of("decaf.rt.placeholder.ByClassWrites"), "wrap",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;"));
        }
        if (this == DEBUG) {
            code.invokestatic(ClassDesc.of("decaf.rt.placeholder.ByClassWrites"), "wrapDebugEntries",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;"));
        }
        code.checkcast(ClassDesc.of("java.util.Map"));
    }
}
