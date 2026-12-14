//! Realpack-r20 (`src/fabric_api_audit.rs`, docs/hotspot/fabric-api-audit.md): the audited Fabric
//! API entrypoints in a real launch. Each launch holds the pinned Fabric API 0.168.0+26.3 jar and
//! one small fixture mod, and asks two things of it: which audited members were counted with the
//! file epoch (`DECAF_FABRIC_API_AUDIT_LOG`, one stderr line per member and reason), and which
//! counted call set the epoch first (`DECAF_EPOCH_TRACE`, the first member only).
//!
//! The inputs are `fabric_runes`'s: DECAF_FABRIC_API_JAR (`tools/fabric_api.py fetch DIR`),
//! DECAF_MODMETA_SHIMS (the pinned shim release: `shims.jar` and its `facts.txt`) and
//! DECAF_FABRIC_CP (runtime classes and real libraries, Mixin among them). Without them the test
//! says so and passes, as `fabric_runes` does.
//!
//! The fixtures:
//! - `baseline`: a mod with a main entrypoint and nothing else. Every condition holds, so no
//!   audited member sets the epoch (the first epoch comes from a Fabric API entrypoint Decaf
//!   runs, `BiomeModifiersImpl`; see the test).
//! - `mixin`: the same mod with a mixin into `ApiLookupImpl`, a class in `ApiLookupImpl#onInitialize`'s
//!   closure. That member counts with the epoch; it is the first epoch in the launch.
//! - `property`: a mixin config plugin puts `fabric.event.dumpInvokers` into
//!   `System.getProperties()` before any entrypoint, without a counted call. Every member counts
//!   with the epoch, because the dump path writes files.
//! - `version`: the baseline mod with a repacked Fabric API jar, the same classes under another
//!   SHA-256. Every member counts with the epoch.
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

/// The fixture mod's own file call, after every Fabric API entrypoint (it depends on
/// `fabric-api`): answered from the file model before the epoch, counted after it.
const PROBE: &str = "java/nio/file/Files#exists(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z";

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Inputs {
    api: PathBuf,
    facts: PathBuf,
    /// The launch class path: the release's shim jar, then DECAF_FABRIC_CP without the build's.
    cp: String,
}

