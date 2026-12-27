package decaf.rt.fabric;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.Placeholders;
import decaf.rt.sandbox.AsyncFiles;
import decaf.rt.sandbox.Boundary;
import java.io.IOException;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;

/**
 * Simple Voice Chat 2.6.27's client pack source (docs/hotspot/fabric.md, "Voice Chat's pack
 * source"). Its Mixin gives the game's {@code PackRepository} the interface
 * {@code IPackRepository}, whose one method adds a source to the repository's set. The game shim
 * lives in the parent loader and never gets that Mixin. Only the adjacent cast/invoke pair in the
 * verified {@code FabricClientCompatibilityManager.addResourcePackSource} is lowered. The source
 * goes nowhere: the call counts, and nobody is handed an {@code IPackRepository}.
 */
public final class VoicePacks {
    static final String REPOSITORY = "net/minecraft/server/packs/repository/PackRepository";
    private static final String VOICE = "de/maxhenkel/voicechat/";
    static final String CONFIG = "voicechat.mixins.json";
    static final String MIXIN = VOICE + "mixin/PackRepositoryMixin";
    private static final String DUCK = VOICE + "resourcepacks/IPackRepository";
    static final String MANAGER = VOICE + "intercompatibility/FabricClientCompatibilityManager";
    private static final String MANAGER_DIGEST = "60fee1f0f89aefba7a0ed90b1d6205ca0f5a9b939bdcbc0dfe6a5a9d200a3ed6";
    private static final String ADD = "voicechat$addSource";
    private static final String ADD_DESC = "(Lnet/minecraft/server/packs/repository/RepositorySource;)V";
    private static final ClassDesc SELF = ClassDesc.of(VoicePacks.class.getName());

    // The config is required, has no plugin, and lists the Mixin for the client. The Mixin's
    // method copies the set and adds the source: no result, no other effect.
    static boolean selected(ModClassLoader loader, String[] rows) {
        boolean config = false;
        for (int i = 0; i < rows.length; i += 4) {
            if (rows[i + 1].equals(CONFIG)) {
                if (config || !rows[i].equals("voicechat")) return false;
                config = true;
            }
        }
        return config
                && matches(loader, CONFIG, "9cca64a102478eadee7123dfeec4c09e73f5ba39da47697d2b0a73da73256ab0")
                && matches(loader, MIXIN + ".class",
                        "8ef3be67b7147e41fe86a60b28484a970078b3db5edb8e6ac7ca555dbe9e8197")
                && matches(loader, DUCK + ".class",
                        "5a356073de112a725bd254d296c07a0db3eb1230ea6feddc3ae9594fe05d878a")
                && matches(loader, MANAGER + ".class", MANAGER_DIGEST);
    }

    private static boolean matches(ModClassLoader loader, String name, String digest) {
        var url = loader.findResource(name);
        if (url == null) return false;
        try (var in = loader.openResource(url)) {
            return digest.equals(AsyncFiles.digest(in.readAllBytes()));
        } catch (IOException unreadable) {
            return false;
        }
    }

    /** Whether no Mixin changed the class the lowering reads its offsets from. */
    static boolean unwoven(byte[] manager) {
        return MANAGER_DIGEST.equals(AsyncFiles.digest(manager));
    }

    static boolean relevant(CodeElement element) {
        return element instanceof TypeCheckInstruction type && type.type().asInternalName().equals(DUCK)
                || element instanceof InvokeInstruction call && call.owner().asInternalName().equals(DUCK);
    }

    static boolean rewrite(CodeBuilder code, CodeElement element, String source, int offset) {
        if (!source.equals(MANAGER + "#addResourcePackSource") || !relevant(element)) return false;
        if (offset == 6 && element instanceof TypeCheckInstruction cast && cast.opcode() == Opcode.CHECKCAST) {
            // Resolve the interface as the cast would, and keep the operand as it is.
            code.ldc(cast.type().asSymbol()).pop();
            return true;
        }
        if (offset == 12 && element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEINTERFACE
                && call.name().equalsString(ADD) && call.type().equalsString(ADD_DESC)) {
            code.invokestatic(SELF, "addSource",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Object;)V"));
            return true;
        }
        return false;
    }

    /**
     * {@code Minecraft.getResourcePackRepository} is counted, so {@code repository} is its unknown
     * value. The field behind it is set before Fabric runs a client entrypoint, so the game's cast
     * and call succeed there. Any other operand, or a Mixin that is not among the selected ones,
     * is refused as the cast was.
     */
    public static void addSource(Object repository, Object source) {
        if (!(Driver.loader instanceof FabricClassLoader loader) || !loader.addsVoicePacks()
                || !Placeholders.producedBy(repository, "net/minecraft/client/Minecraft",
                        "getResourcePackRepository", "()L" + REPOSITORY + ";")) {
            Placeholders.check(repository, "checkcast " + DUCK);
            throw Bridge.countAndRefuse(REPOSITORY, ADD, ADD_DESC, "unverified voice chat pack repository");
        }
        Placeholders.check(source, REPOSITORY + "#" + ADD + ADD_DESC);
        if (source == null) {
            throw Bridge.countAndRefuse(REPOSITORY, ADD, ADD_DESC, "null pack source");
        }
        Boundary.countTrusted(REPOSITORY, ADD, ADD_DESC);
    }
}
