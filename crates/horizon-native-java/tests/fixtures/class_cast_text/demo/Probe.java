package demo;

import java.util.ArrayList;
import net.minecraft.world.entity.MobCategory;

/** Failed {@code Class.cast} calls. {@code main} prints Java's answers. */
public class Probe {
    interface Marker {}

    enum Local {
        PLAIN,
        BODY {
            @Override
            int value() {
                return 1;
            }
        };

        int value() {
            return 0;
        }
    }

    record Point(int x) {}

    static class Other {}

    public static String cast(Class<?> type, Object value) {
        try {
            return type.cast(value) == value ? "ok" : "changed";
        } catch (ClassCastException e) {
            return e.getMessage();
        }
    }

    public static String toProbe(Object value) {
        return cast(Probe.class, value);
    }

    public static String object() {
        return cast(Marker.class, new Probe()) + "|" + cast(Other.class, new Probe());
    }

    public static String record() {
        return cast(Probe.class, new Point(3)) + "|" + cast(Marker.class, new Point(3));
    }

    public static String constant() {
        return cast(Probe.class, Local.PLAIN) + "|" + cast(Marker.class, Local.PLAIN);
    }

    public static String constantWithBody() {
        return cast(Probe.class, Local.BODY) + "|" + cast(Local.class, Local.BODY);
    }

    public static String list() {
        return cast(Probe.class, new ArrayList<Object>());
    }

    public static String category() {
        return cast(Probe.class, MobCategory.values()[7]);
    }

    public static String categoryMarker() {
        return cast(Marker.class, MobCategory.values()[7]);
    }

    /** Text that spells an object's key is a {@code String}. */
    public static String text() {
        return cast(Probe.class, "demo/Probe$Local#0") + "|" + cast(Marker.class, "demo/Probe#0");
    }

    public static void main(String[] args) {
        System.out.println("object=" + object());
        System.out.println("record=" + record());
        System.out.println("constant=" + constant());
        System.out.println("constantWithBody=" + constantWithBody());
        System.out.println("list=" + list());
        System.out.println("category=" + category());
        System.out.println("categoryMarker=" + categoryMarker());
        System.out.println("text=" + text());
    }
}
