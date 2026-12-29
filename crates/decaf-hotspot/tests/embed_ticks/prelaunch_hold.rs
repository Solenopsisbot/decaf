//! `--fabric-hold-bootstrap-effects` on the embedded path (`embed::start_prepared`).
//!
//! The `ticks` report has no `fabric_bootstrap_hold`, so the hold is read from what the file
//! model counted. `preLaunch` asks only `Files.exists` and `main` asks only
//! `Files.isDirectory`, so each entrypoint's count has its own key.

use super::*;

/// Compile-only stand-ins. `PreLaunchEntrypoint` is also put last on the run's class path.
const DIFFICULTY: (&str, &str) = (
    "net/minecraft/world/Difficulty",
    "package net.minecraft.world; public enum Difficulty { PEACEFUL, EASY, NORMAL, HARD }",
);
const PRE_LAUNCH: (&str, &str) = (
    "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint",
    "package net.fabricmc.loader.api.entrypoint; public interface PreLaunchEntrypoint { \
     void onPreLaunch(); }",
);

/// One counted `<clinit>` callback: the bootstrap pass marks the files for it.
const BOOT: (&str, &str) = (
    "demo/mixin/Boot",
    r#"package demo.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "net.minecraft.world.Difficulty")
public class Boot {
    @Inject(method = "<clinit>", at = @At("HEAD"), remap = false)
    private static void write(CallbackInfo ci) throws Exception {
        java.nio.file.Files.writeString(java.nio.file.Path.of("config/first.toml"), "set");
    }
}
"#,
);

const MAIN: &str = r#"package demo;
import java.nio.file.Files;
import java.nio.file.Path;
public class Main {
    public static void early() throws Exception {
        BODY
        Files.exists(Path.of("config/first.toml"));
    }
    public static void later() {
        Files.isDirectory(Path.of("config/first.toml"));
    }
}
"#;

/// The pack whose `preLaunch` runs `body` before its file question, built under `dir`.
fn held_pack(inputs: &Inputs, dir: &Path, body: &str) -> PathBuf {
    let stubs = dir.join("stubs");
    javac(
        "",
        &sources(&dir.join("stub-src"), &[DIFFICULTY, PRE_LAUNCH]),
        &stubs,
    );
    let classes = dir.join("classes");
    let main = MAIN.replace("BODY", body);
    javac(
        &format!("{}:{}", stubs.display(), inputs.cp),
        &sources(&dir.join("src"), &[BOOT, ("demo/Main", &main)]),
        &classes,
    );
    let metadata = json!({"schemaVersion": 1, "id": "held", "version": "1.0.0",
        "mixins": ["boot.mixins.json"],
        "entrypoints": {"preLaunch": ["demo.Main::early"], "main": ["demo.Main::later"]}});
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, bytes) in [
        ("fabric.mod.json", metadata.to_string().into_bytes()),
        (
            "boot.mixins.json",
            br#"{"required":true,"package":"demo.mixin","mixins":["Boot"]}"#.to_vec(),
        ),
        (
            "demo/Main.class",
            fs::read(classes.join("demo/Main.class")).unwrap(),
        ),
        (
            "demo/mixin/Boot.class",
            fs::read(classes.join("demo/mixin/Boot.class")).unwrap(),
        ),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let jar = dir.join("held.jar");
    fs::write(&jar, zip.finish().unwrap().into_inner()).unwrap();
    jar
}

/// The start's counts of one `Files` member.
fn files_counted(report: &Value, member: &str) -> u64 {
    let wanted = format!("java/nio/file/Files#{member}(");
    report["start_counted"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.contains(&wanted))
        .map(|(_, count)| count.as_u64().unwrap())
        .sum()
}

/// One launch: the counts of `preLaunch`'s question and of `main`'s.
fn launch(inputs: &Inputs, dir: &Path, body: &str, extra: &[&str]) -> (u64, u64) {
    let jar = held_pack(inputs, dir, body);
    let inputs = Inputs {
        facts: inputs.facts.clone(),
        cp: format!("{}:{}", inputs.cp, dir.join("stubs").display()),
    };
    // The ordinary "fabric" profile starts at main and would never ask the first question.
    let report = ticks_with_kind(&inputs, &[jar], 1, extra, "preLaunch,main,server");
    eprintln!("{extra:?} {body:?}: {report}");
    assert_eq!(report["start"]["entrypoints"], 2, "{report}");
    assert_eq!(report["start"]["ran"], 2, "{report}");
    assert_eq!(report["start"]["failures"], 0, "{report}");
    (
        files_counted(&report, "exists"),
        files_counted(&report, "isDirectory"),
    )
}

