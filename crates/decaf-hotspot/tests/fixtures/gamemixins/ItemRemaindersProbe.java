package decaf.rt.fabric;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Instruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.jar.JarFile;

/**
 * Which instructions and which files {@link ItemRemainders} accepts. With a BCLib jar as its
 * argument it also reads the shipped files. It calls no native, so it needs no bridge.
 */
public final class ItemRemaindersProbe {
    private static final ClassDesc ITEM = ClassDesc.ofInternalName(ItemRemainders.ITEM);
    private static final ClassDesc ITEMS = ClassDesc.of("net.minecraft.world.item.Items");
    private static final ClassDesc TEMPLATE = ClassDesc.ofInternalName(ItemRemainders.TEMPLATE);
    private static final ClassDesc ACCESSOR = ClassDesc.ofInternalName(ItemRemainders.ACCESSOR);
    private static final String GET = "bcl_craftingRemainingItem";
    private static final String SET = "bcl_setCraftingRemainingItem";
    private static final String CALLER = ItemRemainders.CALLER + "#onInitialize";
    private static final List<String> SHIPPED = List.of("CHECKCAST ItemAccessor", GET,
            "CHECKCAST ItemAccessor", SET);
    private static final List<String> LOWERED = List.of("remainder", "CHECKCAST ItemStackTemplate", "setRemainder");

    private ItemRemaindersProbe() {}

    private static void check(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }

