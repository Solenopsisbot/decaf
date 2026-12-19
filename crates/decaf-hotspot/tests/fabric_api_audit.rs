//! Combined r20 and calls regression tests. Explicit --ignored runs require the pinned inputs.
//! A counted Properties writer can advance the file epoch before any audited entry.
use serde_json::{Value, json};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

/// The 17 audited members (`data/fabric-api-audit.json`), as `Entrypoints` names them.
const AUDITED: [&str; 17] = [
    "net.fabricmc.fabric.impl.attachment.AttachmentEntrypoint#onInitialize",
    "net.fabricmc.fabric.impl.attachment.sync.AttachmentSync#onInitialize",
    "net.fabricmc.fabric.impl.dimension.DimensionModificationImpl#onInitialize",
    "net.fabricmc.fabric.impl.event.interaction.InteractionEventsRouter#onInitialize",
    "net.fabricmc.fabric.impl.event.lifecycle.LifecycleEventsImpl#onInitialize",
    "net.fabricmc.fabric.impl.lookup.ApiLookupImpl#onInitialize",
    "net.fabricmc.fabric.impl.menu.Networking#onInitialize",
    "net.fabricmc.fabric.impl.networking.CommonPacketsImpl#init",
    "net.fabricmc.fabric.impl.networking.NetworkingImpl#init",
    "net.fabricmc.fabric.impl.particle.ExtendedBlockParticleOptionSync#onInitialize",
    "net.fabricmc.fabric.impl.recipe.ingredient.CustomIngredientInit#onInitialize",
    "net.fabricmc.fabric.impl.recipe.ingredient.CustomIngredientSync#onInitialize",
    "net.fabricmc.fabric.impl.recipe.sync.RecipeSyncImpl#onInitialize",
    "net.fabricmc.fabric.impl.registry.sync.FabricRegistryInit#onInitialize",
    "net.fabricmc.fabric.impl.resource.conditions.ResourceConditionsImpl#onInitialize",
    "net.fabricmc.fabric.impl.tag.TagInit#onInitialize",
    "net.fabricmc.fabric.impl.tag.convention.v2.TranslationConventionLogWarnings#onInitialize",
];

/// Answered from the file model before the epoch, counted after it.
const PROBE: &str = "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";

const LOOKUP: &str = "net/fabricmc/fabric/impl/lookup/ApiLookupImpl#onInitialize()V Other";
const REGISTRY: &str = "net/fabricmc/fabric/api/event/registry/DynamicRegistries#register(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)V Other";
const EARLY: &str = "fabric-api-probe"; // after fabric-api-lookup-api-v1, before fabric-biome-api-v1

struct Inputs {
    api: PathBuf,
    facts: PathBuf,
    /// Keep the runtime first and replace the build's shim jar with the release jar in place.
    cp: String,
}

fn minimal() -> bool {
    std::env::var("DECAF_AUDIT_MINIMAL_CP").as_deref() == Ok("1")
}

fn independent_setter() -> &'static str {
    if minimal() {
        "net/minecraft/resources/Identifier#CODECLcom/mojang/serialization/Codec; Other"
    } else {
        REGISTRY
    }
}

