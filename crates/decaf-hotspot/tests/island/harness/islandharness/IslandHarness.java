package islandharness;

import decaf.rt.island.Island;
import decaf.rt.island.IslandCounted;
import decaf.rt.island.IslandEdge;
import decaf.rt.island.IslandLoader;
import decaf.rt.island.IslandSet;
import decaf.rt.mixin.Weaving;
import islandtools.ExportList;

import java.io.IOException;
import java.io.InputStream;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * The island on the 198-jar pack, through Decaf's own production classes (tests/island/README.md):
 * {@code Island.prepare} with the player's jar and every tweaker, {@code Weaving.open} in island
 * mode (Decaf's {@code MixinWeaver} and {@code Configs}), {@code start}, {@code Island.build},
 * then S1's oracle linked against the island loader.
 *
 * <p>What stands in for a launch, and why it is still the production path for the island:
 * <ul>
 *   <li>the "mod loader" is a plain {@code URLClassLoader} over the 198 jars: the island never
 *       uses the mod loader's rewrites, only its resources and ownership answers;</li>
 *   <li>Decaf's declared selection ({@code Island.Declared}, which a launch takes from Decaf's own
 *       selected-Mixin computation) is derived mechanically from the real launch's Mixin export
 *       ({@code p198/applied-real.tsv}, written by ref.sh): per island class, the Mixins the
 *       export shows merged that declare the class as a target. Never a hand list (S2);</li>
 *   <li>the weaver's config documents are each listed config's own Mixins that are in that
 *       selection, plugins removed (S1's caveat: a plugin would run unsandboxed in this JVM). The
 *       plugins still go to the island, with the hashes of the declared config files
 *       ({@code island.configInputs}), which a launch's plugins read;</li>
 *   <li>{@code decaf.rt.mixin.Counted.total} is a Java stub answering 0 (no Rust host here, so
 *       nothing can be counted; no plugin runs either);</li>
 *   <li>the parent is a launch's, jar for jar ({@code p198/launch-parent.txt}): Decaf's runtime,
 *       the pinned {@code shims.jar}, then the launch's libraries. Only the launch's own overlay
 *       directory of access-widened shims is absent; the island reads no parent game class.</li>
 * </ul>
 *
 * <p>System properties (all paths absolute): {@code island.declaration}, {@code island.gameJar},
 * {@code island.cache}, {@code island.resolverCp}, {@code island.pack} (the jars directory),
 * {@code island.inputs} (tests/island/p198), {@code island.nested} (a scratch directory for
 * nested jars), {@code island.oracle} (compiled oracle classes), {@code island.out} (output
 * prefix), {@code island.configInputs} (the declared config files' directory). Controls:
 * {@code island.dropMixins} (comma list of Mixins, simple names after the config's package, or
 * {@code *} for all, removed from the weave but not from the declared selection), {@code island.dropTweakers} (comma
 * list of tweaker sources handed over unread), {@code island.undeclaredConfig=true} (the config
 * inputs are not declared), {@code island.breakShadow=<mixin>:<field>} (that Mixin's {@code @Shadow}
 * field renamed and its config made non-required, so Mixin suppresses it while it stays selected:
 * the failure comes while the target context is made, and Mixin drops the Mixin from the context),
 * {@code island.breakInject=<mixin>:<handler>} (that handler's {@code @Inject} loses its
 * {@code method} element and the config is made non-required: the failure comes in the
 * pre-inject pass, after the main pass merged the Mixin's other members, and Mixin suppresses it
 * while it stays in the context's mixins, so only {@code AppliedTrail}'s subtraction of the
 * suppressed failures says it was not applied), {@code island.breakKeepRequired=true} (with either,
 * the config stays required: Mixin's failure fails the transformation, the weaver throws
 * {@code Refused}, and the island must close, not the launch).
 */
public final class IslandHarness {
    private IslandHarness() {}

    static Path pack, nested;

    public static void main(String[] args) throws Exception {
        Path inputs = Path.of(System.getProperty("island.inputs"));
        pack = Path.of(System.getProperty("island.pack"));
        nested = Path.of(System.getProperty("island.nested"));
        Files.createDirectories(nested);
        String outPrefix = System.getProperty("island.out");
        Set<String> dropMixins = csv(System.getProperty("island.dropMixins", ""));
        Set<String> dropTweakers = csv(System.getProperty("island.dropTweakers", ""));
        String[] breakShadow = System.getProperty("island.breakShadow") == null ? null : System.getProperty("island.breakShadow").split(":");
        String[] breakInject = System.getProperty("island.breakInject") == null ? null : System.getProperty("island.breakInject").split(":");
        String[] broken = breakShadow != null ? breakShadow : breakInject;

        IslandSet set = IslandSet.parse(Files.readString(Path.of(System.getProperty("island.declaration"))));

        Pack launchPack = Pack.read(inputs, dropMixins, dropTweakers, broken);
        var tweakers = launchPack.tweakers();
        List<Path> jars = launchPack.jars();
        var targetsOf = launchPack.targetsOf();
        var selection = launchPack.selection();
        var plugins = launchPack.plugins();
        var configInputs = launchPack.configInputs();
        List<String> rows = launchPack.rows();
        Path docDir = launchPack.docDir();
        var overrides = launchPack.overrides();
        if (breakShadow != null) {
            // Control: the Mixin's @Shadow field renamed so it locates nothing; its config is not
            // required, so Mixin suppresses the failure and goes on (MixinApplicatorStandard).
            String path = breakShadow[0].replace('.', '/') + ".class";
            Path patched = docDir.resolve("broken.class");
            Files.write(patched, renameField(new ModLoader(jars, Map.of(), null).bytes(path), breakShadow[1], breakShadow[1] + "$island$broken"));
            overrides.put(path, patched);
        }
        if (breakInject != null) {
            String path = breakInject[0].replace('.', '/') + ".class";
            Path patched = docDir.resolve("badinject.class");
            Files.write(patched, dropInjectTarget(new ModLoader(jars, Map.of(), null).bytes(path), breakInject[1]));
            overrides.put(path, patched);
        }
        // The launch key the island extends: here, the pack's jars by content, plus every entry the
        // harness serves in place of a jar's own (the filtered config documents, a control's
        // patched class), as a changed jar would change a launch's key.
        StringBuilder launch = new StringBuilder();
        for (Path j : jars) launch.append(j.getFileName()).append(' ').append(sha256(Files.readAllBytes(j))).append('\n');
        for (var o : new TreeMap<>(overrides).entrySet()) {
            launch.append("served ").append(o.getKey()).append(' ').append(sha256(Files.readAllBytes(o.getValue()))).append('\n');
        }
        // Every mod file of the launch (I2: the I1 review's P2-7 writes, read-only array statics,
        // confinement): every class and text resource of every root jar and of every jar nested in
        // one, at any depth (not only the nested jars an input names). Streamed: the harness runs
        // with the launch's heap (lowmem.opts), where the pack does not fit at once.
        List<Path> scanJars = new ArrayList<>();
        for (String[] f : rows(inputs.resolve("mods.txt"))) scanJars.add(jar(f[0]));
        Island.ModFiles modFiles = each -> {
            for (Path j : scanJars) {
                try (InputStream in = Files.newInputStream(j)) {
                    packFiles(j.getFileName().toString(), in, each);
                } catch (IOException e) {
                    throw new java.io.UncheckedIOException(e);
                }
            }
            // Control: one more mod class, beside a config's Mixins but no Mixin itself (as a config
            // plugin is), that writes the named guard field while it loads.
            String writer = System.getProperty("island.pluginWrites");
            if (writer != null) each.accept(new Island.PackFile("control.jar!/Plugin.class", writerClass(writer.split(":"))));
        };
        // I2 round 3: another launch key with nothing else changed (the entry cache must miss).
        launch.append(System.getProperty("island.launchSalt", ""));
        Island.Declared declared = new Island.Declared(selection, plugins, configInputs,
                Boolean.getBoolean("island.noLaunchKey") ? null : sha256(launch.toString().getBytes(StandardCharsets.UTF_8)),
                Boolean.getBoolean("island.noModClasses") ? null : modFiles, parentKey(inputs));
        ModLoader mods = new ModLoader(jars, overrides, IslandHarness.class.getClassLoader());

        Island island = Island.prepare(set, Path.of(System.getProperty("island.gameJar")),
                Path.of(System.getProperty("island.cache")), System.getProperty("island.resolverCp"), tweakers);
        // I2: the launch layout (every game class outside the declaration is an island-defined
        // aborting NEIGHBOUR stub, as in a launch whose parent holds shims) is the default; the
        // hollow layout is I1's stand-in, kept for comparison (island.layout=hollow).
        boolean hollow = "hollow".equals(System.getProperty("island.layout", "launch"));
        island.bind(internal -> mods.bytes(internal + ".class"), IslandHarness.class.getClassLoader(), hollow);
        Weaving weaving = Weaving.open(mods, mods, "SERVER", rows.toArray(String[]::new), island.names(), island.tweakedBytes());
        if (weaving == null) throw new IllegalStateException("Mixin is not on the class path");
        if (weaving.failure() == null) weaving.start();

        // I2 round 3: the launch's own entry cache, off unless a run asks for it (controls.sh).
        String entryCache = System.getProperty("island.entryCache");
        if (entryCache != null) island.entryCache(decaf.rt.island.LaunchEntryCache.in(Path.of(entryCache)));

        // I2: classes whose weave this run calls uncertain, put in as a counted selection would.
        for (String name : csv(System.getProperty("island.uncertain", ""))) uncertain(weaving).add(name);
        // The classes a config plugin's unknown decision may have changed ("?": any class).
        for (String name : csv(System.getProperty("island.selectionUncertain", ""))) live(weaving, "selectionTargets").add(name);

        // The neighbour rule's audit rows: Decaf's own Configs.auditRow for every Mixin a common or
        // server list declares (a superset of the real selection).
        List<String> audit = new ArrayList<>();
        for (String[] f : rows(inputs.resolve("selected-superset.tsv"))) {
            List<String> targets = f[2].equals("?") ? List.of("?") : List.of(f[2].split(","));
            audit.add(decaf.rt.mixin.impl.AuditRows.row(f[0], f[1], targets));
        }
        long t0 = System.nanoTime();
        island.build(weaving, audit.toArray(String[]::new), declared);
        long buildMs = (System.nanoTime() - t0) / 1_000_000;

        StringBuilder report = new StringBuilder(island.report());
        report.append("build-ms ").append(buildMs).append('\n');
        String text = "";
        IslandLoader loader = island.loader();
        // I2 round 5: with island.stored=DIR, the oracle and the door run on the stored island's
        // classes, written to DIR and read back as a warm start does.
        String storedDir = System.getProperty("island.stored");
        ClassLoader classes = loader;
        if (storedDir != null) {
            long t = System.nanoTime();
            classes = decaf.rt.island.LaunchEntryCache.stored(island, Path.of(storedDir), "k".repeat(64), IslandHarness.class.getClassLoader());
            report.append("stored ").append(classes == null ? "none" : "used").append(" ms ").append((System.nanoTime() - t) / 1_000_000).append('\n');
        }
        if (classes != null && System.getProperty("island.oracle") != null) {
            ClassLoader oracle = new OracleLoader(Path.of(System.getProperty("island.oracle")), classes);
            long t1 = System.nanoTime();
            text = (String) Class.forName("islandoracle.Main", true, oracle).getMethod("run").invoke(null);
            report.append("oracle-ms ").append((System.nanoTime() - t1) / 1_000_000).append('\n');
            loader.defined().forEach((name, source) -> report.append("defined ").append(source).append(' ').append(name).append('\n'));
        }
        // I2: the oracle again, through the routing door (RouteReplay). A CLOSED island installs
        // nothing, so every line counts.
        String expectedValues = System.getProperty("island.expected");
        if (expectedValues != null) {
            boolean installed = storedDir != null ? classes != null : decaf.rt.island.IslandCalls.install(island);
            String route = RouteReplay.run(Files.readAllLines(Path.of(expectedValues)));
            Files.writeString(Path.of(outPrefix + ".route"), route);
            String summary = route.lines().filter(l -> l.startsWith("ROUTE-REPLAY")).findFirst().orElse("ROUTE-REPLAY none");
            report.append("route-installed ").append(installed).append('\n');
            System.err.println(summary + " installed=" + installed);
        }
        // I1 review P2-1: the shim side keeps its unwoven-interface rows for island targets.
        report.append("shim-missing-island-targets ").append(shimMissingIslandTargets(set)).append('\n');
        report.append("edge-hits ").append(IslandEdge.hits()).append('\n');
        report.append("counted-hits ").append(IslandCounted.hits()).append('\n');
        report.append("weaver-counts ").append(weaving.counts().length).append('\n');
        // I2 round 3: the launch's own class of an island name is the unwoven parent shim, so it
        // is no weave target for H6 and its loads do not count for the island copy's Mixins.
        report.append(shimProbe(weaving, selection)).append('\n');
        if (island.edges() != null) report.append(reweave(weaving, island, mods)).append('\n');
        Files.writeString(Path.of(outPrefix + ".island"), report.toString());
        Files.writeString(Path.of(outPrefix + ".txt"), text);
        Files.writeString(Path.of(outPrefix + ".key"), island.keyText());
        // The island's woven classes listed as ref.sh lists the real launch's export.
        Set<String> mixinClasses = new TreeSet<>(targetsOf.keySet());
        StringBuilder applied = new StringBuilder();
        for (String name : set.classes) applied.append(ExportList.line(name, island.woven().get(name), mixinClasses)).append('\n');
        Files.writeString(Path.of(outPrefix + ".applied"), applied.toString());
        System.err.println("ISLAND-HARNESS-DONE status=" + island.status() + " key=" + island.key()
                + " lines=" + text.lines().count() + " build-ms=" + buildMs);
        System.exit(0);
    }

    /**
     * The pack as both harnesses hand it to the island: tweakers (source, text), the mods' jars,
     * the targets each selected Mixin declares, Decaf's declared selection, each island Mixin's
     * plugin, the config inputs, {@code Weaving.open}'s rows, and the filtered config documents
     * (in {@code docDir}) served in place of the jars' own.
     */
    record Pack(List<Map.Entry<String, String>> tweakers, List<Path> jars, Map<String, Set<String>> targetsOf,
            Map<String, Set<String>> selection, Map<String, String> plugins, Map<String, String> configInputs, List<String> rows,
            Path docDir, Map<String, Path> overrides) {
        static Pack read(Path inputs, Set<String> dropMixins, Set<String> dropTweakers, String[] broken) throws Exception {
            // Every tweaker, in Fabric's mod order, as source -> text.
            List<Map.Entry<String, String>> tweakers = new ArrayList<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("tweakers.tsv"))) {
                String source = f[0] + "/" + f[1];
                // A null text is a tweaker handed over unread (Map.entry refuses null).
                tweakers.add(new java.util.AbstractMap.SimpleEntry<>(source, dropTweakers.contains(source) ? null
                        : new String(IslandHarness.read(f[0], f[1]), StandardCharsets.UTF_8)));
            }

            // The mods' jars: the 198 roots plus every nested jar an input names.
            List<Path> jars = new ArrayList<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("mods.txt"))) jars.add(jar(f[0]));
            Set<String> nestedRefs = new TreeSet<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("configs.tsv"))) if (f[2].contains("!")) nestedRefs.add(f[2]);
            for (String[] f : IslandHarness.rows(inputs.resolve("selected-superset.tsv"))) if (f[3].contains("!")) nestedRefs.add(f[3]);
            for (String ref : nestedRefs) jars.add(jar(ref));

            // Decaf's declared selection, from the real launch's export: per island class, the
            // Mixins merged into it that declare it as a target (superset column 3).
            Map<String, Set<String>> targetsOf = new HashMap<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("selected-superset.tsv"))) {
                targetsOf.computeIfAbsent(f[1], k -> new TreeSet<>()).addAll(List.of(f[2].split(",")));
            }
            Map<String, Set<String>> selection = new TreeMap<>();
            Set<String> declaredAll = new TreeSet<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("applied-real.tsv"))) {
                Set<String> mine = new TreeSet<>();
                if (f.length > 1) {
                    for (String m : f[1].split(",")) {
                        if (targetsOf.getOrDefault(m, Set.of()).contains(f[0].replace('.', '/'))) mine.add(m);
                    }
                }
                selection.put(f[0], mine);
                declaredAll.addAll(mine);
            }

            // Config documents: each listed config's own Mixins that are in the declared selection,
            // without the plugin. Every declared Mixin must be in exactly one listed config.
            Map<String, byte[]> docs = new LinkedHashMap<>();
            List<String> rows = new ArrayList<>();
            Map<String, String> plugins = new TreeMap<>();
            Map<String, Integer> foundIn = new HashMap<>();
            for (String[] f : IslandHarness.rows(inputs.resolve("configs.tsv"))) {
                byte[] orig = IslandHarness.read(f[2], f[3]);
                var doc = com.google.gson.JsonParser.parseString(new String(orig, StandardCharsets.UTF_8)).getAsJsonObject();
                String pkg = doc.get("package").getAsString();
                String plugin = doc.has("plugin") ? doc.get("plugin").getAsString() : null;
                List<String> keep = new ArrayList<>();
                for (String sec : new String[] {"mixins", "server"}) {
                    if (!doc.has(sec)) continue;
                    for (var e : doc.getAsJsonArray(sec)) {
                        String simple = e.getAsString();
                        String mixin = pkg + "." + simple;
                        if (!declaredAll.contains(mixin)) continue;
                        foundIn.merge(mixin, 1, Integer::sum);
                        if (plugin != null) plugins.put(mixin, plugin);
                        if (!dropMixins.contains(simple) && !dropMixins.contains("*")) keep.add(simple);
                    }
                }
                byte[] served = filtered(orig, keep);
                if (broken != null && !Boolean.getBoolean("island.breakKeepRequired") && broken[0].startsWith(pkg + ".")
                        && keep.contains(broken[0].substring(pkg.length() + 1))) {
                    var o = com.google.gson.JsonParser.parseString(new String(served, StandardCharsets.UTF_8)).getAsJsonObject();
                    o.addProperty("required", false);
                    served = o.toString().getBytes(StandardCharsets.UTF_8);
                }
                docs.put(f[3], served);
                rows.addAll(List.of(f[0], f[3], f[1], "-1"));
            }
            for (String mixin : declaredAll) {
                if (foundIn.getOrDefault(mixin, 0) != 1) {
                    throw new IllegalStateException("declared Mixin " + mixin + " is in " + foundIn.getOrDefault(mixin, 0)
                            + " listed configs (p198/configs.tsv must list each config that holds one, once)");
                }
            }
            Map<String, String> configInputs = null;
            if (!Boolean.getBoolean("island.undeclaredConfig")) {
                configInputs = new TreeMap<>();
                try (var files = Files.list(Path.of(System.getProperty("island.configInputs")))) {
                    for (Path f : files.sorted().toList()) configInputs.put("config/" + f.getFileName(), sha256(Files.readAllBytes(f)));
                }
            }
            Path docDir = nested.resolve("configs-" + Long.toHexString(System.nanoTime()));
            Files.createDirectories(docDir);
            Map<String, Path> overrides = new HashMap<>();
            for (var d : docs.entrySet()) {
                Files.write(docDir.resolve(d.getKey()), d.getValue());
                overrides.put(d.getKey(), docDir.resolve(d.getKey()));
            }
            return new Pack(tweakers, jars, targetsOf, selection, plugins, configInputs, rows, docDir, overrides);
        }
    }

    /**
     * The parent class path, which must be a launch's: Decaf's runtime (here, class directories),
     * the pinned {@code shims.jar}, then the launch's libraries. {@code p198/launch-parent.txt}
     * lists the jars the real 198 launch had, in order ({@code sha256sum} lines), and any other
     * jar, content or order stops the run. The review of I1+I2 found this harness proving an
     * island no launch would build, because its parent had no shims.
     */
    static String parentKey(Path inputs) throws Exception {
        List<Map.Entry<String, String>> jars = new ArrayList<>();
        StringBuilder have = new StringBuilder();
        for (String entry : System.getProperty("java.class.path").split(java.io.File.pathSeparator)) {
            Path p = Path.of(entry);
            if (entry.isEmpty() || !Files.isRegularFile(p)) continue;
            String sha = sha256(Files.readAllBytes(p));
            jars.add(Map.entry(p.getFileName().toString(), sha));
            have.append(sha).append("  ").append(p.getFileName()).append('\n');
        }
        String want = Files.readString(inputs.resolve("launch-parent.txt"));
        if (!have.toString().equals(want) && !Boolean.getBoolean("island.foreignParent")) {
            throw new IllegalStateException("the harness's class path is not the real launch's (p198/launch-parent.txt):\n" + have);
        }
        return Island.parentKey(jars);
    }

    /**
     * The review's P3-5: the launch's mod loader weaves a mod class the island already wove, with
     * the same transformer. {@code reweave N of N same} compares the two weaves of every reached
     * mod class: the launch must get the bytes it gets without an island.
     */
    static String reweave(Weaving weaving, Island island, ModLoader mods) throws IOException {
        int n = 0, same = 0;
        StringBuilder differ = new StringBuilder();
        for (String c : new TreeSet<>(island.edges().reached())) {
            byte[] raw = mods.bytes(c.replace('.', '/') + ".class");
            byte[] first = decaf.rt.island.LaunchEntryCache.woven(island, c);
            if (raw == null || first == null) continue;
            n++;
            if (java.util.Arrays.equals(first, weaving.weave(c, raw))) same++;
            else differ.append(' ').append(c);
        }
        return "reweave " + same + " of " + n + " same" + differ;
    }

    /** Class {@code w[0]} whose initializer writes boolean static {@code w[2]} of class {@code w[1]}. */
    static byte[] writerClass(String[] w) {
        return java.lang.classfile.ClassFile.of().build(java.lang.constant.ClassDesc.of(w[0]), b -> b.withMethodBody("<clinit>",
                java.lang.constant.MethodTypeDesc.of(java.lang.constant.ConstantDescs.CD_void), java.lang.classfile.ClassFile.ACC_STATIC,
                c -> c.iconst_1().putstatic(java.lang.constant.ClassDesc.of(w[1]), w[2], java.lang.constant.ConstantDescs.CD_boolean).return_()));
    }

    /** The weaver's live uncertain set. */
    static Set<String> uncertain(Weaving weaving) throws ReflectiveOperationException {
        return live(weaving, "uncertain");
    }

    /** One of the weaver's live sets of class names (reflection). */
    @SuppressWarnings("unchecked")
    static Set<String> live(Weaving weaving, String field) throws ReflectiveOperationException {
        java.lang.reflect.Field f = weaving.getClass().getDeclaredField(field);
        f.setAccessible(true);
        return (Set<String>) f.get(weaving);
    }

    /**
     * I2 round 3 ({@code MixinWeaver.shimOfIsland}): {@code shim-probe kept K of N} counts the
     * island classes with a selected Mixin (N) that {@code keptTargets()} still names (K, must
     * be 0); {@code island-load L other-load O} is how many counts a launch-loader load of an
     * uncertain island class (L, must be 0) and of an uncertain other class (O, must be 1) adds.
     * The uncertain marks are put in by reflection, after the build, as a counted selection
     * would put them.
     */
    static String shimProbe(Weaving weaving, Map<String, Set<String>> selection) throws ReflectiveOperationException {
        Map<String, String> kept = weaving.keptTargets();
        int n = 0, k = 0;
        String island = null;
        for (var e : selection.entrySet()) {
            if (e.getValue().isEmpty() || !e.getKey().startsWith("net.minecraft.")) continue;
            n++;
            if (kept.containsKey(e.getKey())) k++;
            if (island == null) island = e.getKey();
        }
        Set<String> uncertain = uncertain(weaving);
        String other = "islandharness.NotAnIslandClass";
        int before = weaving.counts().length;
        if (island != null) {
            uncertain.add(island);
            weaving.loaded(island);
        }
        int afterIsland = weaving.counts().length;
        uncertain.add(other);
        weaving.loaded(other);
        int afterOther = weaving.counts().length;
        return "shim-probe kept " + k + " of " + n + " island-load " + (afterIsland - before)
                + " other-load " + (afterOther - afterIsland);
    }

    /** How many island classes GameMixins installed an unwoven-interface row for (reflection). */
    static int shimMissingIslandTargets(decaf.rt.island.IslandSet set) throws ReflectiveOperationException {
        java.lang.reflect.Field f = decaf.rt.GameMixins.class.getDeclaredField("index");
        f.setAccessible(true);
        Object index = f.get(null);
        java.lang.reflect.Method direct = index.getClass().getDeclaredMethod("direct");
        direct.setAccessible(true);
        int n = 0;
        for (Object target : ((Map<?, ?>) direct.invoke(index)).keySet()) {
            if (set.classes.contains(String.valueOf(target))) n++;
        }
        return n;
    }

    /** {@code cls} with its field {@code from} and every reference to it named {@code to}. */
    static byte[] renameField(byte[] cls, String from, String to) {
        var cf = java.lang.classfile.ClassFile.of();
        var model = cf.parse(cls);
        String self = model.thisClass().asInternalName();
        return cf.transformClass(model, (b, e) -> {
            if (e instanceof java.lang.classfile.FieldModel f && f.fieldName().equalsString(from)) {
                b.withField(to, f.fieldTypeSymbol(), fb -> {
                    fb.withFlags(f.flags().flagsMask());
                    for (var fe : f) if (!(fe instanceof java.lang.classfile.AccessFlags)) fb.with(fe);
                });
            } else if (e instanceof java.lang.classfile.MethodModel m && m.code().isPresent()) {
                b.transformMethod(m, java.lang.classfile.MethodTransform.transformingCode((cb, ce) -> {
                    if (ce instanceof java.lang.classfile.instruction.FieldInstruction fi && fi.owner().asInternalName().equals(self)
                            && fi.name().equalsString(from)) {
                        cb.fieldAccess(fi.opcode(), fi.owner().asSymbol(), to, fi.typeSymbol());
                    } else {
                        cb.with(ce);
                    }
                }));
            } else {
                b.with(e);
            }
        });
    }

    /**
     * {@code cls} with the {@code method} element removed from the {@code @Inject} on its method
     * {@code handler} (visible or invisible annotations): Mixin's {@code InjectionInfo} then
     * refuses it ("missing 'method' or 'target'") when the pre-inject pass prepares it.
     */
    static byte[] dropInjectTarget(byte[] cls, String handler) {
        var cf = java.lang.classfile.ClassFile.of();
        String inject = "Lorg/spongepowered/asm/mixin/injection/Inject;";
        boolean[] done = {false};
        java.util.function.Function<List<java.lang.classfile.Annotation>, List<java.lang.classfile.Annotation>> strip = list -> list.stream()
                .map(a -> {
                    if (!a.className().equalsString(inject)) return a;
                    done[0] = true;
                    return java.lang.classfile.Annotation.of(a.classSymbol(),
                            a.elements().stream().filter(e -> !e.name().equalsString("method")).toList());
                }).toList();
        byte[] out = cf.transformClass(cf.parse(cls), (b, e) -> {
            if (e instanceof java.lang.classfile.MethodModel m && m.methodName().equalsString(handler)) {
                b.transformMethod(m, (mb, me) -> {
                    if (me instanceof java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute v) {
                        mb.with(java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute.of(strip.apply(v.annotations())));
                    } else if (me instanceof java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute v) {
                        mb.with(java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute.of(strip.apply(v.annotations())));
                    } else {
                        mb.with(me);
                    }
                });
            } else {
                b.with(e);
            }
        });
        if (!done[0]) throw new IllegalStateException("no @Inject on " + handler);
        return out;
    }

    static String sha256(byte[] bytes) throws java.security.NoSuchAlgorithmException {
        return java.util.HexFormat.of().formatHex(java.security.MessageDigest.getInstance("SHA-256").digest(bytes));
    }

    static Set<String> csv(String s) {
        Set<String> out = new HashSet<>();
        for (String x : s.split(",")) if (!x.isBlank()) out.add(x.strip());
        return out;
    }

    static List<String[]> rows(Path file) throws IOException {
        List<String[]> out = new ArrayList<>();
        for (String l : Files.readAllLines(file)) if (!l.isBlank() && !l.startsWith("#")) out.add(l.split("\t"));
        return out;
    }

    /**
     * Hands every class and text resource of the jar read from {@code in} to {@code out}, recursing
     * into every nested {@code .jar} entry. Text resources are the files a class name can be
     * written in for something to load it (fabric.mod.json, Mixin configs, services, configs):
     * everything but images, sounds, models' binary data and other binary formats.
     */
    static void packFiles(String where, InputStream in, java.util.function.Consumer<Island.PackFile> out) throws IOException {
        decaf.rt.island.PackFiles.read(where, in, true, out);
    }

    /** {@code outer.jar}, or {@code outer.jar!inner.jar[!deeper.jar...]} (each under META-INF/jars/), extracted once. */
    static Path jar(String ref) throws IOException {
        int bang = ref.lastIndexOf('!');
        if (bang < 0) return pack.resolve(ref);
        String inner = ref.substring(bang + 1);
        Path out = nested.resolve(ref.substring(0, bang).replace('!', '_').replace('/', '_') + "__" + inner);
        if (!Files.exists(out)) {
            try (ZipFile z = new ZipFile(jar(ref.substring(0, bang)).toFile())) {
                ZipEntry e = z.getEntry("META-INF/jars/" + inner);
                if (e == null) throw new IOException(ref + " not found");
                try (InputStream in = z.getInputStream(e)) {
                    Files.copy(in, out);
                }
            }
        }
        return out;
    }

    static byte[] read(String ref, String entry) throws IOException {
        try (ZipFile z = new ZipFile(jar(ref).toFile())) {
            ZipEntry e = z.getEntry(entry);
            if (e == null) throw new IOException(entry + " not in " + ref);
            try (InputStream in = z.getInputStream(e)) {
                return in.readAllBytes();
            }
        }
    }

    /** The config document with "mixins" = the kept names in the original order, no client/server lists, no plugin. */
    static byte[] filtered(byte[] orig, List<String> keep) {
        var o = com.google.gson.JsonParser.parseString(new String(orig, StandardCharsets.UTF_8)).getAsJsonObject();
        o.remove("plugin");
        o.remove("client");
        Set<String> want = new HashSet<>(keep);
        var a = new com.google.gson.JsonArray();
        for (String sec : new String[] {"mixins", "server"}) {
            if (!o.has(sec)) continue;
            for (var e : o.getAsJsonArray(sec)) if (want.remove(e.getAsString())) a.add(e.getAsString());
        }
        if (!want.isEmpty()) throw new IllegalArgumentException("selected mixins not in config: " + want);
        o.remove("server");
        o.add("mixins", a);
        return o.toString().getBytes(StandardCharsets.UTF_8);
    }

    /** The harness's mod loader: the mods' jars, the filtered config documents, ownership answers. */
    static final class ModLoader extends URLClassLoader implements Weaving.Owners {
        /** Resources served from a file in place of the jars': the filtered config documents, a control's patched class. */
        private final Map<String, Path> overrides;

        ModLoader(List<Path> jars, Map<String, Path> overrides, ClassLoader parent) throws IOException {
            super("island-harness-mods", urls(jars), parent);
            this.overrides = overrides;
        }

        static URL[] urls(List<Path> jars) throws IOException {
            URL[] out = new URL[jars.size()];
            for (int i = 0; i < out.length; i++) out[i] = jars.get(i).toUri().toURL();
            return out;
        }

        @Override
        public URL getResource(String name) {
            Path file = overrides.get(name);
            if (file != null) {
                try {
                    return file.toUri().toURL();
                } catch (IOException e) {
                    return null;
                }
            }
            return super.getResource(name);
        }

        byte[] bytes(String path) throws IOException {
            Path file = overrides.get(path);
            if (file != null) return Files.readAllBytes(file);
            URL url = findResource(path);
            if (url == null) return null;
            var c = url.openConnection();
            c.setUseCaches(false);
            try (InputStream in = c.getInputStream()) {
                return in.readAllBytes();
            }
        }

        @Override
        public int owner(String binaryName) {
            String path = binaryName.replace('.', '/') + ".class";
            if (findResource(path) != null) return Weaving.MOD;
            return getParent().getResource(path) != null ? Weaving.PARENT : Weaving.ABSENT;
        }

        @Override
        public boolean isLoaded(String binaryName) {
            return findLoadedClass(binaryName) != null;
        }
    }

    /** Defines the oracle's own classes child-first; everything else from the island loader. */
    static final class OracleLoader extends ClassLoader {
        private final Path dir;

        OracleLoader(Path dir, ClassLoader island) {
            super("island-oracle", island);
            this.dir = dir;
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            synchronized (getClassLoadingLock(name)) {
                Class<?> c = findLoadedClass(name);
                if (c == null && name.startsWith("islandoracle.")) {
                    try {
                        byte[] b = Files.readAllBytes(dir.resolve(name.replace('.', '/') + ".class"));
                        c = defineClass(name, b, 0, b.length);
                    } catch (IOException e) {
                        throw new ClassNotFoundException(name, e);
                    }
                }
                if (c == null) c = getParent().loadClass(name);
                if (resolve) resolveClass(c);
                return c;
            }
        }
    }
}
