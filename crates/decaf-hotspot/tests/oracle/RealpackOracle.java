import java.io.ByteArrayInputStream;
import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;

/**
 * Fabric Loader 0.20.1's own answers for the real-pack loader questions
 * (docs/hotspot/scale.md, "Real pack"; docs/hotspot/fabric.md). Two modes, both pure loader code
 * with no game classes (run under `unshare -rn` anyway):
 *
 * <ul>
 * <li>{@code resolve <mods-dir> [SERVER|CLIENT]}: the real discovery
 *     ({@code ClasspathModCandidateFinder}, which in production adds the loader's own jar, then
 *     {@code DirectoryModCandidateFinder}) and {@code ModResolver.resolve}, as
 *     {@code JijOracle} runs them. Prints one line per selected mod, {@code id version
 *     root|nested}, then one line per entrypoint the loader would register for {@code main}
 *     and the side's own key ({@code server} or {@code client}): {@code ep key id value}, in
 *     the order {@code EntrypointStorage} keeps them (selected-mod order, declaration order).
 *     A refused set prints {@code error} and the {@code ModResolutionException}'s lines.
 * <li>{@code json <file>...}: {@code ModMetadataParser.parseMetadata} on each file's bytes, as
 *     {@code ModDiscoverer} reads a jar's {@code fabric.mod.json}. Prints {@code ok <file> <id>
 *     <name>|<description>} with the strings escaped, or {@code error <file> <message>}.
 * </ul>
 *
 * Usage: java -cp fabric-loader-0.20.1.jar:ASM tests/oracle/RealpackOracle.java MODE ARGS...
 */
@SuppressWarnings({"unchecked", "rawtypes"})
public final class RealpackOracle {
    public static void main(String[] args) throws Throwable {
        switch (args[0]) {
            case "resolve" -> resolve(Path.of(args[1]).toAbsolutePath(), args.length > 2 ? args[2] : "SERVER");
            case "json" -> {
                for (int i = 1; i < args.length; i++) json(Path.of(args[i]));
            }
            default -> throw new IllegalArgumentException(args[0]);
        }
    }

    private static String escape(String s) {
        if (s == null) return "null";
        StringBuilder out = new StringBuilder();
        for (char c : s.toCharArray()) {
            if (c < 0x20 || c == '\\' || c > 0x7e) out.append(String.format("\\u%04x", (int) c));
            else out.append(c);
        }
        return out.toString();
    }

    private static void json(Path file) throws Throwable {
        Class<?> vo = Class.forName("net.fabricmc.loader.impl.metadata.VersionOverrides");
        Class<?> dov = Class.forName("net.fabricmc.loader.impl.metadata.DependencyOverrides");
        Object versionOverrides = vo.getConstructor().newInstance();
        Object dependencyOverrides = dov.getConstructor(Path.class).newInstance(file.resolveSibling("no-overrides"));
        Method parse = Class.forName("net.fabricmc.loader.impl.metadata.ModMetadataParser").getMethod("parseMetadata",
                java.io.InputStream.class, String.class, List.class, vo, dov, boolean.class);
        try {
            Object meta = parse.invoke(null, new ByteArrayInputStream(Files.readAllBytes(file)), file.toString(),
                    List.of(), versionOverrides, dependencyOverrides, false);
            var m = (net.fabricmc.loader.api.metadata.ModMetadata) meta;
            System.out.println("ok " + file.getFileName() + " " + escape(m.getId()) + " " + escape(m.getName()) + "|"
                    + escape(m.getDescription()));
        } catch (InvocationTargetException e) {
            Throwable t = e.getCause();
            while (t.getCause() != null && t.getMessage() == null) t = t.getCause();
            System.out.println("error " + file.getFileName() + " " + t.getClass().getSimpleName() + ": "
                    + String.valueOf(t.getMessage()).replace('\n', ' '));
        }
    }

