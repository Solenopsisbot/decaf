//! Small hand-written classes, compiled here, in jars as a launch has them.
use super::*;
use horizon_native_java::SkippedCode;
use std::io::Write;
use std::path::Path;
use std::process::Command;

/// Types a real launch has outside its mod jars. They are on the compiler's path only.
const OUTSIDE: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/fabricmc/loader/api/FabricLoader",
        "package net.fabricmc.loader.api; public interface FabricLoader {
           static FabricLoader getInstance() { return null; }
           java.nio.file.Path getConfigDir(); boolean isModLoaded(String id); }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixin",
        "package org.spongepowered.asm.mixin; public @interface Mixin { Class<?>[] value(); }",
    ),
    (
        "org/slf4j/LoggerFactory",
        "package org.slf4j; public class LoggerFactory {
           public static Logger getLogger(String name) { return null; } }",
    ),
    (
        "org/slf4j/Logger",
        "package org.slf4j; public interface Logger { String getName(); void info(String text); }",
    ),
    (
        "net/minecraft/Game",
        "package net.minecraft; public class Game { public void tick() {}
           public static void later(Runnable task) {} }",
    ),
];

const MAIN: (&str, &str) = (
    "a/Main",
    "package a; public class Main implements net.fabricmc.api.ModInitializer {
       public void onInitialize() { Config.load(); } }",
);
const CONFIG_CLASS: (&str, &str) = (
    "a/Config",
    "package a; import java.nio.file.*; public class Config {
       public static void load() { read(\"alpha.json\"); }
       static void read(String name) {
         Files.exists(net.fabricmc.loader.api.FabricLoader.getInstance().getConfigDir().resolve(name)); } }",
);
const ALPHA: &str = "/horizon/game/config/alpha.json";

struct Jar<'a> {
    classes: &'a [(&'a str, &'a str)],
    files: &'a [(&'a str, &'a str)],
}

const MAIN_METADATA: (&str, &str) = (
    "fabric.mod.json",
    r#"{"id":"alpha","entrypoints":{"main":["a.Main"]}}"#,
);

struct Launch {
    _work: tempfile::TempDir,
    reach: PathReach,
}

fn launch(jars: &[Jar], entries: &[&str]) -> Launch {
    let work = tempfile::tempdir().unwrap();
    let (source, out) = (work.path().join("src"), work.path().join("out"));
    std::fs::create_dir_all(&out).unwrap();
    let mut sources = Vec::new();
    for (name, text) in OUTSIDE
        .iter()
        .chain(jars.iter().flat_map(|jar| jar.classes))
    {
        let path = source.join(format!("{name}.java"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        sources.push(path);
    }
    let javac = std::env::var_os("JAVA_HOME")
        .map_or_else(|| "javac".into(), |home| Path::new(&home).join("bin/javac"));
    let made = Command::new(javac)
        .args(["-proc:none", "-d"])
        .arg(&out)
        .args(&sources)
        .output()
        .expect("a JDK to compile the test classes");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let mut paths = Vec::new();
    for (i, jar) in jars.iter().enumerate() {
        let path = work.path().join(format!("{i}.jar"));
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, _) in jar.classes {
            let (folder, simple) = name.rsplit_once('/').unwrap();
            for file in std::fs::read_dir(out.join(folder)).unwrap() {
                let file = file.unwrap();
                let found = file.file_name().into_string().unwrap();
                let top = found.trim_end_matches(".class").split('$').next().unwrap();
                if top == simple {
                    zip.start_file(format!("{folder}/{found}"), options)
                        .unwrap();
                    zip.write_all(&std::fs::read(file.path()).unwrap()).unwrap();
                }
            }
        }
        for (name, text) in jar.files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        paths.push(path.display().to_string());
    }
    let entries = entries.iter().map(|e| e.to_string());
    Launch {
        reach: PathReach::new(&paths, entries, true),
        _work: work,
    }
}

impl Launch {
    fn why(&self, path: &str) -> String {
        let mut state = self.reach.lock();
        match self.reach.known(&mut state, path) {
            Ok(()) => "known".to_owned(),
            Err(why) => why,
        }
    }

    fn roots(&self, name: &str) -> Vec<String> {
        let mut state = self.reach.lock();
        let roots = self.reach.roots(&mut state, name).unwrap();
        roots.into_iter().collect()
    }
}

/// The mod above with one more class, whose Mixin configuration lists it under `list`.
fn with_mixin(list: &str, class: &str) -> Launch {
    let config = format!(r#"{{"package":"a","{list}":["Woven"]}}"#);
    launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS, ("a/Woven", class)],
            files: &[MAIN_METADATA, ("alpha.mixins.json", &config)],
        }],
        &["a.Main"],
    )
}

