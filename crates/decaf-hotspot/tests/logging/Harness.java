package probe;

/**
 * Decaf's game logging outside the sandbox: installs one launcher configuration in a plain JVM
 * and prints every row, the oracle's included ({@code tests/game_logging.rs}).
 */
public class Harness {
    public static void main(String[] args) {
        decaf.rt.logging.GameLogging.install(args[0]);
        if (args.length > 1) {
            LogRows.loud();
            return;
        }
        System.out.print(LogRows.rows(true));
    }
}
