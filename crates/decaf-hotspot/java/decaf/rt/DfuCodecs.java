package decaf.rt;

import java.lang.reflect.Constructor;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.util.function.Function;
import java.util.function.Supplier;
import java.util.stream.IntStream;

/**
 * Builds exact parent-loader DataFixerUpper {@code Codec} instances for static {@code final}
 * Minecraft 26.3 / DFU codec fields whose entire runtime behaviour (exact DFU class,
 * {@code toString}, identity {@code equals}/{@code hashCode}, {@code Lifecycle}, combinators,
 * and {@code encode}/{@code decode}) can be reproduced without approximation.
 *
 * <p>Uses reflection over {@code com.mojang.serialization.*} so minimal test harnesses that
 * compile {@code decaf.rt} without {@code datafixerupper} on the {@code javac} classpath continue
 * to compile; when DFU or the target game shim is absent at runtime, {@link #build} returns
 * {@code null} and the bridge falls back to the counted #705 placeholder.
 */
public final class DfuCodecs {
    private DfuCodecs() {}

    /**
     * Returns whether {@link #build(String, String)} can materialize the exact parent-loader DFU
     * {@code Codec} for {@code (owner, name)} in this JVM/session (real DFU present on parent
     * loader and any required target shim methods present without initializing the shim).
     */
    public static boolean isAvailable(String owner, String name) {
        if (owner == null || name == null) return false;
        try {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("com/mojang/serialization/Codec".equals(owner)) {
                return switch (name) {
                    case "BOOL", "BYTE", "SHORT", "INT", "LONG", "FLOAT", "DOUBLE",
                         "STRING", "BYTE_BUFFER", "INT_STREAM", "LONG_STREAM",
                         "PASSTHROUGH", "EMPTY" -> codecCls.getField(name).get(null) != null;
                    default -> false;
                };
            }
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            dataResultCls.getMethod("success", Object.class);
            dataResultCls.getMethod("error", Supplier.class);
            if ("net/minecraft/util/ExtraCodecs".equals(owner)) {
                if (!"NON_NEGATIVE_INT".equals(name) && !"POSITIVE_INT".equals(name)) {
                    return false;
                }
                codecCls.getField("INT");
                codecCls.getMethod("validate", Function.class);
                return true;
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
                if (idCls == null) return false;
                idCls.getMethod("parse", String.class);
                codecCls.getField("STRING");
                codecCls.getMethod("comapFlatMap", Function.class, Function.class);
                codecCls.getMethod("stable");
                return true;
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                if (Driver.loader == null) return false;
                Class<?> posCls = Driver.classFor("net/minecraft/core/BlockPos");
                if (posCls == null) return false;
                posCls.getConstructor(int.class, int.class, int.class);
                posCls.getMethod("getX");
                posCls.getMethod("getY");
                posCls.getMethod("getZ");
                codecCls.getField("INT_STREAM");
                codecCls.getMethod("comapFlatMap", Function.class, Function.class);
                codecCls.getMethod("stable");
                dataResultCls.getMethod("error", Supplier.class, Object.class);
                return true;
            }
            return false;
        } catch (Throwable unavailable) {
            return false;
        }
    }

    /**
     * Returns the exact parent-loader DFU {@code Codec} for {@code (owner, name)}, or
     * {@code null} when that field is not an exact-materializable static constant or when
     * DFU / the session's target shim is unavailable.
     *
     * <p>Never initializes shim classes (called while Rust holds the bridge lock).
     */
    public static Object build(String owner, String name) {
        if (owner == null || name == null) return null;
        try {
            ClassLoader parent = DfuCodecs.class.getClassLoader();
            Class<?> codecCls = Class.forName("com.mojang.serialization.Codec", true, parent);
            if ("com/mojang/serialization/Codec".equals(owner)) {
                return switch (name) {
                    case "BOOL", "BYTE", "SHORT", "INT", "LONG", "FLOAT", "DOUBLE",
                         "STRING", "BYTE_BUFFER", "INT_STREAM", "LONG_STREAM",
                         "PASSTHROUGH", "EMPTY" -> codecCls.getField(name).get(null);
                    default -> null;
                };
            }
            Class<?> dataResultCls = Class.forName("com.mojang.serialization.DataResult", true, parent);
            if ("net/minecraft/util/ExtraCodecs".equals(owner)) {
                return switch (name) {
                    case "NON_NEGATIVE_INT" -> boundedIntCodec(
                            codecCls, dataResultCls, 0, Integer.MAX_VALUE, "Value must be non-negative: ");
                    case "POSITIVE_INT" -> boundedIntCodec(
                            codecCls, dataResultCls, 1, Integer.MAX_VALUE, "Value must be positive: ");
                    default -> null;
                };
            }
            if ("net/minecraft/resources/Identifier".equals(owner) && "CODEC".equals(name)) {
                return buildIdentifierCodec(codecCls, dataResultCls);
            }
            if ("net/minecraft/core/BlockPos".equals(owner) && "CODEC".equals(name)) {
                return buildBlockPosCodec(codecCls, dataResultCls);
            }
            return null;
        } catch (Throwable unavailable) {
            return null;
        }
    }

