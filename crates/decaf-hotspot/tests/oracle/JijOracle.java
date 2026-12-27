import java.lang.reflect.*;
import java.nio.file.*;
import java.util.*;

/**
 * Fabric Loader 0.20.1's own answer for which MixinExtras a mod set runs
 * (`loader::fabric` tests, `nested_mixinextras_*`). Runs the real discovery and resolver:
 * `ClasspathModCandidateFinder` (in production it adds the loader's own jar, whose
 * `fabric.mod.json` nests `mixinextras-fabric-0.5.5.jar`), `DirectoryModCandidateFinder` over
 * the given mods directory, then `ModResolver.resolve`. Prints one line per selected mod,
 * `id version root|nested`, sorted, or `error` and the first line of the
 * `ModResolutionException`. Pure loader code: no game classes, no network (run it under
 * `unshare -rn` anyway).
 *
 * Usage: java -cp fabric-loader-0.20.1.jar tests/oracle/JijOracle.java <mods-dir> [SERVER|CLIENT]
 */
@SuppressWarnings({"unchecked", "rawtypes"})
public final class JijOracle {
    public static void main(String[] args) throws Throwable {
        Path mods = Path.of(args[0]).toAbsolutePath();
        String env = args.length > 1 ? args[1] : "SERVER";
        Class<?> envType = Class.forName("net.fabricmc.api.EnvType");
        Object side = Enum.valueOf((Class) envType, env);
        Class<?> launcher = Class.forName("net.fabricmc.loader.impl.launch.FabricLauncher");
        Object launcherProxy = Proxy.newProxyInstance(JijOracle.class.getClassLoader(), new Class<?>[] {launcher},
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
        Object provider = Proxy.newProxyInstance(JijOracle.class.getClassLoader(), new Class<?>[] {providerType},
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
        try {
            List<?> candidates = (List<?>) discovererType.getMethod("discoverMods", loader.getClass(), Map.class)
                    .invoke(discoverer, loader, disabled);
            // discoverMods already ran ModResolver.resolve in 0.20.1? Resolve explicitly when it did not.
            List<?> selected = candidates;
            Method resolve = Class.forName("net.fabricmc.loader.impl.discovery.ModResolver")
                    .getMethod("resolve", Collection.class, envType, Map.class);
            selected = (List<?>) resolve.invoke(null, candidates, side, disabled);
            for (Object c : selected) {
                out.add(candidateType.getMethod("getId").invoke(c) + " "
                        + ((net.fabricmc.loader.api.Version) candidateType.getMethod("getVersion").invoke(c)).getFriendlyString() + " "
                        + (Boolean.TRUE.equals(candidateType.getMethod("isRoot").invoke(c)) ? "root" : "nested"));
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
    }
}
