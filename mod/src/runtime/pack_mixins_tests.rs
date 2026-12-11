//! r20fix2: the interpreter runs no pack that has Mixin in it (`pack_mixins.rs`).
//!
//! One test per rule, (a) to (d), each on a jar where only that rule can fire, and a pack with no
//! Mixin that the rule leaves alone. Then the re-review's probes P1-P7
//! (`hj-scratch/rv20f/adversarial_r20f.rs`), each of which r20fix's allow-list let run
//! `ran-clean` with the unwoven answer: each pack is now refused, and refused again with every
//! Mixin config and declaration taken out, by its classes alone.
//!
//! Classes are compiled with javac against stubs that are never packaged, as a real mod is built
//! against Mixin without shipping it.

use super::*;
use std::io::Write as _;

/// Compile-time stubs (never packaged).
const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/fabricmc/loader/api/entrypoint/PreLaunchEntrypoint.java",
        "package net.fabricmc.loader.api.entrypoint; public interface PreLaunchEntrypoint { void onPreLaunch(); }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixins.java",
        "package org.spongepowered.asm.mixin; public final class Mixins { public static void addConfiguration(String configFile) {} }",
    ),
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
    ),
    (
        "org/spongepowered/asm/mixin/Pseudo.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Pseudo { }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/At.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value() default \"\"; String target() default \"\"; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/Redirect.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Redirect { String[] method(); At at(); }",
    ),
    (
        "org/objectweb/asm/tree/ClassNode.java",
        "package org.objectweb.asm.tree; public class ClassNode { }",
    ),
    (
        "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
        "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo { }",
    ),
    (
        "net/minecraft/server/level/ServerPlayer.java",
        "package net.minecraft.server.level; public class ServerPlayer { public void tick() {} }",
    ),
    (
        "net/minecraft/world/MenuProvider.java",
        "package net.minecraft.world; public interface MenuProvider { }",
    ),
];

/// The refusal's fixed prefix (`MixinRefusal`'s `Display`).
const PREFIX: &str = "the interpreter cannot apply Mixin, so it runs no pack with any: ";

/// A jar's entries: path and bytes.
type Entries = Vec<(String, Vec<u8>)>;

