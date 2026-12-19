package decaf.rt;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.Map;
import java.util.NoSuchElementException;
import java.util.Optional;
import java.util.Spliterators;
import java.util.concurrent.ConcurrentHashMap;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import java.util.stream.StreamSupport;

/** 26.3 Registry.stream delegates to the default Iterable spliterator.
 * MappedRegistry.iterator transforms the byId holder iterator. There
 * are no SIZED or ORDERED flags, even for the complete bootstrap walk. */
final class RegistryStreams {
    private RegistryStreams() {}
    private static volatile Object generation = new Object();

    static void invalidate() { generation = new Object(); }

    static Stream<Object> stream(Object[] values) {
        var iterator = new Iterator<Object>() {
            final Object expected = generation;
            final long epoch = Carriers.factsEpoch();
            int index;
            public boolean hasNext() {
                if (expected != generation || epoch != Carriers.factsEpoch())
                    throw Bridge.countAndRefuse("net/minecraft/core/Registry", "stream",
                        "()Ljava/util/stream/Stream;", "root changed during traversal");
                return index < values.length;
            }
            public Object next() {
                if (!hasNext()) throw new NoSuchElementException();
                return values[index++];
            }
        };
        Stream<Object> stream = StreamSupport.stream(Spliterators.spliteratorUnknownSize(iterator, 0), false);
        remember(stream);
        return stream;
    }

    private record Source(WeakReference<Object> value, long epoch, boolean stream) {}
    private static final ArrayList<Source> sources = new ArrayList<>();

    private static synchronized void remember(Object value) {
        long epoch = Carriers.factsEpoch();
        sources.removeIf(s -> s.epoch() != epoch || s.value().refersTo(null));
        sources.add(new Source(new WeakReference<>(value), epoch, value instanceof Stream<?>));
    }

    // No mod hashCode, equals or other callback while the bridge holds STATE.
    static synchronized boolean owns(Object value, boolean stream) {
        if (value == null) return false;
        long epoch = Carriers.factsEpoch();
        for (Source source : sources)
            if (source.epoch() == epoch && source.stream() == stream && source.value().refersTo(value))
                return true;
        return false;
    }

    private static final String PROVIDER = "net/minecraft/core/HolderLookup$Provider";
    private static final String OPS = "net/minecraft/resources/RegistryOps";

    private static Class<?> verified(String name, String digest) throws Exception {
        Class<?> type = Driver.classFor(name);
        if (type == null || !Carriers.isShim(type) || !Carriers.pinnedClass(type, digest))
            throw Bridge.countAndRefuse(PROVIDER, "create", "(Ljava/util/stream/Stream;)L" + PROVIDER + ";",
                    "unverified lookup class " + name);
        return type;
    }

    private static Object instance(Class<?> type) throws Exception {
        var ctor = type.getDeclaredConstructor(Marker.class);
        ctor.setAccessible(true);
        return ctor.newInstance((Object) null);
    }

    private static void set(Class<?> type, Object target, String name, Object value) throws Exception {
        var field = type.getDeclaredField(name);
        field.setAccessible(true);
        field.set(target, value);
    }

    // Called after releasing STATE. Invoke the ordinary Registry.key() shim
    // on every element and let Java 25 own collection and map traversal.
    static Object lookup(String name, Object self, Object arg) throws Throwable {
        Class<?> provider = verified(PROVIDER + "$1", "0803ae13454eac2c7969c50c6ebab95304a3cf3928514d7774de007fd705d632");
        if (name.equals("create")) {
            Stream<?> input = (Stream<?>) arg;
            if (!owns(input, true) || input.isParallel())
                throw Bridge.countAndRefuse(PROVIDER, name, "(Ljava/util/stream/Stream;)L" + PROVIDER + ";",
                        "unsupported root stream");
            var key = MethodHandles.publicLookup().findVirtual(Driver.classFor("net/minecraft/core/Registry"),
                    "key", MethodType.methodType(Driver.classFor("net/minecraft/resources/ResourceKey")));
            Map<?, ?> map = input.collect(Collectors.toUnmodifiableMap(registry -> {
                try { return key.invoke(registry); }
                catch (RuntimeException | Error failure) { throw failure; }
                catch (Throwable failure) { throw new AssertionError(failure); }
            }, registry -> registry));
            Object result = instance(provider);
            set(provider, result, "val$map", map);
            remember(result);
            return result;
        }
        if (self.getClass() != provider || !owns(self, false))
            throw Bridge.countAndRefuse(PROVIDER, name, "", "unverified root provider");
        if (name.equals("createSerializationContext")) {
            Class<?> adapter = verified(OPS + "$HolderLookupAdapter", "806c7f5d28a8c37e0000c35b9c954e0987741ee56dde9b39d76d7834150a298d");
            Class<?> ops = verified(OPS, "d054a0b2e65c75fbf4ab828ad13035d9070ca048573f6194d98dba64d5263165");
            Class<?> base = verified("net/minecraft/resources/DelegatingOps", "9c2e0c16d218ce0a4f33e2c34e26e0ed9411c9a356d90762fefc6b7ee069de9b");
            Object lookup = instance(adapter);
            set(adapter, lookup, "lookups", new ConcurrentHashMap<>());
            set(adapter, lookup, "lookupProvider", self);
            Object result = instance(ops);
            set(base, result, "delegate", arg);
            set(ops, result, "lookupProvider", lookup);
            remember(result);
            return result;
        }
        var field = provider.getDeclaredField("val$map");
        field.setAccessible(true);
        Map<?, ?> map = (Map<?, ?>) field.get(self);
        return name.equals("lookup") ? Optional.ofNullable(map.get(arg)) : map.keySet().stream();
    }

    private static Object read(Class<?> type, Object self, String name) throws Exception {
        var field = type.getDeclaredField(name);
        field.setAccessible(true);
        return field.get(self);
    }

    // The pinned DelegatingOps methods call the identically typed method
    // on the delegate. The two builders wrap the result, retain this$0
    // and return themselves for fluent overloads without an Encoder.
    static Object delegate(String name, String desc, Object self, Object[] args) throws Throwable {
        ClassLoader parent = RegistryStreams.class.getClassLoader();
        String pkg = "com.mojang.serialization.";
        Class<?> type = self.getClass();
        boolean context = type.getName().equals("net.minecraft.resources.RegistryOps");
        boolean list = type.getName().endsWith("$DelegateListBuilder");
        if (!context && name.equals("ops")) return read(type, self, "this$0");
        Object target = context ? read(type.getSuperclass(), self, "delegate") : read(type, self, "original");
        String service = context ? "DynamicOps" : list ? "ListBuilder" : "RecordBuilder";
        var method = MethodHandles.publicLookup().findVirtual(Class.forName(pkg + service, false, parent),
                name, MethodType.fromMethodDescriptorString(desc, parent));
        Object result = method.bindTo(target).invokeWithArguments(args);
        if (!context) return name.equals("build") ? result : self;
        if (!name.equals("mapBuilder") && !name.equals("listBuilder")) return result;
        String owner = "net/minecraft/resources/DelegatingOps$";
        Class<?> builder = name.equals("listBuilder")
                ? verified(owner + "DelegateListBuilder", "be3efd29b283e16e4a701f5c957115d332546556a48f12555fe6db66a904f25a")
                : verified(owner + "DelegateRecordBuilder", "f6623bd3efb699614fcffd1ec2d04acf281a9e09d389e6c6ef6871776dd80460");
        Object wrapper = instance(builder);
        set(builder, wrapper, "this$0", self);
        set(builder, wrapper, "original", result);
        remember(wrapper);
        return wrapper;
    }
}
