package lib;
import java.util.EnumSet;
public class Calls {
  public static String outsideString() { return outside(String.class); }
  public static String outsideState() { return outside(Thread.State.class); }
  @SuppressWarnings({"rawtypes", "unchecked"})
  private static String outside(Class type) {
    return String.valueOf(EnumSet.allOf(type));
  }
}
