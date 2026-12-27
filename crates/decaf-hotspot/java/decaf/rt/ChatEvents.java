package decaf.rt;

import java.lang.reflect.Field;
import java.lang.reflect.Modifier;

/**
 * {@code ClickEvent.CopyToClipboard} and {@code HoverEvent.ShowText} a mod made itself, run on the
 * shim's own {@code private final value}, as 26.3's records run ({@code javap -c -p}, 26.3.jar).
 *
 * <p>Each is a record of that one component. Its constructor only stores it, so the JVM's object is
 * the whole event, and the host needs no copy to answer these members. The bridge's {@code call}
 * native ({@code bridge/chat_events.rs}) asks here first, on the pinned Fabric surface only.
 *
 * <p><b>A null {@code value} means the event is not known here</b> (one the host made, or whose
 * constructor took its route), and every member then takes its route, counted, as before. So a
 * {@code new CopyToClipboard(null)} takes the route too.
 */
public final class ChatEvents {
    private ChatEvents() {}

    // The members, as bridge/chat_events.rs's READS numbers them.
    static final int VALUE = 0;
    static final int EQUALS = 1;
    static final int HASH_CODE = 2;
    static final int TO_STRING = 3;

    private static final String COPY = "net.minecraft.network.chat.ClickEvent$CopyToClipboard";
    private static final String SHOW = "net.minecraft.network.chat.HoverEvent$ShowText";
    // Fabric fdcd7c055.
    private static final String COPY_SHA256 = "6e8bd54970df9f074eaddaa1d8b48733e2eb92893fa0dd8989dafb3017ccb57e";
    private static final String SHOW_SHA256 = "6b2d090cbcf3bcaff36d9aaf5341e32c4423357024ddc9d1a01348060f3ca1e3";

    /** The shim's {@code value}, or null for any class but the two pinned ones. */
    private static final ClassValue<Field> VALUES = new ClassValue<>() {
        @Override protected Field computeValue(Class<?> type) {
            String digest = switch (type.getName()) {
                case COPY -> COPY_SHA256;
                case SHOW -> SHOW_SHA256;
                default -> null;
            };
            try {
                if (digest == null || !Carriers.pinnedClass(type, digest)) return null;
                Field field = type.getDeclaredField("value");
                if (field.getModifiers() != (Modifier.PRIVATE | Modifier.FINAL)) return null;
                field.setAccessible(true);
                return field;
            } catch (Exception | LinkageError unavailable) {
                return null;
            }
        }
    };

    /**
     * Whether {@code event}, whose constructor is running, may store {@code value}. The bridge then
     * stores it: reflection can't write a record's final field, and JNI can.
     */
    static boolean admits(Object event, Object value) throws IllegalAccessException {
        Field field = VALUES.get(event.getClass());
        // The verifier lets any object pass as an interface, so check it is a Component.
        return field != null && field.getType().isInstance(value) && !Placeholders.isPlaceholder(value)
                && field.get(event) == null;
    }

    /** What {@code event} holds, or null when that is not known here. Runs no mod code. */
    static Object value(Object event) throws IllegalAccessException {
        Field field = event == null ? null : VALUES.get(event.getClass());
        return field == null ? null : field.get(event);
    }

    /**
     * One member of {@code event}. Answers {@code args} itself, which no member can answer, when the
     * call must take its route instead; nothing has changed then. {@code ObjectMethods} makes the
     * last three from the component's own, which may call back into the bridge.
     */
    static Object call(int op, Object event, Object[] args) throws IllegalAccessException {
        Object mine = value(event);
        if (mine == null) return args;
        switch (op) {
            case VALUE:
                return mine;
            case EQUALS:
                Object other = args[0];
                if (other == event) return true;
                if (Placeholders.isPlaceholder(other)) return args;
                if (other == null || other.getClass() != event.getClass()) return false;
                Object theirs = value(other);
                return theirs == null ? args : mine.equals(theirs);
            case HASH_CODE:
                return mine.hashCode();
            case TO_STRING:
                return (event.getClass().getName().equals(COPY) ? "CopyToClipboard" : "ShowText")
                        + "[value=" + mine + "]";
            default:
                throw new IllegalArgumentException("ChatEvents op " + op);
        }
    }
}
