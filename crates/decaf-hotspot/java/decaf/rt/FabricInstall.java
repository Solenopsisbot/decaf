package decaf.rt;

import java.io.IOException;
import java.net.URL;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.HashMap;
import java.util.HashSet;
import java.util.HexFormat;
import java.util.Map;
import java.util.Set;

/**
 * The declared game folder of one launch, as it is when Fabric Loader starts
 * (docs/hotspot/fabric.md, "Install view"). A closed listing, so a name it leaves out of a
 * listed folder is a statement that nothing has that name:
 *
 * <pre>
 * decaf-fabric-install 1
 * dir PATH              a plain folder. Every child it has is on a line of its own
 * file SHA256 PATH      a regular file
 * opaque PATH           something is here. Nothing at or below it is known
 * </pre>
 *
 * Paths are relative to the game folder, which is {@code .}, and follow their folder's line.
 * The listing is checked against the launch before any mod code runs, and any difference fails
 * the launch. It answers one question, {@link #absent}. It never selects a jar, adds one to a
 * class path or opens a path it names.
 */
final class FabricInstall {
    static final String HEADER = "decaf-fabric-install 1";
    private static final String GAME = "/horizon/game/";
    private static final String MODS = "mods/";
    private static final String COPIES = ".fabric/processedMods/";

    private enum Kind { DIR, FILE, OPAQUE }
    private record Entry(Kind kind, String sha256) {}

    private final Map<String, Entry> entries = new HashMap<>();
    /** What the launch itself puts in the folder, listed or not. */
    private final Set<String> placed = new HashSet<>(Set.of("mods", ".fabric", ".fabric/processedMods"));

    /**
     * {@code launch} and {@code selected} are (private file, presented path) pairs: every jar the
     * launch was given and the loader's own extracted copies, then the selected jars.
     */
    FabricInstall(byte[] text, String[] launch, String[] selected) throws IOException {
        parse(text);
        var given = new HashMap<String, String>();
        for (int i = 0; i < launch.length; i += 2) {
            String path = relative(launch[i + 1]);
            if (given.putIfAbsent(path, launch[i]) != null) throw bad("two launch files named " + path);
            if (path.startsWith(MODS) && !entries.containsKey(path)) throw bad("no line for launch jar " + path);
            verify(path, launch[i]);
        }
        for (int i = 0; i < selected.length; i += 2) {
            // An ambiguous presentation. FabricSources refuses to order the class path at all.
            if (selected[i + 1].isEmpty()) continue;
            String path = relative(selected[i + 1]);
            // The loader chose this root among the launch jars. Never let the listing vouch for another.
            if (path.startsWith(MODS) ? !selected[i].equals(given.get(path)) : given.containsKey(path)) {
                throw bad("selected jar is not the launch's " + path);
            }
            if (!path.startsWith(MODS)) verify(path, selected[i]);
        }
        // DirectoryModCandidateFinder.isValidFile. Another jar there is another set of candidates.
        for (var entry : entries.entrySet()) {
            String path = entry.getKey();
            if (!path.startsWith(MODS) || path.indexOf('/', MODS.length()) >= 0 || !path.endsWith(".jar")
                    || path.startsWith(".", MODS.length()) || entry.getValue().kind == Kind.DIR) continue;
            if (!given.containsKey(path)) throw bad(path + " is not in the launch");
        }
    }

