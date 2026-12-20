package islandoracle;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Reference side: runs the oracle inside a real Fabric Loader 0.20.1 server launch, from the hook
 * named by -Doracle.when (prelaunch or main), writes the text to -Doracle.out and halts the JVM before the
 * server's own main runs (so no world, no network, no Mojang services).
 */
public final class FabricEntry implements net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint, net.fabricmc.api.ModInitializer {
    static void go(String hook) {
        if (!hook.equals(System.getProperty("oracle.when", "prelaunch"))) return;
        int code = 0;
        try {
            String text = OracleCore.run();
            Files.writeString(Path.of(System.getProperty("oracle.out")), text);
            System.err.println("ORACLE-DONE " + hook + " lines=" + text.lines().count()
                    + " loader=" + OracleCore.class.getClassLoader().getClass().getName());
        } catch (Throwable t) {
            t.printStackTrace();
            code = 3;
        }
        System.err.flush();
        System.out.flush();
        Runtime.getRuntime().halt(code);
    }

    @Override public void onPreLaunch() { go("prelaunch"); }
    @Override public void onInitialize() { go("main"); }
}