    /**
     * Bounded integer codec matching MC 26.3's {@code ExtraCodecs.NON_NEGATIVE_INT} and
     * {@code ExtraCodecs.POSITIVE_INT}: {@code Codec.INT.validate(...)}.
     */
    private static Object boundedIntCodec(
            Class<?> codecCls,
            Class<?> dataResultCls,
            int min,
            int max,
            String errorPrefix) throws Exception {
        Object intCodec = codecCls.getField("INT").get(null);
        Method validate = codecCls.getMethod("validate", Function.class);
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Function<Object, Object> checker = raw -> {
            Integer v = (Integer) raw;
            if (v.compareTo(min) >= 0 && v.compareTo(max) <= 0) {
                return invokeUnwrapped(drSuccess, null, v);
            }
            Supplier<String> msg = () -> errorPrefix + v;
            return invokeUnwrapped(drError, null, msg);
        };
        return validate.invoke(intCodec, checker);
    }

    /**
     * Exact reproduction of MC 26.3 {@code Identifier.<clinit>}:
     * {@code Codec.STRING.comapFlatMap(Identifier::read, Identifier::toString).stable()}.
     */
    private static Object buildIdentifierCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return null;
        Class<?> idCls = Driver.classFor("net/minecraft/resources/Identifier");
        if (idCls == null) return null;
        Method parse = idCls.getMethod("parse", String.class);
        Object stringCodec = codecCls.getField("STRING").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method stable = codecCls.getMethod("stable");
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);

        Function<Object, Object> to = raw -> {
            String s = (String) raw;
            if (s == null) {
                throw new NullPointerException("Cannot invoke \"String.indexOf(int)\" because \"identifier\" is null");
            }
            String err = validateIdentifier(s);
            if (err != null) {
                Supplier<String> msg = () -> "Not a valid resource location: " + s + " " + err;
                return invokeUnwrapped(drError, null, msg);
            }
            Object id = invokeUnwrapped(parse, null, s);
            return invokeUnwrapped(drSuccess, null, id);
        };
        Function<Object, Object> from = raw -> {
            Object id = idCls.cast(raw);
            if (id == null) {
                throw new NullPointerException();
            }
            return id.toString();
        };
        Object mapped = comapFlatMap.invoke(stringCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact reproduction of MC 26.3 {@code BlockPos.<clinit>}:
     * {@code Codec.INT_STREAM.comapFlatMap(s -> Util.fixedSize(s, 3).map(a -> new BlockPos(a[0], a[1], a[2])), p -> IntStream.of(p.getX(), p.getY(), p.getZ())).stable()}.
     */
    private static Object buildBlockPosCodec(Class<?> codecCls, Class<?> dataResultCls) throws Exception {
        if (Driver.loader == null) return null;
        Class<?> posCls = Driver.classFor("net/minecraft/core/BlockPos");
        if (posCls == null) return null;
        Constructor<?> ctor = posCls.getConstructor(int.class, int.class, int.class);
        Method getX = posCls.getMethod("getX");
        Method getY = posCls.getMethod("getY");
        Method getZ = posCls.getMethod("getZ");
        Object intStreamCodec = codecCls.getField("INT_STREAM").get(null);
        Method comapFlatMap = codecCls.getMethod("comapFlatMap", Function.class, Function.class);
        Method stable = codecCls.getMethod("stable");
        Method drSuccess = dataResultCls.getMethod("success", Object.class);
        Method drError = dataResultCls.getMethod("error", Supplier.class);
        Method drErrorPartial = dataResultCls.getMethod("error", Supplier.class, Object.class);

        Function<Object, Object> to = raw -> {
            IntStream stream = (IntStream) raw;
            int[] arr = stream.limit(4L).toArray();
            if (arr.length != 3) {
                Supplier<String> msg = () -> "Input is not a list of 3 ints";
                if (arr.length >= 3) {
                    Object partial = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
                    return invokeUnwrapped(drErrorPartial, null, msg, partial);
                }
                return invokeUnwrapped(drError, null, msg);
            }
            Object pos = newInstanceUnwrapped(ctor, arr[0], arr[1], arr[2]);
            return invokeUnwrapped(drSuccess, null, pos);
        };
        Function<Object, Object> from = raw -> {
            Object pos = posCls.cast(raw);
            if (pos == null) {
                throw new NullPointerException(
                        "Cannot invoke \"net.minecraft.core.BlockPos.getX()\" because \"pos\" is null");
            }
            int x = (Integer) invokeUnwrapped(getX, pos);
            int y = (Integer) invokeUnwrapped(getY, pos);
            int z = (Integer) invokeUnwrapped(getZ, pos);
            return IntStream.of(x, y, z);
        };
        Object mapped = comapFlatMap.invoke(intStreamCodec, to, from);
        return stable.invoke(mapped);
    }

    /**
     * Exact MC 26.3 {@code Identifier.bySeparator(input, ':')} + {@code assertValidNamespace} +
     * {@code assertValidPath} + {@code IdentifierException} {@code StringEscapeUtils.escapeJava}.
     * Returns {@code null} when valid, or the exact escaped exception message when invalid.
     */
    private static String validateIdentifier(String input) {
        int sep = input.indexOf(':');
        String ns;
        String path;
        if (sep >= 0) {
            path = input.substring(sep + 1);
            ns = sep == 0 ? "minecraft" : input.substring(0, sep);
        } else {
            ns = "minecraft";
            path = input;
        }
        if (!isValidNamespace(ns)) {
            return escapeJava("Non [a-z0-9_.-] character in namespace of identifier: " + ns + ":" + path);
        }
        if (!isValidPath(path)) {
            return escapeJava("Non [a-z0-9/._-] character in path of location: " + ns + ":" + path);
        }
        return null;
    }

    private static boolean isValidNamespaceChar(char c) {
        return c == '_' || c == '-' || c == '.' || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9');
    }

    private static boolean isValidPathChar(char c) {
        return isValidNamespaceChar(c) || c == '/';
    }

    private static boolean isValidNamespace(String ns) {
        if ("..".equals(ns)) return false;
        for (int i = 0; i < ns.length(); i++) {
            if (!isValidNamespaceChar(ns.charAt(i))) return false;
        }
        return true;
    }

    private static boolean isValidPath(String path) {
        for (int i = 0; i < path.length(); i++) {
            if (!isValidPathChar(path.charAt(i))) return false;
        }
        return true;
    }

    private static String escapeJava(String text) {
        StringBuilder out = new StringBuilder(text.length());
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            switch (c) {
                case '"' -> out.append("\\\"");
                case '\\' -> out.append("\\\\");
                case '\b' -> out.append("\\b");
                case '\t' -> out.append("\\t");
                case '\n' -> out.append("\\n");
                case '\f' -> out.append("\\f");
                case '\r' -> out.append("\\r");
                default -> {
                    if (c >= 0x20 && c <= 0x7f) {
                        out.append(c);
                    } else {
                        out.append(String.format("\\u%04X", (int) c));
                    }
                }
            }
        }
        return out.toString();
    }

    private static Object invokeUnwrapped(Method method, Object receiver, Object... args) {
        try {
            return method.invoke(receiver, args);
        } catch (InvocationTargetException e) {
            throw sneakyThrow(e.getCause());
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private static Object newInstanceUnwrapped(Constructor<?> ctor, Object... args) {
        try {
            return ctor.newInstance(args);
        } catch (InvocationTargetException e) {
            throw sneakyThrow(e.getCause());
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    @SuppressWarnings("unchecked")
    private static <T extends Throwable> RuntimeException sneakyThrow(Throwable t) throws T {
        throw (T) t;
    }
}