    /** The two pairs of {@code BCLib.onInitialize} at their offsets, after {@code shift} more bytes. */
    private static byte[] caller(int shift, boolean instance, String getter) {
        return ClassFile.of().build(ClassDesc.ofInternalName(ItemRemainders.CALLER), type -> type.withMethodBody(
                "onInitialize", ConstantDescs.MTD_void, ClassFile.ACC_PUBLIC, code -> {
                    for (int i = 0; i < 48 + shift; i++) code.nop();
                    code.getstatic(ITEMS, "POTION", ITEM);
                    if (instance) {
                        code.instanceOf(ACCESSOR).pop().aconst_null();
                        // Keep the later sites where they are: pop and aconst_null took two bytes.
                    } else {
                        code.checkcast(ACCESSOR);
                    }
                    code.invokeinterface(ACCESSOR, getter, MethodTypeDesc.of(TEMPLATE)).astore(1);
                    for (int i = 0; i < (instance ? 17 : 19); i++) code.nop();
                    code.getstatic(ITEMS, "POTION", ITEM).checkcast(ACCESSOR)
                            .new_(TEMPLATE).dup().getstatic(ITEMS, "GLASS_BOTTLE", ITEM)
                            .invokespecial(TEMPLATE, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void, ITEM))
                            .invokeinterface(ACCESSOR, SET, MethodTypeDesc.of(ConstantDescs.CD_void, TEMPLATE))
                            .return_();
                }));
    }

    private static byte[] lower(byte[] bytes, String source) {
        int[] offset = {0};
        ClassFile files = ClassFile.of();
        return files.transformClass(files.parse(bytes), ClassTransform.transformingMethodBodies(
                method -> method.methodName().equalsString("onInitialize"), (code, element) -> {
                    int at = offset[0];
                    if (element instanceof Instruction instruction) offset[0] += instruction.sizeInBytes();
                    if (!ItemRemainders.rewrite(code, element, source, at)) code.with(element);
                }));
    }

    /** The casts and calls of the accessor and of its replacement, in order. */
    private static List<String> uses(byte[] bytes) {
        List<String> uses = new ArrayList<>();
        for (var method : ClassFile.of().parse(bytes).methods()) {
            if (method.code().isEmpty()) continue;
            for (CodeElement element : method.code().get()) {
                if (element instanceof TypeCheckInstruction type) {
                    String name = type.type().asInternalName();
                    if (name.equals(ItemRemainders.ACCESSOR) || name.equals(ItemRemainders.TEMPLATE)) {
                        uses.add(type.opcode() + " " + name.substring(name.lastIndexOf('/') + 1));
                    }
                } else if (element instanceof InvokeInstruction call) {
                    String owner = call.owner().asInternalName();
                    if (owner.equals(ItemRemainders.ACCESSOR) || owner.equals("decaf/rt/fabric/ItemRemainders")) {
                        uses.add(call.name().stringValue());
                    }
                }
            }
        }
        return uses;
    }

    private static void instructions() {
        byte[] shipped = caller(0, false, GET);
        check(uses(shipped).equals(SHIPPED), "fixture " + uses(shipped));
        check(uses(lower(shipped, CALLER)).equals(LOWERED), "lowered " + uses(lower(shipped, CALLER)));
        for (String source : List.of(ItemRemainders.CALLER + "#onDatagen", "org/betterx/bclib/Other#onInitialize",
                "fx/BCLib#onInitialize")) {
            check(uses(lower(shipped, source)).equals(SHIPPED), "kept in " + source);
        }
        byte[] moved = caller(1, false, GET);
        check(uses(lower(moved, CALLER)).equals(SHIPPED), "kept at other offsets");
        // An instanceof at the cast's offset moves the getter. Only the second pair is left to lower.
        byte[] instance = caller(0, true, GET);
        check(uses(lower(instance, CALLER)).equals(List.of("INSTANCEOF ItemAccessor", GET, "setRemainder")),
                "instanceof " + uses(lower(instance, CALLER)));
        byte[] renamed = caller(0, false, "bcl_other");
        check(uses(lower(renamed, CALLER)).equals(List.of("bcl_other", "setRemainder")),
                "another method " + uses(lower(renamed, CALLER)));
    }

    private static String[] rows(String mod, String... configs) {
        String[] rows = new String[configs.length * 4];
        for (int i = 0; i < configs.length; i++) {
            rows[i * 4] = mod;
            rows[i * 4 + 1] = configs[i];
            rows[i * 4 + 2] = "0";
            rows[i * 4 + 3] = "0";
        }
        return rows;
    }

    private static void files(String jar) throws Exception {
        String config = ItemRemainders.CONFIG;
        Map<String, byte[]> files = new HashMap<>();
        try (var in = new JarFile(jar)) {
            for (String name : List.of(config, ItemRemainders.ACCESSOR + ".class", ItemRemainders.CALLER + ".class")) {
                try (var entry = in.getInputStream(in.getEntry(name))) {
                    files.put(name, entry.readAllBytes());
                }
            }
        }
        String[] rows = rows("bclib", "bclib.mixins.client.json", config);
        check(ItemRemainders.pinned(rows, files::get), "the shipped files");
        check(!ItemRemainders.pinned(rows("bclib", "bclib.mixins.client.json"), files::get), "config not selected");
        check(!ItemRemainders.pinned(rows("other", config), files::get), "another mod's config");
        check(!ItemRemainders.pinned(rows("bclib", config, config), files::get), "two configs");
        for (String name : List.copyOf(files.keySet())) {
            byte[] kept = files.remove(name);
            check(!ItemRemainders.pinned(rows, files::get), "missing " + name);
            byte[] changed = kept.clone();
            changed[changed.length - 1] ^= 1;
            files.put(name, changed);
            check(!ItemRemainders.pinned(rows, files::get), "changed " + name);
            files.put(name, kept);
        }
        byte[] caller = files.get(ItemRemainders.CALLER + ".class");
        check(ItemRemainders.unwoven(caller), "the shipped caller");
        check(uses(caller).equals(SHIPPED), "shipped uses " + uses(caller));
        byte[] lowered = lower(caller, CALLER);
        check(uses(lowered).equals(LOWERED), "lowered uses " + uses(lowered));
        check(!ItemRemainders.unwoven(lowered), "a changed caller");
    }

    public static void main(String[] args) throws Exception {
        instructions();
        check(!ItemRemainders.pinned(rows("bclib", ItemRemainders.CONFIG), name -> null), "absent files");
        check(!ItemRemainders.pinned(rows("bclib", ItemRemainders.CONFIG), name -> new byte[0]), "empty files");
        check(!ItemRemainders.pinned(new String[0], name -> null), "no configs");
        if (args.length == 1) files(args[0]);
        System.out.println("item remainders checked");
    }
}
