package decaf.rt;

import java.io.IOException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HexFormat;
import java.util.List;
import java.util.TreeSet;
import java.util.jar.Attributes;
import java.util.jar.JarEntry;
import java.util.jar.JarOutputStream;
import java.util.jar.Manifest;

/**
 * {@link FabricSources#classPathGap} over a declared game folder ({@link FabricInstall}).
 *
 * <p>{@code InstallProbe DIR} builds each case twice: Decaf's private layout, and the game folder
 * that Fabric would run in. Every jar holds one {@code version.json} with its own name, so the
 * stock {@code URLClassLoader} over the game folder lists the jars Fabric searches, in order. An
 * accepted case must give the same list in both. A refused one says whether the lists differ, so
 * the cases that must be refused are told from the ones that merely are.
 *
 * <p>{@code InstallProbe DIR index-off} runs without a fixed search order
 * ({@code -Ddecaf.loader.index=off}), where a missing link is never accepted.
 */
public final class InstallProbe {
    static {
        System.setProperty("decaf.spike.facts", "1"); // an empty facts file, as in IndexProbe
    }

    private static final String ENTRY = "version.json";
    private static final String GAME = "/horizon/game/";
    private static final String COPIES = ".fabric/processedMods/";
    private static Path dir;
    private static int cases;

    public static void main(String[] args) throws Exception {
        dir = Path.of(args[0]).toAbsolutePath();
        Files.createDirectories(dir);
        Files.write(dir.resolve("facts"), new byte[0]);
        if (args.length > 1) {
            var c = new Case();
            c.root("a.jar", "gone.jar");
            c.config("z.jar");
            c.refuses(c.view(), "no fixed search order", false);
            System.out.println("install probe: index off refused");
            return;
        }
        accepted();
        unproven();
        rejected();
        later();
        listings();
        System.out.println("install probe: " + cases + " cases");
    }

    /** Links to nothing, in every place the pack's nine linked jars have them. */
    private static void accepted() throws Exception {
        var c = new Case();
        c.root("a.jar", "c.jar");
        c.root("b.jar", null);
        c.root("c.jar", null);
        c.accepts(null); // every link is to a selected jar: no listing needed, as before

        c = new Case();
        c.root("a.jar", "gone.jar other.jar");
        c.config("z.jar");
        c.accepts(c.view());

        c = new Case(); // a nested jar's link is resolved beside Fabric's copy
        c.nested("lib-1-ab.jar", "core.jar ast.jar");
        c.config("z.jar");
        c.accepts(c.view());

        c = new Case(); // copies of the last launch, and one that this launch does not use
        c.nested("lib-1-ab.jar", "core.jar");
        c.config("z.jar");
        c.extract();
        c.place(COPIES + "old-1-cd.jar");
        c.accepts(c.view());

        c = new Case(); // WorldEdit's four places
        c.root("a.jar", "gone.jar WorldEdit/gone.jar ../gone.jar ../WorldEdit/gone.jar");
        c.config("z.jar");
        c.accepts(c.view());

        c = new Case(); // names that are there and that no link asks for
        c.root("a.jar", "gone.jar");
        c.config("z.jar");
        for (String other : List.of("config/a.jar", "logs/latest.log", "mods/readme.txt", "mods/b.jar.disabled",
                "mods/.gone.jar", "mods/old/gone.jar", "options.txt", ".fabric/remappedJars/gone.jar")) c.place(other);
        c.accepts(c.view());

        c = new Case(); // a selected link moves c.jar forward in both layouts
        c.root("a.jar", "c.jar");
        c.root("b.jar", "gone.jar");
        c.root("c.jar", null);
        c.config("z.jar");
        c.accepts(c.view());
        if (!c.fabric().equals(List.of("a.jar", "c.jar", "b.jar", "z.jar"))) throw new AssertionError(c.fabric());

        c = new Case(); // a launch jar that the loader left out is not on the class path
        c.root("a.jar", "gone.jar");
        c.leftOut("server-only.jar");
        c.config("z.jar");
        c.accepts(c.view());
    }

