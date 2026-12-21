package islandharness;

import decaf.rt.island.HostStub;
import decaf.rt.island.LaunchIsland;
import decaf.rt.mixin.Weaving;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;

/**
 * The island through the launch's own steps ({@code LaunchIsland.declare}, {@code prepare},
 * {@code Weaving.open}, {@code start}, {@code LaunchIsland.build}), so with its caches: a first run
 * builds and stores, a second one takes the stored island ({@code useStored}). Then the routing
 * replay, as in {@link IslandHarness}. {@code LaunchIsland} reads the mod jars itself, with the
 * parallel reader a launch uses.
 *
 * <p>Everything of Decaf's is in jars here (run.sh packs them), as in a launch: without its runtime
 * jar on the class path nothing is cached. {@link HostStub} answers for the host. The weaver runs no config
 * plugin (see {@link IslandHarness}), so a decision that changed is the host's answer changing:
 * {@code launch.decides=<class>=<mixin>} adds one selected Mixin. After M1 those rows are the
 * plugins' real decisions. {@code tests/island/decision.sh} changes a real plugin's.
 *
 * <p>Other properties: {@code launch.storing=oom} throws an {@code OutOfMemoryError} while the
 * island is stored; {@code launch.touch=true} gives a mod jar another time after it was hashed.
 */
public final class LaunchHarness {
    private LaunchHarness() {}

    public static void main(String[] args) throws Exception {
        Path inputs = Path.of(System.getProperty("island.inputs"));
        IslandHarness.pack = Path.of(System.getProperty("island.pack"));
        IslandHarness.nested = Path.of(System.getProperty("island.nested"));
        Files.createDirectories(IslandHarness.nested);
        var pack = IslandHarness.Pack.read(inputs, Set.of(), Set.of(), null);
        // The launch's jars: one per mod, as Fabric selects them. The tweaker list names the copies
        // the real launch selected, so they come first.
        Set<Path> candidates = new java.util.LinkedHashSet<>();
        for (String[] f : IslandHarness.rows(inputs.resolve("tweakers.tsv"))) candidates.add(IslandHarness.jar(f[0]));
        candidates.addAll(pack.jars());
        Map<String, Path> byId = new java.util.LinkedHashMap<>();
        for (Path jar : candidates) byId.putIfAbsent(modId(jar), jar);
        List<Path> jars = new ArrayList<>(byId.values());
        String[] modJars = jars.stream().map(Path::toString).toArray(String[]::new);

        Map<String, Set<String>> selection = new HashMap<>();
        pack.selection().forEach((name, mixins) -> selection.put(name, new TreeSet<>(mixins)));
        String decides = System.getProperty("launch.decides");
        if (decides != null) {
            String[] d = decides.split("=");
            selection.computeIfAbsent(d[0], k -> new TreeSet<>()).add(d[1]);
        }
        HostStub.selection = selection;
        if ("oom".equals(System.getProperty("launch.storing"))) HostStub.storing = new OutOfMemoryError("control");

        List<String> configs = new ArrayList<>();
        new TreeMap<>(pack.configInputs()).forEach((path, sha) -> configs.addAll(List.of(path, sha)));
        LaunchIsland.declare(Files.readString(Path.of(System.getProperty("island.declaration"))), System.getProperty("island.gameJar"),
                System.getProperty("island.cache"), System.getProperty("island.resolverCp"), configs.toArray(String[]::new),
                "launch harness" + System.getProperty("island.launchSalt", ""), ProcessHandle.current().info().command().orElseThrow());

        // FabricClassLoader's order.
        long t0 = System.nanoTime();
        var mods = new IslandHarness.ModLoader(jars, pack.overrides(), LaunchHarness.class.getClassLoader());
        var island = LaunchIsland.prepare(mods, modJars, "SERVER");
        String[] rows = pack.rows().toArray(String[]::new);
        Weaving weaving = island == null ? Weaving.open(mods, mods, "SERVER", rows)
                : Weaving.open(mods, mods, "SERVER", rows, island.names(), island.tweakedBytes());
        weaving.start();
        if (Boolean.getBoolean("launch.touch")) {
            // A nested jar: the harness's own copy.
            Path jar = jars.stream().filter(j -> j.startsWith(IslandHarness.nested)).findFirst().orElseThrow();
            jar.toFile().setLastModified(System.currentTimeMillis());
        }
        LaunchIsland.build(weaving);
        long ms = (System.nanoTime() - t0) / 1_000_000;

        String route = RouteReplay.run(Files.readAllLines(Path.of(System.getProperty("island.expected"))));
        String out = System.getProperty("island.out");
        Files.writeString(Path.of(out + ".route"), route);
        Files.writeString(Path.of(out + ".summary"), LaunchIsland.summary() + "\n");
        System.err.println(route.lines().filter(l -> l.startsWith("ROUTE-REPLAY")).findFirst().orElse("ROUTE-REPLAY none"));
        String summary = LaunchIsland.summary();
        System.err.println("LAUNCH-HARNESS-DONE reported=" + HostStub.reported + " island-mode=" + (island != null) + " ms=" + ms + " "
                + summary.substring(0, Math.min(summary.length(), 900)));
        System.exit(0);
    }

    /** The id in {@code jar}'s fabric.mod.json, or the jar's name without one. */
    private static String modId(Path jar) throws java.io.IOException {
        try (var zip = new java.util.zip.ZipFile(jar.toFile())) {
            var meta = zip.getEntry("fabric.mod.json");
            if (meta == null) return jar.getFileName().toString();
            try (var in = new java.io.InputStreamReader(zip.getInputStream(meta), java.nio.charset.StandardCharsets.UTF_8)) {
                var reader = new com.google.gson.stream.JsonReader(in);
                reader.setStrictness(com.google.gson.Strictness.LENIENT);
                return com.google.gson.JsonParser.parseReader(reader).getAsJsonObject().get("id").getAsString();
            }
        }
    }
}