    private void parse(byte[] text) throws IOException {
        String all;
        try {
            all = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(text)).toString();
        } catch (CharacterCodingException e) {
            throw bad("not UTF-8");
        }
        String[] lines = all.split("\n", -1);
        if (!lines[0].equals(HEADER)) throw bad("first line is not \"" + HEADER + "\"");
        // The last line ends too, so a truncated listing is not a shorter one.
        if (lines.length < 2 || !lines[lines.length - 1].isEmpty()) throw bad("last line has no end");
        for (int i = 1; i < lines.length - 1; i++) {
            String[] fields = lines[i].split(" ", 2);
            String path = fields.length == 2 ? fields[1] : "";
            Entry entry;
            switch (fields[0]) {
                case "dir" -> entry = new Entry(Kind.DIR, null);
                case "opaque" -> entry = new Entry(Kind.OPAQUE, null);
                case "file" -> {
                    if (!path.matches("(?s)[0-9a-f]{64} .+")) throw bad("line " + (i + 1));
                    entry = new Entry(Kind.FILE, path.substring(0, 64));
                    path = path.substring(65);
                }
                default -> throw bad("line " + (i + 1));
            }
            if (i == 1 ? !lines[i].equals("dir .") : !plain(path)) throw bad("line " + (i + 1));
            int slash = path.lastIndexOf('/');
            Entry folder = i == 1 ? entry : entries.get(slash < 0 ? "." : path.substring(0, slash));
            if (folder == null || folder.kind != Kind.DIR) throw bad("line " + (i + 1) + " is outside a listed folder");
            if (entries.putIfAbsent(path, entry) != null) throw bad("line " + (i + 1) + " repeats a path");
        }
        Entry mods = entries.get("mods");
        if (mods == null || mods.kind != Kind.DIR) throw bad("mods is not a listed folder");
    }

    private static boolean plain(String path) {
        for (String name : path.split("/", -1)) {
            if (name.isEmpty() || name.equals(".") || name.equals("..")) return false;
        }
        return path.chars().noneMatch(c -> c < ' ' || c == 0x7f);
    }

    /**
     * The file the launch puts at {@code path}. A listed one is already there: a mods jar is read
     * from it, and {@code ModCandidateImpl.copyToDir} keeps a copy of the right size as it is.
     */
    private void verify(String path, String file) throws IOException {
        if (!path.startsWith(MODS) && !path.startsWith(COPIES)) throw bad("launch file at " + path);
        placed.add(path);
        Entry entry = entries.get(path);
        if (entry == null) return;
        if (entry.kind != Kind.FILE || !entry.sha256.equals(sha256(Path.of(file)))) {
            throw bad(path + " differs from the launch's");
        }
    }

    private static String relative(String shown) throws IOException {
        if (!shown.startsWith(GAME) || !plain(shown.substring(GAME.length()))) throw bad("unplaced launch file");
        return shown.substring(GAME.length());
    }

    private static String sha256(Path file) throws IOException {
        try (var in = Files.newInputStream(file)) {
            var digest = MessageDigest.getInstance("SHA-256");
            var buffer = new byte[1 << 16];
            for (int n; (n = in.read(buffer)) > 0;) digest.update(buffer, 0, n);
            return HexFormat.of().formatHex(digest.digest());
        } catch (NoSuchAlgorithmException impossible) {
            throw new AssertionError(impossible);
        } catch (IOException unreadable) {
            throw bad("a launch jar cannot be read"); // its message can name a private path
        }
    }

    private static IOException bad(String why) {
        return new IOException("Fabric install view: " + why);
    }

    /**
     * Whether the listing shows that nothing is at a presented {@code Class-Path} target when
     * Fabric Loader starts. Only a plain path in the game folder can be shown absent: the JDK
     * decodes an escape after it resolves the URL, so an escaped name is another file.
     */
    boolean absent(URL url, boolean bundledServer) {
        String authority = url.getAuthority();
        String path = url.getPath();
        if (!url.getProtocol().equals("file") || authority != null && !authority.isEmpty()
                || url.getQuery() != null || url.getRef() != null || !path.startsWith(GAME)) return false;
        path = path.substring(GAME.length());
        // The server bundler writes below these roots after the listing is taken.
        if (bundledServer && (path.equals("libraries") || path.startsWith("libraries/")
                || path.equals("versions") || path.startsWith("versions/")
                || path.equals(".fabric/server") || path.startsWith(".fabric/server/"))) return false;
        if (!plain(path) || !path.chars().allMatch(c -> c > ' ' && c < 0x7f && c != '%' && c != '\\')
                || placed.contains(path)) return false;
        for (int slash = path.indexOf('/');; slash = path.indexOf('/', slash + 1)) {
            Entry entry = entries.get(slash < 0 ? path : path.substring(0, slash));
            if (entry == null) return true; // its folder is listed, and it is not in it
            if (slash < 0 || entry.kind != Kind.DIR) return false;
        }
    }
}