    /** The listing fits the launch, and does not show that a link has nothing. */
    private static void unproven() throws Exception {
        var c = new Case();
        c.root("a.jar", "gone.jar");
        c.config("z.jar");
        c.refuses(null, "unproven link", false);

        for (String[] at : new String[][] {
                {"gone.zip", "mods/gone.zip"}, // listed, and no mod's name
                {"../gone.jar", "gone.jar"},
                {"../config/gone.jar", "config/gone.jar"}, // below a folder that is not listed
                {"%67one.zip", "mods/gone.zip"}, // the JDK decodes the name when it opens it
                {"gone.zip?x", "mods/gone.zip?x"}, // and opens the query as part of it
                {"gone.zip#x", "mods/gone.zip"},
                {"classes/", "mods/classes/" + ENTRY}, // a folder on the class path
                {"../../outside.jar", "../outside.jar"}}) { // not in the game folder
            c = new Case();
            c.root("a.jar", at[0]);
            c.config("z.jar");
            c.place(at[1]);
            c.refuses(c.view(), "unproven link", true);
        }

        c = new Case(); // nothing is there, and only plain names are ever shown absent
        c.root("a.jar", "gone.zip#x");
        c.config("z.jar");
        c.refuses(c.view(), "unproven link", false);

        c = new Case(); // a copy that an earlier launch left behind
        c.nested("lib-1-ab.jar", "core.jar");
        c.config("z.jar");
        c.place(COPIES + "core.jar");
        c.refuses(c.view(), "unproven link", true);

        c = new Case(); // the loader's own copy, which the listing need not name
        c.nested("lib-1-ab.jar", "mixinextras-0.5.5-ef.jar");
        c.config("z.jar");
        c.builtin("mixinextras-0.5.5-ef.jar");
        c.refuses(c.view(), "unproven link", true);

        c = new Case(); // relocated: Fabric finds a selected jar that the private copy does not
        c.nested("lib-1-ab.jar", "../../mods/c.jar");
        c.root("b.jar", null);
        c.root("c.jar", null);
        c.config("z.jar");
        c.refuses(c.view(), "relocated link", true);

        c = new Case(); // relocated, to a file the loader did not select
        c.nested("lib-1-ab.jar", "../../mods/gone.zip");
        c.config("z.jar");
        c.place("mods/gone.zip");
        c.refuses(c.view(), "unproven link", true);

        c = new Case(); // a launch jar the loader left out joins through the link, here and there
        c.root("a.jar", "server-only.jar");
        c.leftOut("server-only.jar");
        c.config("z.jar");
        c.refuses(c.view(), "unproven link", false);

        c = new Case(); // only Decaf's folder has a file at the link
        c.root("a.jar", "gone.zip");
        c.config("z.jar");
        jar(c.pack.resolve("gone.zip"), "gone.zip", null);
        c.refuses(c.view(), "unselected jar beside a private copy", true);

        c = new Case();
        c.root("a.jar", "nope:gone.jar");
        c.config("z.jar");
        c.refuses(c.view(), "malformed Class-Path", false);

        c = new Case(); // c.jar's own links would open between the two
        c.root("a.jar", "c.jar gone.jar");
        c.root("c.jar", null);
        c.config("z.jar");
        c.refuses(c.view(), "links to both a jar and nothing", false);
    }

    /** The listing is not this launch's, which fails the launch before any mod code. */
    private static void rejected() throws Exception {
        var c = new Case(); // an extra jar in mods is another candidate for the loader
        c.root("a.jar", "gone.jar");
        c.config("z.jar");
        c.place("mods/gone.jar");
        c.refuses(c.view(), "view: mods/gone.jar is not in the launch", true);

        c = new Case(); // copyToDir keeps a file of the right size under a copy's name
        c.nested("lib-1-ab.jar", "core.jar");
        c.config("z.jar");
        c.place(COPIES + "lib-1-ab.jar");
        c.refuses(c.view(), "view: " + COPIES + "lib-1-ab.jar differs", true);

        c = new Case();
        c.root("a.jar", "gone.jar");
        c.config("z.jar");
        byte[] before = c.view();
        c.replace("mods/a.jar");
        c.refuses(c.view(), "view: mods/a.jar differs", false);
        c.refuses(text(new String(before, StandardCharsets.UTF_8).replaceFirst("file \\S+ mods/z.jar\n", "")),
                "view: no line for launch jar mods/z.jar", false);
        c.refuses(text(new String(before, StandardCharsets.UTF_8).replaceFirst("file \\S+ mods/a", "opaque mods/a")),
                "view: mods/a.jar differs", false);
        c.launch.addAll(List.of(c.launch.get(0), GAME + "mods/a.jar"));
        c.refuses(before, "view: two launch files named mods/a.jar", false);

        c = new Case(); // the selection must be of the listed launch jars, and no other file
        c.root("a.jar", "gone.jar");
        c.config("z.jar");
        c.launch.set(0, jar(c.pack.resolve("other.jar"), "a.jar", "gone.jar").toString());
        c.refuses(c.view(), "view: selected jar is not the launch's mods/a.jar", false);
    }

