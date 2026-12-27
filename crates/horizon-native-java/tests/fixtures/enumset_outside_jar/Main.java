// Run on JDK 25.0.5+8. Only exact rows are recorded; counted rows have no neutral oracle.
public class Main {
    public static void main(String[] args) throws Exception {
        for (String method : new String[] { "exact", "arities", "emptyCopies", "addOrder", "direction", "capturedJdk", "errors", "nullErrors", "fmlMapClass" }) {
            System.out.println(method + "=" + demo.Probe.class.getMethod(method).invoke(null));
        }
    }
}