/// The zip of `entries`, in their order, deflated (or `stored`).
fn zip_of(entries: &[(String, Vec<u8>)], stored: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
    let method = if stored {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .large_file(false);
    for (name, body) in entries {
        zip.start_file(name.as_str(), options).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap();
    bytes
}

/// `zip_of`, deflated.
fn jar(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    zip_of(entries, false)
}

/// Text entries.
fn text(entries: &[(&str, &str)]) -> Entries {
    entries
        .iter()
        .map(|(name, body)| ((*name).to_owned(), body.as_bytes().to_vec()))
        .collect()
}

/// The class entries `sources` compile to (against [`STUBS`], which are not among them), sorted
/// by path. `tag` names the scratch directory.
fn classes(tag: &str, sources: &[(&str, &str)]) -> Entries {
    let root = std::env::temp_dir().join(format!("hnj-mixin-rule-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let write = |base: &std::path::Path, relative: &str, source: &str| {
        let path = base.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        path
    };
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| std::path::PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let compile = |out: &std::path::Path,
                   classpath: Option<&std::path::Path>,
                   sources: &[std::path::PathBuf]| {
        let mut command = std::process::Command::new(&javac);
        command.args(["--release", "17", "-nowarn", "-d"]).arg(out);
        if let Some(classpath) = classpath {
            command.arg("-cp").arg(classpath);
        }
        assert!(
            command
                .args(sources)
                .status()
                .expect("javac runs")
                .success(),
            "javac failed"
        );
    };
    let stubs: Vec<_> = STUBS
        .iter()
        .map(|(path, source)| write(&root.join("stub-src"), path, source))
        .collect();
    compile(&root.join("stubs"), None, &stubs);
    let paths: Vec<_> = sources
        .iter()
        .map(|(path, source)| write(&root.join("src"), path, source))
        .collect();
    let out = root.join("classes");
    compile(&out, Some(&root.join("stubs")), &paths);
    let mut found = Vec::new();
    let mut pending = vec![out.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path
                    .strip_prefix(&out)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    let _ = std::fs::remove_dir_all(&root);
    found
}

/// The rule over a pack of named jars.
fn refusal(jars: &[(&str, &[u8])]) -> Option<MixinRefusal> {
    pack_mixin_refusal(jars.iter().copied())
}

/// The rule over one jar.
fn refusal_of(name: &str, bytes: &[u8]) -> Option<MixinRefusal> {
    refusal(&[(name, bytes)])
}

/// Asserts that `found` is the refusal `(trigger, jar, detail)`, and that its message is the
/// prefix, the jar and the detail.
fn assert_refused(found: Option<MixinRefusal>, trigger: MixinTrigger, jar: &str, detail: &str) {
    let refusal = found.unwrap_or_else(|| panic!("not refused; expected {jar}: {detail}"));
    assert_eq!(
        (
            refusal.trigger,
            refusal.jar.as_str(),
            refusal.detail.as_str()
        ),
        (trigger, jar, detail),
    );
    assert_eq!(refusal.to_string(), format!("{PREFIX}{jar}: {detail}"));
}

/// `entries` with every Mixin config and declaration taken out: no `.json` but
/// `fabric.mod.json`, whose `mixins` field is removed. What is left is the jar's classes (and
/// nested jars, which this does not touch).
fn without_configs(entries: &[(String, Vec<u8>)]) -> Entries {
    entries
        .iter()
        .filter(|(name, _)| name == "fabric.mod.json" || !name.ends_with(".json"))
        .map(|(name, body)| {
            if name != "fabric.mod.json" {
                return (name.clone(), body.clone());
            }
            let mut metadata: serde_json::Value = serde_json::from_slice(body).unwrap();
            metadata.as_object_mut().unwrap().remove("mixins");
            (name.clone(), serde_json::to_vec(&metadata).unwrap())
        })
        .collect()
}

/// A Mixin-free Fabric mod: a main entrypoint against a Fabric API stub and a game class, a
/// recipe, a lang file, an icon, a manifest, assets.
fn plain_mod(id: &str) -> Entries {
    let mut entries = text(&[
        (
            "fabric.mod.json",
            &format!(
                r#"{{"schemaVersion":1,"id":"{id}","version":"1","entrypoints":{{"main":["{id}.Main"]}},"mixins":[]}}"#
            ),
        ),
        (
            "META-INF/MANIFEST.MF",
            "Manifest-Version: 1.0\r\nImplementation-Title: plain\r\n",
        ),
        (
            &format!("data/{id}/recipe/thing.json"),
            r##"{"type":"minecraft:crafting_shaped","pattern":["#"],"key":{"#":"minecraft:stick"},"result":{"id":"minecraft:stick"}}"##,
        ),
        (
            &format!("assets/{id}/lang/en_us.json"),
            r#"{"item.plain.thing":"Thing"}"#,
        ),
        // A JSON with `package` but no Mixin list, and one with `client` but no `package`.
        (
            "plain.package.json",
            r#"{"package":"not.mixin","name":"x"}"#,
        ),
        ("plain.client.json", r#"{"client":["a"],"server":["b"]}"#),
    ]);
    entries.push((
        format!("assets/{id}/icon.png"),
        vec![0x89, b'P', b'N', b'G'],
    ));
    entries.extend(classes(
        id,
        &[(
            &format!("{id}/Main.java"),
            &format!(
                "package {id}; public final class Main implements net.fabricmc.api.ModInitializer {{ public void onInitialize() {{ new net.minecraft.server.level.ServerPlayer().tick(); }} }}"
            ),
        )],
    ));
    entries
}

/// A pack with no Mixin anywhere, a nested jar and a NeoForge jar included, is not refused, and
/// it is a pack the interpreter reads (`NativeJar`).
#[test]
fn a_pack_without_mixin_is_not_refused() {
    let nested = jar(&plain_mod("inner"));
    let mut outer = plain_mod("outer");
    outer[0] = (
        "fabric.mod.json".to_owned(),
        br#"{"schemaVersion":1,"id":"outer","version":"1","entrypoints":{"main":["outer.Main"]},"jars":[{"file":"META-INF/jars/inner.jar"}]}"#.to_vec(),
    );
    outer.push(("META-INF/jars/inner.jar".to_owned(), nested));
    let outer = jar(&outer);
    let neoforge = jar(&text(&[(
        "META-INF/neoforge.mods.toml",
        "modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\nmodId=\"neo\"\nversion=\"1\"\n# [[mixins]] in a comment\n",
    )]));
    for bytes in [&outer, &neoforge] {
        NativeJar::from_bytes(bytes).expect("a jar the interpreter reads");
    }
    assert_eq!(
        refusal(&[("outer.jar", &outer), ("neo.jar", &neoforge)]),
        None
    );
}

/// (a) Loader metadata that declares Mixin configs refuses, though no config or mixin class is
/// in the jar: Fabric's `mixins` in either form, a `fabric.mod.json` that cannot be parsed, a
/// NeoForge `[[mixins]]` table or inline array, a manifest's `MixinConfigs`.
#[test]
fn rule_a_declared_configs_refuse() {
    let declared =
        |metadata: &str| refusal_of("a.jar", &jar(&text(&[("fabric.mod.json", metadata)])));
    assert_refused(
        declared(r#"{"schemaVersion":1,"id":"a","version":"1","mixins":["a.mixins.json"]}"#),
        MixinTrigger::DeclaredConfigs,
        "a.jar",
        r#"fabric.mod.json declares Mixin configs ("mixins": ["a.mixins.json"])"#,
    );
    assert_refused(
        declared(
            r#"{"schemaVersion":1,"id":"a","version":"1","mixins":[{"config":"a.mixins.json","environment":"client"}]}"#,
        ),
        MixinTrigger::DeclaredConfigs,
        "a.jar",
        r#"fabric.mod.json declares Mixin configs ("mixins": [{"config":"a.mixins.json","environment":"client"}])"#,
    );
    assert_refused(
        declared(r#"{"schemaVersion":1,"id":"a","version":"1","mixins":"a.mixins.json"}"#),
        MixinTrigger::DeclaredConfigs,
        "a.jar",
        r#"fabric.mod.json declares Mixin configs ("mixins": "a.mixins.json")"#,
    );
    assert_refused(
        declared("{\"schemaVersion\":1, // a comment\n\"id\":\"a\",\"version\":\"1\"}"),
        MixinTrigger::DeclaredConfigs,
        "a.jar",
        "fabric.mod.json cannot be parsed as a JSON object, so whether it declares Mixin configs is unknown",
    );
    assert_eq!(
        declared(r#"{"schemaVersion":1,"id":"a","version":"1","mixins":[]}"#),
        None
    );
    // A `[[mixins]]` table, and the same as an inline array.
    for line in [
        "[[mixins]]\nconfig=\"n.mixins.json\"\n",
        "mixins = [ { config = \"n.mixins.json\" } ]\n",
    ] {
        let bytes = jar(&text(&[(
            "META-INF/neoforge.mods.toml",
            &format!("modLoader=\"javafml\"\n[[mods]]\nmodId=\"n\"\n{line}"),
        )]));
        assert_refused(
            refusal_of("n.jar", &bytes),
            MixinTrigger::DeclaredConfigs,
            "n.jar",
            "META-INF/neoforge.mods.toml declares Mixin configs ([[mixins]])",
        );
    }
    let bytes = jar(&text(&[(
        "META-INF/MANIFEST.MF",
        "Manifest-Version: 1.0\r\nmixinconfigs: m.mixins.json\r\n",
    )]));
    assert_refused(
        refusal_of("m.jar", &bytes),
        MixinTrigger::DeclaredConfigs,
        "m.jar",
        "META-INF/MANIFEST.MF declares Mixin configs (MixinConfigs)",
    );
}

/// (b) A class that names Mixin's API refuses, with no config or declaration anywhere: a
/// `@Mixin` class, a caller of `Mixins.addConfiguration`, a `Class.forName` of it by its dotted
/// name, and a class the interpreter never loads (`module-info`, `package-info`, a
/// `META-INF/versions/` copy).
#[test]
fn rule_b_a_reference_to_mixin_refuses() {
    let compiled = classes(
        "rule-b",
        &[
            (
                "demo/mx/AMixin.java",
                "package demo.mx; @org.spongepowered.asm.mixin.Mixin(net.minecraft.server.level.ServerPlayer.class) public abstract class AMixin { }",
            ),
            (
                "demo/Adder.java",
                "package demo; public final class Adder { public static void add() { org.spongepowered.asm.mixin.Mixins.addConfiguration(\"late.mixins.json\"); } }",
            ),
            (
                "demo/Reflect.java",
                "package demo; public final class Reflect { public static Object get() throws Exception { return Class.forName(\"org.spongepowered.asm.mixin.Mixins\"); } }",
            ),
        ],
    );
    let class = |name: &str| {
        compiled
            .iter()
            .find(|(path, _)| path == name)
            .unwrap_or_else(|| panic!("{name} compiled"))
            .1
            .clone()
    };
    let metadata = (
        "fabric.mod.json".to_owned(),
        br#"{"schemaVersion":1,"id":"b","version":"1"}"#.to_vec(),
    );
    for (entry, bytes, shown) in [
        (
            "demo/mx/AMixin.class",
            class("demo/mx/AMixin.class"),
            "demo/mx/AMixin",
        ),
        ("demo/Adder.class", class("demo/Adder.class"), "demo/Adder"),
        (
            "demo/Reflect.class",
            class("demo/Reflect.class"),
            "demo/Reflect",
        ),
        (
            "module-info.class",
            class("demo/Adder.class"),
            "module-info",
        ),
        (
            "demo/package-info.class",
            class("demo/Adder.class"),
            "demo/package-info",
        ),
        (
            "META-INF/versions/21/demo/Adder.class",
            class("demo/Adder.class"),
            "META-INF/versions/21/demo/Adder",
        ),
    ] {
        let bytes = jar(&[metadata.clone(), (entry.to_owned(), bytes)]);
        assert_refused(
            refusal_of("b.jar", &bytes),
            MixinTrigger::MixinReference,
            "b.jar",
            &format!("class {shown} references Mixin (org/spongepowered/asm/mixin/)"),
        );
    }
}

/// (c) A JSON resource that reads as a Mixin config refuses, though nothing names it: strict
/// JSON with `"package"` and any of `"mixins"`, `"client"`, `"server"`, and the lenient forms
/// Mixin's Gson reads (comments, unquoted names, single quotes).
#[test]
fn rule_c_a_config_resource_refuses() {
    for (list, config) in [
        ("mixins", r#"{"package":"demo.mx","mixins":[]}"#),
        ("client", r#"{"package":"demo.mx","client":["A"]}"#),
        (
            "server",
            r#"{"required":true,"package":"demo.mx","server":["A"]}"#,
        ),
        (
            "lenient",
            "// a Gson-lenient config\n{ package: 'demo.mx.', mixins: ['A'], }",
        ),
    ] {
        let bytes = jar(&text(&[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"c","version":"1"}"#,
            ),
            ("nobody.names.this.json", config),
        ]));
        let found = refusal_of("c.jar", &bytes);
        assert!(found.is_some(), "{list}: not refused");
        assert_refused(
            found,
            MixinTrigger::ConfigResource,
            "c.jar",
            "resource nobody.names.this.json is a Mixin config (\"package\" with \"mixins\", \"client\" or \"server\")",
        );
    }
}

/// A stored jar whose one resource is `size` bytes of zeros, `size` past what fits in a nested
/// jar, plus `entries`.
fn padded(size: usize, entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut all = entries.to_vec();
    all.push(("assets/pad.bin".to_owned(), vec![0; size]));
    zip_of(&all, true)
}

/// (d) What the rule cannot read in full refuses, with no Mixin in it anywhere: a top-level file
/// that is no jar, a corrupt nested jar, a nested jar past the 4 MiB the interpreter keeps of
/// one, a jar holding nested jars whose resources pass the 32 MiB budget, an entry whose bytes
/// fail their check, nesting past the walk's depth, and more nested jars than it takes.
#[test]
fn rule_d_what_cannot_be_read_refuses() {
    let metadata = |id: &str| {
        (
            "fabric.mod.json".to_owned(),
            format!(r#"{{"schemaVersion":1,"id":"{id}","version":"1"}}"#).into_bytes(),
        )
    };
    let small = jar(&[metadata("small")]);

    let found = refusal_of("notajar.jar", b"not a zip").expect("refused");
    assert_eq!(
        (found.trigger, found.jar.as_str()),
        (MixinTrigger::Unreadable, "notajar.jar")
    );
    assert!(
        found.detail.starts_with("cannot be read as a jar: "),
        "{found}"
    );

    let outer = jar(&[
        metadata("outer"),
        (
            "META-INF/jars/bad.jar".to_owned(),
            b"PK not really".to_vec(),
        ),
    ]);
    let found = refusal_of("outer.jar", &outer).expect("refused");
    assert_eq!(
        (found.trigger, found.jar.as_str()),
        (MixinTrigger::Unreadable, "outer.jar!META-INF/jars/bad.jar")
    );
    assert!(
        found.detail.starts_with("cannot be read as a jar: "),
        "{found}"
    );

    // Past 4 MiB: the interpreter's NativeJar drops the entry, so the jar in it never loads.
    let big = padded(MAX_RESOURCE_BYTES, &[metadata("big")]);
    assert!(big.len() > MAX_RESOURCE_BYTES);
    let outer = jar(&[
        metadata("outer"),
        ("META-INF/jars/big.jar".to_owned(), big.clone()),
    ]);
    assert_refused(
        refusal_of("outer.jar", &outer),
        MixinTrigger::Unreadable,
        "outer.jar",
        &format!(
            "META-INF/jars/big.jar is {} bytes, past the {MAX_RESOURCE_BYTES}-byte limit of what the interpreter reads",
            big.len()
        ),
    );

    // Nine 3.9 MiB resources (each under the per-entry cap) beside a small nested jar: past the
    // 32 MiB budget NativeJar keeps per jar.
    let mut entries = vec![
        metadata("total"),
        ("META-INF/jars/small.jar".to_owned(), small.clone()),
    ];
    for index in 0..9 {
        entries.push((format!("assets/total/blob{index}.bin"), vec![0; 3_900_000]));
    }
    let total: usize = entries.iter().map(|(_, body)| body.len()).sum();
    assert!(total > MAX_RESOURCE_TOTAL);
    assert_refused(
        refusal_of("total.jar", &jar(&entries)),
        MixinTrigger::Unreadable,
        "total.jar",
        &format!(
            "holds nested jars and {total} bytes of resources, past the {MAX_RESOURCE_TOTAL}-byte budget the interpreter reads, so a nested jar may be left out"
        ),
    );

    // A stored class whose bytes no longer match their CRC.
    let mut stored = zip_of(
        &[
            metadata("crc"),
            (
                "demo/Broken.class".to_owned(),
                b"CAFEBABE-marker-0123456789".to_vec(),
            ),
        ],
        true,
    );
    let at = stored
        .windows(6)
        .position(|window| window == b"marker")
        .expect("the stored bytes");
    stored[at] ^= 0x20;
    let found = refusal_of("crc.jar", &stored).expect("refused");
    assert_eq!(
        (found.trigger, found.jar.as_str()),
        (MixinTrigger::Unreadable, "crc.jar")
    );
    assert!(
        found
            .detail
            .starts_with("demo/Broken.class cannot be read: "),
        "{found}"
    );

    // Nine levels of nesting below the top jar: the walk (`nested_jars.rs`) reads eight.
    let mut chain = small.clone();
    for level in (1..=nested_jars::MAX_NESTING + 1).rev() {
        chain = jar(&[
            metadata(&format!("level{level}")),
            (format!("l{level}.jar"), chain),
        ]);
    }
    let found = refusal_of("deep.jar", &chain).expect("refused");
    assert_eq!(found.trigger, MixinTrigger::Unreadable);
    assert!(
        found.detail.ends_with(&format!(
            "is nested more than {} jars deep, past what the interpreter reads",
            nested_jars::MAX_NESTING
        )),
        "{found}"
    );
    assert_eq!(
        found.jar.matches('!').count(),
        nested_jars::MAX_NESTING,
        "{found}"
    );

    // More nested jars than the walk takes.
    let mut many = vec![metadata("many")];
    for index in 0..=nested_jars::MAX_NESTED_JARS {
        many.push((format!("META-INF/jars/j{index}.jar"), small.clone()));
    }
    assert_refused(
        refusal_of("many.jar", &jar(&many)),
        MixinTrigger::Unreadable,
        "many.jar",
        &format!(
            "nested jar META-INF/jars/j{}.jar is past the {} nested jars the interpreter reads",
            nested_jars::MAX_NESTED_JARS,
            nested_jars::MAX_NESTED_JARS
        ),
    );
}

/// The first trigger of the pack names it, in pack order: a later jar's Mixin refuses the pack
/// even when the first jar is clean (the launchers refuse every jar with it).
#[test]
fn the_first_trigger_in_pack_order_is_named() {
    let clean = jar(&text(&[(
        "fabric.mod.json",
        r#"{"schemaVersion":1,"id":"clean","version":"1"}"#,
    )]));
    let declared = jar(&text(&[(
        "fabric.mod.json",
        r#"{"schemaVersion":1,"id":"m","version":"1","mixins":["m.mixins.json"]}"#,
    )]));
    let config = jar(&text(&[(
        "c.mixins.json",
        r#"{"package":"c","mixins":[]}"#,
    )]));
    let found = refusal(&[("a.jar", &clean), ("b.jar", &declared), ("c.jar", &config)]);
    assert_eq!(found.map(|refusal| refusal.jar), Some("b.jar".to_owned()));
    let found = refusal(&[("a.jar", &clean), ("c.jar", &config), ("b.jar", &declared)]);
    assert_eq!(found.map(|refusal| refusal.jar), Some("c.jar".to_owned()));
}

// ---- The re-review's probes (rv20f/adversarial_r20f.rs), P1-P7. ----

/// A mod `Target` whose `go()` returns 300 unless a mixin redirects it.
const TARGET: (&str, &str) = (
    "demo/Target.java",
    "package demo; public final class Target { static int three00() { return 300; } public static int go() { return three00(); } }",
);

/// A `@Redirect` mixin `<pkg>.<name>` on `Target.go()`, its target named by `annotation`.
fn redirect(package: &str, name: &str, annotation: &str) -> (String, String) {
    (
        format!("{}/{name}.java", package.replace('.', "/")),
        format!(
            "package {package}; import org.spongepowered.asm.mixin.Mixin; import org.spongepowered.asm.mixin.injection.*; @Mixin({annotation}) public abstract class {name} {{ @Redirect(method = \"go()I\", at = @At(value = \"INVOKE\", target = \"Ldemo/Target;three00()I\")) private static int rd() {{ return 11; }} }}"
        ),
    )
}

/// A config plugin `<pkg>.<name>`; `on_load` is its `onLoad` body.
fn plugin(package: &str, name: &str, on_load: &str, refmap: &str) -> (String, String) {
    (
        format!("{}/{name}.java", package.replace('.', "/")),
        format!(
            "package {package}; import java.util.*; public final class {name} {{ public void onLoad(String p) {{ {on_load} }} public String getRefMapperConfig() {{ return {refmap}; }} public boolean shouldApplyMixin(String t, String m) {{ return true; }} public void acceptTargets(Set<String> a, Set<String> b) {{}} public List<String> getMixins() {{ return null; }} public void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{}} public void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, org.spongepowered.asm.mixin.extensibility.IMixinInfo i) {{}} }}"
        ),
    )
}

/// `Main`, whose entrypoint reads `Target.go()`.
const MAIN: (&str, &str) = (
    "demo/Main.java",
    "package demo; public final class Main implements net.fabricmc.api.ModInitializer { public static int seen; public void onInitialize() { seen = Target.go(); } }",
);

/// A probe jar: `resources` first (as the probe wrote them), then the classes of `sources`.
fn probe(tag: &str, resources: &[(&str, &str)], sources: &[(String, String)]) -> Entries {
    let sources: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, body)| (path.as_str(), body.as_str()))
        .collect();
    let mut entries = text(resources);
    if !sources.is_empty() {
        entries.extend(classes(tag, &sources));
    }
    entries
}

fn owned(source: (&str, &str)) -> (String, String) {
    (source.0.to_owned(), source.1.to_owned())
}

/// Each probe pack is refused with `expected` (its first trigger), and refused again by its
/// classes alone (rule (b), on `mixin_class`) once every config and declaration is out.
fn assert_probe(
    name: &str,
    entries: &[(String, Vec<u8>)],
    expected: (MixinTrigger, &str),
    mixin_class: &str,
) {
    let found = refusal_of(name, &jar(entries)).unwrap_or_else(|| panic!("{name}: ran"));
    assert_eq!(
        (found.trigger, found.detail.as_str()),
        expected,
        "{name}: {found}"
    );
    let bare = without_configs(entries);
    assert_refused(
        refusal_of(name, &jar(&bare)),
        MixinTrigger::MixinReference,
        name,
        &format!("class {mixin_class} references Mixin (org/spongepowered/asm/mixin/)"),
    );
}

/// P1: no `"refmap"`, so Mixin reads the default `mixin.refmap.json`, which remaps a game target
/// to `demo.Target`. The allow-list saw a game target; the rule refuses on the declaration.
#[test]
fn probe_p1_default_refmap_is_refused() {
    let entries = probe(
        "p1",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p1","version":"1.0","entrypoints":{"main":["demo.Main"]},"mixins":["p1.mixins.json"]}"#,
            ),
            (
                "p1.mixins.json",
                r#"{"required":true,"package":"demo.mx","mixins":["RefMixin"]}"#,
            ),
            (
                "mixin.refmap.json",
                r#"{"mappings":{"demo/mx/RefMixin":{"net.minecraft.server.level.ServerPlayer":"Ldemo/Target;"}}}"#,
            ),
        ],
        &[
            owned(TARGET),
            redirect(
                "demo.mx",
                "RefMixin",
                "targets = \"net.minecraft.server.level.ServerPlayer\"",
            ),
            owned(MAIN),
        ],
    );
    assert_probe(
        "p1.jar",
        &entries,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["p1.mixins.json"])"#,
        ),
        "demo/mx/RefMixin",
    );
}

/// P2: a plugin's `getRefMapperConfig()` and a config's `refmapWrapper` remap targets.
#[test]
fn probe_p2_plugin_refmap_and_wrapper_are_refused() {
    let entries = probe(
        "p2",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p2","version":"1.0","entrypoints":{"main":["demo.Main"]},"mixins":["p2a.mixins.json","p2b.mixins.json"]}"#,
            ),
            (
                "p2a.mixins.json",
                r#"{"required":true,"package":"demo.mx","plugin":"demo.mx.RefPlugin","mixins":["PluginRefMixin"]}"#,
            ),
            (
                "custom.refmap.json",
                r#"{"mappings":{"demo/mx/PluginRefMixin":{"net.minecraft.server.level.ServerPlayer":"Ldemo/Target;"}}}"#,
            ),
            (
                "p2b.mixins.json",
                r#"{"required":true,"package":"demo.mx2","refmapWrapper":"MyWrapper","mixins":["WrapMixin"]}"#,
            ),
        ],
        &[
            owned(TARGET),
            redirect(
                "demo.mx",
                "PluginRefMixin",
                "targets = \"net.minecraft.server.level.ServerPlayer\"",
            ),
            plugin("demo.mx", "RefPlugin", "", "\"custom.refmap.json\""),
            redirect(
                "demo.mx2",
                "WrapMixin",
                "targets = \"net.minecraft.server.level.ServerPlayer\"",
            ),
            owned(MAIN),
        ],
    );
    assert_probe(
        "p2.jar",
        &entries,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["p2a.mixins.json","p2b.mixins.json"])"#,
        ),
        "demo/mx/PluginRefMixin",
    );
}