    /** A file that is created at a link after the launch starts. */
    private static void later() throws Exception {
        var c = new Case(); // here: after the loader opened, and before the first check
        c.root("a.jar", "gone.zip");
        c.config("z.jar");
        byte[] view = c.view();
        try (var loader = c.open(view)) {
            jar(c.pack.resolve("gone.zip"), "gone.zip", null);
            String gap = loader.fabricSources().classPathGap(loader, c.rows());
            if (gap != null || !names(loader.findResources(ENTRY)).equals(c.fabric())
                    || !loader.findResource(ENTRY).equals(c.selected(0, ENTRY))) throw new AssertionError("later here: " + gap);
            cases++;
        }

        // In Fabric: Mixin has looked up z.jar's config by then, so the link is gone for good.
        c = new Case();
        c.root("a.jar", "gone.zip");
        c.config("z.jar");
        c.accepts(c.view());
        if (c.late("mods/gone.zip", true).contains("gone.zip")) throw new AssertionError("later in Fabric");
        // Nothing has looked past a.jar. The same file is found.
        c = new Case();
        c.root("a.jar", "gone.zip");
        c.config("z.jar");
        if (!c.late("mods/gone.zip", false).contains("gone.zip")) throw new AssertionError("the control proves nothing");

        c = new Case(); // no config is in a later jar
        c.config("a.jar");
        c.root("z.jar", "gone.zip");
        c.refuses(c.view(), "link can open late in /horizon/game/mods/z.jar", false);
        if (!c.late("mods/gone.zip", true).contains("gone.zip")) throw new AssertionError("z.jar's link was open");
        c = new Case();
        c.config("a.jar", "gone.zip");
        c.refuses(c.view(), "link can open late", false);
        if (!c.late("mods/gone.zip", true).contains("gone.zip")) throw new AssertionError("a.jar's link was open");

        c = new Case(); // the JDK keeps a link to a folder that is not there
        c.root("a.jar", "classes/");
        c.config("z.jar");
        c.refuses(c.view(), "unproven link", false);
        if (!c.late("mods/classes/" + ENTRY, true).contains("version.json")) throw new AssertionError("a folder link was dropped");

        c = new Case(); // an adapter would find its interface before the end of the class path
        c.root("a.jar", "gone.zip", "net/fabricmc/loader/api/LanguageAdapter.class");
        c.config("z.jar");
        c.refuses(c.view(), "a mod provides LanguageAdapter", false);
    }

    private static void listings() throws Exception {
        String sha = "0".repeat(64);
        String good = FabricInstall.HEADER + "\ndir .\ndir mods\n";
        var install = new FabricInstall(text(good), new String[0], new String[0]);
        for (String path : new String[] {"libraries", "libraries/foo.jar", "versions", "versions/a/b.jar",
                ".fabric/server", ".fabric/server/launch.jar"}) {
            URL url = java.net.URI.create("file:/horizon/game/" + path).toURL();
            if (install.absent(url, true) || !install.absent(url, false)) throw new AssertionError(path);
        }
        if (!install.absent(java.net.URI.create("file:/horizon/game/libraries2/a.jar").toURL(), true))
            throw new AssertionError("unrelated folder");
        for (String bad : new String[] {
                "", "\n", FabricInstall.HEADER, FabricInstall.HEADER + "\n", good.replace(" 1\n", " 2\n"),
                good.substring(0, good.length() - 1), good.replace("\n", "\r\n"), good.replace("dir .\n", ""),
                good.replace("dir mods\n", ""), good.replace("dir mods", "opaque mods"),
                good.replace("dir mods", "file " + sha + " mods"), good + "opaque a", good + "\n", good + "dir\n", good + "dir \n",
                good + "dir .\n", good + "dir mods\n", good + "dir /mods/a\n", good + "dir mods/\n", good + "dir mods//a\n",
                good + "dir ..\n", good + "dir mods/../a\n", good + "dir ./a\n", good + "dir a/b\n", good + "link a\n",
                good + "DIR a\n", good + "opaque a\u0001\n", good + "opaque a\nopaque a/b\n", good + "file " + sha + " a\ndir a/b\n",
                good + "file a\n", good + "file " + sha + "\n", good + "file " + sha.substring(1) + " a\n",
                good + "file " + "A".repeat(64) + " a\n", good + "opaque mods/a.jar\n", good + "file " + sha + " mods/a.jar\n"}) {
            rejects(text(bad), bad);
        }
        byte[] broken = text(good + "opaque a\n");
        broken[broken.length - 2] = (byte) 0xff;
        rejects(broken, "not UTF-8");
    }

