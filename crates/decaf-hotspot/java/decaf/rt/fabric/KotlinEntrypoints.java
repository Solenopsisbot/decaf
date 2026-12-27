package decaf.rt.fabric;

import java.lang.annotation.Annotation;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Modifier;

/**
 * What {@code fabric-language-kotlin}'s {@code KotlinAdapter.create(mod, value, type)} makes of a
 * class-only value, for the adapter whose class bytes are {@link #ADAPTER_SHA256} (1.14.4, over
 * kotlin-reflect 2.5.0). Its bytecode, for a value without {@code ::}:
 * <ol>
 * <li>{@code Class.forName(value)}, then {@code type.isAssignableFrom(c)}, else "cannot be cast";</li>
 * <li>{@code c.kotlin.objectInstance}: the metadata's class kind decides. For {@code object} it is
 * the static field {@code INSTANCE}, for a companion the enclosing class's field of the
 * companion's name, both read with {@code Field.get(null)} and no {@code setAccessible};</li>
 * <li>otherwise {@code c.kotlin.createInstance()}: the single constructor whose parameters are all
 * optional, called without arguments.</li>
 * </ol>
 * The kind is read from {@code kotlin.Metadata} rather than guessed from the fields: a class with a
 * private constructor and a {@code @JvmField val INSTANCE} in its companion has the shape of an
 * {@code object}, and the adapter fails on it.
 *
 * <p>Decaf reads the metadata itself. It neither loads the adapter nor runs kotlin-reflect.
 */
final class KotlinEntrypoints {
    private KotlinEntrypoints() {}

    static final String ADAPTER = "net.fabricmc.language.kotlin.KotlinAdapter";
    static final String ADAPTER_SHA256 = "72fb646a19b8524d641e774bf01ce097921f35ecd17c2d5fff534f75a3a050b1";

    /** The metadata's {@code Flags.CLASS_KIND} values this class acts on. */
    private static final int CLASS = 0, OBJECT = 5, COMPANION = 6;
    /** No {@code kotlin.Metadata}: a Java class, which kotlin-reflect constructs like a Kotlin one. */
    private static final int JAVA = -1;
    /** Metadata this reader does not take: not a class, another version, another encoding. */
    private static final int UNKNOWN = -2;

    /**
     * The field holding {@code cls}'s object instance, or null when its metadata does not say it is
     * an {@code object} or a companion.
     */
    static Field objectField(Class<?> cls) throws ReflectiveOperationException {
        return switch (kind(cls)) {
            case OBJECT -> cls.getDeclaredField("INSTANCE");
            case COMPANION -> cls.getEnclosingClass().getDeclaredField(cls.getSimpleName());
            default -> null;
        };
    }

    /**
     * The constructor {@code createInstance()} calls on {@code cls}, which has no object instance.
     * Strict allow-list: exactly one constructor, without parameters. A class whose parameters all
     * have defaults has several, and which of them the adapter calls is not decided here.
     */
    static Constructor<?> constructor(Class<?> cls) throws ReflectiveOperationException {
        int kind = kind(cls);
        if (kind != CLASS && kind != JAVA || cls.isSynthetic() || cls.isEnum() || cls.isInterface()
                || Modifier.isAbstract(cls.getModifiers())) {
            throw new InstantiationException("not a Kotlin object or a class createInstance() is known to construct");
        }
        Constructor<?> only = null;
        for (Constructor<?> constructor : cls.getDeclaredConstructors()) {
            if (constructor.isSynthetic()) continue;
            if (only != null) throw new InstantiationException("more than one constructor");
            only = constructor;
        }
        if (only == null || only.getParameterCount() != 0) {
            throw new InstantiationException("Class should have a single no-arg constructor: " + cls);
        }
        return only;
    }

    private static int kind(Class<?> cls) throws ReflectiveOperationException {
        for (Annotation annotation : cls.getDeclaredAnnotations()) {
            Class<?> type = annotation.annotationType();
            if (!type.getName().equals("kotlin.Metadata")) continue;
            int[] version = (int[]) member(annotation, type, "mv");
            if ((int) member(annotation, type, "k") != 1 || version.length < 2
                    || !(version[0] == 1 && version[1] >= 1 || version[0] == 2 && version[1] <= 5)) {
                return UNKNOWN;
            }
            return classKind((String[]) member(annotation, type, "d1"));
        }
        return JAVA;
    }

    private static Object member(Annotation annotation, Class<?> type, String name)
            throws ReflectiveOperationException {
        try {
            return type.getMethod(name).invoke(annotation);
        } catch (InvocationTargetException e) {
            throw new ReflectiveOperationException(e.getCause());
        }
    }

    /**
     * {@code ProtoBuf.Class.flags}'s kind out of {@code Metadata.d1}: a zero character marks the
     * one-byte-per-character encoding, then come a length-prefixed string table and the class
     * message. {@code flags} is its field 1, 6 (a public final class) when it is absent.
     */
    private static int classKind(String[] d1) {
        String data = String.join("", d1);
        if (data.isEmpty() || data.charAt(0) != 0) return UNKNOWN;
        for (int i = 0; i < data.length(); i++) if (data.charAt(i) > 0xff) return UNKNOWN;
        try {
            var in = new Reader(data);
            in.skip(in.varint());
            long flags = 6;
            while (in.at < data.length()) {
                long tag = in.varint();
                switch ((int) (tag & 7)) {
                    case 0 -> {
                        long value = in.varint();
                        if (tag >>> 3 == 1) flags = value;
                    }
                    case 1 -> in.skip(8);
                    case 2 -> in.skip(in.varint());
                    case 5 -> in.skip(4);
                    default -> {
                        return UNKNOWN;
                    }
                }
            }
            return (int) (flags >>> 6 & 7);
        } catch (IndexOutOfBoundsException truncated) {
            return UNKNOWN;
        }
    }

    /** The protobuf bytes of {@code data}, one a character, after its marker. */
    private static final class Reader {
        private final String data;
        private int at = 1;

        Reader(String data) {
            this.data = data;
        }

        long varint() {
            long value = 0;
            for (int shift = 0; shift < 64; shift += 7) {
                int next = data.charAt(at++);
                value |= (long) (next & 0x7f) << shift;
                if (next < 0x80) return value;
            }
            throw new IndexOutOfBoundsException();
        }

        void skip(long count) {
            if (count < 0 || count > data.length() - at) throw new IndexOutOfBoundsException();
            at += (int) count;
        }
    }
}