/// The positive controls, the silent initializers and the loader calls are one test: a released
/// answer means something only while the same pack without a game use is held.
#[test]
fn held_bootstrap_effects_on_the_embedded_path() {
    let Some(inputs) = inputs() else { return };
    let work = Work(std::env::temp_dir().join(format!("decaf-embed-hold-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    const HOLD: &[&str] = &["--fabric-hold-bootstrap-effects"];

    // Without the option the mark is in force in both entrypoints.
    assert_eq!(launch(&inputs, &work.0.join("off"), "", &[]), (1, 1));
    // With it, `preLaunch` reads known files and `main` does not.
    assert_eq!(launch(&inputs, &work.0.join("clean"), "", HOLD), (0, 1));
    // Loader's own answers over its own objects run no game code.
    for (name, body) in [
        (
            "loader",
            r#"if (!net.fabricmc.loader.api.FabricLoader.getInstance().isModLoaded("held"))
                throw new AssertionError();"#,
        ),
        (
            "loader-metadata",
            r#"if (!net.fabricmc.loader.api.FabricLoader.getInstance().getModContainer("held")
                .get().getMetadata().getVersion().getFriendlyString().equals("1.0.0"))
                throw new AssertionError();"#,
        ),
        (
            // Two walks, one inside the other, and a key without entries.
            "loader-entrypoints",
            r#"var loader = net.fabricmc.loader.api.FabricLoader.getInstance();
                if (!loader.getEntrypointContainers("absent", Object.class).isEmpty())
                    throw new AssertionError();
                int seen = 0;
                for (var outer : loader.getEntrypointContainers("main", Object.class)) {
                    for (var inner : loader.getEntrypointContainers("preLaunch", Runnable.class)) {
                        if (inner.getProvider() != outer.getProvider()) throw new AssertionError();
                        seen++;
                    }
                }
                if (seen != 1) throw new AssertionError();"#,
        ),
        (
            "loader-path",
            r#"var held = net.fabricmc.loader.api.FabricLoader.getInstance()
                    .getModContainer("held").get();
                if (!held.findPath("fabric.mod.json").isPresent()
                    || held.findPath("absent").isPresent()) throw new AssertionError();"#,
        ),
    ] {
        assert_eq!(
            launch(&inputs, &work.0.join(name), body, HOLD),
            (0, 1),
            "{name}"
        );
    }
    for (name, body) in [
        (
            // The game is used between two steps of a proven walk.
            "loader-entrypoints-then-game",
            r#"var loader = net.fabricmc.loader.api.FabricLoader.getInstance();
                for (var entry : loader.getEntrypointContainers("main", Object.class)) {
                    net.minecraft.world.Difficulty.EASY.name();
                    entry.getProvider();
                }"#,
        ),
        (
            // Its root is a folder of the JDK's, and Decaf may refuse the name.
            "loader-java-path",
            r#"var java = net.fabricmc.loader.api.FabricLoader.getInstance()
                    .getModContainer("java").get();
                try { java.findPath("decaf-absent-from-every-jdk"); } catch (Throwable refused) {}"#,
        ),
        (
            // Answered, and not a member the hold has a proof for.
            "loader-unlisted",
            r#"net.fabricmc.loader.api.FabricLoader.getInstance().getModContainer("held")
                .get().getMetadata().getName();"#,
        ),
        (
            "loader-worker",
            "try { Thread t = new Thread(() -> \
             net.fabricmc.loader.api.FabricLoader.getInstance()); \
             t.start(); t.join(); } catch (Throwable refused) {}",
        ),
        (
            "loader-then-game",
            r#"net.fabricmc.loader.api.FabricLoader.getInstance().isModLoaded("held");
                net.minecraft.world.Difficulty.EASY.name();"#,
        ),
        (
            "enum",
            "if (net.minecraft.world.Difficulty.EASY == null) throw new AssertionError();",
        ),
        (
            "by-name",
            r#"Class.forName("net.minecraft.world.Difficulty");"#,
        ),
        (
            "worker",
            "try { Thread t = new Thread(() -> net.minecraft.world.Difficulty.EASY.name()); \
             t.start(); t.join(); } catch (Throwable refused) {}",
        ),
    ] {
        assert_eq!(
            launch(&inputs, &work.0.join(name), body, HOLD),
            (1, 1),
            "{name}"
        );
    }
}