    private static void rejects(byte[] view, String what) throws IOException {
        try {
            new FabricInstall(view, new String[0], new String[0]);
        } catch (IOException refused) {
            if (refused.getMessage().startsWith("Fabric install view: ")) {
                cases++;
                return;
            }
        }
        throw new AssertionError("accepted a bad listing: " + what);
    }

    private static final class Case {
        final Path home, pack, archives, game;
        final List<String> launch = new ArrayList<>();
        private final List<String> selected = new ArrayList<>();
        private final List<String> rows = new ArrayList<>();
        private final List<Path> copies = new ArrayList<>();

        Case() throws IOException {
            home = Files.createTempDirectory(dir, "case");
            pack = Files.createDirectories(home.resolve("here/deep/pack"));
            archives = Files.createDirectories(home.resolve("here/deep/archives"));
            game = home.resolve("there/game");
            Files.createDirectories(game.resolve("mods"));
        }

        void root(String name, String classPath, String... entries) throws IOException {
            leftOut(name, classPath, entries);
            selected.addAll(launch.subList(launch.size() - 2, launch.size()));
        }

        void config(String name) throws IOException { config(name, null); }

        void config(String name, String classPath) throws IOException {
            rows.addAll(List.of(name, name + ".mixins.json", "9002", String.valueOf(selected.size() / 2)));
            root(name, classPath, name + ".mixins.json");
        }

        void leftOut(String name) throws IOException { leftOut(name, null); }

        private void leftOut(String name, String classPath, String... entries) throws IOException {
            Path file = jar(pack.resolve(name), name, classPath, entries);
            Files.copy(file, game.resolve("mods").resolve(name));
            launch.addAll(List.of(file.toString(), GAME + "mods/" + name));
        }

        /** Decaf numbers its private copy. Fabric's keeps the loader's name. */
        void nested(String name, String classPath) throws IOException {
            Path file = jar(archives.resolve(selected.size() / 2 + ".jar"), name, classPath);
            copies.add(file);
            selected.addAll(List.of(file.toString(), GAME + COPIES + name));
        }

        void builtin(String name) throws IOException {
            Path file = jar(archives.resolve("builtin-" + name), name, null);
            Files.createDirectories(game.resolve(COPIES));
            launch.addAll(List.of(file.toString(), GAME + COPIES + name));
            built = name;
        }

        private String built;

        void place(String path) throws IOException {
            Path file = game.resolve(path);
            Files.createDirectories(file.getParent());
            jar(file, "extra", null);
        }

        void replace(String path) throws IOException {
            Files.delete(game.resolve(path));
            jar(game.resolve(path), Path.of(path).getFileName().toString(), "changed.jar");
        }

        /** FabricLoaderImpl.setup, which runs after the listing was made. */
        void extract() throws IOException {
            Files.createDirectories(game.resolve(COPIES));
            for (int i = 0; i < selected.size(); i += 2) {
                String at = selected.get(i + 1).substring(GAME.length());
                if (at.startsWith(COPIES) && !Files.exists(game.resolve(at))) Files.copy(Path.of(selected.get(i)), game.resolve(at));
            }
            if (built != null && !Files.exists(game.resolve(COPIES + built))) {
                Files.copy(archives.resolve("builtin-" + built), game.resolve(COPIES + built));
            }
        }

        /** As scripts/fabric_install_view.py lists a folder. */
        byte[] view() throws Exception {
            var lines = new ArrayList<String>(List.of(FabricInstall.HEADER));
            list(lines, "", List.of("", "mods", ".fabric", ".fabric/processedMods"));
            return text(String.join("\n", lines) + "\n");
        }

        private void list(List<String> lines, String at, List<String> closed) throws Exception {
            lines.add("dir " + (at.isEmpty() ? "." : at));
            var names = new TreeSet<String>();
            try (var children = Files.list(game.resolve(at))) {
                children.forEach(child -> names.add((at.isEmpty() ? "" : at + "/") + child.getFileName()));
            }
            for (String name : names) {
                Path file = game.resolve(name);
                if (closed.contains(name)) list(lines, name, closed);
                else if (Files.isRegularFile(file) && !at.isEmpty()) lines.add("file " + sha256(file) + " " + name);
                else lines.add("opaque " + name);
            }
        }

        String[] rows() { return rows.toArray(String[]::new); }

