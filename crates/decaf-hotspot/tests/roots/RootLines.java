import java.io.BufferedReader;
import java.io.InputStream;
import java.nio.file.DirectoryStream;
import java.nio.file.FileSystem;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import net.fabricmc.loader.api.ModContainer;

/**
 * realpack-r7/r8: the lines both sides print for a jar mod's roots (docs/hotspot/fabric.md, "Mod
 * roots"). The oracle (`RootsOracle.java`, real Fabric Loader 0.20.1) and the probe mod
 * (`tests/fabric_roots.rs`) share this file verbatim. realpack-r8: the lines include the text
 * that names the jar (the file system's `toString`, `Path#toUri`), which must be the path the
 * real loader shows in the install Decaf presents (`/horizon/game/mods/...`, or
 * `/horizon/game/.fabric/processedMods/...` for a Jar-in-Jar mod). The oracle runs in a copy of
 * that install under a host directory and sets {@link #STRIP} to it; HotSpot leaves it empty.
 * Only the jar's `fabric.mod.json` and `assets/` are read, so the oracle may run over a jar that
 * holds those and not the probe's classes.
 */
public final class RootLines {
    /** The host directory standing for the install's `/`, cut out of every line (oracle only). */
    static String STRIP = "";

    /** Names asked of `findPath` and `getPath`. */
    static final String[] NAMES = {"fabric.mod.json", "assets/roots/lang/en_us.json", "assets", "assets/",
            "", "missing.txt", "../fabric.mod.json", "/fabric.mod.json", "assets//roots", "./assets"};