/// P3: a `"parent"` config nothing declares (P3a), and a child that inherits `required` (P3b).
#[test]
fn probe_p3_parent_configs_are_refused() {
    let p3a = probe(
        "p3a",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p3a","version":"1.0","entrypoints":{"main":["demo.Main"]},"mixins":["child.mixins.json"]}"#,
            ),
            (
                "child.mixins.json",
                r#"{"parent":"parent.mixins.json","package":"demo.child","mixins":[]}"#,
            ),
            (
                "parent.mixins.json",
                r#"{"required":true,"package":"demo.parent","mixins":["ParentMixin"]}"#,
            ),
        ],
        &[
            owned(TARGET),
            redirect("demo.parent", "ParentMixin", "demo.Target.class"),
            owned(MAIN),
        ],
    );
    assert_probe(
        "p3a.jar",
        &p3a,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["child.mixins.json"])"#,
        ),
        "demo/parent/ParentMixin",
    );
    // The parent alone, named by nothing at all, still refuses (rule c).
    let only_parent: Entries = without_configs(&p3a)
        .into_iter()
        .filter(|(name, _)| !name.ends_with(".class"))
        .chain(text(&[(
            "parent.mixins.json",
            r#"{"required":true,"package":"demo.parent","mixins":["ParentMixin"]}"#,
        )]))
        .collect();
    assert_refused(
        refusal_of("p3a.jar", &jar(&only_parent)),
        MixinTrigger::ConfigResource,
        "p3a.jar",
        "resource parent.mixins.json is a Mixin config (\"package\" with \"mixins\", \"client\" or \"server\")",
    );
    let p3b = probe(
        "p3b",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p3b","version":"1.0","mixins":["child.mixins.json"]}"#,
            ),
            (
                "child.mixins.json",
                r#"{"parent":"parent.mixins.json","package":"demo.child","mixins":["ChildMixin"]}"#,
            ),
            (
                "parent.mixins.json",
                r#"{"required":true,"package":"demo.parent","mixins":[]}"#,
            ),
        ],
        &[
            owned(TARGET),
            redirect("demo.child", "ChildMixin", "demo.Target.class"),
        ],
    );
    assert_probe(
        "p3b.jar",
        &p3b,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["child.mixins.json"])"#,
        ),
        "demo/child/ChildMixin",
    );
}

