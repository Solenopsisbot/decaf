package demo;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.function.BinaryOperator;
import java.util.function.Function;
import java.util.function.IntFunction;
import java.util.function.Supplier;

public final class Probe {
    private interface Call {
        Object run();
    }

    private static String attempt(Call call) {
        try {
            return "ok:" + call.run();
        } catch (Throwable throwable) {
            return throwable.getClass().getName() + ":" + throwable.getMessage();
        }
    }

    private static String takesLong(long value) {
        return "L" + (value << 33);
    }

    private static String takesDouble(double value) {
        return "D" + value;
    }

    private static int intResult(int value) {
        return value + 1;
    }

    private static long longResult(int value) {
        return value + 2L;
    }

    public static String constructors() {
        Function<Integer, List<String>> listFactory = ArrayList::new;
        Function<Integer, Map<String, Integer>> mapFactory = HashMap::new;
        Function<Integer, StringBuilder> builderFactory = StringBuilder::new;
        Function<Integer, IntCtor> jarFactory = IntCtor::new;
        List<String> list = listFactory.apply(5);
        Map<String, Integer> map = mapFactory.apply(5);
        StringBuilder builder = builderFactory.apply(5);
        list.add("a");
        map.put("k", 1);
        builder.append("b");
        return list.size() + "|" + map.get("k") + "|" + builder + "|" + jarFactory.apply(17).value();
    }

    public static String arrayConstructors() {
        Function<Integer, int[]> boxed = int[]::new;
        IntFunction<int[]> primitive = int[]::new;
        Function<Integer, String[]> strings = String[]::new;
        return boxed.apply(3).length + "|" + primitive.apply(4).length + "|" + strings.apply(2).length;
    }

    public static String staticAndVirtual() {
        Function<Integer, String> hex = Integer::toHexString;
        BinaryOperator<Integer> max = Math::max;
        Function<Integer, String> longText = Probe::takesLong;
        Function<Integer, String> doubleText = Probe::takesDouble;
        Function<Integer, Integer> boxedInt = Probe::intResult;
        Function<Integer, Long> boxedLong = Probe::longResult;
        Function<Integer, Integer> intValue = Integer::intValue;
        Function<Integer, Long> longValue = Integer::longValue;
        return hex.apply(255)
                + "|" + max.apply(7, 9)
                + "|" + longText.apply(3)
                + "|" + doubleText.apply(2)
                + "|" + boxedInt.apply(4).getClass().getSimpleName() + ":" + boxedInt.apply(4)
                + "|" + boxedLong.apply(4).getClass().getSimpleName() + ":" + boxedLong.apply(4)
                + "|" + intValue.apply(6).getClass().getSimpleName() + ":" + intValue.apply(6)
                + "|" + longValue.apply(7).getClass().getSimpleName() + ":" + longValue.apply(7);
    }

    public static String nullUnboxing() {
        Function<Integer, List<String>> listFactory = ArrayList::new;
        Function<Integer, String> hex = Integer::toHexString;
        BinaryOperator<Integer> max = Math::max;
        return attempt(() -> listFactory.apply(null))
                + "|" + attempt(() -> hex.apply(null))
                + "|" + attempt(() -> max.apply(null, 1));
    }

    public static String supplierStillWorks() {
        Supplier<ArrayList<String>> factory = ArrayList::new;
        return factory.get().getClass().getSimpleName();
    }

    public static void main(String[] args) {
        for (java.lang.reflect.Method method : Probe.class.getDeclaredMethods()) {
            if (method.getParameterCount() == 0
                    && method.getReturnType() == String.class
                    && java.lang.reflect.Modifier.isPublic(method.getModifiers())) {
                try {
                    System.out.println(method.getName() + "=" + method.invoke(null));
                } catch (ReflectiveOperationException exception) {
                    throw new AssertionError(exception);
                }
            }
        }
    }
}
