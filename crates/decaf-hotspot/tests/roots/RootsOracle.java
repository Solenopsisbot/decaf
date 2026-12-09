import java.io.ByteArrayInputStream;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;

/**
 * realpack-r7: the real Fabric Loader 0.20.1's roots for jar mods, rendered by
 * {@link RootLines}. Run with only fabric-loader-0.20.1.jar on the class path, under
 * `unshare -rn`.
 *
 * <p>Arguments: pairs of {@code NAME JAR}. Each builds the container Fabric builds for a jar in
 * the mods folder: {@code createPlain} over the jar's real path, its metadata parsed from the
 * jar's own {@code fabric.mod.json}. A nested jar's container differs only in its origin: its
 * code source path is Fabric's extracted copy of the same bytes ({@code ModCandidateImpl.copyToDir},
 * {@code FabricLoaderImpl.setup}), and {@code ModContainerImpl.obtainRootPaths} reads nothing
 * else, so the test passes a file holding the nested jar's bytes.
 */
public final class RootsOracle {
    public static void main(String[] args) throws Throwable {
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
        for (int i = 0; i < args.length; i += 2) {
            Path jar = Path.of(args[i + 1]).toRealPath();
            byte[] json;
            try (var zip = new java.util.zip.ZipFile(jar.toFile())) {
                json = zip.getInputStream(zip.getEntry("fabric.mod.json")).readAllBytes();
            }
            Object meta = parse.invoke(null, new ByteArrayInputStream(json), args[i], new ArrayList<String>(),
                    versionOverrides, depOverrides, false);
            Object candidate = createPlain.invoke(null, List.of(jar), meta, false, List.of());
            var container = (net.fabricmc.loader.api.ModContainer) containerClass.getConstructor(cand).newInstance(candidate);
            System.out.print(RootLines.render(args[i], container));
        }
    }
}