#[test]
fn a_mods_own_file_is_known_until_code_is_skipped_after_its_entrypoint_started() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA],
        }],
        &["a.Main", "b.Main"],
    );
    l.reach.note_skipped();
    assert_ne!(l.why(ALPHA), "known", "nothing that leads there runs");
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known", "what was skipped cannot lead there");
    assert!(l.reach.spares(ALPHA));
    assert_ne!(l.why("/horizon/game/config/other.json"), "known");
    assert_ne!(l.why("/horizon/game/alpha.json"), "known");
    assert_ne!(l.why("/horizon/game/config"), "known");
    l.reach.note_skipped();
    assert_ne!(l.why(ALPHA), "known", "it may run code of the mod");
    assert!(!l.reach.spares(ALPHA));
}

#[test]
fn an_entrypoint_not_found_to_lead_to_the_file_is_not_answered() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA],
        }],
        &["a.Main", "b.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    l.reach.entrypoint_ends(true);
    assert_ne!(l.why(ALPHA), "known", "between two entrypoints");
    l.reach.entrypoint_starts("b.Main");
    assert_ne!(l.why(ALPHA), "known");
}

#[test]
fn an_entrypoint_that_failed_left_code_out() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    l.reach.entrypoint_ends(false);
    l.reach.entrypoint_starts("a.Main");
    assert_ne!(l.why(ALPHA), "known");
}

