package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.Instruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.util.Map;
import net.minecraft.world.level.block.state.properties.IntegerProperty;

/** Inspect, but never initialize, these declarations. */
public final class IntegerBoundsProbe {
    static class Sites {
        static int input;
        static IntegerProperty real = IntegerProperty.create("real", 0, 10);
        static IntegerProperty fromRead = IntegerProperty.create("read", 0, input);
        static IntegerProperty merged = IntegerProperty.create("merged", 0, input == 0 ? 1 : 2);
    }

    public static void verify() throws IOException {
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