fn inputs() -> Inputs {
    let api = std::env::var_os("DECAF_FABRIC_API_JAR").expect("set DECAF_FABRIC_API_JAR");
    let cp = std::env::var("DECAF_FABRIC_CP").expect("set DECAF_FABRIC_CP");
    let shims = PathBuf::from(
        std::env::var_os("DECAF_MODMETA_SHIMS")
            .expect("DECAF_FABRIC_API_JAR is set but DECAF_MODMETA_SHIMS is not"),
    );
    let facts = shims.join("facts.txt");
    assert!(
        fs::read(&facts).unwrap().starts_with(
            // fdcd7c055's Fabric surface (docs/hotspot/shims.md, "Pinned releases"); 70d9b323f's
            // is refused by every launch path (facts::STALE_SURFACES).
            b"# decaf-shims 1 c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd\n"
        ),
        "{} is not the audited shim release (fabric_api_audit.rs pins its digest)",
        facts.display()
    );
    // The build's own shim jar swapped for the release's in its place (realpack-r20): Decaf's
    // runtime classes stay ahead of every shim, since the release has a stub of the Mixin
    // service's name (`MixinServiceKnot`) and Decaf's own must be the one found.
    let release_jar = shims.join("shims.jar").to_str().unwrap().to_owned();
    let cp = cp
        .split(':')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            if entry.ends_with("shims-fabric.jar") {
                release_jar.clone()
            } else {
                entry.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(":");
    assert!(
        cp.split(':').any(|entry| entry == release_jar),
        "the build's class path has no shims-fabric.jar to swap: {cp}"
    );
    Inputs {
        api: api.into(),
        facts,
        cp,
    }
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

/// `javac` of `sources` into `out` against `cp`, with the compiler's output on failure.
fn javac(cp: &str, sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "21", "-proc:none", "-cp", cp, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

fn zip(files: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn fixture_mod(
    work: &Path,
    inputs: &Inputs,
    id: &str,
    plugin: Option<&str>,
    extra: Option<(&str, &str)>,
    entries: Value,
) -> PathBuf {
    let mut meta = json!({
        "schemaVersion": 1, "id": id, "version": "1", "depends": {"fabric-api": "*"},
        "entrypoints": entries,
    });
    let src = work.join("src");
    let mut sources = vec![write(
        &src.join("fx/Main.java"),
        r#"package fx;
public final class Main implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        if (java.nio.file.Files.exists(java.nio.file.Path.of("config", "r20fixture.json")))
            throw new AssertionError("absent config exists");
    }
}"#,
    )];
    let mut files = Vec::new();
    if let Some((file, text)) = extra {
        sources.push(write(&src.join(file), text));
    }
    if let Some(body) = plugin {
        meta["mixins"] = json!(["fx.mixins.json"]);
        let config = if body == "mixin" {
            sources.push(write(&src.join("fx/mixin/LookupMixin.java"), r#"package fx.mixin;
@org.spongepowered.asm.mixin.Mixin(targets = "net.fabricmc.fabric.impl.lookup.ApiLookupImpl", remap = false)
public abstract class LookupMixin {}"#));
            json!({"mixins":["LookupMixin"]})
        } else {
            sources.push(write(
                &src.join("fx/mixin/DumpPlugin.java"),
                &r#"package fx.mixin;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
public final class DumpPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) { BODY }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#
                .replace("BODY", body),
            ));
            json!({"plugin":"fx.mixin.DumpPlugin","mixins":[]})
        };
        let mut config = config;
        config["required"] = json!(true);
        config["package"] = json!("fx.mixin");
        config["compatibilityLevel"] = json!("JAVA_21");
        files.push(("fx.mixins.json".into(), config.to_string().into_bytes()));
    }
    let classes = work.join("classes");
    javac(
        &format!("{}:{}", inputs.cp, inputs.api.display()),
        &sources,
        &classes,
    );
    for entry in walk(&classes) {
        let rel = entry
            .strip_prefix(&classes)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        files.push((rel, fs::read(&entry).unwrap()));
    }
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let path = work.join("fixture.jar");
    fs::write(&path, zip(files)).unwrap();
    path
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// One launch's evidence: the report, the audit's stderr lines, and the first epoch.
struct Launch {
    report: Value,
    /// `Entrypoints`'s audit lines: member -> reason.
    epoch_members: Vec<(String, String)>,
    first_epoch: Option<String>,
}

fn launch(inputs: &Inputs, work: &Path, label: &str, api: &Path, jar: &Path, kind: &str) -> Launch {
    let result = launch_report(inputs, work, label, api, jar, kind);
    // Minimal runs stop inside two initializers. Full launches must complete.
    let failed = result.report["failed"].as_array().unwrap();
    if minimal() {
        assert_eq!(
            failed.len(),
            if kind == "main,main" { 4 } else { 2 },
            "{label}: {failed:?}"
        );
        for pair in failed.as_chunks::<2>().0 {
            assert!(
                pair[0]
                    .as_str()
                    .unwrap()
                    .contains("Identifier#CODECLcom/mojang/serialization/Codec;"),
                "{pair:?}"
            );
            assert!(
                pair[1]
                    .as_str()
                    .unwrap()
                    .contains("com/mojang/brigadier/Message"),
                "{pair:?}"
            );
        }
    } else if kind == "main,main" {
        // The full class path lets the first biome initializer register its types.
        // The pinned API rejects the first duplicate on the second invocation.
        let duplicate = concat!(
            "main net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl: ",
            "java.lang.IllegalArgumentException: Biome modifier type already registered: ",
            "fabric:add_features (at net.fabricmc.fabric.impl.biome.modification.data.",
            "BiomeModifiersImpl.registerType(BiomeModifiersImpl.java:49))"
        );
        // The second main also reaches ModProtocolInit. It registers the
        // response before the request. The serverbound configuration
        // registry still holds the first response under this id.
        let response = concat!(
            "main net.fabricmc.fabric.impl.modprotocol.ModProtocolInit: ",
            "java.lang.IllegalArgumentException: Packet type Type[id=fabric:mod_protocol/response/v1] ",
            "is already registered! (at decaf.rt.Bridge.call(Native Method))"
        );
        assert_eq!(
            failed.as_slice(),
            &[json!(duplicate), json!(response)],
            "{label}"
        );
    } else {
        assert!(failed.is_empty(), "{label}: {failed:?}");
    }
    result
}

fn launch_report(
    inputs: &Inputs,
    work: &Path,
    label: &str,
    api: &Path,
    jar: &Path,
    kind: &str,
) -> Launch {
    let trace = work.join(format!("epoch-{label}.txt"));
    let game = work.join(format!("game-{label}"));
    fs::create_dir_all(&game).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .current_dir(&game)
        .env("DECAF_FABRIC_API_AUDIT_LOG", "1")
        .env("DECAF_EPOCH_TRACE", &trace)
        .args(["run", "--kind", kind, "--facts"])
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(jar)
        .arg(api)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report: Value = output
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice(line).ok())
        .unwrap_or_else(|| panic!("{label}: missing HotSpot JSON report: {stderr}"));
    assert!(output.status.success(), "{label}: {report}\n{stderr}");
    let prefix = "[decaf] Fabric API entrypoint ";
    let epoch_members = stderr
        .lines()
        .filter_map(|line| line.strip_prefix(prefix))
        .map(|rest| {
            let (member, reason) = rest
                .split_once(" counted with the file epoch: ")
                .unwrap_or_else(|| panic!("{label}: malformed audit line {rest}"));
            (member.to_owned(), reason.to_owned())
        })
        .collect();
    let first_epoch = fs::read_to_string(&trace)
        .ok()
        .and_then(|text| text.lines().next().map(str::to_owned));
    assert!(first_epoch.is_some(), "{label}: missing first epoch");
    eprintln!("{label}: {first_epoch:?}, vetoes={epoch_members:?}");
    Launch {
        report,
        epoch_members,
        first_epoch,
    }
}

impl Launch {
    fn counted(&self, member: &str) -> u64 {
        self.report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[0] == member)
            .map_or(0, |row| row[1].as_u64().unwrap())
    }

    /// Every audited member stays counted, whatever the audit decided: the entry only keeps
    /// the epoch unset.
    fn assert_all_counted(&self, label: &str) {
        self.assert_counts(label, 1);
    }

    fn assert_counts(&self, label: &str, expected: u64) {
        for member in AUDITED {
            let (class, method) = member.split_once('#').unwrap();
            let key = format!("{}#{method}()V", class.replace('.', "/"));
            assert_eq!(
                self.counted(&key),
                expected,
                "{label}: {key}: {}",
                self.report
            );
        }
    }

    /// The audit lines name exactly `members`, each with a reason containing `why`.
    fn assert_epoch_members(&self, label: &str, members: &[&str], why: &str) {
        let named: Vec<&str> = self.epoch_members.iter().map(|(m, _)| m.as_str()).collect();
        let mut want = members.to_vec();
        want.sort();
        let mut got = named.clone();
        got.sort();
        assert_eq!(got, want, "{label}: {:?}", self.epoch_members);
        for (member, reason) in &self.epoch_members {
            assert!(reason.contains(why), "{label}: {member}: {reason}");
        }
    }
}

fn fixture(id: &str, plugin: Option<&str>) -> (Inputs, tempfile::TempDir, PathBuf) {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        work.path(),
        &inputs,
        id,
        plugin,
        None,
        json!({"main":["fx.Main"]}),
    );
    (inputs, work, jar)
}

fn veto(label: &str, launch: &Launch, reason: &str) {
    launch.assert_all_counted(label);
    launch.assert_epoch_members(label, &AUDITED, reason);
    assert_eq!(launch.first_epoch.as_deref(), Some(LOOKUP));
    assert_eq!(launch.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn baseline() {
    let (i, w, jar) = fixture("r20fixture", None);
    let l = launch(&i, w.path(), "baseline", &i.api, &jar, "fabric");
    l.assert_all_counted("baseline");
    let uncertain: Vec<_> = [1, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
        .map(|index| AUDITED[index])
        .to_vec();
    l.assert_epoch_members("baseline", &uncertain, "bootstrap proof incomplete");
    assert_eq!(l.first_epoch.as_deref(), Some(independent_setter()));
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn between_lookup_and_biome() {
    let (i, w, jar) = fixture(EARLY, None);
    let l = launch(&i, w.path(), "early", &i.api, &jar, "main");
    l.assert_all_counted("early");
    assert_eq!(
        l.report["entrypoints"][0],
        "net.fabricmc.fabric.impl.lookup.ApiLookupImpl"
    );
    assert_eq!(l.report["entrypoints"][1], "fx.Main");
    assert_eq!(
        l.report["entrypoints"][2],
        "net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl"
    );
    assert_eq!(l.counted(PROBE), 0);
    assert_eq!(l.first_epoch.as_deref(), Some(independent_setter()));
    let rest: Vec<_> = AUDITED.into_iter().filter(|m| *m != AUDITED[5]).collect();
    l.assert_epoch_members("early", &rest, "before foreign code");
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn prior_unknown_survives() {
    let (i, w, jar) = fixture(
        EARLY,
        Some("System.setProperties(new java.util.Properties());"),
    );
    let l = launch(&i, w.path(), "prior", &i.api, &jar, "fabric");
    l.assert_all_counted("prior");
    assert_eq!(
        l.first_epoch.as_deref(),
        Some("java/lang/System#setProperties(Ljava/util/Properties;)V Other")
    );
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn mixin() {
    let (i, w, jar) = fixture("r20fixture", Some("mixin"));
    let l = launch(&i, w.path(), "mixin", &i.api, &jar, "fabric");
    veto("mixin", &l, "r20fixture");
    assert!(l.epoch_members.iter().any(|(m, r)| m == AUDITED[5]
        && r.contains("targets net/fabricmc/fabric/impl/lookup/ApiLookupImpl")));
}

const SETTER: &str =
    "java/util/Properties#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;";
const REMOVE: &str = "java/util/Properties#remove(Ljava/lang/Object;)Ljava/lang/Object;";
const SET: &str =
    r#"System.getProperties().setProperty("fabric.event.dumpInvokers","dumped-invokers");"#;
const TRANSIENT: &str = r#"
    var table = System.getProperties();
    table.setProperty("fabric.event.dumpInvokers","dumped-invokers");
    java.util.Map<Object,Object> alias = table;
    alias.remove("fabric.event.dumpInvokers");
    // Both mutations count. A boolean read of the tainted key would refuse in the
    // plugin and prevent the audited entries themselves from exercising the veto.
"#;

fn property_case(label: &str, body: &str) {
    let (i, w, jar) = fixture("r20fixture", Some(body));
    let l = launch(&i, w.path(), label, &i.api, &jar, "fabric");
    l.assert_all_counted(label);
    l.assert_epoch_members(label, &AUDITED, "fabric.event.dumpInvokers");
    let writes = matches!(body, SET | TRANSIENT);
    let first = if writes {
        format!("{SETTER} Other")
    } else if label == "reset" {
        // The process trace also includes pre-launch config-plugin analysis.
        assert_eq!(
            l.counted("java/lang/System#setProperties(Ljava/util/Properties;)V"),
            1
        );
        "java/lang/System#setProperties(Ljava/util/Properties;)V Pure".to_owned()
    } else {
        LOOKUP.to_owned()
    };
    assert_eq!(l.first_epoch.as_deref(), Some(first.as_str()), "{label}");
    assert_eq!(l.counted(SETTER), u64::from(writes), "{label}");
    assert_eq!(l.counted(REMOVE), u64::from(body == TRANSIENT), "{label}");
    assert_eq!(l.counted(PROBE), 1, "{label}");
    eprintln!(
        "{label}: all 17 vetoed, setter={}, alias remove={}, exists=1",
        l.counted(SETTER),
        l.counted(REMOVE)
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn property() {
    property_case("property", SET);
}
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn transient_property() {
    property_case("transient", TRANSIENT);
}
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn transient_initializer_refuses_before_alias_removal() {
    // Reading the tainted String during initialization stops config selection.
    // Exercise the alias without this read in transient_property.
    let body = format!(
        r#"{SET}
        try {{ Class.forName("net.fabricmc.fabric.impl.base.event.CombinedInvokerFactory"); }}
        catch (ClassNotFoundException e) {{ throw new AssertionError(e); }}"#
    );
    let (i, w, jar) = fixture("r20fixture", Some(&body));
    let l = launch_report(&i, w.path(), "initializer", &i.api, &jar, "fabric");
    let failures = l.report["failed"].as_array().unwrap();
    assert_eq!(failures.len(), 1, "{failures:?}");
    let reader = "java/lang/System#getProperty(Ljava/lang/String;)Ljava/lang/String;";
    let reason = failures[0].as_str().unwrap();
    assert!(
        reason.contains("mixin config selection") && reason.contains(reader),
        "{reason}"
    );
    assert_eq!(
        l.first_epoch.as_deref().unwrap_or_default(),
        format!("{SETTER} Other")
    );
    assert_eq!(l.counted(SETTER), 1);
    assert_eq!(l.counted(reader), 1);
    assert_eq!(l.counted(PROBE), 0);
    assert!(l.epoch_members.is_empty());
}
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn escape_alone() {
    property_case("escape", "System.getProperties();");
}
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn escape_survives_null_reset() {
    property_case(
        "reset",
        "System.getProperties(); System.setProperties(null);",
    );
}
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn bootstrap_plugin_without_mixin_rows() {
    let (i, w, jar) = fixture("r20fixture", Some(""));
    veto(
        "plugin",
        &launch(&i, w.path(), "plugin", &i.api, &jar, "fabric"),
        "unverified bootstrap",
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn repack() {
    let (inputs, w, jar) = fixture("r20fixture", None);
    let repacked = w.path().join("fabric-api-0.168.0+26.3.jar");
    {
        let mut archive = ZipArchive::new(fs::File::open(&inputs.api).unwrap()).unwrap();
        let mut files = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            if entry.is_dir() {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            files.push((entry.name().unwrap().into_owned(), bytes));
        }
        fs::write(&repacked, zip(files)).unwrap();
    }

    veto(
        "repack",
        &launch(&inputs, w.path(), "repack", &repacked, &jar, "fabric"),
        "not the audited",
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn duplicate_class() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "r20fixture",
        None,
        Some((
            "net/fabricmc/fabric/impl/lookup/ApiLookupImpl.java",
            r#"package net.fabricmc.fabric.impl.lookup;
public final class ApiLookupImpl implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        try { java.nio.file.Files.createFile(java.nio.file.Path.of("marker")); }
        catch (java.io.IOException e) { throw new AssertionError(e); }
    }
}"#,
        )),
        json!({"main":["fx.Main"]}),
    );
    veto(
        "duplicate",
        &launch(&i, w.path(), "duplicate", &i.api, &jar, "fabric"),
        "possible duplicate",
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn duplicate_declaration() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "aaa_probe",
        None,
        None,
        json!({"main":["net.fabricmc.fabric.impl.lookup.ApiLookupImpl","fx.Main"]}),
    );
    let l = launch(&i, w.path(), "declaration", &i.api, &jar, "fabric");
    assert_eq!(l.counted(LOOKUP.strip_suffix(" Other").unwrap()), 2);
    assert_eq!(
        l.epoch_members
            .iter()
            .filter(|(m, _)| m == AUDITED[5])
            .count(),
        2
    );
    assert_eq!(l.first_epoch.as_deref(), Some(LOOKUP));
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn repeated_stage() {
    let (i, w, jar) = fixture("r20fixture", None);
    let l = launch(&i, w.path(), "repeat", &i.api, &jar, "main,main");
    l.assert_counts("repeat", 2);
    l.assert_epoch_members("repeat", &AUDITED.repeat(2), "server main phase");
    assert_eq!(l.first_epoch.as_deref(), Some(LOOKUP));
    assert_eq!(l.counted(PROBE), 2);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn server_method_declaration_is_not_a_second_main() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "r20fixture",
        None,
        None,
        json!({"main":["fx.Main"],
        "server":["net.fabricmc.fabric.impl.networking.NetworkingImpl::init"]}),
    );
    let l = launch(&i, w.path(), "server", &i.api, &jar, "fabric");
    let owner = "net/fabricmc/fabric/impl/networking/NetworkingImpl#init()V";
    assert_eq!(l.counted(owner), 2);
    assert_eq!(
        l.epoch_members
            .iter()
            .filter(|(m, r)| m == AUDITED[8] && r.contains("canonical server main slot"))
            .count(),
        1
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn active_loader_and_prepared_inputs() {
    use decaf_hotspot::{
        embed,
        vm::{Vm, VmConfig},
    };
    let (i, clean_dir, clean) = fixture(EARLY, None);
    let dirty_dir = tempfile::tempdir().unwrap();
    let source = write(
        &dirty_dir.path().join("fx/Dirty.java"),
        r#"package fx;
public final class Dirty implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        System.getProperties().setProperty("fabric.event.dumpInvokers","dumped-invokers");
    }
}"#,
    );
    javac(&i.cp, &[source], dirty_dir.path());
    let plain = |class: &str, bytes: Vec<u8>| {
        let path = dirty_dir.path().join(format!("{class}.jar"));
        fs::write(&path,zip(vec![
            ("fabric.mod.json".into(),json!({"schemaVersion":1,"id":"plain","version":"1","entrypoints":{"main":[format!("fx.{class}")]}}).to_string().into_bytes()),
            (format!("fx/{class}.class"),bytes)
        ])).unwrap();
        path
    };
    let dirty = plain(
        "Dirty",
        fs::read(dirty_dir.path().join("fx/Dirty.class")).unwrap(),
    );
    let plain_clean = plain(
        "Main",
        fs::read(clean_dir.path().join("classes/fx/Main.class")).unwrap(),
    );
    let (_, _changed, changed) = fixture(EARLY, None);
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").unwrap();
    // Mixin permits one woven launch per JVM. Exercise both orders and the
    // changed-root control in separate processes, retaining each plain loader.
    let mutate = std::env::var_os("DECAF_TEST_CHANGED_AUDIT_ROOT").is_some();
    let woven_last = std::env::var_os("DECAF_TEST_WOVEN_LAST").is_some();
    const COMPLETED: &str = "prepared launch checks completed";
    if !mutate && !woven_last {
        for mode in ["DECAF_TEST_CHANGED_AUDIT_ROOT", "DECAF_TEST_WOVEN_LAST"] {
            let output = Command::new(std::env::current_exe().unwrap())
                .env(mode, "1")
                .args([
                    "--exact",
                    "active_loader_and_prepared_inputs",
                    "--ignored",
                    "--nocapture",
                ])
                .stderr(std::process::Stdio::inherit())
                .output()
                .unwrap();
            // An exact filter that matches zero tests also exits successfully.
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains(COMPLETED),
                "{mode} child exited with {}: {stdout}",
                output.status
            );
        }
    }
    let vm = Vm::create(&VmConfig::from_env(&i.cp).unwrap()).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: all JNI references stay on this attachment. Local references
        // retain previous loaders in both directions, with no reliance on GC.
        let mut env = unsafe { thread.raw_env() };
        let mut loaders = Vec::new();
        let sequence = if mutate {
            vec![&changed]
        } else if woven_last {
            vec![&dirty, &plain_clean, &dirty, &plain_clean, &clean]
        } else {
            vec![&clean, &dirty, &plain_clean, &dirty, &plain_clean]
        };
        for path in sequence {
            let mut jars = vec![path.display().to_string()];
            if path == &clean || path == &changed {
                jars.push(i.api.display().to_string());
            }
            let launch = embed::FabricLaunch {
                jars: &jars,
                kind: "main",
                facts: i.facts.to_str().unwrap(),
                resolver: &resolver,
                game_version: None,
            };
            let selection = embed::select_fabric(&mut env, &launch).unwrap();
            let prepared = std::thread::scope(|scope| {
                scope
                    .spawn(|| embed::prepare_fabric(&launch, selection))
                    .join()
                    .unwrap()
                    .unwrap()
            });
            if path == &changed {
                // Replace with a valid jar with identical declarations but different bytes.
                let mut bytes = fs::read(path).unwrap();
                bytes.extend_from_slice(b"changed");
                let replacement = path.with_extension("new");
                fs::write(&replacement, bytes).unwrap();
                fs::rename(replacement, path).unwrap();
            }
            eprintln!(
                "pid={} retained={} start_prepared={} woven={} changed={mutate}",
                std::process::id(),
                loaders.len(),
                path.display(),
                jars.len() == 2
            );
            let (start, mut session) =
                embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
            assert!(
                start.failures.iter().all(|f| minimal()
                    && (f.contains("Identifier#CODEC")
                        || f.contains("com/mojang/brigadier/Message"))),
                "{:?}",
                start.failures
            );
            eprintln!("ran={} failures={:?}", start.ran, start.failures);
            let counts = session.with_host(|host| host.unknown_host_calls()).unwrap();
            let count = |key: &str| counts.iter().find(|(k, _)| k == key).map_or(0, |(_, n)| *n);
            let escaped = env
                .call_static_method("decaf/rt/sandbox/Models", "propertiesEscaped", "()Z", &[])
                .unwrap()
                .z()
                .unwrap();
            assert_eq!(escaped, path == &dirty);
            assert_eq!(
                count(SETTER),
                usize::from(path == &dirty),
                "{}",
                path.display()
            );
            if jars.len() == 2 {
                if minimal() {
                    assert_eq!(start.failures.len(), 2);
                    assert!(
                        start.failures[0]
                            .contains("Identifier#CODECLcom/mojang/serialization/Codec;")
                    );
                    assert!(start.failures[1].contains("com/mojang/brigadier/Message"));
                }
                for member in AUDITED {
                    let (class, method) = member.split_once('#').unwrap();
                    let key = format!("{}#{method}()V", class.replace('.', "/"));
                    assert_eq!(count(&key), 1, "{key}");
                }
                eprintln!("all 17 audited members counted once");
                assert_eq!(count(LOOKUP.strip_suffix(" Other").unwrap()), 1);
                assert_eq!(
                    count(PROBE),
                    usize::from(mutate),
                    "{}: {counts:?}",
                    path.display()
                );
            } else {
                assert!(start.failures.is_empty());
                assert_eq!(start.ran, 1);
                if path == &plain_clean {
                    assert_eq!(count(PROBE), 0, "clean launch inherited a file count");
                }
            }
            eprintln!(
                "{} escaped={escaped}, exists count={}",
                path.display(),
                count(PROBE)
            );
            let loader = env
                .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
                .unwrap()
                .l()
                .unwrap();
            assert!(!loader.is_null());
            for old in &loaders {
                assert!(!env.is_same_object(old, &loader).unwrap());
            }
            loaders.push(loader);
            session.close(&mut env);
        }
        assert_eq!(loaders.len(), if mutate { 1 } else { 5 });
        eprintln!(
            "pid={} distinct loaders={}",
            std::process::id(),
            loaders.len()
        );
    }
    // SAFETY: the attachment, class paths and all sessions have been dropped.
    unsafe {
        vm.destroy().unwrap();
    }
    if mutate || woven_last {
        println!("{COMPLETED}");
    }
}

// Indigo's client plugin stops normal Mixin selection before any entrypoint.
// Omit the weaver explicitly to exercise both the side gate and unknown rows.
fn without_weaver(kind: &str, why: &str) {
    let (mut i, w, jar) = fixture("r20fixture", None);
    i.cp =
        i.cp.split(':')
            .filter(|p| !p.contains("sponge-mixin-"))
            .collect::<Vec<_>>()
            .join(":");
    veto(kind, &launch(&i, w.path(), kind, &i.api, &jar, kind), why);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn client_without_weaver() {
    without_weaver("main-client", "server main phase");
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn server_without_weaver() {
    without_weaver("main", "mixins are unknown");
}

/// Exercise a real selected module set. Each mode needs a fresh loader because
/// a failed <clinit> must stay failed for the rest of that launch.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries"]
fn transfer_initialization() {
    let inputs = inputs();
    for mode in ["Forward", "Reverse", "Conflict", "EarlyConflict"] {
        let work = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            work.path(),
            &inputs,
            "transferfixture",
            None,
            Some((
                "fx/TransferProbe.java",
                include_str!("fixtures/TransferProbe.java"),
            )),
            json!({"main":[format!("fx.TransferProbe${mode}"), "fx.Main"]}),
        );
        let result = launch(&inputs, work.path(), mode, &inputs.api, &jar, "fabric");
        result.assert_all_counted(mode);
        assert_eq!(result.counted(PROBE), 1, "fixture must have run");
        for row in result.report["unknown_host_calls"].as_array().unwrap() {
            let key = row[0].as_str().unwrap();
            assert!(
                !key.starts_with("net/fabricmc/fabric/api/lookup/")
                    && !key.starts_with("net/fabricmc/fabric/api/transfer/v1/item/ItemStorage#")
                    && !key.starts_with("net/fabricmc/fabric/api/transfer/v1/fluid/FluidStorage#")
                    && !key.starts_with("net/minecraft/world/level/block/ColorCollection#")
                    && !key
                        .starts_with("net/minecraft/world/level/block/LayeredCauldronBlock#LEVEL"),
                "{mode}: {row}"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries"]
fn block_entity_builder_snapshots_and_lookup_registration() {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        work.path(),
        &inputs,
        "blockfixture",
        None,
        Some((
            "fx/BlockEntityBuilderProbe.java",
            include_str!("fixtures/BlockEntityBuilderProbe.java"),
        )),
        json!({"main":["fx.BlockEntityBuilderProbe", "fx.Main"]}),
    );
    let result = launch(
        &inputs,
        work.path(),
        "blockentity",
        &inputs.api,
        &jar,
        "fabric",
    );
    result.assert_all_counted("blockentity");
    assert_eq!(result.counted(PROBE), 1);
    assert_eq!(
        result.counted("net/minecraft/world/level/block/entity/BlockEntityType#<init>(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V"),
        3,
        "all three superclass constructors must retain their accounting"
    );
    assert!(
        result.report["registrations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row["registry"] == "minecraft:block_entity_type" && row["id"] == "blockfixture:type"
            })
    );
    for row in result.report["unknown_host_calls"].as_array().unwrap() {
        let member = row[0].as_str().unwrap();
        assert!(
            !member.starts_with("net/fabricmc/fabric/api/object/builder/v1/block/entity/")
                && !member.starts_with("net/fabricmc/fabric/api/lookup/v1/block/")
                && !member.starts_with(
                    "net/fabricmc/fabric/impl/object/builder/ExtendedBlockEntityType#"
                ),
            "unexpected fallback {row}"
        );
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn simple_registry_gate() {
    const REGISTER: &str = "net/minecraft/core/registries/BuiltInRegistries#registerSimple(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/Registry;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let work = w.path();
    // Compile against the widened ABI used by mods. Neither this class nor
    // its SAM is packaged or placed on the launch class path.
    let api = work.join("widened");
    let source = write(
        &work.join("api/net/minecraft/core/registries/BuiltInRegistries.java"),
        r#"package net.minecraft.core.registries;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
public class BuiltInRegistries {
    public static final Registry<? extends Registry<?>> REGISTRY = null;
    public interface RegistryBootstrap<T> { Object run(Registry<T> registry); }
    public static native <T> Registry<T> registerSimple(ResourceKey<? extends Registry<T>> key, RegistryBootstrap<T> bootstrap);
}"#,
    );
    javac(&i.cp, &[source], &api);
    let probe = write(
        &work.join("src/fx/Reg.java"),
        r#"package fx;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.*;
import net.fabricmc.fabric.api.event.registry.RegistryEntryAddedCallback;
public class Reg {
    static ResourceKey<Registry<Object>> key(String id) {
        return ResourceKey.createRegistryKey(Identifier.fromNamespaceAndPath("regprobe", id));
    }
    static Object bootstrap(Registry<Object> r) { throw new AssertionError("eager bootstrap"); }
    static final ResourceKey<Registry<Object>> KEY = key("types");
    public static void mainProbe() {
        Registry<Object> reg = BuiltInRegistries.registerSimple(KEY, Reg::bootstrap);
        if (reg.key() != KEY)
            throw new AssertionError("registry changed key identity");
    }
    public static void probe() { BuiltInRegistries.registerSimple(key("extra"), Reg::bootstrap); }
    public static void locations() {
        Registry<Object> reg = BuiltInRegistries.registerSimple(KEY, Reg::bootstrap);
        var entry = new Reg();
        var id = Identifier.fromNamespaceAndPath("regprobe", "value");
        var holder = Registry.registerForHolder(reg, id, entry);
        if (holder.value() != entry) throw new AssertionError("holder lost its value");
        try { holder.key().identifier(); } catch (Throwable refused) { }
        reg.getResourceKey(entry);
    }
    public static void hooks() {
        Registry<Object> reg = BuiltInRegistries.registerSimple(key("types"), Reg::bootstrap);
        RegistryEntryAddedCallback.event(reg).register((raw, id, value) -> { throw new AssertionError(); });
        Registry.register(reg, Identifier.fromNamespaceAndPath("regprobe", "value"), new Reg());
        RegistryEntryAddedCallback.event(BuiltInRegistries.REGISTRY).register((raw, id, value) -> { throw new AssertionError(); });
        probe();
    }
    public static void refusal() {
        Registry<Object> reg = BuiltInRegistries.registerSimple(key("types"), Reg::bootstrap);
        var id = Identifier.fromNamespaceAndPath("regprobe", "absent");
        if (reg.containsKey(id)) throw new AssertionError("fresh registry");
        try { FileToIdConverter.json(null); } catch (Throwable expected) { }
        reg.containsKey(id);
    }
}"#,
    );
    let classes = work.join("classes");
    javac(&format!("{}:{}", api.display(), i.cp), &[probe], &classes);
    let meta = json!({"schemaVersion":1,"id":"regprobe","version":"1","depends":{"fabric-api":"*"},
        "accessWidener":"probe.accesswidener",
        "entrypoints":{"main":["fx.Reg::mainProbe"],"server":["fx.Reg::probe"],"preLaunch":["fx.Reg::probe"]}});
    let jar = work.join("fixture.jar");
    let widener = format!(
        "accessWidener v2 official\naccessible class net/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap\naccessible method {}\n",
        REGISTER.replace('#', " ").replace('(', " (")
    );
    let write_probe = |meta: &Value| {
        fs::write(
            &jar,
            zip(vec![
                ("fabric.mod.json".into(), meta.to_string().into_bytes()),
                ("probe.accesswidener".into(), widener.as_bytes().to_vec()),
                (
                    "fx/Reg.class".into(),
                    fs::read(classes.join("fx/Reg.class")).unwrap(),
                ),
            ]),
        )
        .unwrap();
    };
    write_probe(&meta);
    let main = launch(&i, work, "main", &i.api, &jar, "main");
    assert_eq!(main.counted(REGISTER), 0);
    let server = launch(&i, work, "server", &i.api, &jar, "fabric");
    // Conservative boundary. Registry Sync 8.0.7 actually defers freeze past
    // server entrypoints too. Only main is verified for the current answer.
    assert_eq!(server.counted(REGISTER), 1);
    let early = launch(&i, work, "early", &i.api, &jar, "preLaunch");
    assert_eq!(early.counted(REGISTER), 1);

    let mut archive = ZipArchive::new(fs::File::open(&i.api).unwrap()).unwrap();
    let mut files = Vec::new();
    let mut changed = false;
    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).unwrap();
        if entry.is_dir() {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.starts_with("META-INF/jars/fabric-registry-sync-v0-") && name.ends_with(".jar") {
            // Add one byte to the EOCD comment, leaving all entries intact.
            assert!(bytes.ends_with(&[0, 0]));
            let n = bytes.len();
            bytes[n - 2] = 1;
            bytes.push(b'x');
            changed = true;
        }
        files.push((name, bytes));
    }
    assert!(changed);
    let unpinned = work.join("repacked.jar");
    fs::write(&unpinned, zip(files)).unwrap();
    let other = launch_report(&i, work, "unpinned", &unpinned, &jar, "main");
    assert_eq!(other.counted(REGISTER), 1, "unpinned registry sync");

    let mut other_probe = meta;
    other_probe["entrypoints"] = json!({"main":["fx.Reg::hooks"]});
    write_probe(&other_probe);
    let hooks = launch(&i, work, "hooks", &i.api, &jar, "main");
    assert_eq!(hooks.counted(REGISTER), 1, "root listener");
    assert_eq!(hooks.counted("net/minecraft/core/Registry#register(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;"),1,"target listener");
    other_probe["entrypoints"] = json!({"main":["fx.Reg::locations"]});
    write_probe(&other_probe);
    let locations = launch_report(&i, work, "locations", &i.api, &jar, "main");
    assert_eq!(locations.counted(REGISTER), 0);
    // Both source paths reach the same retained Identifier on the JVM.
    // Returning a freshly reconstructed Identifier would lose that identity.
    for member in [
        "net/minecraft/resources/ResourceKey#identifier()Lnet/minecraft/resources/Identifier;",
        "net/minecraft/core/MappedRegistry#getResourceKey(Ljava/lang/Object;)Ljava/util/Optional;",
    ] {
        assert_eq!(
            locations.counted(member),
            1,
            "{member}: {}",
            locations.report
        );
    }
    other_probe["entrypoints"] = json!({"main":["fx.Reg::refusal"]});
    write_probe(&other_probe);
    let refused = launch_report(&i, work, "refused", &i.api, &jar, "main");
    assert_eq!(refused.counted(REGISTER), 0);
    assert!(
        refused.report["bridge_refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r.to_string().contains("missing file converter prefix")),
        "{}",
        refused.report
    );
    assert_eq!(
        refused.counted(
            "net/minecraft/core/MappedRegistry#containsKey(Lnet/minecraft/resources/Identifier;)Z"
        ),
        1,
        "{}",
        refused.report
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn root_registry_stream() {
    const STREAM: &str = "net/minecraft/core/Registry#stream()Ljava/util/stream/Stream;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
public class Roots {
    public static void probe() {
        var root = BuiltInRegistries.REGISTRY;
        var stream = root.stream();
        if (stream.isParallel() || stream == root.stream()) throw new AssertionError("fresh sequential stream");
        var split = stream.spliterator();
        if (split.characteristics() != 0 || split.estimateSize() != Long.MAX_VALUE)
            throw new AssertionError("Iterable spliterator");
        int[] visited = {0};
        var entries = root.stream().map(r -> { visited[0]++; return r; });
        if (visited[0] != 0) throw new AssertionError("eager root traversal");
        var values = entries.toList();
        String[] ids = "ORDER".split(",");
        if (visited[0] != ids.length || values.size() != ids.length) throw new AssertionError("root size");
        for (int i = 0; i < ids.length; i++) {
            var id = Identifier.parse(ids[i]);
            if (values.get(i) != root.getValue(id) || !values.get(i).key().identifier().equals(id))
                throw new AssertionError("wrong registry at " + i + " " + ids[i]);
        }
        if (values.get(0) != BuiltInRegistries.GAME_EVENT || values.get(4) != BuiltInRegistries.BLOCK
                || values.getLast() != BuiltInRegistries.TEST_FUNCTION)
            throw new AssertionError("static field identity");
        var source = root.stream();
        var provider = net.minecraft.core.HolderLookup.Provider.create((java.util.stream.Stream) source);
        if (provider.lookup(net.minecraft.core.registries.Registries.BLOCK).orElseThrow() != BuiltInRegistries.BLOCK
                || provider.lookup(net.minecraft.core.registries.Registries.BIOME).isPresent()
                || provider.listRegistryKeys().count() != values.size())
            throw new AssertionError("provider identity");
        try { source.count(); throw new AssertionError("unconsumed stream"); }
        catch (IllegalStateException expected) {}
        var ops = com.mojang.serialization.JsonOps.INSTANCE;
        com.mojang.serialization.DynamicOps<com.google.gson.JsonElement> context = provider.createSerializationContext(ops);
        if (context == null || context == provider.createSerializationContext(ops))
            throw new AssertionError("registry ops identity");
        var list = context.listBuilder();
        var record = context.mapBuilder();
        if (list.ops() != context || record.ops() != context || context.compressMaps() != ops.compressMaps()
                || context.empty() != ops.empty() || list.add(context.createInt(5)) != list
                || record.add("test", context.createInt(6)) != record
                || !list.build(context.empty()).getOrThrow().toString().equals("[5]")
                || !record.build(context.empty()).getOrThrow().toString().equals("{\"test\":6}"))
            throw new AssertionError("registry ops builder");
    }
}"#.replace("ORDER", &include_str!("fixtures/root-registry-order.txt").lines().collect::<Vec<_>>().join(","));
    let jar = fixture_mod(
        w.path(),
        &i,
        "rootprobe",
        None,
        Some(("fx/Roots.java", &source)),
        json!({"main":["fx.Roots::probe"],"server":["fx.Roots::probe"]}),
    );
    let main = launch(&i, w.path(), "roots", &i.api, &jar, "main");
    assert_eq!(main.counted(STREAM), 0);
    let server = launch_report(&i, w.path(), "rootslate", &i.api, &jar, "server");
    assert!(server.counted(STREAM) > 0);
}