/// P4: `Mixins.addConfiguration` from a `preLaunch` entrypoint (P4a, no `mixins` declared at
/// all), from a config plugin's `onLoad` (P4b), and from another jar's plugin (P4c).
#[test]
fn probe_p4_programmatic_configurations_are_refused() {
    let p4a = probe(
        "p4a",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p4a","version":"1.0","entrypoints":{"preLaunch":["demo.Pre"],"main":["demo.Main"]}}"#,
            ),
            (
                "late.mixins.json",
                r#"{"required":true,"package":"demo.late","mixins":["LateMixin"]}"#,
            ),
        ],
        &[
            owned(TARGET),
            owned((
                "demo/Pre.java",
                "package demo; import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint; import org.spongepowered.asm.mixin.Mixins; public final class Pre implements PreLaunchEntrypoint { public void onPreLaunch() { Mixins.addConfiguration(\"late.mixins.json\"); } }",
            )),
            redirect("demo.late", "LateMixin", "demo.Target.class"),
            owned(MAIN),
        ],
    );
    assert_probe(
        "p4a.jar",
        &p4a,
        (
            MixinTrigger::ConfigResource,
            "resource late.mixins.json is a Mixin config (\"package\" with \"mixins\", \"client\" or \"server\")",
        ),
        "demo/Pre",
    );
    // With the late mixin's class gone too, `Pre` alone still refuses.
    let pre_only: Entries = without_configs(&p4a)
        .into_iter()
        .filter(|(name, _)| !name.starts_with("demo/late/"))
        .collect();
    assert_refused(
        refusal_of("p4a.jar", &jar(&pre_only)),
        MixinTrigger::MixinReference,
        "p4a.jar",
        "class demo/Pre references Mixin (org/spongepowered/asm/mixin/)",
    );
    let adder = plugin(
        "demo.boot",
        "AdderPlugin",
        "org.spongepowered.asm.mixin.Mixins.addConfiguration(\"late.mixins.json\");",
        "null",
    );
    let p4b = probe(
        "p4b",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p4b","version":"1.0","entrypoints":{"main":["demo.Main"]},"mixins":["boot.mixins.json"]}"#,
            ),
            (
                "boot.mixins.json",
                r#"{"required":true,"package":"demo.boot","plugin":"demo.boot.AdderPlugin","mixins":[]}"#,
            ),
            (
                "late.mixins.json",
                r#"{"required":true,"package":"demo.late","mixins":["LateMixin"]}"#,
            ),
        ],
        &[
            owned(TARGET),
            adder.clone(),
            redirect("demo.late", "LateMixin", "demo.Target.class"),
            owned(MAIN),
        ],
    );
    assert_probe(
        "p4b.jar",
        &p4b,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["boot.mixins.json"])"#,
        ),
        "demo/boot/AdderPlugin",
    );
    // P4c: jar A holds the target and runs; jar B's plugin adds a config targeting A. A alone is
    // clean; the pack of both is refused on B, so A never runs either.
    let a = jar(&probe(
        "p4c-a",
        &[(
            "fabric.mod.json",
            r#"{"schemaVersion":1,"id":"p4ca","version":"1.0","entrypoints":{"main":["demo.Main"]}}"#,
        )],
        &[owned(TARGET), owned(MAIN)],
    ));
    let b = probe(
        "p4c-b",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p4cb","version":"1.0","mixins":["boot.mixins.json"]}"#,
            ),
            (
                "boot.mixins.json",
                r#"{"required":true,"package":"demo.boot","plugin":"demo.boot.AdderPlugin","mixins":[]}"#,
            ),
            (
                "late.mixins.json",
                r#"{"required":true,"package":"demo.late","mixins":["LateMixin"]}"#,
            ),
        ],
        &[
            adder,
            // Jar A holds `demo.Target`, so B names it by string, as a cross-jar mixin does.
            redirect("demo.late", "LateMixin", "targets = \"demo.Target\""),
        ],
    );
    assert_eq!(refusal_of("p4c-a.jar", &a), None);
    let found = refusal(&[("p4c-a.jar", &a), ("p4c-b.jar", &jar(&b))]).expect("refused");
    assert_eq!(
        (found.trigger, found.jar.as_str()),
        (MixinTrigger::DeclaredConfigs, "p4c-b.jar")
    );
    assert_refused(
        refusal(&[("p4c-a.jar", &a), ("p4c-b.jar", &jar(&without_configs(&b)))]),
        MixinTrigger::MixinReference,
        "p4c-b.jar",
        "class demo/boot/AdderPlugin references Mixin (org/spongepowered/asm/mixin/)",
    );
}

