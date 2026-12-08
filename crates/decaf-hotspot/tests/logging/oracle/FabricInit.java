package probe;

/** The oracle's Fabric mod: prints the rows the real server's mod sees, then stops the server. */
public class FabricInit implements net.fabricmc.api.ModInitializer {
    @Override
    public void onInitialize() {
        String rows = LogRows.rows(true);
        System.out.print("ROWS-BEGIN\n" + rows + "ROWS-END\n");
        System.out.flush();
        Runtime.getRuntime().halt(0);
    }
}
