package oracle;

import java.io.IOException;
import java.nio.file.Files;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Comparator;

/**
 * Prints one {@code name=value} row for every probe of {@code demo.Probe}, in name order.
 * The loader's game directory is set first, as a launcher sets it before mods load.
 */
public final class Run {
    public static void main(String[] args) throws Exception {
        // The loader creates the config directory when it is asked for it, so the game
        // directory has to exist and be writable.
        Path game = Path.of(System.getProperty("java.io.tmpdir"), "decaf-fabric-loader-oracle", "game");
        Files.createDirectories(game);
        Object loader = net.fabricmc.loader.api.FabricLoader.getInstance();
        Method setGameDir = loader.getClass().getDeclaredMethod("setGameDir", Path.class);
        setGameDir.setAccessible(true);
        setGameDir.invoke(loader, game);
        Method[] methods = demo.Probe.class.getDeclaredMethods();
        Arrays.sort(methods, Comparator.comparing(Method::getName));
        for (Method method : methods) {
            if (method.getReturnType() != String.class || method.getParameterCount() != 0) continue;
            try {
                System.out.println(method.getName() + "=" + method.invoke(null));
            } catch (InvocationTargetException e) {
                System.out.println(method.getName() + "=!" + e.getCause());
            }
        }
    }
}
