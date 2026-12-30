package decaf.probe;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.TreeMap;
import net.fabricmc.api.DedicatedServerModInitializer;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;

/**
 * A mod that writes what it can see of its launch ({@code probe.txt} in the game folder), and that
 * ends the launch in the way {@code probe-mode.txt} asks for. The same jar runs under the real
 * Fabric server and under {@code --fabric-real-startup}; {@code test.py} compares the two.
 */
public final class Probe implements PreLaunchEntrypoint, ModInitializer, DedicatedServerModInitializer {
    private static String mode() {
        try {
            return Files.readString(Path.of("probe-mode.txt")).trim();
        } catch (IOException none) {
            return "";
        }
    }

    @Override
    public void onPreLaunch() {
        if (mode().equals("throw-prelaunch")) throw new IllegalStateException("probe preLaunch");
    }

    @Override
    public void onInitialize() {
        write("probe.txt", seen());
        switch (mode()) {
            case "throw-main" -> throw new IllegalStateException("probe main", new RuntimeException("cause"));
            case "exit" -> System.exit(7);
            case "exit-zero" -> System.exit(0);
            case "halt" -> Runtime.getRuntime().halt(8);
            case "worker-exit" -> {
                Thread worker = new Thread(() -> System.exit(9), "probe-worker");
                worker.start();
                try {
                    worker.join();
                } catch (InterruptedException ignored) {
                    // The exit ends the wait.
                }
            }
            default -> { }
        }
    }

    @Override
    public void onInitializeServer() {
        Runtime.getRuntime().addShutdownHook(new Thread(() -> write("probe-hook.txt", List.of("ran")), "probe-hook"));
        Thread main = Thread.currentThread();
        Thread watcher = new Thread(() -> {
            // Long enough for the main thread to be at the stop, or at the game's own end.
            for (int i = 0; i < 200 && main.isAlive(); i++) {
                List<String> rows = new ArrayList<>(List.of("thread " + main.getName() + " " + main.getState()));
                for (StackTraceElement frame : main.getStackTrace()) rows.add(frame.toString());
                if (rows.stream().anyMatch(r -> r.contains("Gate.stop"))) {
                    write("probe-stack.txt", rows);
                    return;
                }
                try {
                    Thread.sleep(5);
                } catch (InterruptedException e) {
                    return;
                }
            }
        }, "probe-watcher");
        watcher.setDaemon(true);
        watcher.start();
        if (mode().equals("throw-server")) throw new IllegalStateException("probe server");
    }

    private static List<String> seen() {
        List<String> rows = new ArrayList<>();
        new TreeMap<>(System.getProperties()).forEach((k, v) -> rows.add("property " + k + "=" + v.toString().replace("\n", "\\n")));
        new TreeMap<>(System.getenv()).forEach((k, v) -> rows.add("env " + k + "=" + v));
        for (String one : ManagementFactory.getRuntimeMXBean().getInputArguments()) rows.add("argument " + one);
        Thread main = Thread.currentThread();
        rows.add("thread " + main.getName() + " id " + main.threadId() + " group " + main.getThreadGroup().getName()
                + " priority " + main.getPriority() + " daemon " + main.isDaemon() + " loader " + main.getContextClassLoader().getClass().getName());
        for (StackTraceElement frame : main.getStackTrace()) rows.add("frame " + frame);
        rows.add("process command " + ProcessHandle.current().info().command().orElse(null));
        rows.add("runtime processors " + Runtime.getRuntime().availableProcessors() + " max " + Runtime.getRuntime().maxMemory());
        FabricLoader loader = FabricLoader.getInstance();
        rows.add("fabric game folder " + loader.getGameDir() + " arguments " + List.of(loader.getLaunchArguments(false)));
        loader.getAllMods().forEach(mod -> rows.add("mod " + mod.getMetadata().getId() + " " + mod.getMetadata().getVersion()));
        rows.add("class Gate " + find("decaf.rt.real.launch.Gate"));
        rows.add("class Driver " + find("decaf.rt.Driver"));
        rows.add("resource Gate " + Probe.class.getClassLoader().getResource("decaf/rt/real/launch/Gate.class"));
        return rows;
    }

    private static String find(String name) {
        try {
            return "found, loader " + Class.forName(name, false, Probe.class.getClassLoader()).getClassLoader();
        } catch (ClassNotFoundException e) {
            return "absent";
        }
    }

    private static void write(String file, List<String> rows) {
        try {
            Files.write(Path.of(file), rows);
        } catch (IOException e) {
            throw new IllegalStateException(e);
        }
    }
}
