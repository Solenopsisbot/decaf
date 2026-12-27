import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;

public final class ReflectionLoadOracle {
    interface Call { Object run() throws Throwable; }

    private static void row(String name, Call call) {
        try {
            Object value = call.run();
            System.out.println(name + " OK " + value.getClass().getName());
        } catch (Throwable error) {
            System.out.println(name + " " + error.getClass().getName() + " " + error.getMessage());
        }
    }

    public static void main(String[] args) throws Exception {
        URL[] urls = {Path.of(args[0]).toUri().toURL()};
        ClassLoader loader = new URLClassLoader(urls, null);
        Class<?> target = Class.forName("demoprobe.Target", false, loader);
        row("getDeclaredFields", () -> target.getDeclaredFields());
        row("getFields", () -> target.getFields());
        row("getDeclaredField", () -> target.getDeclaredField("field"));
        row("getField", () -> target.getField("field"));
        row("getDeclaredMethods", () -> target.getDeclaredMethods());
        row("getMethods", () -> target.getMethods());
        row("getDeclaredMethod", () -> target.getDeclaredMethod("typedThrows", String.class));
        row("getMethod", () -> target.getMethod("typedThrows", String.class));
        row("getDeclaredConstructors", () -> target.getDeclaredConstructors());
        row("getConstructors", () -> target.getConstructors());
        row("getDeclaredConstructor", () -> target.getDeclaredConstructor(String.class));
        row("getConstructor", () -> target.getConstructor(String.class));
    }
}
