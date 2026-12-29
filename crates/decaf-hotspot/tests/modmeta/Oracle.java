import java.io.ByteArrayInputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;

/**
 * The real Fabric Loader 0.20.1 answers for the members Decaf's HotSpot host answers exactly
 * (docs/hotspot/fabric.md, "ModContainer metadata"). Run with only fabric-loader-0.20.1.jar on
 * the class path, under `unshare -rn`. The mod-side probe (`tests/fabric_modmeta.rs`) renders the same
 * lines on HotSpot through the public API, so the two outputs compare line for line after
 * {@link Lines#normalize} masks identity hashes.
 *
 * Arguments, one case per group:
 *   plain  NAME  JSON-FILE  JAR-PATH
 *   nested NAME  JSON-FILE  PARENT-JSON-FILE  ENTRY
 *
 * A plain case builds the candidate Fabric's discovery builds for a jar in the mods folder
 * (`createPlain` over the jar's real path, `LoaderUtil.normalizeExistingPath`); a nested case
 * builds a Jar-in-Jar candidate (`createNested` with the zip entry name, one parent added).
 *
 * Two other modes, each taking the whole argument list:
 *   shape   CLASS...  one line per class, as tests/modmeta/shapes.txt pins it: modifiers,
 *                     superclass, interfaces, and the class declaring equals, hashCode and
 *                     toString. Classes are loaded without initialization, so the same mode
 *                     reads the production shim jar.
 *   version TEXT...   one line per text: the class and `toString` Fabric's version parser
 *                     (`VersionParser.parse(text, false)`, as V1ModMetadataParser calls it) makes
 *                     of it, or `throws`.
 */
public final class Oracle {
    public static void main(String[] args) throws Throwable {
        if (args.length > 0 && args[0].equals("shape")) {
            for (int i = 1; i < args.length; i++) {
                Class<?> c = Class.forName(args[i], false, Oracle.class.getClassLoader());
                StringBuilder interfaces = new StringBuilder();
                for (Class<?> each : c.getInterfaces()) {
                    interfaces.append(interfaces.length() == 0 ? "" : ",").append(each.getName());
                }
                System.out.println(c.getName() + " [" + java.lang.reflect.Modifier.toString(c.getModifiers())
                        + "] extends " + c.getSuperclass().getName() + " implements [" + interfaces + "]"
                        + " equals@" + c.getMethod("equals", Object.class).getDeclaringClass().getName()
                        + " hashCode@" + c.getMethod("hashCode").getDeclaringClass().getName()
                        + " toString@" + c.getMethod("toString").getDeclaringClass().getName());
            }
            return;
        }
        if (args.length > 0 && args[0].equals("version")) {
            Method parseVersion = Class.forName("net.fabricmc.loader.impl.util.version.VersionParser")
                    .getMethod("parse", String.class, boolean.class);
            for (int i = 1; i < args.length; i++) {
                String line;
                try {
                    net.fabricmc.loader.api.Version v =
                            (net.fabricmc.loader.api.Version) parseVersion.invoke(null, args[i], false);
                    line = v.getClass().getSimpleName() + " " + v; // what ModContainerImpl.toString formats
                } catch (java.lang.reflect.InvocationTargetException e) {
                    line = "throws";
                }
                System.out.println("[" + args[i] + "] " + line);
            }
            return;
        }
        Class<?> parser = Class.forName("net.fabricmc.loader.impl.metadata.ModMetadataParser");
        Class<?> vo = Class.forName("net.fabricmc.loader.impl.metadata.VersionOverrides");
        Class<?> dov = Class.forName("net.fabricmc.loader.impl.metadata.DependencyOverrides");
        Class<?> lmm = Class.forName("net.fabricmc.loader.impl.metadata.LoaderModMetadata");
        Class<?> cand = Class.forName("net.fabricmc.loader.impl.discovery.ModCandidateImpl");
        Class<?> containerClass = Class.forName("net.fabricmc.loader.impl.ModContainerImpl");
        Method parse = parser.getMethod("parseMetadata", java.io.InputStream.class, String.class,
                List.class, vo, dov, boolean.class);
        Object versionOverrides = vo.getConstructor().newInstance();
        Object depOverrides = dov.getConstructor(Path.class)
                .newInstance(Path.of("/nonexistent-decaf-oracle-config"));
        Method createPlain = cand.getDeclaredMethod("createPlain", List.class, lmm, boolean.class, Collection.class);
        Method createNested = cand.getDeclaredMethod("createNested", String.class, long.class, lmm, boolean.class, Collection.class);
        Method addParent = cand.getDeclaredMethod("addParent", cand);
        createPlain.setAccessible(true);
        createNested.setAccessible(true);
        addParent.setAccessible(true);
        Constructor<?> newContainer = containerClass.getConstructor(cand);
        int i = 0;
        while (i < args.length) {
            String kind = args[i++];
            String name = args[i++];
            Object meta = parse.invoke(null, new ByteArrayInputStream(Files.readAllBytes(Path.of(args[i++]))),
                    name, new ArrayList<String>(), versionOverrides, depOverrides, false);
            Object candidate;
            if (kind.equals("plain")) {
                Path jar = Path.of(args[i++]).toRealPath();
                // ModDiscoverer copies the finder's paths to an ArrayList before ModScanTask
                // creates a candidate. ModOriginImpl exposes that very list to the mod.
                List<Path> paths = new ArrayList<>(1);
                paths.add(jar);
                candidate = createPlain.invoke(null, paths, meta, false, List.of());
            } else {
                Object parentMeta = parse.invoke(null, new ByteArrayInputStream(Files.readAllBytes(Path.of(args[i++]))),
                        name + "-parent", new ArrayList<String>(), versionOverrides, depOverrides, false);
                Object parent = createPlain.invoke(null, List.of(Path.of("/").toRealPath()), parentMeta, false, List.of());
                candidate = createNested.invoke(null, args[i++], 0L, meta, false, List.of());
                addParent.invoke(candidate, parent);
                // The loader sets an extracted copy's path before it builds the container; a
                // NESTED origin never reads it.
                cand.getMethod("setPaths", List.class).invoke(candidate, List.of(Path.of("/").toRealPath()));
            }
            net.fabricmc.loader.api.ModContainer container =
                    (net.fabricmc.loader.api.ModContainer) newContainer.newInstance(candidate);
            System.out.print(Lines.render(name, container, true));
        }
    }
}