/// P5: one config listed twice, `client` and `*`: the allow-list dropped the server side. The
/// rule has no side.
#[test]
fn probe_p5_duplicate_environments_are_refused() {
    let entries = probe(
        "p5",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p5","version":"1.0","mixins":[{"config":"p5.mixins.json","environment":"client"},{"config":"p5.mixins.json","environment":"*"}]}"#,
            ),
            (
                "p5.mixins.json",
                r#"{"required":true,"package":"demo.mx","mixins":["TMixin"]}"#,
            ),
        ],
        &[
            owned(TARGET),
            redirect("demo.mx", "TMixin", "demo.Target.class"),
        ],
    );
    assert_probe(
        "p5.jar",
        &entries,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": [{"config":"p5.mixins.json","environment":"client"},{"config":"p5.mixins.json","environment":"*"}])"#,
        ),
        "demo/mx/TMixin",
    );
}

/// P6: configs Mixin's Gson reads that Decaf's parser did not (a trailing-dot package, a
/// comment), and a config declared in one jar and stored in another.
#[test]
fn probe_p6_configs_decafs_parser_misread_are_refused() {
    let mixin = redirect("demo.mx", "TMixin", "demo.Target.class");
    for (tag, config) in [
        (
            "p6dot",
            r#"{"required":true,"package":"demo.mx.","mixins":["TMixin"]}"#,
        ),
        (
            "p6cmt",
            "// comment\n{\"required\":true,\"package\":\"demo.mx\",\"mixins\":[\"TMixin\"]}",
        ),
    ] {
        let metadata = format!(
            r#"{{"schemaVersion":1,"id":"{tag}","version":"1.0","mixins":["{tag}.mixins.json"]}}"#
        );
        let config_name = format!("{tag}.mixins.json");
        let entries = probe(
            tag,
            &[("fabric.mod.json", &metadata), (&config_name, config)],
            &[owned(TARGET), mixin.clone()],
        );
        assert_probe(
            &format!("{tag}.jar"),
            &entries,
            (
                MixinTrigger::DeclaredConfigs,
                format!(
                    r#"fabric.mod.json declares Mixin configs ("mixins": ["{tag}.mixins.json"])"#
                )
                .as_str(),
            ),
            "demo/mx/TMixin",
        );
        // The config alone, undeclared, in either form, refuses too (rule c).
        let config_only = jar(&text(&[(&config_name, config)]));
        assert_eq!(
            refusal_of("c.jar", &config_only).map(|refusal| refusal.trigger),
            Some(MixinTrigger::ConfigResource),
            "{tag}"
        );
    }
    let a = jar(&text(&[(
        "fabric.mod.json",
        r#"{"schemaVersion":1,"id":"p6a","version":"1.0","mixins":["shared.mixins.json"]}"#,
    )]));
    let b = jar(&probe(
        "p6b",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"p6b","version":"1.0"}"#,
            ),
            (
                "shared.mixins.json",
                r#"{"required":true,"package":"demo.mx","mixins":["TMixin"]}"#,
            ),
        ],
        &[owned(TARGET), mixin],
    ));
    assert_refused(
        refusal(&[("p6a.jar", &a), ("p6b.jar", &b)]),
        MixinTrigger::DeclaredConfigs,
        "p6a.jar",
        r#"fabric.mod.json declares Mixin configs ("mixins": ["shared.mixins.json"])"#,
    );
    // B alone, its config named by no jar: refused on the config itself.
    assert_refused(
        refusal_of("p6b.jar", &b),
        MixinTrigger::ConfigResource,
        "p6b.jar",
        "resource shared.mixins.json is a Mixin config (\"package\" with \"mixins\", \"client\" or \"server\")",
    );
}

