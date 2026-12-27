package probe;
import java.lang.reflect.*;
public final class Probe implements net.fabricmc.api.ModInitializer {
  interface Call { void run() throws Throwable; }
  private static void row(String name, Call call) {
    try { call.run(); System.out.println("REFLECT " + name + " OK"); }
    catch (Throwable error) {
      Throwable cause = error;
      while (cause.getCause() != null && cause.getClass().getName().equals("java.lang.RuntimeException")) cause = cause.getCause();
      System.out.println("REFLECT " + name + " " + error.getClass().getName() + " " + String.valueOf(error.getMessage()));
      if (cause != error) System.out.println("REFLECT " + name + " CAUSE " + cause.getClass().getName() + " " + String.valueOf(cause.getMessage()));
    }
  }
  public void onInitialize() {
    row("getDeclaredFields", () -> Target.class.getDeclaredFields());
    row("getFields", () -> Target.class.getFields());
    row("getDeclaredField", () -> Target.class.getDeclaredField("field"));
    row("getField", () -> Target.class.getField("field"));
    row("getDeclaredMethods", () -> Target.class.getDeclaredMethods());
    row("getMethods", () -> Target.class.getMethods());
    row("getDeclaredMethod", () -> Target.class.getDeclaredMethod("typedThrows", String.class));
    row("getMethod", () -> Target.class.getMethod("typedThrows", String.class));
    row("getDeclaredConstructors", () -> Target.class.getDeclaredConstructors());
    row("getConstructors", () -> Target.class.getConstructors());
    row("getDeclaredConstructor", () -> Target.class.getDeclaredConstructor(String.class));
    row("getConstructor", () -> Target.class.getConstructor(String.class));
  }
}
