import java.io.ByteArrayInputStream;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * realpack-r7/r8: the real Fabric Loader 0.20.1's roots for a jar mod and its Jar-in-Jar mod,
 * rendered by {@link RootLines}, in the install Decaf presents. Run with only
 * fabric-loader-0.20.1.jar on the class path, under `unshare -rn`.
 *
 * <p>Arguments: {@code INSTALL ROOT_NAME ROOT_FILE NESTED_NAME NESTED_ENTRY}. {@code INSTALL}
 * stands for the file system root of that install: the test has written the root jar to
 * {@code INSTALL/staging/ROOT_FILE}. realpack-r12: the oracle asks the real loader for its mods
 * folder, with the game at {@code INSTALL/horizon/game} and no {@code fabric.modsFolder} property
 * ({@code FabricLoaderImpl.getModsDirectory0}, {@code gameDir.resolve("mods")}), and copies the
 * jar there, where Fabric's {@code ModDiscoverer} would find it. The oracle builds the container Fabric builds for it ({@code createPlain} over its real path,
 * metadata parsed from its own {@code fabric.mod.json}). For the jar nested at
 * {@code NESTED_ENTRY} it does what {@code ModDiscoverer}, {@code ModCandidateImpl.copyToDir}
 * and {@code FabricLoaderImpl.setup} do: hash the entry ({@code ModCandidateImpl.hash}), name
 * it ({@code createNested(...).getDefaultFileName()}), copy its bytes to
 * {@code INSTALL/horizon/game/.fabric/processedMods/<that name>} and build the container over
 * the copy. {@link RootLines#STRIP} is set to {@code INSTALL}, so every line prints what the
 * loader would print with the install at {@code /}.
 */
public final class RootsOracle {
    public static void main(String[] args) throws Throwable {
        Path install = Path.of(args[0]).toRealPath();
        RootLines.STRIP = install.toString();
        Class<?> parser = Class.forName("net.fabricmc.loader.impl.metadata.ModMetadataParser");
        Class<?> vo = Class.forName("net.fabricmc.loader.impl.metadata.VersionOverrides");
        Class<?> dov = Class.forName("net.fabricmc.loader.impl.metadata.DependencyOverrides");
        Class<?> lmm = Class.forName("net.fabricmc.loader.impl.metadata.LoaderModMetadata");
        Class<?> cand = Class.forName("net.fabricmc.loader.impl.discovery.ModCandidateImpl");
        Class<?> containerClass = Class.forName("net.fabricmc.loader.impl.ModContainerImpl");
        Method parse = parser.getMethod("parseMetadata", java.io.InputStream.class, String.class,
                List.class, vo, dov, boolean.class);
        Object versionOverrides = vo.getConstructor().newInstance();
        Object depOverrides = dov.getConstructor(Path.class).newInstance(Path.of("/nonexistent-decaf-oracle-config"));
        Method createPlain = cand.getDeclaredMethod("createPlain", List.class, lmm, boolean.class, Collection.class);
        createPlain.setAccessible(true);
        Method createNested = cand.getDeclaredMethod("createNested", String.class, long.class, lmm, boolean.class,
                Collection.class);
        createNested.setAccessible(true);
        Method hash = cand.getDeclaredMethod("hash", ZipEntry.class);
        hash.setAccessible(true);
        Method defaultName = cand.getDeclaredMethod("getDefaultFileName");
        defaultName.setAccessible(true);

        // realpack-r10/r12: the real loader's folders with the game at /horizon/game. The launcher
        // hands `setGameDir` the game provider's launch directory (`setGameProvider`); the mods
        // folder is `fabric.modsFolder` if set, else `gameDir.resolve("mods")`.
        Class<?> loaderClass = Class.forName("net.fabricmc.loader.impl.FabricLoaderImpl");
        Object realLoader = loaderClass.getField("INSTANCE").get(null);
        Method setGameDir = loaderClass.getDeclaredMethod("setGameDir", Path.class);
        setGameDir.setAccessible(true);
        setGameDir.invoke(realLoader, install.resolve("horizon/game"));
        System.clearProperty("fabric.modsFolder");
        Method modsDirectory = loaderClass.getDeclaredMethod("getModsDirectory0");
        modsDirectory.setAccessible(true);
        Path modsDir = (Path) modsDirectory.invoke(realLoader);
        Files.createDirectories(modsDir);
        Path jar = Files.copy(install.resolve("staging").resolve(args[2]), modsDir.resolve(args[2])).toRealPath();
        byte[] json;
        byte[] nested;
        long nestedHash;
        try (var zip = new ZipFile(jar.toFile())) {
            json = zip.getInputStream(zip.getEntry("fabric.mod.json")).readAllBytes();
            ZipEntry entry = zip.getEntry(args[4]);
            nested = zip.getInputStream(entry).readAllBytes();
            nestedHash = (long) hash.invoke(null, entry);
        }
        Object meta = parse.invoke(null, new ByteArrayInputStream(json), args[1], new ArrayList<String>(),
                versionOverrides, depOverrides, false);
        Object candidate = createPlain.invoke(null, List.of(jar), meta, false, List.of());
        var container = (net.fabricmc.loader.api.ModContainer) containerClass.getConstructor(cand).newInstance(candidate);
        if (!Path.of(container.getOrigin().toString()).getParent().equals(modsDir.toRealPath())) {
            throw new AssertionError("the root jar's origin is not in the mods folder: " + container.getOrigin());
        }
        if (args.length == 5) System.out.print(RootLines.render(args[1], container));

        byte[] nestedJson;
        try (var zip = new java.util.zip.ZipInputStream(new ByteArrayInputStream(nested))) {
            ZipEntry entry;
            while (!(entry = zip.getNextEntry()).getName().equals("fabric.mod.json")) { }
            nestedJson = zip.readAllBytes();
        }
        Object nestedMeta = parse.invoke(null, new ByteArrayInputStream(nestedJson), args[3],
                new ArrayList<String>(), versionOverrides, depOverrides, false);
        Object named = createNested.invoke(null, "/" + args[4], nestedHash, nestedMeta, false, List.of());
        Path processed = Files.createDirectories(install.resolve("horizon/game/.fabric/processedMods"));
        Path copy = Files.write(processed.resolve((String) defaultName.invoke(named)), nested);
        Object nestedCandidate = createPlain.invoke(null, List.of(copy.toRealPath()), nestedMeta, false, List.of());
        var nestedContainer = (net.fabricmc.loader.api.ModContainer) containerClass.getConstructor(cand)
                .newInstance(nestedCandidate);
        if (args.length == 5) System.out.print(RootLines.render(args[3], nestedContainer));

        if (args.length == 6) {
            // Ask the real Knot delegate to add each archive, in resolved id order.
            // No transformer or game provider is needed for these plain classes.
            Class<?> knot = Class.forName("net.fabricmc.loader.impl.launch.knot.KnotClassLoader");
            var ctor = knot.getDeclaredConstructors()[0];
            ctor.setAccessible(true);
            ClassLoader cl = (ClassLoader) ctor.newInstance(false, net.fabricmc.api.EnvType.SERVER, null);
            Method getDelegate = knot.getDeclaredMethod("getDelegate");
            getDelegate.setAccessible(true);
            Object delegate = getDelegate.invoke(cl);
            Class<?> api = Class.forName("net.fabricmc.loader.impl.launch.knot.KnotClassLoaderInterface");
            Method add = api.getDeclaredMethod("addCodeSource", Path.class);
            add.setAccessible(true);
            add.invoke(delegate, copy);
            add.invoke(delegate, jar);
            Class<?> routes = cl.loadClass(args[5]);
            if (routes.getClassLoader() != cl) throw new AssertionError("not defined by Knot");
            String urls = (String) routes.getMethod("render").invoke(null);
            System.out.println("KNOT " + urls.replace(install.toString(), ""));
        }
        var api = (net.fabricmc.loader.api.FabricLoader) realLoader;
        System.out.print(RootLines.folders(api.getGameDir(), api.getConfigDir(), modsDir));
    }
}
