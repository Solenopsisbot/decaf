package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.Instruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import net.minecraft.world.level.block.state.properties.IntegerProperty;

/** Inspect, but never initialize, these declarations. */
public final class IntegerBoundsProbe {
    static class Sites {
        static int input;
        static IntegerProperty real = IntegerProperty.create("real", 0, 10);
        static IntegerProperty fromRead = IntegerProperty.create("read", 0, input);
        static IntegerProperty merged = IntegerProperty.create("merged", 0, input == 0 ? 1 : 2);
    }

    static int count() { return 2; }

    /** Beautify's HangingPot and Trellis, and lists whose size the bytes do not fix. */
    static class Sizes {
        static int input;
        static final List<String> VALID = Arrays.asList("a", "b", "c");
        static IntegerProperty next = IntegerProperty.create("next", 0, VALID.size() - 1);
        static final List<String> NAMES = List.of("x", "y");
        static IntegerProperty later = IntegerProperty.create("later", 1, VALID.size() - 1);
        static IntegerProperty whole = IntegerProperty.create("whole", 0, VALID.size());

        static List<String> loose = Arrays.asList("a", "b", "c");
        static final List<String> COPIED = new ArrayList<>(VALID);
        static final List<String> COUNTED = Arrays.asList(new String[count()]);
        static IntegerProperty fromLoose = IntegerProperty.create("loose", 0, loose.size() - 1);
        static IntegerProperty fromCopy = IntegerProperty.create("copy", 0, COPIED.size() - 1);
        static IntegerProperty fromCount = IntegerProperty.create("count", 0, COUNTED.size() - 1);
        static IntegerProperty fromOther = IntegerProperty.create("other", 0, Holder.VALID.size() - 1);
        static IntegerProperty lessField = IntegerProperty.create("less", 0, VALID.size() - input);
        static IntegerProperty lowField = IntegerProperty.create("low", input, VALID.size() - 1);
    }
    static class Holder {
        static final List<String> VALID = Arrays.asList("a", "b", "c");
    }
    static class Chosen {
        static int input;
        static final List<String> VALID = input == 0 ? Arrays.asList("a", "b") : Arrays.asList("a", "b", "c");
        static IntegerProperty chosen = IntegerProperty.create("chosen", 0, VALID.size() - 1);
    }
    static class After {
        static int input;
        static final List<String> VALID = Arrays.asList("a", "b", "c");
        static { if (input == 0) input = 1; }
        static IntegerProperty after = IntegerProperty.create("after", 0, VALID.size() - 1);
    }

    private static void sizes(Class<?> type, Map<String, IntegerBounds.Literal> expected) throws IOException {
        String file = type.getName().substring(type.getName().lastIndexOf('.') + 1) + ".class";
        try (var stream = type.getResourceAsStream(file)) {
            sizes(type.getSimpleName(), stream.readAllBytes(), expected);
        }
    }

    private static void sizes(String type, byte[] bytes, Map<String, IntegerBounds.Literal> expected) {
        var found = new TreeMap<String, IntegerBounds.Literal>();
        var model = ClassFile.of().parse(bytes);
        var sites = IntegerBounds.initializers(model);
        int bci = 0, seen = 0;
        for (var method : model.methods()) {
            if (!method.methodName().equalsString("<clinit>")) continue;
            for (var element : method.code().orElseThrow()) {
                if (element instanceof InvokeInstruction call && call.name().equalsString("create")
                        && sites.get(bci) instanceof IntegerBounds.Literal site) {
                    found.put(site.name(), site);
                    seen++;
                }
                if (element instanceof Instruction ins) bci += ins.sizeInBytes();
            }
        }
        // Each one is at its own call.
        if (!found.equals(expected) || seen != sites.size()) throw new AssertionError(type + " " + sites);
    }

    /** HangingPot's form as ModClassLoader defines it: a checked shim read and a guarded store. */
    private static byte[] rewritten(int version) {
        var self = ClassDesc.of("fixture.Rewritten");
        var list = ClassDesc.of("java.util.List");
        var item = ClassDesc.of("net.minecraft.world.item.Item");
        var property = ClassDesc.of("net.minecraft.world.level.block.state.properties.IntegerProperty");
        var objects = ConstantDescs.CD_Object.arrayType();
        var read = new ShimFields.Access(ClassDesc.of("net.minecraft.world.item.Items"), "$decaf$get$AIR",
                MethodTypeDesc.of(item), false, "counted static field net/minecraft/world/item/Items#AIR");
        // Keep the stack maps of a class ready for definition. The verifier needs a frame
        // at the target of each shim read's null check.
        return ClassFile.of(ClassFile.StackMapsOption.GENERATE_STACK_MAPS).build(self, type -> type
                .withVersion(version, 0)
                .withField("VALID", list, ClassFile.ACC_STATIC | ClassFile.ACC_FINAL)
                .withMethodBody("<clinit>", MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_STATIC, code -> {
                    code.loadConstant(26).anewarray(item);
                    for (int index = 0; index < 26; index++) {
                        code.dup().loadConstant(index);
                        read.emit(code);
                        code.invokestatic(ClassDesc.of("decaf.rt.Placeholders"), "store",
                                MethodTypeDesc.of(ConstantDescs.CD_void, objects, ConstantDescs.CD_int,
                                        ConstantDescs.CD_Object));
                    }
                    code.invokestatic(ClassDesc.of("java.util.Arrays"), "asList", MethodTypeDesc.of(list, objects))
                            .putstatic(self, "VALID", list)
                            .ldc("potflower").iconst_0()
                            .getstatic(self, "VALID", list)
                            .invokeinterface(list, "size", MethodTypeDesc.of(ConstantDescs.CD_int))
                            .iconst_1().isub()
                            .invokestatic(property, "create", MethodTypeDesc.of(property, ConstantDescs.CD_String,
                                    ConstantDescs.CD_int, ConstantDescs.CD_int))
                            .pop().return_();
                }));
    }

    private static void verifySizes() throws IOException {
        sizes(Sizes.class, Map.of(
                "next", new IntegerBounds.Literal("next", 0, 2),
                "later", new IntegerBounds.Literal("later", 1, 2),
                "whole", new IntegerBounds.Literal("whole", 0, 3)));
        // Another path may have stored the list, or skipped code the walk would have read.
        sizes(Chosen.class, Map.of());
        sizes(After.class, Map.of());
        sizes("rewritten", rewritten(ClassFile.JAVA_25_VERSION),
                Map.of("potflower", new IntegerBounds.Literal("potflower", 0, 25)));
        // Before version 53 another method of the class could store the final field.
        sizes("old", rewritten(ClassFile.JAVA_8_VERSION), Map.of());
    }

    public static void verify() throws IOException {
        verifySizes();
        try (var stream = Sites.class.getResourceAsStream("IntegerBoundsProbe$Sites.class")) {
            var model = ClassFile.of().parse(stream.readAllBytes());
            var sites = IntegerBounds.initializers(model);
            var init = model.methods().stream().filter(m -> m.methodName().equalsString("<clinit>"))
                    .findFirst().orElseThrow();
            int bci = 0;
            for (var element : init.code().orElseThrow()) {
                if (element instanceof InvokeInstruction call && call.name().equalsString("create")) {
                    if (!sites.equals(Map.of(bci, new IntegerBounds.Literal("real", 0, 10)))) {
                        throw new AssertionError(sites);
                    }
                    return;
                }
                if (element instanceof Instruction ins) bci += ins.sizeInBytes();
            }
            throw new AssertionError("no direct call found");
        }
    }
}
