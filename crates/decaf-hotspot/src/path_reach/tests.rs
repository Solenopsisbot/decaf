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
           java.nio.file.Path getConfigDir(); boolean isModLoaded(String id);
           String getEntrypoints(String stage);
           <T> java.util.List<T> getEntrypoints(String stage, Class<? extends T> type); }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixin",
        "package org.spongepowered.asm.mixin; public @interface Mixin { Class<?>[] value(); }",
    ),
    (
        "org/spongepowered/asm/mixin/Unique",
        "package org.spongepowered.asm.mixin; public @interface Unique {}",
    ),
    (
        "org/spongepowered/asm/mixin/Overwrite",
        "package org.spongepowered.asm.mixin; public @interface Overwrite {}",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Inject",
        "package org.spongepowered.asm.mixin.injection; public @interface Inject { String[] method(); }",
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
    (
        "net/minecraft/resources/Identifier",
        "package net.minecraft.resources; public class Identifier {
           public static Identifier of(String path) { return null; } }",
    ),
    (
        "net/minecraft/Named",
        "package net.minecraft; public interface Named { net.minecraft.resources.Identifier id();
           static void add(Named one) {} }",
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
    r#"{"id":"alpha","entrypoints":{"main":["a.Main"]},"mixins":["alpha.mixins.json"]}"#,
);

const NO_MIXINS: (&str, &str) = ("alpha.mixins.json", r#"{"package":"a","mixins":[]}"#);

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
            files: &[MAIN_METADATA, NO_MIXINS],
        }],
        &["a.Main", "b.Main"],
    );
    l.reach.note_skipped();
    assert_ne!(l.why(ALPHA), "known", "nothing that leads there runs");
    assert!(!l.reach.spares(ALPHA) && !l.reach.spared());
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known", "what was skipped cannot lead there");
    assert!(l.reach.spares(ALPHA) && l.reach.spared());
    assert_ne!(l.why("/horizon/game/config/other.json"), "known");
    assert_ne!(l.why("/horizon/game/alpha.json"), "known");
    assert_ne!(l.why("/horizon/game/config"), "known");
    l.reach.note_skipped();
    assert_ne!(l.why(ALPHA), "known", "it may hold what the mod kept");
    assert!(!l.reach.spares(ALPHA));
}

/// The dispatch thread goes on while a mod thread asks: which of them is first decides nothing.
#[test]
fn a_mod_thread_relies_on_the_proof_only_before_the_first_entrypoint() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA, NO_MIXINS],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert!(l.reach.spares_for(ALPHA, false));
    assert!(!l.reach.spares_for(ALPHA, true));
    l.reach.entrypoint_ends(true);
    assert!(!l.reach.spares_for(ALPHA, true), "between two of them");
    let asked = l.reach.report();
    assert_eq!(asked[ALPHA], "known", "the other thread's row stays");
    assert!(asked[&format!("{ALPHA} (mod thread)")].contains("mod thread asks"));

    let plugin = (
        "a/Plugin",
        "package a; public class Plugin { public Plugin() { Config.load(); } }",
    );
    let config = r#"{"package":"a","mixins":[],"plugin":"a.Plugin"}"#;
    let plugin = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS, plugin],
            files: &[MAIN_METADATA, ("alpha.mixins.json", config)],
        }],
        &["a.Main"],
    );
    assert!(plugin.reach.spares_for(ALPHA, true), "Mixin's selection");
    plugin.reach.note_skipped();
    assert!(!plugin.reach.spares_for(ALPHA, true));
}

#[test]
fn a_refused_call_is_skipped_code() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA, NO_MIXINS],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
    l.reach.note_refused();
    assert_ne!(l.why(ALPHA), "known");
}

