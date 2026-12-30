//! `Patch.stopMain` on a stand-in for the game's `Main`, defined and run by a real JVM
//! (docs/hotspot/real-startup.md). The real `Main` needs the user's own server jar; that test is
//! `tools/realstart/test.sh`.

use std::fs;
use std::path::Path;
use std::process::Command;

/// `java/decaf/rt/real/launch/Gate` as this test needs it: `stop` comes back, so that what follows
/// it is seen too.
const GATE: &str = r#"package decaf.rt.real.launch;
public final class Gate {
    public static void stop() { System.out.println("stop"); }
}
"#;

/// The cut code has a local variable in a slot nothing before it uses, a branch, a handler and a
/// type variable. The game's own `Main` is compiled with the same tables.
const MAIN: &str = r#"package game;
import java.util.List;
public class Main {
    public static class Settings { public Settings(String a) { System.out.println("settings"); } }
    public static class Late { public static void run(Object o) { System.out.println("late"); } }
    public static void main(String[] args) {
        String first = args[0];
        List<String> all = List.of(args);
        try {
            if (first.isEmpty()) return;
            System.out.println("before " + all.size());
            Settings settings = new Settings(first);
            for (String one : all) {
                long wide = one.length();
                List<Long> more = List.of(wide);
                if (wide > 1) Late.run(more);
            }
            Late.run(settings);
        } catch (IllegalStateException failed) {
            System.out.println("failed " + failed + first);
        }
    }
}
"#;

const CUT: &str = r#"import decaf.rt.real.launch.Patch;
import java.nio.file.Files;
import java.nio.file.Path;
public class Cut extends ClassLoader {
    public static void main(String[] args) throws Exception {
        byte[] given = Files.readAllBytes(Path.of(args[0], "game/Main.class"));
        byte[] cut = Patch.stopMain(given, new String[] {"game/Main$Late", "game/Main$Settings"}, "game/Main$Settings",
                Cut.class.getClassLoader());
        Class<?> main = new Cut().defineClass("game.Main", cut, 0, cut.length);
        try {
            main.getMethod("main", String[].class).invoke(null, (Object) new String[] {"a", "bc"});
            System.out.println("went on");
        } catch (java.lang.reflect.InvocationTargetException ended) {
            StackTraceElement at = ended.getCause().getStackTrace()[0];
            System.out.println(ended.getCause().getClass().getName() + " at line " + at.getLineNumber());
        }
        try {
            Patch.stopMain(given, new String[] {"java/util/List"}, "game/Main$Settings", Cut.class.getClassLoader());
        } catch (IllegalStateException refused) {
            System.out.println(refused.getMessage());
        }
    }
}
"#;

fn run(command: &mut Command) -> String {
    let out = command.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{command:?}\n{text}{said}");
    text
}

#[test]
fn a_main_compiled_with_debug_tables_is_cut_and_runs_to_the_stop() {
    let work = std::env::temp_dir().join(format!("decaf-real-startup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let classes = work.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let patch = Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/real/launch/Patch.java");
    let mut sources = vec![patch];
    for (name, text) in [("Gate", GATE), ("Main", MAIN), ("Cut", CUT)] {
        let file = work.join(format!("{name}.java"));
        fs::write(&file, text).unwrap();
        sources.push(file);
    }
    run(Command::new("javac")
        .args(["-g", "--release", "25", "-d"])
        .arg(&classes)
        .args(&sources));
    let said = run(Command::new("java")
        .arg("-cp")
        .arg(&classes)
        .arg("Cut")
        .arg(&classes));
    fs::remove_dir_all(&work).unwrap();
    let line = MAIN
        .lines()
        .position(|l| l.contains("new Settings("))
        .unwrap()
        + 1;
    assert_eq!(
        said,
        format!(
            "before 2\nstop\njava.lang.NullPointerException at line {line}\n\
             the game's main still names java/util/List\n"
        )
    );
}
