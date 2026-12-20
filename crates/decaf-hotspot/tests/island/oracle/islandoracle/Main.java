package islandoracle;

/**
 * The island harness's entry into the oracle (tests/island/README.md): the same program the
 * reference runs from {@link FabricEntry}, linked against whatever loader defined this class.
 */
public final class Main {
    private Main() {}

    /** Run the oracle and return its text; a program that stops early says why on its last line. */
    public static String run() {
        try {
            return OracleCore.run();
        } catch (Throwable t) {
            return OracleCore.out + "PROGRAM-ABORTED " + t + "\n";
        }
    }
}
