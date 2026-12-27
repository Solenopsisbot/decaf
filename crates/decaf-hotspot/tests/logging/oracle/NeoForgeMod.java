package probe;

/** The oracle's NeoForge mod: prints the rows the real server's mod sees, then stops it. */
@net.neoforged.fml.common.Mod("logprobe")
public class NeoForgeMod {
    public NeoForgeMod() {
        String rows = LogRows.rows(true);
        System.out.print("ROWS-BEGIN\n" + rows + "ROWS-END\n");
        System.out.flush();
        Runtime.getRuntime().halt(0);
    }
}
