//! File calls on paths with `.` and `..` segments (docs/hotspot/sandbox.md, "Dot segments").
//! `new File("./config/x.json")`, `Path.of(".")` and `Paths.get("config", "..", "x")` reach the
//! same file as their plain spellings, and the mod's own spelling stays in every text it can
//! read back: the path, its parent and name, the absolute path, listed children and exception
//! messages. The model answers them where its tree shows what the kernel does with each dot
//! segment. One probe runs in the model and on a real JVM, in a folder holding what the probe
//! makes itself below the empty `config/`.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;
use std::process::Command;

const PROBE: &str = r##"package demo;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileReader;
import java.io.FileWriter;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;

public final class Probe {
    /** The absolute game folder as {@code $G}, so a real run prints what the model does. */
    static String at(String text) {
        return text.replace(new File("").getAbsolutePath(), "$G");
    }

    static void setup() throws IOException {
        new File("config/sub").mkdirs();
        new File("config/one").mkdirs();
        Files.writeString(Path.of("config/a.json"), "{a}");
        Files.writeString(Path.of("config/one/only.txt"), "o");
    }

    /** The texts a `Path` and a `File` keep: none of them reads the file system. */
    public static String spelling() {
        String out = "";
        for (String text : new String[] {".", "./config", "config/.", "./config/a.json",
                "config/sub/../a.json", "config/sub/.."}) {
            Path path = Path.of(text);
            File file = new File(text);
            out += path + "," + file.getPath() + "," + file.getName() + "," + file.getParent()
                + "," + path.getFileName() + "," + path.getParent()
                + "," + at(path.toAbsolutePath().toString()) + "," + at(file.getAbsolutePath())
                + "," + path.normalize() + ";";
        }
        return out + Path.of("./config").equals(Path.of("config"))
            + "," + new File("./config").equals(new File("config"))
            + "," + Path.of("./config").compareTo(Path.of("config"))
            + "," + (Path.of("./config").hashCode() == Path.of("config").hashCode())
            + "," + Path.of("./config/a").startsWith("config")
            + "," + Paths.get("config", "..", "config", "a.json");
    }

    /** The answers that read the file system. */
    public static String reads() throws IOException {
        setup();
        String out = "";
        for (String text : new String[] {".", "./config", "config/.", "config/sub/..",
                "./config/a.json", "config/./a.json", "config/sub/../a.json",
                "config/sub/../none", "./config/none", "config/../config/a.json"}) {
            Path path = Path.of(text);
            File file = new File(text);
            out += text + ":" + Files.exists(path) + "," + Files.notExists(path)
                + "," + Files.isDirectory(path) + "," + Files.isRegularFile(path)
                + "," + file.exists() + "," + file.isDirectory() + "," + file.isFile()
                + "," + at(file.getCanonicalPath()) + "," + realPath(path) + ";";
        }
        return out;
    }

    static String realPath(Path path) {
        try {
            return at(path.toRealPath().toString());
        } catch (IOException error) {
            return error.getClass().getSimpleName() + "(" + error.getMessage() + ")";
        }
    }

    public static String contents() throws IOException {
        setup();
        String out = Files.readString(Path.of("./config/a.json"))
            + Files.readString(Path.of("config/sub/../a.json"))
            + new String(Files.readAllBytes(Path.of("config/./a.json")))
            + Files.readAllLines(Path.of("./config/a.json"))
            + new File("config/sub/../a.json").length();
        try (BufferedReader reader = new BufferedReader(new FileReader("./config/a.json"))) {
            out += "," + reader.readLine();
        }
        try (var in = Files.newInputStream(Path.of("config/sub/../a.json"))) {
            out += "," + in.read();
        }
        try (BufferedReader reader = Files.newBufferedReader(Path.of("./config/a.json"))) {
            out += "," + reader.readLine();
        }
        return out;
    }

