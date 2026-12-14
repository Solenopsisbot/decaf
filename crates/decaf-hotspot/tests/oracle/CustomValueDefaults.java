import java.io.StringReader;
import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.metadata.CustomValue;
import net.fabricmc.loader.impl.lib.gson.JsonReader;

/** Run main on full Loader alone and shim() on the installed production bridge. */
public final class CustomValueDefaults {
    private static final String IMPL = "net.fabricmc.loader.impl.metadata.CustomValueImpl";

    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    private static String key(Method m) {
        return m.getDeclaringClass().getName().replace('.', '/') + "#" + m.getName()
                + MethodType.methodType(m.getReturnType(), m.getParameterTypes()).descriptorString();
    }

    private static <T> List<T> inspect(StringBuilder out, Iterable<T> value, String suffix,
            Class<?> api) throws Exception {
        Class<?> c = value.getClass();
        check(c.getName().equals(IMPL + "$" + suffix) && Modifier.isFinal(c.getModifiers())
                && c.getSuperclass().getName().equals(IMPL)
                && Arrays.equals(c.getInterfaces(), new Class<?>[]{api}), c.toString());
        out.append(c.toGenericString()).append(" extends ").append(c.getSuperclass().getName())
                .append(" implements ").append(api.getName()).append(" ")
                .append(Arrays.toString(api.getGenericInterfaces())).append('\n');
        for (Method m : Arrays.stream(c.getMethods()).filter(Method::isDefault)
                .sorted(java.util.Comparator.comparing(CustomValueDefaults::key)).toList()) {
            check(c.getMethod(m.getName(), m.getParameterTypes()).equals(m)
                    && m.getDeclaringClass() == Iterable.class, m.toString());
            out.append(c.getName().replace('.', '/')).append('|').append(key(m)).append('\n');
            out.append(m.toGenericString()).append('\n');
        }
        Method iterator = c.getMethod("iterator");
        check(iterator.getDeclaringClass() == c && iterator.getReturnType() == Iterator.class,
                iterator.toString());
        out.append(key(iterator)).append(" ").append(iterator.toGenericString()).append('\n');
        Iterator<T> it = value.iterator();
        List<T> direct = new ArrayList<>(), each = new ArrayList<>(), split = new ArrayList<>();
        while (it.hasNext()) direct.add(it.next());
        try {
            it.remove();
            throw new AssertionError("mutable iterator");
        } catch (UnsupportedOperationException expected) {}
        value.forEach(each::add);
        var sp = value.spliterator();
        out.append(it.getClass().getName()).append(" ").append(sp.getClass().getName())
                .append(" flags=").append(sp.characteristics()).append(" size=")
                .append(sp.estimateSize()).append('\n');
        sp.forEachRemaining(split::add);
        check(direct.equals(each) && direct.equals(split), "traversals differ for " + c);
        return direct;
    }

    private static String render(CustomValue root) throws Exception {
        StringBuilder out = new StringBuilder();
        var obj = root.getAsObject();
        var entries = inspect(out, obj, "ObjectImpl", CustomValue.CvObject.class);
        var keys = entries.stream().map(Map.Entry::getKey).toList();
        check(keys.equals(List.of("z", "items", "a")), "keys " + keys);
        for (var entry : entries) {
            var v = entry.getValue();
            check(v == obj.get(entry.getKey()), "entry identity");
            out.append(entry.getKey()).append("=").append(v.getClass().getName());
            if (!entry.getKey().equals("items")) out.append(":").append(v.getAsString());
            out.append('\n');
        }
        try {
            entries.getFirst().setValue(root);
            throw new AssertionError("mutable entry");
        } catch (UnsupportedOperationException expected) {}
        var array = obj.get("items").getAsArray();
        var values = inspect(out, array, "ArrayImpl", CustomValue.CvArray.class);
        for (int i = 0; i < values.size(); i++) {
            var v = values.get(i);
            check(v == array.get(i), "element identity");
            out.append(i).append("=").append(v.getClass().getName()).append(":")
                    .append(v.getAsString()).append('\n');
        }
        check(values.stream().map(CustomValue::getAsString).toList()
                .equals(List.of("second", "first", "second")), "array order");
        return out.toString();
    }

    public static void main(String[] args) throws Exception {
        Method read = Class.forName(IMPL).getDeclaredMethod("readCustomValue", JsonReader.class);
        read.setAccessible(true);
        try (var reader = new JsonReader(new StringReader(args[0]))) {
            System.out.print(render((CustomValue) read.invoke(null, reader)));
        }
    }

    public static String shim() throws Exception {
        return render(FabricLoader.getInstance().getModContainer("fixture").orElseThrow()
                .getMetadata().getCustomValue("probe"));
    }
}