    public static String render(String name, ModContainer container) {
        StringBuilder out = new StringBuilder();
        List<Path> roots = container.getRootPaths();
        line(out, name, "roots.class", ((Object) roots).getClass().getName());
        line(out, name, "roots.size", String.valueOf(roots.size()));
        line(out, name, "roots.same", String.valueOf(roots == container.getRootPaths()));
        Path root = container.getRootPath();
        line(out, name, "root.same", String.valueOf(root == roots.get(0)));
        line(out, name, "root.class", ((Object) root).getClass().getName());
        line(out, name, "root.toString", root.toString());
        line(out, name, "root.getRoot", String.valueOf(root.getRoot()));
        line(out, name, "root.isAbsolute", String.valueOf(root.isAbsolute()));
        line(out, name, "root.getFileName", String.valueOf(root.getFileName()));
        line(out, name, "root.getNameCount", String.valueOf(root.getNameCount()));
        FileSystem fs = root.getFileSystem();
        line(out, name, "fs.class", ((Object) fs).getClass().getName());
        line(out, name, "fs.same", String.valueOf(fs == container.getRootPaths().get(0).getFileSystem()));
        line(out, name, "fs.separator", fs.getSeparator());
        line(out, name, "fs.isReadOnly", String.valueOf(fs.isReadOnly()));
        line(out, name, "fs.isOpen", String.valueOf(fs.isOpen()));
        List<String> dirs = new ArrayList<>();
        for (Path dir : fs.getRootDirectories()) dirs.add(dir + "=" + (dir.equals(root)));
        line(out, name, "fs.rootDirectories", dirs.toString());
        line(out, name, "fs.getPath", fs.getPath("assets", "roots").toString());
        // The text that names the jar: the archive's path in the install, as zipfs prints it.
        line(out, name, "fs.toString", String.valueOf(fs));
        line(out, name, "fs.concat", "" + fs);
        line(out, name, "root.toUri", root.toUri().toString());
        line(out, name, "root.toUri.ascii", root.toUri().toASCIIString());
        for (String asked : NAMES) {
            Optional<Path> found = container.findPath(asked);
            line(out, name, "findPath(" + asked + ")",
                    found.map(path -> ((Object) path).getClass().getName() + " " + path).orElse("empty"));
            Optional<Path> again = container.findPath(asked);
            line(out, name, "findPath(" + asked + ").again",
                    "equals=" + found.equals(again) + " same=" + (found == again));
            Path path = container.getPath(asked);
            line(out, name, "getPath(" + asked + ")", ((Object) path).getClass().getName() + " " + path);
        }
        Path json = container.findPath("fabric.mod.json").get();
        Path lang = container.findPath("assets/roots/lang/en_us.json").get();
        Path assets = root.resolve("assets");
        try {
            line(out, name, "readString", Files.readString(json));
            line(out, name, "readAllBytes", String.valueOf(Files.readAllBytes(lang).length));
            line(out, name, "readAllLines", Files.readAllLines(lang).toString());
            line(out, name, "size", String.valueOf(Files.size(lang)));
            line(out, name, "exists", Files.exists(json) + " " + Files.exists(root.resolve("nope")));
            line(out, name, "notExists", String.valueOf(Files.notExists(root.resolve("nope"))));
            line(out, name, "isDirectory", Files.isDirectory(assets) + " " + Files.isDirectory(json));
            line(out, name, "isRegularFile", Files.isRegularFile(json) + " " + Files.isRegularFile(assets));
            line(out, name, "isReadable", String.valueOf(Files.isReadable(json)));
            line(out, name, "isSymbolicLink", String.valueOf(Files.isSymbolicLink(json)));
            try (InputStream in = Files.newInputStream(lang)) {
                line(out, name, "newInputStream", String.valueOf(in.readAllBytes().length));
            }
            try (BufferedReader reader = Files.newBufferedReader(lang)) {
                line(out, name, "newBufferedReader", reader.readLine());
            }
            try (Stream<String> lines = Files.lines(lang)) {
                line(out, name, "lines", String.valueOf(lines.count()));
            }
            // Unsorted (realpack-r10, F2): the order is part of what a mod is answered, and the
            // oracle runs the same JDK over the same central directory.
            try (Stream<Path> list = Files.list(assets.resolve("roots"))) {
                line(out, name, "list", list.map(Path::toString).collect(Collectors.toList()).toString());
            }
            try (Stream<Path> walk = Files.walk(assets)) {
                line(out, name, "walk", walk.map(Path::toString).collect(Collectors.toList()).toString());
            }
            List<String> entries = new ArrayList<>();
            try (DirectoryStream<Path> stream = Files.newDirectoryStream(assets.resolve("roots"))) {
                for (Path entry : stream) entries.add(entry.getFileName().toString());
            }
            line(out, name, "newDirectoryStream", entries.toString());
            line(out, name, "toAbsolutePath", json.toAbsolutePath().toString());
            line(out, name, "toRealPath", json.toRealPath().toString());
            line(out, name, "toUri", json.toUri().toString());
            line(out, name, "lang.toUri", lang.toUri().toString());
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
        // The archive is read-only (`accessMode=readOnly`): every change throws, and nothing
        // under the root names a file outside it.
        line(out, name, "writeString", thrown(() -> Files.writeString(root.resolve("new.txt"), "x")));
        line(out, name, "createFile", thrown(() -> Files.createFile(root.resolve("new.txt"))));
        line(out, name, "createDirectories", thrown(() -> Files.createDirectories(root.resolve("d/e"))));
        line(out, name, "newOutputStream", thrown(() -> Files.newOutputStream(root.resolve("o.bin"))));
        line(out, name, "delete", thrown(() -> { Files.delete(json); return null; }));
        line(out, name, "copy", thrown(() -> Files.copy(json, root.resolve("c.json"))));
        line(out, name, "move", thrown(() -> Files.move(json, root.resolve("m.json"))));
        line(out, name, "readString.absent", thrown(() -> Files.readString(root.resolve("absent.txt"))));
        line(out, name, "toFile", thrown(json::toFile));
        Path outside = root.resolve("../../../etc/hostname").normalize();
        line(out, name, "outside", outside + " exists=" + Files.exists(outside));
        return out.toString();
    }

    interface Call {
        Object run() throws Exception;
    }

    /** What `call` throws: its class and message, or `returned`. */
    static String thrown(Call call) {
        try {
            call.run();
            return "returned";
        } catch (Exception e) {
            return e.getClass().getName() + ": " + e.getMessage();
        }
    }

    /**
     * realpack-r10: the loader's own folders, as {@code FabricLoader} answers them, with the game
     * at {@code /horizon/game}. 0.20.1's {@code setGameDir} makes the config folder
     * {@code gameDir.resolve("config")}, so it is always {@code <gameDir>/config}.
     *
     * <p>realpack-r12: {@code modsDir} is the folder a root jar mod sits in: the real loader's
     * {@code getModsDirectory0()} (no {@code fabric.modsFolder} property) in the oracle, and the
     * parent of the probe's own origin path on HotSpot, so the two must name the same folder.
     */
    static String folders(java.nio.file.Path gameDir, java.nio.file.Path configDir, java.nio.file.Path modsDir) {
        StringBuilder out = new StringBuilder();
        line(out, "loader", "gameDir", String.valueOf(gameDir));
        line(out, "loader", "configDir", String.valueOf(configDir));
        line(out, "loader", "modsDir", String.valueOf(modsDir));
        return out.toString();
    }

    static void line(StringBuilder out, String name, String key, String value) {
        if (!STRIP.isEmpty()) value = value.replace(STRIP, "");
        out.append(name).append(' ').append(key).append(" = ").append(value).append('\n');
    }
}
