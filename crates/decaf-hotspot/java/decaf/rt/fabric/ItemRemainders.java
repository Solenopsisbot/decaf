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
import java.util.function.Function;

/**
 * BCLib 26.302.2's crafting remainder of the potion (docs/hotspot/fabric.md, "BCLib's potion
 * remainder"). Its {@code ItemAccessor} Mixin gives {@code Item} a getter and a setter of the
 * private {@code craftingRemainingItem}. The game shim lives in the parent loader and never gets
 * that Mixin. Only the two cast/invoke pairs in the verified {@code BCLib.onInitialize} are
 * lowered, and nobody is handed an {@code ItemAccessor}. The Mixin stays among the filtered ones, so
 * every other cast, {@code instanceof} or reflective question is refused as before.
 *
 * <p>The bridge holds the value. The setter counts, because the game does not get the write.
 */
public final class ItemRemainders {
    static final String ITEM = "net/minecraft/world/item/Item";
    static final String TEMPLATE = "net/minecraft/world/item/ItemStackTemplate";
    /** As {@link FabricClassLoader#fieldOpened} names it. */
    static final String FIELD = ITEM + "#craftingRemainingItem:L" + TEMPLATE + ";";
    static final String CONFIG = "bclib.mixins.common.json";
    static final String ACCESSOR = "org/betterx/bclib/mixin/common/ItemAccessor";
    static final String CALLER = "org/betterx/bclib/BCLib";
    private static final String CONFIG_DIGEST = "7d3e6639cfcbdafc1915a2068813434f0214f746b12dfb25d70edbd9e1082567";
    private static final String ACCESSOR_DIGEST = "134ec3375de14664abdb5ebadfd21ec55584468acba443efcf5ddfbf57836631";
    private static final String CALLER_DIGEST = "bb0d505efd55470613ba9d7084af89f67fde5e84b552eb1b3492f84e10a36827";
    private static final String GET = "bcl_craftingRemainingItem";
    private static final String GET_DESC = "()L" + TEMPLATE + ";";
    private static final String SET = "bcl_setCraftingRemainingItem";
    private static final String SET_DESC = "(L" + TEMPLATE + ";)V";
    private static final ClassDesc SELF = ClassDesc.of(ItemRemainders.class.getName());

    static boolean selected(ModClassLoader loader, String[] rows) {
        // Mixin falls back to this refmap when a config names none, and could rename the field.
        return loader.findResource("mixin.refmap.json") == null && pinned(rows, name -> {
            var url = loader.findResource(name);
            if (url == null) return null;
            try (var in = loader.openResource(url)) {
                return in.readAllBytes();
            } catch (IOException unreadable) {
                return null;
            }
        });
    }

    // The config is required, has no plugin and no refmap, and lists the Mixin for both sides.
    static boolean pinned(String[] rows, Function<String, byte[]> files) {
        boolean config = false;
        for (int i = 0; i + 3 < rows.length; i += 4) {
            if (rows[i + 1].equals(CONFIG)) {
                if (config || !rows[i].equals("bclib")) return false;
                config = true;
            }
        }
        return config
                && matches(files.apply(CONFIG), CONFIG_DIGEST)
                && matches(files.apply(ACCESSOR + ".class"), ACCESSOR_DIGEST)
                && matches(files.apply(CALLER + ".class"), CALLER_DIGEST);
    }

    private static boolean matches(byte[] file, String digest) {
        return file != null && digest.equals(AsyncFiles.digest(file));
    }

    /** Whether no Mixin changed the class the lowering reads its offsets from. */
    static boolean unwoven(byte[] caller) {
        return matches(caller, CALLER_DIGEST);
    }

    static boolean relevant(CodeElement element) {
        return element instanceof TypeCheckInstruction type && type.type().asInternalName().equals(ACCESSOR)
                || element instanceof InvokeInstruction call && call.owner().asInternalName().equals(ACCESSOR);
    }

    static boolean rewrite(CodeBuilder code, CodeElement element, String source, int offset) {
        if (!source.equals(CALLER + "#onInitialize") || !relevant(element)) return false;
        if (element instanceof TypeCheckInstruction cast) {
            // Leave the operand as it is: the call it goes to checks it. Do not resolve the
            // interface here, since Mixin refuses to load a class of a mixin package.
            return cast.opcode() == Opcode.CHECKCAST && (offset == 51 || offset == 82);
        }
        if (!(element instanceof InvokeInstruction call) || call.opcode() != Opcode.INVOKEINTERFACE) return false;
        if (offset == 54 && call.name().equalsString(GET) && call.type().equalsString(GET_DESC)) {
            code.invokestatic(SELF, "remainder",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;)Ljava/lang/Object;"))
                    .checkcast(ClassDesc.ofInternalName(TEMPLATE));
            return true;
        }
        if (offset == 95 && call.name().equalsString(SET) && call.type().equalsString(SET_DESC)) {
            code.invokestatic(SELF, "setRemainder",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/Object;)V"));
            return true;
        }
        return false;
    }

    private static boolean admitted() {
        return Driver.loader instanceof FabricClassLoader loader && loader.addsItemRemainders();
    }

    /** {@code ((ItemAccessor) item).bcl_craftingRemainingItem()}. Null is a known empty remainder. */
    public static Object remainder(Object item) {
        boolean read = false;
        try {
            Placeholders.check(item, "checkcast " + ACCESSOR);
            Object[] value = new Object[1];
            if (!admitted() || item == null || !Bridge.craftingRemainder(item, value)) {
                throw Bridge.countAndRefuse(ITEM, GET, GET_DESC, "unverified BCLib crafting remainder");
            }
            read = true;
            return value[0];
        } finally {
            // A failed read can skip the following write, including if the operand was unknown.
            if (!read) Bridge.recordCraftingRemainder(null, null);
        }
    }

    /** {@code ((ItemAccessor) item).bcl_setCraftingRemainingItem(template)}. */
    public static void setRemainder(Object item, Object template) {
        boolean stored = false;
        try {
            Placeholders.check(item, "checkcast " + ACCESSOR);
            Placeholders.check(template, ITEM + "#" + SET + SET_DESC);
            stored = admitted() && Bridge.recordCraftingRemainder(item, template);
            if (!stored) {
                throw Bridge.countAndRefuse(ITEM, SET, SET_DESC, "unverified BCLib crafting remainder");
            }
        } finally {
            if (!stored) Bridge.recordCraftingRemainder(null, null);
        }
        // Later reads in this session see the write. The game's own recipes do not.
        Boundary.countTrusted(ITEM, SET, SET_DESC);
    }
}
