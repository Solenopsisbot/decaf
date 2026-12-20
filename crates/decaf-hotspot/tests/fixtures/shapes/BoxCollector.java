import java.util.ArrayList;
import java.util.List;
import net.minecraft.world.phys.shapes.Shapes;

/**
 * Wave 1220 P9: a mod's {@code Shapes.DoubleLineConsumer}. It records every box
 * {@code VoxelShape.forAllBoxes} hands it, in call order, and throws on box {@code stopAt}
 * (counted from 0; -1 never), so the test sees whether the bridge loop ends on the
 * consumer's exception and passes it through unchanged.
 */
public final class BoxCollector implements Shapes.DoubleLineConsumer {
    public final List<double[]> boxes = new ArrayList<>();
    private final int stopAt;

    public BoxCollector(int stopAt) {
        this.stopAt = stopAt;
    }

    @Override
    public void consume(double x1, double y1, double z1, double x2, double y2, double z2) {
        if (boxes.size() == stopAt) {
            throw new IllegalStateException("stop at " + stopAt);
        }
        boxes.add(new double[] {x1, y1, z1, x2, y2, z2});
    }

    /** The recorded boxes, flattened, for the JNI side. */
    public double[] flat() {
        double[] out = new double[boxes.size() * 6];
        for (int i = 0; i < boxes.size(); i++) {
            System.arraycopy(boxes.get(i), 0, out, i * 6, 6);
        }
        return out;
    }
}
