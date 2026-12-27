package decaf.rt.fabric;

import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Properties;
import java.util.Set;
import java.util.TreeSet;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * The real Fabric Loader 0.20.1's mod selection, run over exactly one launch's jars
 * (docs/hotspot/fabric.md, "The real resolver"). Decaf does not model Fabric's resolver: this
 * class runs Fabric's own discovery ({@code ClasspathModCandidateFinder}, which adds the loader's
 * own jar and its nested MixinExtras, then the launch's jars) and {@code ModResolver.resolve}, and
 * Decaf launches exactly the set it selects, or refuses with Fabric's own message.
 *
 * <p><b>Isolation.</b> The loader jar and ASM (SHA-256 pinned by the Rust caller) are opened in their own
 * {@link URLClassLoader} whose parent is the platform class loader. Decaf's generated shims of
 * {@code net.fabricmc.*} are on the application class path and the mods' class loader; neither is
 * visible from here, and nothing here is visible to them: this class names no Fabric type (every
 * call is reflection on the isolated loader's classes), keeps no reference after it returns, and
 * closes the loader. No mod class loader exists yet when it runs. The thread's context class
 * loader is the isolated one only for the call, and the system properties are put back as they
 * were (none are expected to change; {@code properties} is the record of that).
 *
 * <p><b>Builtins.</b> As on the real 26.3 server: {@code minecraft 26.3} from the game provider,
 * {@code java} (this JVM's version) added by the discoverer, and {@code fabricloader 0.20.1} with
 * its nested {@code mixinextras 0.5.5} from the loader jar itself.
 *
 * <p><b>Answer.</b> One line per fact, ended by {@code \n}, its fields tab separated and each
 * escaped ({@link #escape}: backslash, tab, line feed and carriage return), so a version, path or
 * jar entry name holding any of them still reads back whole. The first line is {@code ok},
 * {@code error}, {@code decaf} or {@code fail}. After {@code error} the rest of the text is
 * Fabric's own refusal ({@code ModResolutionException} or {@code FormattedException}, with its
 * causes); after {@code decaf}, why Decaf cannot run the set Fabric selected; after
 * {@code fail}, an exception that is not Fabric's refusal (Decaf's proxies, I/O, memory). After
 * {@code ok}:
 * <ul>
 * <li>{@code server-arguments 0 0}: the provider's raw and sanitized server argument
 *     arrays are both empty. Omission means unknown. No argument contents cross this boundary.
 * <li>{@code builtin ID VERSION}: a selected mod Decaf's host supplies: {@code minecraft},
 *     {@code java}, {@code fabricloader}, and a mod whose selected parents include
 *     {@code fabricloader} (its nested MixinExtras);
 * <li>{@code builtin-file ID FILE}: after the {@code builtin} line of that nested mod, the copy
 *     Fabric's own {@code ModCandidateImpl.copyToDir} extracts under {@code out} (wave-1220 P2:
 *     its container's root, as for any nested jar);
 * <li>{@code dependency ID KIND TARGET RANGES}: one dependency of the builtin {@code ID} as
 *     Fabric's selected candidate has it ({@code KIND} its key, {@code RANGES} its version
 *     predicates joined by {@code " || "}), so the caller can check the builtins are the real
 *     server's;
 * <li>{@code children ID [CHILD ...]}: the candidate's {@code ModContainerImpl.childModIds}
 *     in encounter order, before lookup in the selected loader's mod map;
 * <li>{@code parent ID [PARENT]}: the candidate's {@code ModContainerImpl.parentModId}, with no
 *     {@code PARENT} where that field is null (a mod nested in none);
 * <li>{@code root INDEX ID VERSION}: a selected launch jar, by its index in {@code jars};
 * <li>{@code nested FILE ID VERSION ORIGIN PARENTS ENTRY CERTAIN}: a selected nested jar, extracted by
 *     Fabric's own {@code ModCandidateImpl.copyToDir} to {@code FILE} under {@code out}.
 *     {@code ORIGIN} is the chain of jar entries it came from through its first selected parent
 *     (by id), {@code PARENTS} the ids of its selected parents, comma separated and sorted, and
 *     {@code ENTRY} its {@code ModCandidateImpl.getLocalPath()}, the jar entry its parents nest
 *     it under. {@code ModResolver.resolve} has already taken every candidate it left out of
 *     its children's {@code getParentMods()} (bytecode offsets 1006-1143), so these parents are
 *     the ones a {@code ModContainerImpl}'s {@code NESTED} origin is built from. {@code CERTAIN}
 *     is {@code entry} when {@code ENTRY} cannot depend on discovery's thread race and
 *     {@code raced} otherwise ({@link #entryCertain}).
 * </ul>
 *
 * <p><b>System properties.</b> Every {@code fabric.*} property is cleared for the call and put
 * back after it: the loader reads several ({@code fabric.debug.disableModIds},
 * {@code fabric.debug.replaceVersion}, ...), and the server Decaf answers for sets none.
 */
public final class RealResolver {
    private RealResolver() {}

    /**
     * Run the real loader's selection. {@code classPath} is the pinned
     * {@code fabric-loader-0.20.1.jar} first, then the ASM 9.10.1 jars its constructor links
     * ({@code File.pathSeparator}-separated); {@code jars} the launch's root jars (absolute paths);
     * {@code side} {@code CLIENT} or {@code SERVER}; {@code out} an empty private directory for
     * the extracted nested jars and the loader's launch directory.
     */
    public static String resolve(String classPath, String[] jars, String side, String out) throws Exception {
        String[] entries = classPath.split(java.io.File.pathSeparator);
        Path loaderJar = Path.of(entries[0]).toAbsolutePath().normalize();
        URL[] urls = new URL[entries.length];
        for (int i = 0; i < entries.length; i++) urls[i] = Path.of(entries[i]).toAbsolutePath().toUri().toURL();
        Path outDir = Path.of(out).toAbsolutePath().normalize();
        Properties before = (Properties) System.getProperties().clone();
        // The loader reads `fabric.*` system properties (`fabric.debug.disableModIds`,
        // `fabric.debug.replaceVersion`, `fabric.debug.discoveryTimeout`, ...), and the JVM's
        // options can set them (`DECAF_JVM_OPTS`, `JAVA_TOOL_OPTIONS`). The 26.3 server Decaf
        // answers for sets none, so none is seen here, in this JVM or in a resolver process
        // (review round 3, B2). `restore` puts them back.
        for (String key : before.stringPropertyNames()) {
            if (key.startsWith("fabric.")) System.clearProperty(key);
        }
        Thread thread = Thread.currentThread();
        ClassLoader context = thread.getContextClassLoader();
        try (URLClassLoader isolated = new URLClassLoader("decaf-fabric-resolver", urls,
                ClassLoader.getPlatformClassLoader())) {
            thread.setContextClassLoader(isolated);
            return run(isolated, loaderJar, jars, side, outDir);
        } finally {
            thread.setContextClassLoader(context);
            restore(before);
        }
    }

    /** Put back every system property as it was, and drop any the loader added. */
    private static void restore(Properties before) {
        Properties now = System.getProperties();
        for (String key : now.stringPropertyNames()) {
            if (!before.containsKey(key)) now.remove(key);
        }
        for (String key : before.stringPropertyNames()) {
            String value = before.getProperty(key);
            if (!Objects.equals(now.getProperty(key), value)) now.setProperty(key, value);
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static String run(ClassLoader cl, Path loaderJar, String[] jars, String sideName, Path out)
            throws Exception {
        // Silence the loader's log before any of its classes logs: its built-in handler prints
        // to stdout and writes a log file in the working directory.
        Class<?> logHandler = cl.loadClass("net.fabricmc.loader.impl.util.log.LogHandler");
        Object silent = Proxy.newProxyInstance(cl, new Class<?>[] {logHandler}, (proxy, method, args) ->
                switch (method.getName()) {
                    case "shouldLog" -> false;
                    case "log", "close" -> null;
                    default -> objectMethod(proxy, method, args);
                });
        cl.loadClass("net.fabricmc.loader.impl.util.log.Log").getMethod("init", logHandler).invoke(null, silent);

        Class<?> envType = cl.loadClass("net.fabricmc.api.EnvType");
        Object side = Enum.valueOf((Class) envType, sideName);
        Class<?> launcher = cl.loadClass("net.fabricmc.loader.impl.launch.FabricLauncher");
        Object launcherProxy = Proxy.newProxyInstance(cl, new Class<?>[] {launcher}, (proxy, method, args) ->
                switch (method.getName()) {
                    case "getEnvironmentType" -> side;
                    case "isDevelopment" -> false;
                    case "getClassPath" -> List.of();
                    default -> unexpected(proxy, method, args);
                });
        cl.loadClass("net.fabricmc.loader.impl.launch.FabricLauncherBase")
                .getMethod("setLauncher", launcher).invoke(null, launcherProxy);
        Object loader = cl.loadClass("net.fabricmc.loader.impl.FabricLoaderImpl").getField("INSTANCE").get(null);

        // The game provider answers the builtin `minecraft 26.3`, as the real server's
        // `MinecraftGameProvider.getBuiltinMods` builds it (javap, 0.20.1): named `Minecraft`
        // (`getGameName`), depending on `java >=N` where N is the game's class file version
        // minus 44. 26.3's classes are version 69 (`net/minecraft/server/Main.class`), so
        // `java >=25`.
        Class<?> builtinMod = cl.loadClass("net.fabricmc.loader.impl.game.GameProvider$BuiltinMod");
        Class<?> builderType = cl.loadClass("net.fabricmc.loader.impl.metadata.BuiltinModMetadata$Builder");
        Class<?> dependencyApi = cl.loadClass("net.fabricmc.loader.api.metadata.ModDependency");
        Class<?> kindType = cl.loadClass("net.fabricmc.loader.api.metadata.ModDependency$Kind");
        Object javaDependency = cl.loadClass("net.fabricmc.loader.impl.metadata.ModDependencyImpl")
                .getConstructor(kindType, String.class, List.class)
                .newInstance(Enum.valueOf((Class) kindType, "DEPENDS"), "java", List.of(">=25"));
        Object minecraftBuilder = builderType.getConstructor(String.class, String.class).newInstance("minecraft", "26.3");
        builderType.getMethod("setName", String.class).invoke(minecraftBuilder, "Minecraft");
        builderType.getMethod("addDependency", dependencyApi).invoke(minecraftBuilder, javaDependency);
        Object minecraftMeta = builderType.getMethod("build").invoke(minecraftBuilder);
        Object minecraft = builtinMod
                .getConstructor(List.class, cl.loadClass("net.fabricmc.loader.api.metadata.ModMetadata"))
                .newInstance(List.of(), minecraftMeta);
        Class<?> providerType = cl.loadClass("net.fabricmc.loader.impl.game.GameProvider");
        Object arguments = cl.loadClass("net.fabricmc.loader.impl.util.Arguments").getConstructor().newInstance();
        Object provider = Proxy.newProxyInstance(cl, new Class<?>[] {providerType}, (proxy, method, args) ->
                switch (method.getName()) {
                    case "getLaunchDirectory" -> out;
                    case "getRawGameVersion", "getNormalizedGameVersion" -> "26.3";
                    case "getArguments" -> arguments;
                    case "isDevelopmentEnvironment" -> false;
                    case "getBuiltinMods" -> List.of(minecraft);
                    default -> unexpected(proxy, method, args);
                });
        loader.getClass().getMethod("setGameProvider", providerType).invoke(loader, provider);

        Class<?> vo = cl.loadClass("net.fabricmc.loader.impl.metadata.VersionOverrides");
        Class<?> dov = cl.loadClass("net.fabricmc.loader.impl.metadata.DependencyOverrides");
        Object versionOverrides = vo.getConstructor().newInstance();
        // No `config/fabric_loader_dependencies.json`: Decaf's launch has no config directory.
        Object dependencyOverrides = dov.getConstructor(Path.class).newInstance(out.resolve("no-config"));
        Class<?> discovererType = cl.loadClass("net.fabricmc.loader.impl.discovery.ModDiscoverer");
        Object discoverer = discovererType.getConstructor(vo, dov).newInstance(versionOverrides, dependencyOverrides);
        Class<?> finderType = cl.loadClass("net.fabricmc.loader.impl.discovery.ModCandidateFinder");
        Method add = discovererType.getMethod("addCandidateFinder", finderType);
        // Production's first finder: in a non-development launch it adds the loader's own jar.
        add.invoke(discoverer, cl.loadClass("net.fabricmc.loader.impl.discovery.ClasspathModCandidateFinder")
                .getConstructor().newInstance());
        // Then exactly the launch's jars, where production scans the mods folder.
        Class<?> consumerType = cl.loadClass("net.fabricmc.loader.impl.discovery.ModCandidateFinder$ModCandidateConsumer");
        Method accept = consumerType.getMethod("accept", List.class, boolean.class);
        List<Path> roots = new ArrayList<>();
        for (String jar : jars) roots.add(Path.of(jar).toAbsolutePath().normalize());
        add.invoke(discoverer, Proxy.newProxyInstance(cl, new Class<?>[] {finderType}, (proxy, method, args) -> {
            if (!method.getName().equals("findCandidates")) return objectMethod(proxy, method, args);
            for (Path root : roots) accept.invoke(args[0], List.of(root), false);
            return null;
        }));

        Map<String, Set<Object>> disabled = new HashMap<>();
        Class<?> candidate = cl.loadClass("net.fabricmc.loader.impl.discovery.ModCandidateImpl");
        List<?> selected;
        Map<Object, List<Object>> discoveredParents;
        try {
            List<?> candidates = (List<?>) discovererType.getMethod("discoverMods", loader.getClass(), Map.class)
                    .invoke(discoverer, loader, disabled);
            discoveredParents = discoveredParents(candidates, candidate);
            selected = (List<?>) cl.loadClass("net.fabricmc.loader.impl.discovery.ModResolver")
                    .getMethod("resolve", Collection.class, envType, Map.class).invoke(null, candidates, side, disabled);
        } catch (InvocationTargetException e) {
            // Fabric's own refusal is a `ModResolutionException` (or a `FormattedException`);
            // anything else (Decaf's proxies, I/O, memory) is not Fabric's answer about the set.
            Throwable cause = e.getCause();
            if (cl.loadClass("net.fabricmc.loader.impl.discovery.ModResolutionException").isInstance(cause)
                    || cl.loadClass("net.fabricmc.loader.impl.FormattedException").isInstance(cause)) {
                return refusal(cause);
            }
            return failure(cause);
        }

        Method getId = candidate.getMethod("getId");
        Method getVersion = candidate.getMethod("getVersion");
        Method friendly = cl.loadClass("net.fabricmc.loader.api.Version").getMethod("getFriendlyString");
        Method isBuiltin = candidate.getMethod("isBuiltin");
        Method isRoot = candidate.getMethod("isRoot");
        Method originPaths = candidate.getMethod("getOriginPaths");
        Method localPath = candidate.getMethod("getLocalPath");
        Method parentMods = candidate.getMethod("getParentMods");
        Method nestedMods = candidate.getMethod("getNestedMods");
        Method copyToDir = candidate.getMethod("copyToDir", Path.class, boolean.class);
        Method getDependencies = candidate.getMethod("getDependencies");
        Method dependencyKind = dependencyApi.getMethod("getKind");
        Method dependencyId = dependencyApi.getMethod("getModId");
        Method requirements = dependencyApi.getMethod("getVersionRequirements");
        Method kindKey = cl.loadClass("net.fabricmc.loader.api.metadata.ModDependency$Kind").getMethod("getKey");

        Map<Object, Boolean> chosen = new IdentityHashMap<>();
        for (Object c : selected) chosen.put(c, true);
        Object fabricLoader = null;
        for (Object c : selected) {
            List<Path> origin = (List<Path>) originPaths.invoke(c);
            if ("fabricloader".equals(getId.invoke(c)) && origin.size() == 1
                    && origin.get(0).toAbsolutePath().normalize().equals(loaderJar)) {
                fabricLoader = c;
            }
        }
        if (fabricLoader == null) {
            // A mod whose id or `provides` is `fabricloader` with a higher version wins over the
            // loader's own jar in Fabric's selection; Decaf runs only the pinned loader.
            return "decaf\nFabric selected another fabricloader than the pinned " + loaderJar.getFileName()
                    + "; Decaf runs only that loader";
        }

        Map<Path, Integer> rootIndex = new HashMap<>(roots.size() * 2);
        for (int i = 0; i < roots.size(); i++) rootIndex.putIfAbsent(roots.get(i), i);
        EntryCertainChecker certainChecker = new EntryCertainChecker(candidate, cl, out.resolve("parents"));
        StringBuilder answer = new StringBuilder("ok\n");
        if ("SERVER".equals(sideName) && emptyServerArguments(cl, arguments, envType, side)) {
            line(answer, "server-arguments", "0", "0");
        }
        int extracted = 0;
        for (Object c : selected) {
            String id = (String) getId.invoke(c);
            String version = (String) friendly.invoke(getVersion.invoke(c));
            // ModContainerImpl.<init>, 0.20.1, offsets 104-177. The first parent is
            // selected by object identity from this resolver's own candidate set, before
            // the separate origin report sorts its copy of the parents. Do not invert
            // the sorted origin rows, filter by candidate identity, or deduplicate ids.
            List<String> children = new ArrayList<>();
            children.add("children");
            children.add(id);
            for (Object child : (Collection<?>) nestedMods.invoke(c)) {
                Collection<?> owners = (Collection<?>) parentMods.invoke(child);
                if (owners.size() <= 1 || owners.iterator().next() == c) {
                    children.add((String) getId.invoke(child));
                }
            }
            line(answer, children.toArray(String[]::new));
            // ModContainerImpl.<init>, 0.20.1, offsets 25-62: `parentModId` is the id of the
            // first of `getParentMods()` in discovery order, null when there is none. Read here,
            // before `selectedParents` sorts its copy.
            Collection<?> containing = (Collection<?>) parentMods.invoke(c);
            if (containing.isEmpty()) {
                line(answer, "parent", id);
            } else {
                line(answer, "parent", id, (String) getId.invoke(containing.iterator().next()));
            }
            List<Object> parents = selectedParents(c, parentMods, getId, chosen);
            if ((Boolean) isBuiltin.invoke(c) || c == fabricLoader || parents.contains(fabricLoader)) {
                line(answer, "builtin", id, version);
                // wave-1220 P2: the loader's own nested jar (MixinExtras) is extracted like any
                // other: `FabricLoaderImpl.setup` copies it into `processedMods` with
                // `copyToDir`, and its container's root is that copy. Same call, so the same
                // file name.
                if (c != fabricLoader && !(Boolean) isBuiltin.invoke(c)) {
                    Path dir = Files.createDirectories(out.resolve("builtin").resolve(Integer.toString(extracted++)));
                    Path file = (Path) copyToDir.invoke(c, dir, false);
                    line(answer, "builtin-file", id, file.toAbsolutePath().toString());
                }
                for (Object dependency : (Collection<?>) getDependencies.invoke(c)) {
                    List<String> ranges = new ArrayList<>();
                    for (Object range : (Collection<?>) requirements.invoke(dependency)) ranges.add(range.toString());
                    line(answer, "dependency", id, (String) kindKey.invoke(dependencyKind.invoke(dependency)),
                            (String) dependencyId.invoke(dependency), String.join(" || ", ranges));
                }
            } else if ((Boolean) isRoot.invoke(c)) {
                List<Path> origin = (List<Path>) originPaths.invoke(c);
                int index = origin.size() == 1
                        ? rootIndex.getOrDefault(origin.get(0).toAbsolutePath().normalize(), -1)
                        : -1;
                if (index < 0) {
                    return "decaf\nDecaf cannot match Fabric's root mod " + id + " " + version + " at " + origin
                            + " to one launch jar";
                }
                line(answer, "root", Integer.toString(index), id, version);
            } else {
                // One directory per candidate: Fabric names the copy after the entry, and two
                // parents may nest different jars under the same name.
                Path dir = Files.createDirectories(out.resolve("nested").resolve(Integer.toString(extracted++)));
                String entry = (String) localPath.invoke(c);
                Path file = (Path) copyToDir.invoke(c, dir, false);
                List<String> ids = new ArrayList<>();
                for (Object parent : parents) ids.add((String) getId.invoke(parent));
                boolean certain = certainChecker.isCertain(c, entry, discoveredParents.get(c));
                line(answer, "nested", file.toAbsolutePath().toString(), id, version,
                        origin(c, roots, parentMods, getId, isRoot, originPaths, localPath, chosen),
                        String.join(",", ids), entry, certain ? "entry" : "raced");
            }
        }
        return answer.toString();
    }

    /**
     * The standalone CLI's full server launch uses this selection's game provider.
     * Verify both views of its actual Arguments in the isolated, pinned loader. There is
     * no game lookup: 0.20.1's locateGame consumes fabric.gameVersion and invokes
     * processArgumentMap, and ArgumentModCandidateFinder consumes fabric.addMods. Each
     * is a removal on a server. Never infer an empty raw array from a sanitized one.
     */
    private static boolean emptyServerArguments(ClassLoader cl, Object args, Class<?> envType, Object side) {
        try {
            Class<?> type = args.getClass();
            if (((String[]) type.getMethod("toArray").invoke(args)).length != 0) return false;
            Class<?> provider = cl.loadClass("net.fabricmc.loader.impl.game.minecraft.MinecraftGameProvider");
            Object game = provider.getConstructor().newInstance();
            var arguments = provider.getDeclaredField("arguments");
            if (!arguments.trySetAccessible()) return false;
            arguments.set(game, args);
            Method process = provider.getDeclaredMethod("processArgumentMap", type, envType);
            if (!process.trySetAccessible()) return false;
            process.invoke(null, args, side);
            Method get = provider.getMethod("getLaunchArguments", boolean.class);
            String[] raw = (String[]) get.invoke(game, false);
            String[] safe = (String[]) get.invoke(game, true);
            return raw != safe && raw.length == 0 && safe.length == 0;
        } catch (ReflectiveOperationException | LinkageError unavailable) {
            // The resolver can still select. The API query remains counted in that launch.
            return false;
        }
    }

    /** One answer line: the fields, each escaped ({@link #escape}), tab separated. */
    private static void line(StringBuilder answer, String... fields) {
        for (int i = 0; i < fields.length; i++) {
            if (i > 0) answer.append('\t');
            answer.append(escape(fields[i]));
        }
        answer.append('\n');
    }

    /**
     * A field as the answer carries it: a backslash, tab, line feed and carriage return become
     * {@code \\}, {@code \t}, {@code \n} and {@code \r}, so no version, path or jar entry name can
     * split a line or a field (review round 3, B4). The Rust reader undoes exactly these.
     */
    static String escape(String field) {
        StringBuilder out = new StringBuilder(field.length());
        for (int i = 0; i < field.length(); i++) {
            char c = field.charAt(i);
            switch (c) {
                case '\\' -> out.append("\\\\");
                case '\t' -> out.append("\\t");
                case '\n' -> out.append("\\n");
                case '\r' -> out.append("\\r");
                default -> out.append(c);
            }
        }
        return out.toString();
    }

    /** A sorted copy for the origin report. Fabric keeps parents in discovery order. */
    private static List<Object> selectedParents(Object c, Method parentMods, Method getId, Map<Object, Boolean> chosen)
            throws Exception {
        List<Object> parents = new ArrayList<>();
        for (Object parent : (Collection<?>) parentMods.invoke(c)) {
            if (chosen.containsKey(parent)) parents.add(parent);
        }
        parents.sort((a, b) -> {
            try {
                return ((String) getId.invoke(a)).compareTo((String) getId.invoke(b));
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException(e);
            }
        });
        return parents;
    }

    /**
     * Every discovered candidate's parents as discovery left them, before
     * {@code ModResolver.resolve} prunes the unselected ones (review round 4).
     */
    private static Map<Object, List<Object>> discoveredParents(List<?> candidates, Class<?> candidate)
            throws Exception {
        Method parentMods = candidate.getMethod("getParentMods");
        Method nestedMods = candidate.getMethod("getNestedMods");
        Map<Object, List<Object>> parents = new IdentityHashMap<>();
        ArrayDeque<Object> todo = new ArrayDeque<>(candidates);
        while (!todo.isEmpty()) {
            Object c = todo.pop();
            if (parents.containsKey(c)) continue;
            parents.put(c, new ArrayList<>((Collection<?>) parentMods.invoke(c)));
            todo.addAll((Collection<?>) nestedMods.invoke(c));
        }
        return parents;
    }

    /**
     * Checks whether each nested candidate's {@code getLocalPath()} is the same in every run,
     * caching the per-parent zip scan of declared nested jars so a parent with K nested jars
     * (such as Fabric API's 45+ modules) is opened once instead of K times.
     *
     * <p>Discovery scans parents on a {@code ForkJoinPool} and keeps one candidate per nested
     * jar's bytes ({@code ModDiscoverer$ModScanTask.computeNestedMods}: {@code nestedCache}, keyed
     * by {@code ModCandidateImpl.hash}, the entry's CRC-32 and size), so its local path is the
     * entry name of whichever parent scanned it first. {@code ModResolver.resolve} later prunes
     * losing parents but never changes that path. It is certain only when every parent discovery
     * gave it (env-disabled roots scan no nested jars, so they are none) declares exactly one
     * entry with those bytes, under that very name. Anything this cannot read is not certain.
     */
    private static final class EntryCertainChecker {
        private final Path scratch;
        private final java.lang.reflect.Field hashField;
        private final Method entryHash;
        private final Method hasPath;
        private final Method getPaths;
        private final Method copyToDir;
        private final Method getMetadata;
        private final Method getJars;
        private final Method getFile;
        private final boolean available;
        private final Map<Object, Map<Long, Set<String>>> parentByHash = new IdentityHashMap<>();
        private int copies;

        EntryCertainChecker(Class<?> candidate, ClassLoader cl, Path scratch) {
            this.scratch = scratch;
            java.lang.reflect.Field hf = null;
            Method eh = null, hp = null, gp = null, ctd = null, gm = null, gj = null, gf = null;
            boolean ok = false;
            try {
                hf = candidate.getDeclaredField("hash");
                hf.setAccessible(true);
                eh = candidate.getDeclaredMethod("hash", ZipEntry.class);
                eh.setAccessible(true);
                hp = candidate.getMethod("hasPath");
                gp = candidate.getMethod("getPaths");
                ctd = candidate.getMethod("copyToDir", Path.class, boolean.class);
                gm = candidate.getMethod("getMetadata");
                gj = cl.loadClass("net.fabricmc.loader.impl.metadata.LoaderModMetadata").getMethod("getJars");
                gf = cl.loadClass("net.fabricmc.loader.impl.metadata.NestedJarEntry").getMethod("getFile");
                ok = true;
            } catch (Throwable ignored) {
                // Fail closed: any reflective failure treats every nested entry as uncertain.
            }
            this.hashField = hf;
            this.entryHash = eh;
            this.hasPath = hp;
            this.getPaths = gp;
            this.copyToDir = ctd;
            this.getMetadata = gm;
            this.getJars = gj;
            this.getFile = gf;
            this.available = ok;
        }

        boolean isCertain(Object c, String entry, List<Object> parents) {
            if (!available || parents == null || parents.isEmpty()) return false;
            try {
                long hash = hashField.getLong(c);
                for (Object parent : parents) {
                    Map<Long, Set<String>> byHash = scanParent(parent);
                    Set<String> names = byHash.get(hash);
                    if (names == null || names.size() != 1 || !names.contains(entry)) return false;
                }
                return true;
            } catch (Throwable unreadable) {
                return false;
            }
        }

        private Map<Long, Set<String>> scanParent(Object parent) {
            Map<Long, Set<String>> cached = parentByHash.get(parent);
            if (cached != null) return cached;
            Map<Long, Set<String>> result = Map.of();
            try {
                Path jar;
                List<?> paths = (Boolean) hasPath.invoke(parent) ? (List<?>) getPaths.invoke(parent) : null;
                if (paths != null) {
                    if (paths.size() != 1) {
                        parentByHash.put(parent, result);
                        return result;
                    }
                    jar = (Path) paths.get(0);
                } else {
                    // A parent nested in another jar: Fabric's own copy of its bytes, one
                    // directory per parent (the copy is named after the parent's id).
                    Path dir = Files.createDirectories(scratch.resolve(Integer.toString(copies++)));
                    jar = (Path) copyToDir.invoke(parent, dir, false);
                }
                Set<String> declared = new TreeSet<>();
                for (Object nested : (Collection<?>) getJars.invoke(getMetadata.invoke(parent))) {
                    declared.add((String) getFile.invoke(nested));
                }
                Map<Long, Set<String>> byHash = new HashMap<>(declared.size() * 2);
                try (ZipFile zip = new ZipFile(jar.toFile())) {
                    for (String name : declared) {
                        ZipEntry e = zip.getEntry(name);
                        if (e != null) {
                            long h = (Long) entryHash.invoke(null, e);
                            byHash.computeIfAbsent(h, k -> new TreeSet<>()).add(name);
                        }
                    }
                }
                result = byHash;
            } catch (Throwable unreadable) {
                result = Map.of();
            }
            parentByHash.put(parent, result);
            return result;
        }
    }

    /** Where a nested jar came from: its first selected parent's origin, then its own entry. */
    @SuppressWarnings("unchecked")
    private static String origin(Object c, List<Path> roots, Method parentMods, Method getId, Method isRoot,
            Method originPaths, Method localPath, Map<Object, Boolean> chosen) throws Exception {
        if ((Boolean) isRoot.invoke(c)) {
            List<Path> origin = (List<Path>) originPaths.invoke(c);
            return origin.isEmpty() ? "?" : origin.get(0).toString();
        }
        List<Object> parents = selectedParents(c, parentMods, getId, chosen);
        String parent = parents.isEmpty() ? "?"
                : origin(parents.get(0), roots, parentMods, getId, isRoot, originPaths, localPath, chosen);
        return parent + "!/" + localPath.invoke(c);
    }

    /** Fabric's refusal, as its {@code ModResolutionException} reads, with every cause. */
    private static String refusal(Throwable error) {
        return chain("error\n", error);
    }

    /** The resolver failing for a reason that is not Fabric's refusal of the set. */
    private static String failure(Throwable error) {
        return chain("fail\n", error);
    }

    private static String chain(String status, Throwable error) {
        StringBuilder text = new StringBuilder(status);
        for (Throwable t = error; t != null; t = t.getCause()) {
            String message = t.getMessage();
            if (t != error) text.append('\n');
            text.append(t == error && t.getClass().getSimpleName().equals("ModResolutionException")
                    ? "" : t.getClass().getName() + ": ").append(message == null ? "" : message.strip());
            if (t.getCause() == t) break;
        }
        return text.toString();
    }

    private static Object objectMethod(Object proxy, Method method, Object[] args) {
        return switch (method.getName()) {
            case "hashCode" -> System.identityHashCode(proxy);
            case "equals" -> proxy == args[0];
            case "toString" -> "decaf-fabric-resolver-proxy";
            default -> throw new UnsupportedOperationException(method.toString());
        };
    }

    /** A call the real discovery and resolution never make; failing beats a made-up answer. */
    private static Object unexpected(Object proxy, Method method, Object[] args) {
        if (method.getDeclaringClass() == Object.class) return objectMethod(proxy, method, args);
        throw new UnsupportedOperationException("Decaf's Fabric resolver does not answer " + method);
    }

    /**
     * The same selection in its own process, for launches with no JVM yet (unit tests,
     * {@code DECAF_RESOLVE_ONLY}): {@code CLASSPATH SIDE OUT JAR...}. Prints {@link #resolve}'s answer.
     */
    public static void main(String[] args) throws Exception {
        String[] jars = java.util.Arrays.copyOfRange(args, 3, args.length);
        System.out.print(resolve(args[0], jars, args[1], args[2]));
        System.out.flush();
    }
}