/// P7: a mixin two jars deep (P7a), `@Pseudo` (P7b), interface mixins (P7c), and a nested jar
/// past 4 MiB (P7e). (P7d was the allow-list's own class list, which is gone.)
#[test]
fn probe_p7_nested_pseudo_interface_and_big_nested_jars_are_refused() {
    let leaf = probe(
        "p7-leaf",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"leaf","version":"1.0","mixins":["leaf.mixins.json"]}"#,
            ),
            (
                "leaf.mixins.json",
                r#"{"required":true,"package":"leaf.mx","mixins":["LeafMixin"]}"#,
            ),
        ],
        &[owned((
            "leaf/mx/LeafMixin.java",
            "package leaf.mx; import org.spongepowered.asm.mixin.Mixin; @Mixin(targets = \"outer.Target\") public abstract class LeafMixin {}",
        ))],
    );
    let nest = |leaf: Vec<u8>| {
        let mid = jar(&[
            (
                "fabric.mod.json".to_owned(),
                br#"{"schemaVersion":1,"id":"mid","version":"1.0","jars":[{"file":"META-INF/jars/leaf.jar"}]}"#.to_vec(),
            ),
            ("META-INF/jars/leaf.jar".to_owned(), leaf),
        ]);
        jar(&[
            (
                "fabric.mod.json".to_owned(),
                br#"{"schemaVersion":1,"id":"outer","version":"1.0","jars":[{"file":"META-INF/jars/mid.jar"}]}"#.to_vec(),
            ),
            ("META-INF/jars/mid.jar".to_owned(), mid),
        ])
    };
    let deep = "outer.jar!META-INF/jars/mid.jar!META-INF/jars/leaf.jar";
    assert_refused(
        refusal_of("outer.jar", &nest(jar(&leaf))),
        MixinTrigger::DeclaredConfigs,
        deep,
        r#"fabric.mod.json declares Mixin configs ("mixins": ["leaf.mixins.json"])"#,
    );
    assert_refused(
        refusal_of("outer.jar", &nest(jar(&without_configs(&leaf)))),
        MixinTrigger::MixinReference,
        deep,
        "class leaf/mx/LeafMixin references Mixin (org/spongepowered/asm/mixin/)",
    );

    let pseudo = probe(
        "p7-pseudo",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"pseudo","version":"1.0","mixins":["pseudo.mixins.json"]}"#,
            ),
            (
                "pseudo.mixins.json",
                r#"{"required":true,"package":"demo.mx","mixins":["PseudoMixin"]}"#,
            ),
        ],
        &[owned((
            "demo/mx/PseudoMixin.java",
            "package demo.mx; import org.spongepowered.asm.mixin.*; @Pseudo @Mixin(targets = \"com.optional.Absent\") public abstract class PseudoMixin {}",
        ))],
    );
    assert_probe(
        "pseudo.jar",
        &pseudo,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["pseudo.mixins.json"])"#,
        ),
        "demo/mx/PseudoMixin",
    );

    let iface = probe(
        "p7-iface",
        &[
            (
                "fabric.mod.json",
                r#"{"schemaVersion":1,"id":"iface","version":"1.0","mixins":["iface.mixins.json"]}"#,
            ),
            (
                "iface.mixins.json",
                r#"{"required":false,"package":"demo.mx","mixins":["GameIfaceMixin","ModIfaceMixin"]}"#,
            ),
        ],
        &[
            owned((
                "demo/ModIface.java",
                "package demo; public interface ModIface { default int x() { return 1; } }",
            )),
            owned((
                "demo/mx/GameIfaceMixin.java",
                "package demo.mx; import org.spongepowered.asm.mixin.Mixin; @Mixin(net.minecraft.world.MenuProvider.class) public interface GameIfaceMixin {}",
            )),
            owned((
                "demo/mx/ModIfaceMixin.java",
                "package demo.mx; import org.spongepowered.asm.mixin.Mixin; @Mixin(demo.ModIface.class) public interface ModIfaceMixin {}",
            )),
        ],
    );
    assert_probe(
        "iface.jar",
        &iface,
        (
            MixinTrigger::DeclaredConfigs,
            r#"fabric.mod.json declares Mixin configs ("mixins": ["iface.mixins.json"])"#,
        ),
        "demo/mx/GameIfaceMixin",
    );

    // P7e: the nested jar holds the mixin, but it is past 4 MiB, which the interpreter's own read
    // drops. The rule refuses it as unreadable before looking inside.
    let big = padded(MAX_RESOURCE_BYTES + 4096, &leaf);
    let outer = jar(&[
        (
            "fabric.mod.json".to_owned(),
            br#"{"schemaVersion":1,"id":"outerbig","version":"1.0","jars":[{"file":"META-INF/jars/big.jar"}]}"#.to_vec(),
        ),
        ("META-INF/jars/big.jar".to_owned(), big.clone()),
    ]);
    assert_refused(
        refusal_of("outer_big.jar", &outer),
        MixinTrigger::Unreadable,
        "outer_big.jar",
        &format!(
            "META-INF/jars/big.jar is {} bytes, past the {MAX_RESOURCE_BYTES}-byte limit of what the interpreter reads",
            big.len()
        ),
    );
}
