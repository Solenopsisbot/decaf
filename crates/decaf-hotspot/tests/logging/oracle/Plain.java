package probe;

/** The oracle's client rows: run under the launcher's client log configuration. */
public class Plain {
    public static void main(String[] args) {
        String rows = LogRows.rows(true);
        System.out.print("ROWS-BEGIN\n" + rows + "ROWS-END\n");
    }
}