#[test]
fn a_counted_change_ends_the_proof_for_the_paths_it_can_reach() {
    let start = || {
        let l = launch(
            &[Jar {
                classes: &[MAIN, CONFIG_CLASS],
                files: &[MAIN_METADATA],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        l
    };
    let config = "/horizon/game/config".to_owned();
    let l = start();
    l.reach.note_changed(&[format!("{config}/beta.json")]);
    l.reach.note_made(std::slice::from_ref(&config));
    assert_eq!(l.why(ALPHA), "known");
    l.reach.note_made(&[format!("{ALPHA}/x")]);
    assert_ne!(l.why(ALPHA), "known");
    for changed in [vec![], vec![config], vec![format!("{ALPHA}/x")]] {
        let l = start();
        l.reach.note_changed(&changed);
        assert_ne!(l.why(ALPHA), "known", "{changed:?}");
    }
}

#[test]
fn a_mixin_that_leads_to_the_name_refuses_the_proof() {
    let class = "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven { void tick() { Config.load(); } }";
    let l = with_mixin("mixins", class);
    l.reach.entrypoint_starts("a.Main");
    assert!(
        l.why(ALPHA).contains("a/Woven leads to"),
        "{}",
        l.why(ALPHA)
    );
    // A server never applies one listed for the client.
    let l = with_mixin("client", class);
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
}

#[test]
fn a_text_that_ends_in_a_question_names_nothing() {
    let l = with_mixin(
        "mixins",
        "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven {
          static final org.slf4j.Logger LOG = org.slf4j.LoggerFactory.getLogger(\"alpha\");
          static boolean loaded(String id) {
            return net.fabricmc.loader.api.FabricLoader.getInstance().isModLoaded(id); }
          void tick() { if (loaded(\"alpha\")) LOG.info(\"alpha\"); } }",
    );
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
}

#[test]
fn a_name_put_together_from_the_mod_id_or_a_logger_is_found() {
    for text in ["\"alpha\"", "LOG.getName()"] {
        let l = with_mixin(
            "mixins",
            &format!(
                "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
                public class Woven {{
                  static final org.slf4j.Logger LOG = org.slf4j.LoggerFactory.getLogger(\"alpha\");
                  void tick() {{ Config.read({text} + \".json\"); }} }}"
            ),
        );
        l.reach.entrypoint_starts("a.Main");
        assert_ne!(l.why(ALPHA), "known", "{text}");
    }
}

#[test]
fn a_name_that_is_kept_or_handed_to_unknown_code_counts() {
    for body in [
        "String[] names = {\"alpha\"}; Config.read(names[0]);",
        "java.util.List.of(\"alpha\");",
        "java.util.function.Supplier<String> s = () -> \"alpha\"; s.get();",
    ] {
        let l = with_mixin(
            "mixins",
            &format!(
                "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
                public class Woven {{ void tick() {{ {body} }} }}"
            ),
        );
        l.reach.entrypoint_starts("a.Main");
        assert_ne!(l.why(ALPHA), "known", "{body}");
    }
}

#[test]
fn an_annotation_that_holds_the_name_counts() {
    let l = launch(
        &[Jar {
            classes: &[
                MAIN,
                CONFIG_CLASS,
                (
                    "a/Named",
                    "package a; import java.lang.annotation.*;
                    @Retention(RetentionPolicy.RUNTIME) public @interface Named { String value(); }",
                ),
                ("a/Data", "package a; @Named(\"alpha\") public class Data {}"),
                (
                    "a/Woven",
                    "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
                    public class Woven { Object tick() { return new Data(); } }",
                ),
            ],
            files: &[MAIN_METADATA],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert!(l.why(ALPHA).contains("a/Woven"), "{}", l.why(ALPHA));
}

#[test]
fn another_mod_that_names_the_file_shares_it() {
    let l = launch(
        &[
            Jar {
                classes: &[MAIN, CONFIG_CLASS],
                files: &[MAIN_METADATA],
            },
            Jar {
                classes: &[(
                    "b/Main",
                    "package b; public class Main implements net.fabricmc.api.ModInitializer {
                       public void onInitialize() { net.minecraft.Game.later(() -> look(\"alpha\")); }
                       static void look(String name) { new java.io.File(name).delete(); } }",
                )],
                files: &[(
                    "fabric.mod.json",
                    r#"{"id":"b","entrypoints":{"main":["b.Main"]}}"#,
                )],
            },
        ],
        &["b.Main", "a.Main"],
    );
    assert_eq!(l.roots("alpha.json"), ["a/Main", "b/Main"]);
    l.reach.entrypoint_starts("b.Main");
    l.reach.note_skipped();
    l.reach.entrypoint_ends(true);
    l.reach.entrypoint_starts("a.Main");
    assert_ne!(l.why(ALPHA), "known", "the skipped code may run the task");
}

#[test]
fn an_entrypoint_method_a_supertype_has_belongs_to_the_entrypoint() {
    let l = launch(
        &[Jar {
            classes: &[
                ("a/Main", "package a; public class Main extends Base { }"),
                (
                    "a/Base",
                    "package a; public class Base implements net.fabricmc.api.ModInitializer {
                       public void onInitialize() { Config.load(); } }",
                ),
                CONFIG_CLASS,
            ],
            files: &[MAIN_METADATA],
        }],
        &["a.Main"],
    );
    assert_eq!(l.roots("alpha.json"), ["a/Main"]);
}

#[test]
fn an_entrypoint_or_class_this_launch_does_not_run_refuses_the_proof() {
    let early = r#"{"id":"alpha","entrypoints":{"main":["a.Main"],"preLaunch":["a.Early"]}}"#;
    let named = r#"{"id":"alpha","entrypoints":{"main":["a.Main"]},"custom":{"x":"a.Early"}}"#;
    let class = (
        "a/Early",
        "package a; public class Early implements Runnable { public void run() { Config.load(); } }",
    );
    for (metadata, known) in [(early, false), (named, false), (MAIN_METADATA.1, true)] {
        let l = launch(
            &[Jar {
                classes: &[MAIN, CONFIG_CLASS, class],
                files: &[("fabric.mod.json", metadata)],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        assert_eq!(l.why(ALPHA) == "known", known, "{metadata}");
    }
}

#[test]
fn a_class_that_does_not_parse_refuses_every_path() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA, ("x/Broken.class", "no class")],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert_ne!(l.why(ALPHA), "known");
}

#[test]
fn every_folder_below_config_needs_its_own_proof() {
    let nested = (
        "a/Config",
        "package a; import java.nio.file.*; public class Config {
           public static void load() { Path.of(\"config\", \"alpha\", \"main.json\"); } }",
    );
    let path = "/horizon/game/config/alpha/main.json";
    let l = launch(
        &[Jar {
            classes: &[MAIN, nested],
            files: &[MAIN_METADATA],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(path), "known");
    assert_ne!(l.why("/horizon/game/config/beta/main.json"), "known");
}