fn inputs() -> Option<Inputs> {
    let (Some(api), Some(cp)) = (
        std::env::var_os("DECAF_FABRIC_API_JAR"),
        std::env::var("DECAF_FABRIC_CP").ok(),
    ) else {
        eprintln!("skipped: DECAF_FABRIC_API_JAR and DECAF_FABRIC_CP are unset");
        return None;
    };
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
    Some(Inputs {
        api: api.into(),
        facts,
        cp,
    })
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

/// The fixture mod `r20fixture`: a main entrypoint that probes a file, plus the mixin config
/// `mixins` (`None`: no config).
fn fixture_mod(work: &Path, classes: &Path, name: &str, mixins: Option<&str>) -> PathBuf {
    let mut meta = json!({
        "schemaVersion": 1, "id": "r20fixture", "version": "1",
        "depends": {"fabric-api": "*"},
        "entrypoints": {"main": ["fx.Main"]},
    });
    let mut files = Vec::new();
    for entry in walk(classes) {
        let rel = entry
            .strip_prefix(classes)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        files.push((rel, fs::read(&entry).unwrap()));
    }
    if let Some(config) = mixins {
        meta["mixins"] = json!(["r20fixture.mixins.json"]);
        files.push(("r20fixture.mixins.json".into(), config.as_bytes().to_vec()));
    }
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let path = work.join(name);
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

fn launch(inputs: &Inputs, work: &Path, label: &str, api: &Path, jar: &Path) -> Launch {
    let trace = work.join(format!("epoch-{label}.txt"));
    let game = work.join(format!("game-{label}"));
    fs::create_dir_all(&game).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .current_dir(&game)
        .env("DECAF_FABRIC_API_AUDIT_LOG", "1")
        .env("DECAF_EPOCH_TRACE", &trace)
        .args(["run", "--kind", "fabric", "--facts"])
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
        for member in AUDITED {
            let (class, method) = member.split_once('#').unwrap();
            let key = format!("{}#{method}()V", class.replace('.', "/"));
            assert_eq!(self.counted(&key), 1, "{label}: {key}: {}", self.report);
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

#[test]
#[ignore = "requires the pinned Fabric API jar, runtime libraries and the pinned shim release"]
fn audited_fabric_api_entrypoints_keep_the_epoch_only_when_every_condition_holds() {
    let Some(inputs) = inputs() else { return };
    let dir = std::env::temp_dir().join(format!("decaf-r20-audit-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let work = Work(dir);

    // The mod's classes. `Main` probes a file after every Fabric API entrypoint has run;
    // `LookupMixin` targets a class in `ApiLookupImpl#onInitialize`'s closure; `DumpPlugin`
    // sets the dump property without a counted call (a mod's `System.getProperties()` is the
    // launch's, `Models.propertyPresent`).
    let src = work.0.join("src");
    let main = write(
        &src.join("fx/Main.java"),
        r#"package fx;
public final class Main implements net.fabricmc.api.ModInitializer {
    @Override
    public void onInitialize() {
        java.nio.file.Files.exists(java.nio.file.Path.of("config", "r20fixture.json"));
    }
}"#,
    );
    let mixin = write(
        &src.join("fx/mixin/LookupMixin.java"),
        r#"package fx.mixin;
@org.spongepowered.asm.mixin.Mixin(targets = "net.fabricmc.fabric.impl.lookup.ApiLookupImpl", remap = false)
public abstract class LookupMixin {}"#,
    );
    let plugin = write(
        &src.join("fx/mixin/DumpPlugin.java"),
        r#"package fx.mixin;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
public final class DumpPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) {
        System.getProperties().setProperty("fabric.event.dumpInvokers", "dumped-invokers");
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#,
    );
    let cp = format!("{}:{}", inputs.cp, inputs.api.display());
    let plain = work.0.join("plain");
    javac(&cp, std::slice::from_ref(&main), &plain);
    let with_mixin = work.0.join("with-mixin");
    javac(&cp, &[main.clone(), mixin], &with_mixin);
    let with_plugin = work.0.join("with-plugin");
    javac(&cp, &[main, plugin], &with_plugin);

    let baseline_jar = fixture_mod(&work.0, &plain, "baseline.jar", None);
    let mixin_jar = fixture_mod(
        &work.0,
        &with_mixin,
        "mixin.jar",
        Some(
            r#"{"required":true,"package":"fx.mixin","compatibilityLevel":"JAVA_21","mixins":["LookupMixin"]}"#,
        ),
    );
    let property_jar = fixture_mod(
        &work.0,
        &with_plugin,
        "property.jar",
        Some(
            r#"{"required":true,"package":"fx.mixin","compatibilityLevel":"JAVA_21","plugin":"fx.mixin.DumpPlugin","mixins":[]}"#,
        ),
    );

    // The same Fabric API classes under another SHA-256: every entry copied, in order, into a
    // fresh archive (the outer jar's digest changes, the nested modules' do not).
    let repacked = work.0.join("fabric-api-0.168.0+26.3.jar");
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

    // Baseline: every condition holds, so no audited member sets the epoch. The launch's epoch
    // still comes during Fabric API's entrypoints, from one Decaf runs rather than counts:
    // `BiomeModifiersImpl` (second in order, not a host shim) uses the counted
    // `ExtraCodecs#idResolverCodec` (the game-models lane). So the first epoch is that
    // entrypoint's, never `ApiLookupImpl#onInitialize`'s (first in order), and the mod's probe
    // after them still counts.
    let base = launch(&inputs, &work.0, "baseline", &inputs.api, &baseline_jar);
    base.assert_all_counted("baseline");
    base.assert_epoch_members("baseline", &[], "");
    assert!(
        base.first_epoch
            .as_deref()
            .is_none_or(|first| !AUDITED.iter().any(|m| {
                let (class, method) = m.split_once('#').unwrap();
                first.starts_with(&format!("{}#{method}()V", class.replace('.', "/")))
            })),
        "baseline: {:?}",
        base.first_epoch
    );

    // A mixin into `ApiLookupImpl`: that member's entry does not apply. It is the first
    // Fabric API entrypoint, so its count is the launch's first epoch, and the probe counts.
    let mixed = launch(&inputs, &work.0, "mixin", &inputs.api, &mixin_jar);
    mixed.assert_all_counted("mixin");
    mixed.assert_epoch_members(
        "mixin",
        &["net.fabricmc.fabric.impl.lookup.ApiLookupImpl#onInitialize"],
        "r20fixture",
    );
    assert_eq!(
        mixed.first_epoch.as_deref(),
        Some("net/fabricmc/fabric/impl/lookup/ApiLookupImpl#onInitialize()V Other"),
        "mixin: {}",
        mixed.report
    );
    assert_eq!(mixed.counted(PROBE), 1, "mixin: {}", mixed.report);

    // The dump property set before the entrypoints: no entry applies.
    let dumped = launch(&inputs, &work.0, "property", &inputs.api, &property_jar);
    dumped.assert_all_counted("property");
    dumped.assert_epoch_members("property", &AUDITED, "fabric.event.dumpInvokers");
    assert_eq!(
        dumped.first_epoch.as_deref(),
        Some("net/fabricmc/fabric/impl/lookup/ApiLookupImpl#onInitialize()V Other"),
        "property: {}",
        dumped.report
    );
    assert_eq!(dumped.counted(PROBE), 1, "property: {}", dumped.report);

    // Another Fabric API jar: no entry applies.
    let other = launch(&inputs, &work.0, "version", &repacked, &baseline_jar);
    other.assert_all_counted("version");
    other.assert_epoch_members("version", &AUDITED, "not the audited");
    assert_eq!(
        other.first_epoch.as_deref(),
        Some("net/fabricmc/fabric/impl/lookup/ApiLookupImpl#onInitialize()V Other"),
        "version: {}",
        other.report
    );
    assert_eq!(other.counted(PROBE), 1, "version: {}", other.report);
}
