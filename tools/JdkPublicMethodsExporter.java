import java.lang.invoke.MethodType;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;

/**
 * Prints the table of `crates/horizon-native-java/src/jdk_public_methods.rs`: each listed class's
 * public methods (`Class.getMethods`, declaring class included) on the JVM that runs it (Java 25).
 *
 *     javac -d /tmp/exporter tools/JdkPublicMethodsExporter.java
 *     java -cp /tmp/exporter JdkPublicMethodsExporter > /tmp/table.txt
 */
public final class JdkPublicMethodsExporter {
  public static void main(String[] args) {
    String[] classes = {
      "java.lang.Boolean", "java.lang.Byte", "java.lang.Character", "java.lang.Double",
      "java.lang.Float", "java.lang.Integer", "java.lang.Long", "java.lang.Short", "java.lang.String",
    };
    System.out.println("pub(crate) const CLASSES: &[(&str, &[Row])] = &[");
    for (String name : classes) {
      Class<?> c;
      try {
        c = Class.forName(name);
      } catch (ClassNotFoundException e) {
        throw new IllegalStateException(e);
      }
      List<String[]> rows = new ArrayList<>();
      for (Method m : c.getMethods()) {
        String descriptor = MethodType.methodType(m.getReturnType(), m.getParameterTypes()).toMethodDescriptorString();
        rows.add(new String[] {
          m.getName(), descriptor, m.getDeclaringClass().getName().replace('.', '/'),
          Modifier.isStatic(m.getModifiers()) ? "true" : "false"
        });
      }
      rows.sort(Comparator.<String[], String>comparing(r -> r[0]).thenComparing(r -> r[1]).thenComparing(r -> r[2]));
      System.out.println("    (");
      System.out.println("        \"" + name.replace('.', '/') + "\",");
      System.out.println("        &[");
      for (String[] r : rows) {
        System.out.println("            (\"" + r[0] + "\", \"" + r[1] + "\", \"" + r[2] + "\", " + r[3] + "),");
      }
      System.out.println("        ],");
      System.out.println("    ),");
    }
    System.out.println("];");
  }
}