        URL selected(int i, String entry) throws IOException {
            return new URL("jar:" + Path.of(selected.get(2 * i)).toUri().toURL() + "!/" + entry);
        }

        ModClassLoader open(byte[] view) throws IOException {
            var jars = new String[selected.size() / 2];
            for (int i = 0; i < jars.length; i++) jars[i] = selected.get(2 * i);
            var loader = new ModClassLoader(jars, dir.resolve("facts").toString(), InstallProbe.class.getClassLoader());
            String[] pairs = selected.toArray(String[]::new);
            try {
                if (view == null) loader.installFabricSources(pairs);
                else loader.installFabricSources(pairs, launch.toArray(String[]::new), view);
            } catch (IOException refused) {
                loader.close();
                throw refused;
            }
            return loader;
        }

        private URLClassLoader stock() throws IOException {
            extract();
            var urls = new URL[selected.size() / 2];
            for (int i = 0; i < urls.length; i++) {
                urls[i] = game.resolve(selected.get(2 * i + 1).substring(GAME.length())).toUri().toURL();
            }
            return new URLClassLoader(urls, null);
        }

        /** The jars that Fabric searches, in order. */
        List<String> fabric() throws IOException {
            try (var stock = stock()) {
                return names(stock.findResources(ENTRY));
            }
        }

        /** The same after Mixin looked up every config (or before) and a mod then created {@code path}. */
        List<String> late(String path, boolean mixin) throws IOException {
            try (var stock = stock()) {
                stock.findResource(ENTRY);
                for (int i = 0; mixin && i < rows.size(); i += 4) {
                    if (stock.findResource(rows.get(i + 1)) == null) throw new AssertionError("no config");
                }
                Files.createDirectories(game.resolve(path).getParent());
                jar(game.resolve(path), path.substring(path.lastIndexOf('/') + 1), null);
                return names(stock.findResources(ENTRY));
            }
        }

        private String gap(byte[] view, List<String> here) throws IOException {
            try (var loader = open(view)) {
                here.addAll(names(loader.findResources(ENTRY)));
                return loader.fabricSources().classPathGap(loader, rows());
            } catch (IOException refused) {
                String why = String.valueOf(refused.getMessage());
                if (!why.startsWith("Fabric install view: ")) throw refused;
                try (var loader = open(null)) {
                    here.addAll(names(loader.findResources(ENTRY)));
                }
                return why.substring("Fabric install ".length());
            }
        }

        void accepts(byte[] view) throws IOException {
            var here = new ArrayList<String>();
            String gap = gap(view, here);
            if (gap != null) throw new AssertionError("refused: " + gap);
            if (!here.equals(fabric())) throw new AssertionError("wrongly accepted: " + here + " and " + fabric());
            cases++;
        }

        void refuses(byte[] view, String why, boolean differs) throws IOException {
            var here = new ArrayList<String>();
            String gap = gap(view, here);
            if (gap == null || !gap.startsWith(why)) throw new AssertionError("expected " + why + ", got " + gap);
            if (here.equals(fabric()) == differs) throw new AssertionError(why + ": " + here + " and " + fabric());
            cases++;
        }
    }

    private static List<String> names(java.util.Enumeration<URL> urls) throws IOException {
        var out = new ArrayList<String>();
        for (URL url : Collections.list(urls)) {
            try (var in = url.openStream()) {
                out.add(new String(in.readAllBytes(), StandardCharsets.UTF_8));
            } catch (java.net.MalformedURLException broken) {
                out.add("a jar whose URL cannot name an entry"); // the JDK's own, for a link with a '#'
            }
        }
        return out;
    }

    private static Path jar(Path path, String name, String classPath, String... entries) throws IOException {
        var manifest = new Manifest();
        manifest.getMainAttributes().put(Attributes.Name.MANIFEST_VERSION, "1.0");
        if (classPath != null) manifest.getMainAttributes().put(Attributes.Name.CLASS_PATH, classPath);
        if (path.endsWith(ENTRY)) return Files.writeString(path, name); // an entry of a folder
        try (var out = new JarOutputStream(Files.newOutputStream(path), manifest)) {
            out.putNextEntry(new JarEntry(ENTRY));
            out.write(name.getBytes(StandardCharsets.UTF_8));
            for (String entry : entries) out.putNextEntry(new JarEntry(entry));
        }
        return path;
    }

    private static byte[] text(String text) { return text.getBytes(StandardCharsets.UTF_8); }

    private static String sha256(Path file) throws Exception {
        return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(file)));
    }
}
