package decaf.rt.sandbox;

import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.Set;
import java.util.stream.BaseStream;
import java.util.stream.DoubleStream;
import java.util.stream.IntStream;
import java.util.stream.LongStream;
import java.util.stream.Stream;

/** The interpreter retains the parallel flag and runs terminals sequentially. */
final class ParallelStreams implements InvocationHandler {
    private static final Set<String> TERMINALS = Set.of("forEach", "forEachOrdered", "toArray", "reduce",
            "collect", "toList", "min", "max", "count", "sum", "average", "summaryStatistics",
            "anyMatch", "allMatch", "noneMatch", "findFirst", "findAny");

    private static final class Mode {
        boolean parallel = true;
    }

    private final BaseStream<?, ?> delegate;
    private final Mode mode;

    private ParallelStreams(BaseStream<?, ?> delegate, Mode mode) {
        this.delegate = delegate;
        this.mode = mode;
    }

    static Object parallel(BaseStream<?, ?> stream) {
        ParallelStreams existing = handler(stream);
        if (existing != null) {
            existing.mode.parallel = true;
            return stream;
        }
        return wrap(stream.sequential(), new Mode());
    }

    private static Object wrap(BaseStream<?, ?> stream, Mode mode) {
        Class<?> type = switch (stream) {
            case IntStream ignored -> IntStream.class;
            case LongStream ignored -> LongStream.class;
            case DoubleStream ignored -> DoubleStream.class;
            case Stream<?> ignored -> Stream.class;
            default -> throw new IllegalArgumentException("Unsupported stream type");
        };
        return Proxy.newProxyInstance(ParallelStreams.class.getClassLoader(),
                new Class<?>[] { type }, new ParallelStreams(stream, mode));
    }

    private static ParallelStreams handler(BaseStream<?, ?> stream) {
        return Proxy.isProxyClass(stream.getClass()) && Proxy.getInvocationHandler(stream) instanceof ParallelStreams p
                ? p : null;
    }

    @SuppressWarnings("unchecked")
    static Object source(String name, Object[] args) {
        var source = args[0] instanceof java.util.function.Supplier<?> s ? s :
                (java.util.function.Supplier<java.util.Spliterator<?>>) () -> (java.util.Spliterator<?>) args[0];
        boolean parallel = (boolean) args[args.length - 1];
        int characteristics = args.length == 3 ? (int) args[1] : ((java.util.Spliterator<?>) args[0]).characteristics();
        BaseStream<?, ?> stream = switch (name) {
            case "intStream" -> java.util.stream.StreamSupport.intStream(
                    (java.util.function.Supplier<java.util.Spliterator.OfInt>) source, characteristics, false);
            case "longStream" -> java.util.stream.StreamSupport.longStream(
                    (java.util.function.Supplier<java.util.Spliterator.OfLong>) source, characteristics, false);
            case "doubleStream" -> java.util.stream.StreamSupport.doubleStream(
                    (java.util.function.Supplier<java.util.Spliterator.OfDouble>) source, characteristics, false);
            default -> java.util.stream.StreamSupport.stream(
                    (java.util.function.Supplier<java.util.Spliterator<Object>>) source, characteristics, false);
        };
        return parallel ? parallel(stream) : stream;
    }

    static Object concat(Class<?> type, BaseStream<?, ?> first, BaseStream<?, ?> second) {
        ParallelStreams a = handler(first);
        ParallelStreams b = handler(second);
        BaseStream<?, ?> left = a == null ? first : a.delegate;
        BaseStream<?, ?> right = b == null ? second : b.delegate;
        BaseStream<?, ?> joined;
        if (type == IntStream.class) joined = IntStream.concat((IntStream) left, (IntStream) right);
        else if (type == LongStream.class) joined = LongStream.concat((LongStream) left, (LongStream) right);
        else if (type == DoubleStream.class) joined = DoubleStream.concat((DoubleStream) left, (DoubleStream) right);
        else joined = Stream.concat((Stream<?>) left, (Stream<?>) right);
        return a != null && a.mode.parallel || b != null && b.mode.parallel ? parallel(joined) : joined;
    }

    @Override
    public Object invoke(Object proxy, Method method, Object[] args) throws Throwable {
        String name = method.getName();
        if (name.equals("isParallel")) return mode.parallel;
        if (name.equals("parallel") || name.equals("sequential")) {
            mode.parallel = name.equals("parallel");
            return proxy;
        }
        if (mode.parallel && TERMINALS.contains(name)) {
            Boundary.count("java/util/stream/Stream", "parallel", "()Ljava/util/stream/BaseStream;");
        }
        try {
            Object result = method.invoke(delegate, args);
            return result == delegate ? proxy : result instanceof BaseStream<?, ?> stream ? wrap(stream, mode) : result;
        } catch (InvocationTargetException e) {
            throw e.getCause();
        }
    }
}