    private static void resolve(Path mods, String env) throws Throwable {
        Class<?> envType = Class.forName("net.fabricmc.api.EnvType");
        Object side = Enum.valueOf((Class) envType, env);
        Class<?> launcher = Class.forName("net.fabricmc.loader.impl.launch.FabricLauncher");
        Object launcherProxy = Proxy.newProxyInstance(RealpackOracle.class.getClassLoader(), new Class<?>[] {launcher},
                (proxy, method, a) -> switch (method.getName()) {
                    case "getEnvironmentType" -> side;
                    case "isDevelopment" -> false;
                    case "getClassPath" -> List.of();
                    default -> method.getReturnType().isPrimitive() ? false : null;
                });
        Class.forName("net.fabricmc.loader.impl.launch.FabricLauncherBase")
                .getMethod("setLauncher", launcher).invoke(null, launcherProxy);
        Object loader = Class.forName("net.fabricmc.loader.impl.FabricLoaderImpl").getField("INSTANCE").get(null);
        Class<?> builtinMod = Class.forName("net.fabricmc.loader.impl.game.GameProvider$BuiltinMod");
        Constructor<?> builder = Class.forName("net.fabricmc.loader.impl.metadata.BuiltinModMetadata$Builder")
                .getConstructor(String.class, String.class);
        Object minecraftMeta = builder.getDeclaringClass().getMethod("build").invoke(builder.newInstance("minecraft", "26.3"));
        Object minecraft = builtinMod.getConstructor(List.class, Class.forName("net.fabricmc.loader.api.metadata.ModMetadata"))
                .newInstance(List.of(), minecraftMeta);
        Class<?> providerType = Class.forName("net.fabricmc.loader.impl.game.GameProvider");
        Object provider = Proxy.newProxyInstance(RealpackOracle.class.getClassLoader(), new Class<?>[] {providerType},
                (proxy, method, a) -> switch (method.getName()) {
                    case "getLaunchDirectory" -> mods.getParent();
                    case "getRawGameVersion", "getNormalizedGameVersion" -> "26.3";
                    case "getArguments" -> new net.fabricmc.loader.impl.util.Arguments();
                    case "isDevelopmentEnvironment" -> false;
                    case "getBuiltinMods" -> List.of(minecraft);
                    default -> method.getReturnType().isPrimitive() ? false : null;
                });
        loader.getClass().getMethod("setGameProvider", providerType).invoke(loader, provider);
        Class<?> vo = Class.forName("net.fabricmc.loader.impl.metadata.VersionOverrides");
        Class<?> dov = Class.forName("net.fabricmc.loader.impl.metadata.DependencyOverrides");
        Object versionOverrides = vo.getConstructor().newInstance();
        Object dependencyOverrides = dov.getConstructor(Path.class).newInstance(mods.resolve("no-overrides"));
        Class<?> discovererType = Class.forName("net.fabricmc.loader.impl.discovery.ModDiscoverer");
        Object discoverer = discovererType.getConstructor(vo, dov).newInstance(versionOverrides, dependencyOverrides);
        Class<?> finderType = Class.forName("net.fabricmc.loader.impl.discovery.ModCandidateFinder");
        Method add = discovererType.getMethod("addCandidateFinder", finderType);
        add.invoke(discoverer, Class.forName("net.fabricmc.loader.impl.discovery.ClasspathModCandidateFinder")
                .getConstructor().newInstance());
        add.invoke(discoverer, Class.forName("net.fabricmc.loader.impl.discovery.DirectoryModCandidateFinder")
                .getConstructor(Path.class, boolean.class).newInstance(mods, false));
        Map<String, Set<Object>> disabled = new HashMap<>();
        Class<?> candidateType = Class.forName("net.fabricmc.loader.impl.discovery.ModCandidateImpl");
        List<String> out = new ArrayList<>();
        List<String> entrypoints = new ArrayList<>();
        String sideKey = env.equals("CLIENT") ? "client" : "server";
        try {
            List<?> candidates = (List<?>) discovererType.getMethod("discoverMods", loader.getClass(), Map.class)
                    .invoke(discoverer, loader, disabled);
            List<?> selected = (List<?>) Class.forName("net.fabricmc.loader.impl.discovery.ModResolver")
                    .getMethod("resolve", Collection.class, envType, Map.class).invoke(null, candidates, side, disabled);
            for (Object c : selected) {
                String id = (String) candidateType.getMethod("getId").invoke(c);
                out.add(id + " "
                        + ((net.fabricmc.loader.api.Version) candidateType.getMethod("getVersion").invoke(c)).getFriendlyString() + " "
                        + (Boolean.TRUE.equals(candidateType.getMethod("isRoot").invoke(c)) ? "root" : "nested"));
                Object meta = candidateType.getMethod("getMetadata").invoke(c);
                for (String key : List.of("main", sideKey)) {
                    List<?> eps = (List<?>) Class.forName("net.fabricmc.loader.impl.metadata.LoaderModMetadata")
                            .getMethod("getEntrypoints", String.class).invoke(meta, key);
                    Method value = Class.forName("net.fabricmc.loader.impl.metadata.EntrypointMetadata").getMethod("getValue");
                    for (Object ep : eps) entrypoints.add("ep " + key + " " + id + " " + value.invoke(ep));
                }
            }
        } catch (InvocationTargetException e) {
            System.out.println("error\t" + e.getCause().getClass().getSimpleName());
            for (Throwable t = e.getCause(); t != null; t = t.getCause()) {
                for (String line : String.valueOf(t.getMessage()).split("\n")) {
                    if (!line.isBlank()) System.out.println("  " + line.strip());
                }
            }
            return;
        }
        Collections.sort(out);
        out.forEach(System.out::println);
        entrypoints.forEach(System.out::println);
    }
}
