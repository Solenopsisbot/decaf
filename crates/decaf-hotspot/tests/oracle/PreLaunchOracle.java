import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.List;
import net.fabricmc.api.EnvType;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;
import net.fabricmc.loader.impl.FabricLoaderImpl;
import net.fabricmc.loader.impl.game.GameProvider;
import net.fabricmc.loader.impl.launch.FabricLauncher;
import net.fabricmc.loader.impl.launch.FabricLauncherBase;
import net.fabricmc.loader.impl.metadata.BuiltinModMetadata;
import net.fabricmc.loader.impl.util.Arguments;

/** Run the same fixture jar through Loader 0.20.1's storage and adapter, without game classes. */
public final class PreLaunchOracle {
    private static <T> T proxy(Class<T> type, InvocationHandler handler) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, handler));
    }

    public static void main(String[] args) throws Exception {
        Path jar = Path.of(args[0]).toAbsolutePath();
        var target = new URLClassLoader(new URL[]{jar.toUri().toURL()}, PreLaunchOracle.class.getClassLoader());
        FabricLauncherBase.setLauncher(proxy(FabricLauncher.class, (p, m, a) -> switch (m.getName()) {
            case "getEnvironmentType" -> EnvType.SERVER;
            case "isDevelopment" -> false;
            case "getClassPath" -> List.of();
            case "getTargetClassLoader" -> target;
            case "addToClassPath" -> null; // The fixture is already on target's class path.
            default -> throw new AssertionError(m);
        }));
        var options = new Arguments();
        options.put("fabric.addMods", jar.toString());
        var game = new GameProvider.BuiltinMod(List.of(),
                new BuiltinModMetadata.Builder("minecraft", "26.3").build());
        var loader = FabricLoaderImpl.INSTANCE;
        loader.setGameProvider(proxy(GameProvider.class, (p, m, a) -> switch (m.getName()) {
            case "getLaunchDirectory" -> Path.of("").toAbsolutePath();
            case "getRawGameVersion", "getNormalizedGameVersion" -> "26.3";
            case "getArguments" -> options;
            case "isDevelopmentEnvironment" -> false;
            case "getBuiltinMods" -> List.of(game);
            default -> throw new AssertionError(m);
        }));
        loader.load();
        loader.freeze();
        int[] calls = {0};
        try {
            loader.invokeEntrypoints("preLaunch", PreLaunchEntrypoint.class, entry -> {
                entry.onPreLaunch();
                calls[0]++;
            });
        } catch (RuntimeException error) {
            Throwable root = error;
            while (root.getCause() != null) root = root.getCause();
            if (!String.valueOf(root.getMessage()).contains("cannot be cast to")) throw error;
            System.out.println("oracle cast failure " + calls[0]);
            return;
        }
        loader.invokeEntrypoints("main", ModInitializer.class, entry -> {
            entry.onInitialize();
            calls[0]++;
        });
        System.out.println("oracle returned " + calls[0]);
    }
}