    /** The exception's text is the path as the mod spelled it. */
    public static String errors() throws IOException {
        setup();
        String out = "";
        try {
            Files.readString(Path.of("./config/none"));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        try {
            Files.newBufferedReader(Path.of("config/./none"));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        try {
            Files.createFile(Path.of("./config/../config/a.json"));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        try {
            Files.createDirectory(Path.of("./config/."));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        try {
            Files.delete(Path.of("./config/none"));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        try {
            Files.delete(Path.of("./config/sub/../one"));
        } catch (IOException error) {
            out += error.getClass().getSimpleName() + "(" + error.getMessage() + ");";
        }
        return out;
    }

    /** A listed child is the receiver's text, a slash and the name. */
    public static String listing() throws IOException {
        setup();
        String out = "";
        for (String text : new String[] {"./config/one", "config/sub/../one", "config/one/.",
                "./config/sub", "config/one/../sub/."}) {
            File[] files = new File(text).listFiles();
            String[] names = new File(text).list();
            out += names.length + "[";
            for (int i = 0; i < files.length; i++) {
                out += names[i] + "=" + files[i].getPath() + "," + Files.readString(files[i].toPath());
            }
            out += "];";
        }
        return out;
    }

    /** Creates, writes and deletes through dot segments, each read back by the plain name. */
    public static String changes() throws IOException {
        setup();
        Path made = Files.createDirectories(Path.of("./config/x/y"));
        String out = made + "," + Files.isDirectory(Path.of("config/x/y"));
        out += "," + Files.createDirectories(Path.of("./config"));
        out += "," + Files.createDirectories(Path.of("."));
        out += "," + Files.createDirectories(Path.of("config/."));
        out += "," + new File("./config").mkdirs() + "," + new File("config/sub/..").mkdirs()
            + "," + new File("config/.").mkdir() + "," + new File("config/sub/.").createNewFile();
        out += "," + new File("./config/x/../z").mkdir() + "," + new File("config/z").isDirectory();
        out += "," + new File("./config/new.txt").createNewFile()
            + "," + new File("config/new.txt").isFile();
        out += "," + Files.writeString(Path.of("config/sub/../w.txt"), "w")
            + "," + Files.readString(Path.of("config/w.txt"));
        out += "," + Files.write(Path.of("./config/b.txt"), new byte[] {'b'})
            + "," + Files.readString(Path.of("config/b.txt"));
        try (FileWriter writer = new FileWriter("./config/sub/../f.txt")) {
            writer.write("f");
        }
        out += "," + Files.readString(Path.of("config/f.txt"));
        try (var stream = Files.newOutputStream(Path.of("config/./o.txt"))) {
            stream.write('o');
        }
        out += "," + Files.readString(Path.of("config/o.txt"));
        Files.delete(Path.of("config/sub/../o.txt"));
        out += "," + Files.exists(Path.of("config/o.txt"));
        out += "," + new File("./config/f.txt").delete() + "," + new File("config/f.txt").exists();
        out += "," + Files.deleteIfExists(Path.of("./config/b.txt"));
        return out;
    }

    public static void main(String[] args) throws IOException {
        String answer = switch (args[0]) {
            case "spelling" -> spelling();
            case "reads" -> reads();
            case "contents" -> contents();
            case "errors" -> errors();
            case "listing" -> listing();
            default -> changes();
        };
        System.out.print(answer);
    }

    // Each call below is one the model cannot prove, over `setup`'s tree. It stays counted.
    public static void missingParent() { new File("config/none/../a.json").exists(); }
    public static void missingDot() { new File("config/none/.").exists(); }
    public static void fileParent() { Files.exists(Path.of("config/a.json/../a.json")); }
    public static void fileDot() { new File("config/a.json/.").exists(); }
    public static void outOfGame() { new File("../game/config").exists(); }
    public static void aboveGame() { Files.exists(Path.of("/horizon/game/config/../../x")); }
    public static void outsideRoots() { new File("/tmp/./x").exists(); }
    public static void rootDot() { new File("/./horizon/game/config").exists(); }
    public static void emptySegment() { new FileReaderHolder().open("config//a.json"); }
    public static void modsAbsolute() { new File("/horizon/game/./mods/x.jar").exists(); }
    public static void mkdirsAcrossMissing() { new File("config/none/../made").mkdirs(); }
    public static void createAcrossMissing() throws IOException {
        Files.createDirectories(Path.of("config/none/.."));
    }
    public static void deleteDirectoryDot() { new File("config/sub/.").delete(); }
    public static void filesDeleteDot() throws IOException { Files.delete(Path.of("config/sub/.")); }
    public static void deleteDotDot() throws IOException {
        Files.deleteIfExists(Path.of("config/sub/.."));
    }
    public static void lengthDot() { new File("config/sub/.").length(); }
    public static void uri() { Path.of("./config").toUri(); }

    static final class FileReaderHolder {
        void open(String path) {
            try {
                new FileReader(path);
            } catch (IOException error) {
                throw new AssertionError(error);
            }
        }
    }
}
"##;

const METHODS: [&str; 6] = [
    "spelling", "reads", "contents", "errors", "listing", "changes",
];

/// The JDK's answer for `method`, in a fresh game folder holding `config/`.
fn jdk(classes: &std::path::Path, method: &str) -> String {
    let game = classes.with_extension(format!("game-{method}"));
    let _ = std::fs::remove_dir_all(&game);
    std::fs::create_dir_all(game.join("config")).unwrap();
    let java = Command::new("java")
        .current_dir(&game)
        .arg("-cp")
        .arg(classes)
        .args(["demo.Probe", method])
        .output()
        .expect("java");
    assert!(
        java.status.success(),
        "{method}: {}",
        String::from_utf8_lossy(&java.stderr)
    );
    let _ = std::fs::remove_dir_all(&game);
    String::from_utf8(java.stdout).unwrap()
}

#[test]
fn dotted_paths_answer_as_the_jdk_does_and_keep_their_spelling() {
    let fixture = Fixture::build("file-dot-segments", &[("demo/Probe.java", PROBE)]);
    let work = std::env::temp_dir().join(format!("hnj-dot-segments-{}", std::process::id()));
    let classes = work.join("classes");
    std::fs::create_dir_all(classes.join("demo")).unwrap();
    let source = classes.join("demo/Probe.java");
    std::fs::write(&source, PROBE).unwrap();
    let javac = Command::new("javac")
        .args(["--release", "21", "-d"])
        .arg(&classes)
        .arg(&source)
        .output()
        .expect("javac");
    assert!(
        javac.status.success(),
        "{}",
        String::from_utf8_lossy(&javac.stderr)
    );
    let mut wrong = Vec::new();
    for method in METHODS {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let model = fixture.text_on(&mut host, method);
        let real = jdk(&classes, method).replace("$G", "/horizon/game");
        let model = model.replace("$G", "/horizon/game");
        if model != real || host.unknown_host_call_count() != 0 {
            wrong.push(format!(
                "{method}\n model {model}\n jdk   {real}\n counted {:?}",
                host.unknown_host_calls()
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_unproven_dot_segment_stays_counted() {
    let fixture = Fixture::build("file-dot-segments-counted", &[("demo/Probe.java", PROBE)]);
    let exists = "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";
    for (method, counted) in [
        ("missingParent", "java/io/File#exists()Z"),
        ("missingDot", "java/io/File#exists()Z"),
        ("fileParent", exists),
        ("fileDot", "java/io/File#exists()Z"),
        ("outOfGame", "java/io/File#exists()Z"),
        ("aboveGame", exists),
        ("outsideRoots", "java/io/File#exists()Z"),
        ("rootDot", "java/io/File#exists()Z"),
        (
            "emptySegment",
            "java/io/FileReader#<init>(Ljava/lang/String;)V",
        ),
        ("modsAbsolute", "java/io/File#exists()Z"),
        ("mkdirsAcrossMissing", "java/io/File#mkdirs()Z"),
        (
            "createAcrossMissing",
            "java/nio/file/Files#createDirectories(Ljava/nio/file/Path;[Ljava/nio/file/attribute/FileAttribute;)Ljava/nio/file/Path;",
        ),
        ("deleteDirectoryDot", "java/io/File#delete()Z"),
        (
            "filesDeleteDot",
            "java/nio/file/Files#delete(Ljava/nio/file/Path;)V",
        ),
        (
            "deleteDotDot",
            "java/nio/file/Files#deleteIfExists(Ljava/nio/file/Path;)Z",
        ),
        ("lengthDot", "java/io/File#length()J"),
        ("uri", "java/nio/file/Path#toUri()Ljava/net/URI;"),
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.text_on(&mut host, "reads");
        assert_eq!(host.unknown_host_call_count(), 0, "setup");
        let _ =
            fixture
                .jar
                .invoke_method_with_args("demo/Probe", method, "()V", None, &[], &mut host);
        let calls = host.unknown_host_calls();
        assert!(
            calls.iter().any(|(call, _)| call == counted),
            "{method}: {counted} not counted ({calls:?})"
        );
    }
}
