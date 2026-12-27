package probe;

import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import net.fabricmc.api.DedicatedServerModInitializer;

/**
 * Measurement probe for docs/hotspot/scale.md "Against vanilla Fabric". Declared as depending on every
 * other mod of the pack, so Fabric orders it after them: its {@code server} entrypoint runs after every
 * mod's {@code main} entrypoint and after every other mod's {@code server} entrypoint. It prints one
 * line with the wall clock, the time since JVM start and /proc/self/status VmRSS and VmHWM (kB).
 */
public class LastInit implements DedicatedServerModInitializer {
    @Override
    public void onInitializeServer() {
        long now = System.currentTimeMillis();
        long up = ManagementFactory.getRuntimeMXBean().getUptime();
        String rss = "", hwm = "";
        try {
            for (String l : Files.readAllLines(Path.of("/proc/self/status"))) {
                if (l.startsWith("VmRSS:")) rss = l.replaceAll("\\D", "");
                if (l.startsWith("VmHWM:")) hwm = l.replaceAll("\\D", "");
            }
        } catch (Exception e) { rss = "err"; }
        System.out.println("LASTINIT epoch_ms=" + now + " uptime_ms=" + up + " rss_kb=" + rss + " hwm_kb=" + hwm);
    }
}