#[test]
fn a_part_of_a_longer_path_is_a_whole_name() {
    for (text, names) in [
        ("alpha/x", false),
        ("x/alpha", true),
        ("alpha.json/x", true),
        ("other/x", false),
    ] {
        let l = with_mixin(
            "mixins",
            &format!(
                "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
                public class Woven {{ void tick(String end) {{ Config.read(\"{text}\" + end); }} }}"
            ),
        );
        l.reach.entrypoint_starts("a.Main");
        assert_eq!(l.why(ALPHA) != "known", names, "{text}");
    }
}

#[test]
fn only_mixins_of_a_configuration_the_launch_applies_count() {
    let woven = (
        "a/Woven",
        "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven { void tick() { Config.load(); } }",
    );
    let adds = (
        "a/Adds",
        "package a; class Adds { Object name = \"other.mixins.json\"; }",
    );
    let main = r#"{"entrypoints":{"main":["a.Main"]}"#;
    let listed = r#"{"package":"a","mixins":["Woven"]}"#;
    let plugin = r#"{"package":"a","mixins":[],"plugin":"p.Plugin"}"#;
    for (mixins, config, class, applies) in [
        ("", listed, None, false),
        ("", listed, Some(adds), true),
        (r#","mixins":["other.mixins.json"]"#, listed, None, true),
        (r#","mixins":["other.mixins.json"]"#, plugin, None, true),
        (r#","mixins":["other.mixins.json"]"#, "{ // a", None, true),
        (
            r#","mixins":["other.mixins.json"]"#,
            "{\n// a\n\"package\":\"a\",\"mixins\":[\"None\",\n]\n}",
            None,
            false,
        ),
        // Valid, and nothing Mixin takes. A class may still have its name as a text.
        ("", "[\"a\"]", Some(adds), false),
        (r#","mixins":["missing.json"]"#, listed, None, true),
        (
            r#","mixins":[{"config":"other.mixins.json","environment":"client"}]"#,
            listed,
            None,
            false,
        ),
    ] {
        let metadata = format!("{main}{mixins}}}");
        let mut classes = vec![MAIN, CONFIG_CLASS, woven];
        classes.extend(class);
        let l = launch(
            &[Jar {
                classes: &classes,
                files: &[
                    ("fabric.mod.json", &metadata),
                    ("other.mixins.json", config),
                ],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        assert_eq!(l.why(ALPHA) != "known", applies, "{mixins} {config}");
    }
}

#[test]
fn an_entrypoint_not_found_to_lead_to_the_file_is_not_answered() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA, NO_MIXINS],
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
            files: &[MAIN_METADATA, NO_MIXINS],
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
                files: &[MAIN_METADATA, NO_MIXINS],
            }],
            &["a.Main"],
        );
        l.reach.note_changed(&[]);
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
        l.why(ALPHA).contains("a/Woven.tick > a/Config.load"),
        "{}",
        l.why(ALPHA)
    );
    // A server never applies one listed for the client.
    let l = with_mixin("client", class);
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
}

/// The Mixin's own methods run when something calls them. The target's code calls the others, and a
/// method without an annotation takes the place of the target's method of its name.
#[test]
fn a_mixins_own_method_is_led_to_by_its_callers() {
    for (body, into) in [
        ("@Unique private void own() { Config.load(); }", None),
        ("void alpha$own() { Config.load(); }", None),
        (
            "@Unique private void own() { Config.load(); } void alpha$own() { own(); }",
            None,
        ),
        (
            "@Unique private void own() { Config.load(); }
             @Inject(method = \"tick\") private void alpha$own() { own(); }",
            Some("tick"),
        ),
        (
            "@Unique private Runnable own() { return () -> Config.load(); }
             @Overwrite public void tick() { own(); }",
            Some("tick()V"),
        ),
        (
            "@Unique private void own() { Config.load(); } private void secret() { own(); }",
            Some("secret()V"),
        ),
        ("void $values() { Config.load(); }", Some("$values()V")),
        ("static { Config.load(); }", Some("<clinit>()V")),
    ] {
        let l = with_mixin(
            "mixins",
            &format!(
                "package a; import org.spongepowered.asm.mixin.*;
                import org.spongepowered.asm.mixin.injection.Inject;
                @Mixin(net.minecraft.Game.class) public class Woven {{ {body} }}"
            ),
        );
        l.reach.entrypoint_starts("a.Main");
        let why = l.why(ALPHA);
        match into {
            None => assert_eq!(why, "known", "{body}"),
            Some(into) => assert!(
                why.ends_with(&format!("into [\"net/minecraft/Game\"] {into}")),
                "{body}: {why}"
            ),
        }
    }
}

/// Another class can call the Mixin's own method through an interface the Mixin adds.
#[test]
fn a_mixins_own_method_may_be_called_through_an_interface() {
    let duck = (
        "a/Duck",
        "package a; public interface Duck { void alpha$own(); }",
    );
    let woven = (
        "a/Woven",
        "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven implements Duck { public void alpha$own() { Config.load(); } }",
    );
    let other = (
        "a/Other",
        "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Other { void tick() { ((Duck) (Object) this).alpha$own(); } }",
    );
    for (mixins, known) in [("\"Woven\"", true), ("\"Woven\",\"Other\"", false)] {
        let config = format!(r#"{{"package":"a","mixins":[{mixins}]}}"#);
        let l = launch(
            &[Jar {
                classes: &[MAIN, CONFIG_CLASS, duck, woven, other],
                files: &[MAIN_METADATA, ("alpha.mixins.json", &config)],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        assert_eq!(l.why(ALPHA) == "known", known, "{mixins}: {}", l.why(ALPHA));
    }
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

/// A Mixin handler with this body, and a class that keeps an identifier and is a map too.
fn with_kept(body: &str) -> Launch {
    let woven = format!(
        "package a; import net.minecraft.resources.Identifier;
        @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven {{ void tick() {{ {body} }} }}"
    );
    let kept = (
        "a/Kept",
        "package a; import net.minecraft.resources.Identifier;
        public class Kept extends java.util.HashMap<String, String> implements net.minecraft.Named {
          static Object[] all; Identifier id; Kept(Identifier id) { this.id = id; }
          public Identifier id() { return id; }
          public String get(Object key) { Config.read((String) key); return null; } }",
    );
    launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS, kept, ("a/Woven", &woven)],
            files: &[
                MAIN_METADATA,
                ("alpha.mixins.json", r#"{"package":"a","mixins":["Woven"]}"#),
            ],
        }],
        &["a.Main"],
    )
}

#[test]
fn a_name_that_is_kept_or_handed_to_unknown_code_counts() {
    for body in [
        "String[] names = {\"alpha\"}; Config.read(names[0]);",
        "java.util.List.of(\"alpha\").forEach(Config::read);",
        "Config.read(java.util.Map.of(\"key\", \"alpha\").get(\"key\"));",
        "java.util.Map<String, String> none = java.util.Map.of();
         Config.read(none.getOrDefault(\"key\", \"alpha\"));",
        "java.util.Map<String, String> own = new Kept(null); own.get(\"alpha\");",
        "Object[] all = new Object[1]; Kept.all = all; all[0] = \"alpha\";",
        "net.minecraft.Named kept = new Kept(Identifier.of(\"alpha\"));
         Config.read(kept.id().toString());",
        "java.util.function.Supplier<String> s = () -> \"alpha\"; s.get();",
    ] {
        let l = with_kept(body);
        l.reach.entrypoint_starts("a.Main");
        assert_ne!(l.why(ALPHA), "known", "{body}");
    }
}

#[test]
fn an_identifier_the_game_reads_names_nothing() {
    let l = with_kept("net.minecraft.Named.add(new Kept(Identifier.of(\"alpha\")));");
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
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
            files: &[
                MAIN_METADATA,
                (NO_MIXINS.0, r#"{"package":"a","mixins":["Woven"]}"#),
            ],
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
                files: &[MAIN_METADATA, NO_MIXINS],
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
            files: &[MAIN_METADATA, NO_MIXINS],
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

/// Who asks Fabric for the entrypoints of a stage makes their objects, and only those.
#[test]
fn who_asks_for_a_stage_makes_its_entrypoints() {
    let page = (
        "a/Page",
        "package a; public class Page implements Runnable { public void run() { Config.load(); } }",
    );
    let ask = |stage: &str| {
        format!(
            "net.fabricmc.loader.api.FabricLoader loader =
               net.fabricmc.loader.api.FabricLoader.getInstance();
             if (loader.isModLoaded(\"page\")) {{ {stage} }}"
        )
    };
    let helper = "ask(\"page\"); } void ask(String stage) {
        net.fabricmc.loader.api.FabricLoader.getInstance().getEntrypoints(stage);";
    let handle = "each(this::ask); } static void each(java.util.function.Consumer<String> to) {}
        void ask(String stage) {
          net.fabricmc.loader.api.FabricLoader.getInstance().getEntrypoints(stage);";
    let captured = "String stage = \"main\"; Runnable r = () ->
        net.fabricmc.loader.api.FabricLoader.getInstance().getEntrypoints(stage + \"\"); r.run();";
    for (stage, body, known) in [
        ("page", ask("loader.getEntrypoints(\"main\");"), true),
        ("page", ask("loader.getEntrypoints(\"page\");"), false),
        ("client", ask("loader.getEntrypoints(\"main\");"), true),
        ("client", ask("loader.getEntrypoints(\"client\");"), false),
        (
            "page",
            ask("loader.getEntrypoints(System.getenv(\"x\"));"),
            false,
        ),
        ("page", helper.to_owned(), false),
        ("other", helper.to_owned(), true),
        ("page", handle.to_owned(), false),
        ("other", captured.to_owned(), true),
    ] {
        let metadata = format!(
            r#"{{"id":"alpha","entrypoints":{{"main":["a.Main"],"{stage}":["a.Page"]}},
            "mixins":["alpha.mixins.json"]}}"#
        );
        let woven = format!(
            "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
            public class Woven {{ void tick() {{ {body} }} }}"
        );
        let l = launch(
            &[Jar {
                classes: &[MAIN, CONFIG_CLASS, page, ("a/Woven", &woven)],
                files: &[
                    ("fabric.mod.json", &metadata),
                    (NO_MIXINS.0, r#"{"package":"a","mixins":["Woven"]}"#),
                ],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        let why = l.why(ALPHA);
        assert_eq!(why == "known", known, "{stage}: {body}: {why}");
    }
}

/// Fabric makes an object of an entrypoint only for a type it has, and loads its class for any.
#[test]
fn a_stage_asked_for_another_type_makes_no_object_of_an_entrypoint() {
    let ask = |ty: &str| {
        format!(
            "net.fabricmc.loader.api.FabricLoader.getInstance()
               .getEntrypoints(System.getenv(\"x\"), {ty});"
        )
    };
    let made = "public class Page implements Runnable { public void run() { Config.load(); } }";
    let loaded = "public class Page implements Runnable { static { Config.load(); }
        public void run() {} }";
    let either = "System.nanoTime() > 0 ? Runnable.class : Comparable.class";
    let page = "\"a.Page\"";
    for (class, entry, ty, known) in [
        (made, page, "a.Other.class", true),
        (made, page, "a.Page.class", false),
        (made, page, "getClass()", false),
        (
            made,
            page,
            "System.nanoTime() > 0 ? a.Page.class : a.Other.class",
            false,
        ),
        (made, page, either, false),
        (loaded, page, "a.Other.class", false),
        (made, "\"a.Page::run\"", "a.Other.class", false),
        (
            made,
            r#"{"value":"a.Page","adapter":"x"}"#,
            "a.Other.class",
            false,
        ),
    ] {
        let metadata = format!(
            r#"{{"id":"alpha","entrypoints":{{"main":["a.Main"],"page":[{entry}]}},
            "mixins":["alpha.mixins.json"]}}"#
        );
        let woven = format!(
            "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
            public class Woven {{ void tick() {{ {} }} }}",
            ask(ty)
        );
        let class = format!("package a; {class}");
        let l = launch(
            &[Jar {
                classes: &[
                    MAIN,
                    CONFIG_CLASS,
                    ("a/Page", &class),
                    ("a/Other", "package a; public interface Other {}"),
                    ("a/Woven", &woven),
                ],
                files: &[
                    ("fabric.mod.json", &metadata),
                    (NO_MIXINS.0, r#"{"package":"a","mixins":["Woven"]}"#),
                ],
            }],
            &["a.Main"],
        );
        l.reach.entrypoint_starts("a.Main");
        let why = l.why(ALPHA);
        assert_eq!(why == "known", known, "{class} {entry} {ty}: {why}");
    }
}

#[test]
fn a_class_that_does_not_parse_refuses_every_path() {
    let l = launch(
        &[Jar {
            classes: &[MAIN, CONFIG_CLASS],
            files: &[MAIN_METADATA, NO_MIXINS, ("x/Broken.class", "no class")],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert_ne!(l.why(ALPHA), "known");
}

#[test]
fn the_entry_directly_below_config_decides() {
    let nested = (
        "a/Config",
        "package a; import java.nio.file.*; public class Config {
           public static void load() { Path.of(\"config\", \"alpha\", \"main.json\"); } }",
    );
    let path = "/horizon/game/config/alpha/main.json";
    let l = launch(
        &[Jar {
            classes: &[MAIN, nested],
            files: &[MAIN_METADATA, NO_MIXINS],
        }],
        &["a.Main"],
    );
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(path), "known");
    assert_ne!(l.why("/horizon/game/config/beta/main.json"), "known");
}

#[test]
fn a_collection_with_the_text_is_followed() {
    let l = with_mixin(
        "mixins",
        "package a; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Game.class)
        public class Woven { void tick() {
          String[] all = {\"beta\", \"alpha\"};
          if (java.util.Set.of(\"alpha\").contains(all[1])) tick();
          if (new java.util.HashMap<String, String>().get(\"alpha\") != null) tick();
          throw new IllegalStateException(\"alpha\"); } }",
    );
    l.reach.entrypoint_starts("a.Main");
    assert_eq!(l.why(ALPHA), "known");
}

/// Diagnosis over a real pack: `DECAF_PATH_REACH` names a file of `jar <path>`, `entry <class>`
/// and `ask <config name>` lines. Prints what leads to each name.
#[test]
#[ignore = "needs a pack on this machine"]
fn what_leads_to_the_names_of_a_pack() {
    let Some(list) = std::env::var_os("DECAF_PATH_REACH") else {
        return;
    };
    let list = std::fs::read_to_string(list).unwrap();
    let lines = |kind: &str| -> Vec<String> {
        let texts = list.lines().filter_map(|line| line.strip_prefix(kind));
        texts.map(|text| text.trim().to_owned()).collect()
    };
    let reach = PathReach::new(&lines("jar "), lines("entry "), true);
    let index = Index::read(&reach.jars, true).unwrap();
    println!("a configuration is not read: {:?}", index.metadata.unread);
    for name in lines("ask ") {
        let start = std::time::Instant::now();
        let roots = reach.roots(&mut reach.lock(), &name);
        println!("{name}\t{} ms\t{roots:?}", start.elapsed().as_millis());
        for (node, using) in Search::new(&reach, &index).naming(&name).unwrap() {
            println!("  named by {}.{} through {using}", node.0, node.1);
        }
    }
}
