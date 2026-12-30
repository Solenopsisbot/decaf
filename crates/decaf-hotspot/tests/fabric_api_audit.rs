//! Combined r20 and calls regression tests. Explicit --ignored runs require the pinned inputs.
//! Distinguish the process trace (including plugin planning), the live file epoch at
//! JVM open, and attempts by entrypoints after the root is already unknown.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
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

const CLEAR_LOOKUP: &str = "net/fabricmc/fabric/mixin/biome/TheEndBiomeSourceMixin#clearLookup(Lnet/minecraft/core/HolderGetter;Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable;)V";
const CREATE: &str = "net/minecraft/world/level/biome/TheEndBiomeSource#create";
const LOOKUP: &str = "net/fabricmc/fabric/impl/lookup/ApiLookupImpl#onInitialize()V";
const REGISTRY: &str = "net/fabricmc/fabric/api/event/registry/DynamicRegistries#register(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)V";
const CODEC: &str = "net/minecraft/resources/Identifier#CODECLcom/mojang/serialization/Codec;";
const SYSTEM: &str = "java/lang/System#setProperties(Ljava/util/Properties;)V";
const EARLY: &str = "fabric-api-probe"; // after fabric-api-lookup-api-v1, before fabric-biome-api-v1
const STRICT_EXTRA_CODECS_ID_RESOLVER: &str = "net/minecraft/util/ExtraCodecs#idResolverCodec(Lcom/mojang/serialization/Codec;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;";
const STRICT_IDENTIFIER_FROM_NS: &str = "net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;";
const STRICT_BIOME_FAILURE: &str = concat!(
    "main net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl: ",
    "com/mojang/serialization/Codec#dispatch(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;: ",
    "unknown value from counted host call ",
    "net/minecraft/util/ExtraCodecs#idResolverCodec(Lcom/mojang/serialization/Codec;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec; was used"
);
const STRICT_MOD_PROTOCOL_FAILURE_SERVER: &str = concat!(
    "main net.fabricmc.fabric.impl.modprotocol.ModProtocolInit: ",
    "net/minecraft/network/protocol/common/custom/CustomPacketPayload$Type#<init>(Lnet/minecraft/resources/Identifier;)V: ",
    "host: unknown value from counted host call ",
    "net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier; was used"
);
const STRICT_MOD_PROTOCOL_FAILURE_CLIENT: &str = concat!(
    "main net.fabricmc.fabric.impl.modprotocol.ModProtocolInit: ",
    "net/minecraft/network/protocol/common/custom/CustomPacketPayload$Type#<init>(Lnet/minecraft/resources/Identifier;)V: ",
    "unknown value from counted host call ",
    "net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier; was used"
);

/// Verify that BOTH exact Fabric API strict-gate failures (`BiomeModifiersImpl` on
/// `ExtraCodecs#idResolverCodec` and `ModProtocolInit` on `Identifier#fromNamespaceAndPath`)
/// occurred and were counted in `unknown_host_calls`, strip ONLY those two exact strings (once
/// each) from `r["failed"]`, and return every remaining failure verbatim (B6 & N-W3).
fn strip_exact_fabric_api_strict_failures(r: &Value) -> Vec<String> {
    let calls = r["unknown_host_calls"].as_array().unwrap();
    for member in [STRICT_EXTRA_CODECS_ID_RESOLVER, STRICT_IDENTIFIER_FROM_NS] {
        assert!(
            calls
                .iter()
                .any(|row| row[0] == member && row[1].as_u64().unwrap_or(0) >= 1),
            "expected Fabric API strict-gate count for {member} in unknown_host_calls: {calls:?}"
        );
    }
    let failed = r["failed"].as_array().unwrap();
    let mut saw_biome = false;
    let mut saw_proto = false;
    let mut rest = Vec::new();
    for entry in failed {
        let s = entry.as_str().unwrap();
        if !saw_biome && s == STRICT_BIOME_FAILURE {
            saw_biome = true;
        } else if !saw_proto
            && (s == STRICT_MOD_PROTOCOL_FAILURE_SERVER || s == STRICT_MOD_PROTOCOL_FAILURE_CLIENT)
        {
            saw_proto = true;
        } else {
            rest.push(s.to_owned());
        }
    }
    assert!(
        saw_biome && saw_proto,
        "N-W3: expected BOTH exact Fabric API strict-gate failures (saw_biome={saw_biome}, saw_proto={saw_proto}); got {failed:?}"
    );
    rest
}

struct Inputs {
    api: PathBuf,
    facts: PathBuf,
    /// Keep the runtime first and replace the build's shim jar with the release jar in place.
    cp: String,
}

fn minimal() -> bool {
    std::env::var("DECAF_AUDIT_MINIMAL_CP").as_deref() == Ok("1")
}

fn biome_attempt() -> &'static str {
    // Under the strict member gate (B3), Identifier.<clinit> is `u`, so BiomeModifiersImpl
    // always counts Identifier#CODEC before reaching DynamicRegistries#register.
    CODEC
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
        let target = match body {
            "mixin" => Some("net.fabricmc.fabric.impl.lookup.ApiLookupImpl"),
            _ => body.strip_prefix("mixin "),
        };
        let config = if let Some(target) = target {
            sources.push(write(
                &src.join("fx/mixin/LookupMixin.java"),
                &r#"package fx.mixin;
@org.spongepowered.asm.mixin.Mixin(targets = "TARGET", remap = false)
public abstract class LookupMixin {}"#
                    .replace("TARGET", target),
            ));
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
    public List<String> getMixins() { return COMPANIONS; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}"#
                .replace("BODY", body)
                // Only a plugin which may name companions makes the whole selection uncertain
                // when it fails.
                .replace(
                    "COMPANIONS",
                    if body.starts_with("throw ") {
                        "List.of()"
                    } else {
                        "null"
                    },
                ),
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
    first_epoch: String,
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
        // Under the strict member gate, the first `main` pass fails `<clinit>` of
        // `BiomeModifiersImpl` (`ExtraCodecs#idResolverCodec`) and
        // `ServerboundModProtocolResponsePayload` (`Identifier#fromNamespaceAndPath`), and the
        // second `main` pass in the same JVM gets JVMS 5.5 `NoClassDefFoundError` for both.
        assert_eq!(failed.len(), 4, "{label}: {failed:?}");
        assert_eq!(failed[0], json!(STRICT_BIOME_FAILURE), "{label}");
        assert_eq!(failed[1], json!(STRICT_MOD_PROTOCOL_FAILURE_SERVER), "{label}");
        let second_biome = failed[2].as_str().unwrap();
        assert!(
            second_biome.contains(
                "NoClassDefFoundError: Could not initialize class net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl"
            ) && second_biome.contains(STRICT_EXTRA_CODECS_ID_RESOLVER),
            "{label}: {second_biome}"
        );
        let second_proto = failed[3].as_str().unwrap();
        assert!(
            second_proto.contains(
                "NoClassDefFoundError: Could not initialize class net.fabricmc.fabric.impl.modprotocol.payload.ServerboundModProtocolResponsePayload"
            ) && second_proto.contains(STRICT_IDENTIFIER_FROM_NS),
            "{label}: {second_proto}"
        );
    } else if kind == "preLaunch" {
        assert!(failed.is_empty(), "{label}: {failed:?}");
    } else {
        assert!(
            strip_exact_fabric_api_strict_failures(&result.report).is_empty(),
            "{label}: {failed:?}"
        );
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
        .args((kind == "fabric").then_some("--fabric-epoch-ladder"))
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
    let trace = fs::read_to_string(&trace).unwrap();
    let mut lines = trace.lines();
    let first_epoch = lines.next().expect("missing first epoch").to_owned();
    assert_eq!(lines.next(), None, "{label}: {trace}");
    if kind == "fabric" {
        assert!(report["fabric_epoch_ladder"].is_object(), "{label}");
    }
    eprintln!("{label}: {first_epoch:?}, vetoes={epoch_members:?}");
    Launch {
        report,
        epoch_members,
        first_epoch,
    }
}

impl Launch {
    /// The two System.setProperties probes also run on an isolated planning host
    /// before the ladder starts. The launcher restores the entrypoint checks' file
    /// snapshot before JVM selection, then reapplies the held bootstrap mark.
    fn assert_epochs(
        &self,
        planning: Option<(&str, &str)>,
        open: &[&str],
        first_entry: Option<(&str, &str)>,
    ) {
        let (member, tier) = planning.unwrap_or((CLEAR_LOOKUP, "Other"));
        assert_eq!(self.first_epoch, format!("{member} {tier}"));
        assert_eq!(self.counted(CREATE), 1);
        let boot = &self.report["fabric_boot"];
        assert_eq!(
            boot["before_open"],
            json!({"root_unknown": false, "cause": null})
        );
        let marked = json!({
            "root_unknown": true,
            "cause": {"member": open[0], "operand_tier": "Other"}
        });
        assert_eq!(boot["after_open"], marked);
        assert_eq!(boot["after_entrypoints"], marked);

        // launch_report passes the ladder flag for --kind fabric only, and requires it there.
        let Some(ladder) = self.report.get("fabric_epoch_ladder") else {
            return;
        };
        let rows = ladder["rows"].as_array().unwrap();
        assert_eq!(ladder["attempts"], rows.len());
        let row = |seq: usize, slot: &str, member: &str, tier: &str, already: bool| {
            json!({
                "seq": seq, "slot": slot, "member": member, "tier": tier,
                "already_unknown": already
            })
        };
        // The selected modules make 15 bootstrap attempts, starting with
        // the static TAIL of TheEndBiomeSource.create(HolderGetter).
        let mut next = 15;
        let mut transitions = vec![row(0, "bootstrap", CLEAR_LOOKUP, "Other", false)];
        assert_eq!(ladder["first_transition"], transitions[0]);
        assert_eq!(rows[0], transitions[0]);
        assert!(
            rows[1..next]
                .iter()
                .all(|r| r["slot"] == "bootstrap" && r["already_unknown"] == true)
        );
        if let Some((member, tier)) = planning {
            let check = row(next, "checks", member, tier, false);
            assert_eq!(rows[next], check);
            transitions.push(check);
            next += 1;
        }
        // A JVM writer during selection wins over the deferred bootstrap mark.
        // In either case the latter must be applied before any entrypoint.
        transitions.push(row(next, "open", open[0], "Other", false));
        assert_eq!(ladder["transitions"], json!(transitions));
        for (i, member) in open.iter().enumerate() {
            assert_eq!(rows[next], row(next, "open", member, "Other", i != 0));
            next += 1;
        }
        if let Some((slot, member)) = first_entry {
            assert_eq!(rows[next], row(next, slot, member, "Other", true));
        } else {
            assert_eq!(rows.len(), next, "selection should have refused");
        }
    }

    fn assert_lookup_veto(&self, planning: Option<(&str, &str)>, open: &[&str]) {
        assert_eq!(
            self.report["entrypoints"][0],
            "net.fabricmc.fabric.impl.lookup.ApiLookupImpl"
        );
        assert_eq!(self.epoch_members[0].0, AUDITED[5]);
        self.assert_epochs(planning, open, Some(("0", LOOKUP)));
    }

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
    launch.assert_lookup_veto(None, &[CLEAR_LOOKUP]);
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
    l.assert_epochs(None, &[CLEAR_LOOKUP], Some(("1", biome_attempt())));
    assert_eq!(l.counted(REGISTRY), 0);
    assert!(l.counted(CODEC) >= 1);
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn between_lookup_and_biome() {
    let (i, w, jar) = fixture(EARLY, None);
    let rest: Vec<_> = AUDITED.into_iter().filter(|m| *m != AUDITED[5]).collect();
    // Keep the stage-only launch. The full launch also records which slot tried
    // to mark the root first, even though bootstrap already made the probe count.
    for (label, kind) in [("early", "main"), ("early-fabric", "fabric")] {
        let l = launch(&i, w.path(), label, &i.api, &jar, kind);
        l.assert_all_counted(label);
        assert_eq!(
            l.report["entrypoints"][0],
            "net.fabricmc.fabric.impl.lookup.ApiLookupImpl"
        );
        assert_eq!(l.report["entrypoints"][1], "fx.Main");
        assert_eq!(
            l.report["entrypoints"][2],
            "net.fabricmc.fabric.impl.biome.modification.data.BiomeModifiersImpl"
        );
        l.assert_epochs(None, &[CLEAR_LOOKUP], Some(("2", biome_attempt())));
        assert_eq!(l.counted(PROBE), 1);
        assert!(l.counted(biome_attempt()) >= 1);
        l.assert_epoch_members(label, &rest, "before foreign code");
    }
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
    l.assert_lookup_veto(Some((SYSTEM, "Other")), &[SYSTEM, CLEAR_LOOKUP]);
    assert_eq!(l.counted(SYSTEM), 2); // entrypoint checks and JVM selection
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
    if label == "reset" {
        l.assert_lookup_veto(Some((SYSTEM, "Pure")), &[CLEAR_LOOKUP]);
        assert_eq!(l.counted(SYSTEM), 1);
    } else {
        let open: &[&str] = match body {
            SET => &[SETTER, CLEAR_LOOKUP],
            TRANSIENT => &[SETTER, REMOVE, CLEAR_LOOKUP],
            _ => &[CLEAR_LOOKUP],
        };
        l.assert_lookup_veto(None, open);
    }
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
    l.assert_epochs(None, &[SETTER, reader, CLEAR_LOOKUP], None);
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
    assert_eq!(l.counted(LOOKUP), 2);
    assert_eq!(
        l.epoch_members
            .iter()
            .filter(|(m, _)| m == AUDITED[5])
            .count(),
        2
    );
    l.assert_lookup_veto(None, &[CLEAR_LOOKUP]);
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn repeated_stage() {
    let (i, w, jar) = fixture("r20fixture", None);
    let l = launch(&i, w.path(), "repeat", &i.api, &jar, "main,main");
    l.assert_counts("repeat", 2);
    l.assert_epoch_members("repeat", &AUDITED.repeat(2), "server main phase");
    l.assert_lookup_veto(None, &[CLEAR_LOOKUP]);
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
    use horizon_native_java::epoch_ladder;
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
            epoch_ladder::enable("prepare");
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
            epoch_ladder::slot("start");
            let (start, mut session) =
                embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
            let ladder = epoch_ladder::take().unwrap();
            if jars.len() == 2 {
                if minimal() {
                    assert_eq!(start.failures.len(), 2, "{:?}", start.failures);
                    assert!(
                        start.failures[0]
                            .contains("Identifier#CODECLcom/mojang/serialization/Codec;")
                    );
                    assert!(start.failures[1].contains("com/mojang/brigadier/Message"));
                } else {
                    assert_eq!(
                        start.failures.as_slice(),
                        &[STRICT_BIOME_FAILURE, STRICT_MOD_PROTOCOL_FAILURE_SERVER],
                        "{:?}",
                        start.failures
                    );
                }
            } else {
                assert!(start.failures.is_empty(), "{:?}", start.failures);
            }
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
                assert_eq!(count(LOOKUP), 1);
                assert_eq!(count(CREATE), 1);
                assert_eq!(count(PROBE), 1, "{}: {counts:?}", path.display());
                // Both woven launches restore the same bootstrap mark. Replacing
                // the root makes lookup itself take the epoch path, before biome.
                assert_eq!(ladder.transitions.len(), 2);
                for (row, slot) in ladder.transitions.iter().zip(["prepare", "start"]) {
                    assert_eq!(row.slot, slot);
                    assert_eq!(row.member, CLEAR_LOOKUP);
                    assert_eq!(row.tier, "Other");
                }
                let first = &ladder.rows[ladder.transitions[1].seq as usize + 1];
                assert_eq!(first.slot, "start");
                assert!(first.already);
                assert_eq!(first.tier, "Other");
                assert_eq!(first.member, if mutate { LOOKUP } else { biome_attempt() });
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

// Indigo 9.1.29's loadIfNeeded (javap offsets 6..65) tests key presence
// across getAllMods(), even when the custom value itself is false.
#[test]
#[ignore = "requires pinned Fabric API, Mixin, runtime and release shims"]
fn client_indigo_uses_selected_metadata() {
    let i = inputs();
    for disabled in [false, true] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "indigoprobe",
            None,
            Some((
                "fx/Check.java",
                r#"package fx;
import net.fabricmc.fabric.impl.client.indigo.IndigoMixinConfigPlugin;
public final class Check implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        var plugin = new IndigoMixinConfigPlugin();
        boolean disabled = net.fabricmc.loader.api.FabricLoader.getInstance()
            .getModContainer("indigoprobe").orElseThrow().getMetadata()
            .containsCustomValue("fabric-renderer-api-v1:contains_renderer");
        if (plugin.shouldApplyMixin("target", "mixin") == disabled)
            throw new AssertionError("wrong renderer selection");
    }
}"#,
            )),
            json!({"main":["fx.Check"]}),
        );
        if disabled {
            let mut archive = ZipArchive::new(Cursor::new(fs::read(&jar).unwrap())).unwrap();
            let mut files = vec![];
            for n in 0..archive.len() {
                let mut entry = archive.by_index(n).unwrap();
                let mut bytes = vec![];
                entry.read_to_end(&mut bytes).unwrap();
                if entry.name().unwrap() == "fabric.mod.json" {
                    let mut meta: Value = serde_json::from_slice(&bytes).unwrap();
                    meta["custom"] = json!({"fabric-renderer-api-v1:contains_renderer":false});
                    bytes = serde_json::to_vec(&meta).unwrap();
                }
                files.push((entry.name().unwrap().into_owned(), bytes));
            }
            fs::write(&jar, zip(files)).unwrap();
        }
        let l = launch_report(&i, w.path(), "indigo", &i.api, &jar, "main-client");
        assert_eq!(l.report["booted"], true, "{}", l.report["failed"]);
        assert!(
            strip_exact_fabric_api_strict_failures(&l.report).is_empty(),
            "{}",
            l.report["failed"]
        );
        assert!(!l.report["bridge_refusals"].to_string().contains("Indigo"));
        assert!(
            !l.report["unknown_host_calls"]
                .to_string()
                .contains("IndigoMixinConfigPlugin#")
        );
    }
}

#[test]
#[ignore = "requires pinned Fabric Loader, Fabric API, runtime and release shims"]
fn client_version_parse_matches_loader() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let probe = r#"package fx;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.SemanticVersion;
public final class Versions {
    public static void main(String[] args) throws Exception { check(); }
    public static void check() throws Exception {
        Version v = Version.parse("0.9.4+mc26.3");
        Version minimum = Version.parse("0.7.0");
        if (v == Version.parse("0.9.4+mc26.3")) throw new AssertionError("identity");
        var semantic = SemanticVersion.parse("0.9.4");
        if (semantic == SemanticVersion.parse("0.9.4") || semantic.compareTo(v) != 0)
            throw new AssertionError("semantic");
        int greater = v.compareTo(minimum);
        if (greater != 1) throw new AssertionError(greater);
        if (minimum.compareTo(v) != -1) throw new AssertionError("less");
        if (v.compareTo(Version.parse("0.9.4.0")) != 0) throw new AssertionError("build");
        if (!v.getClass().getName().equals("net.fabricmc.loader.impl.util.version.SemanticVersionImpl"))
            throw new AssertionError(v.getClass().getName());
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "versionprobe",
        None,
        Some(("fx/Versions.java", probe)),
        json!({"main":["fx.Versions::check"]}),
    );
    let loader = std::env::var("DECAF_FABRIC_LOADER_JAR").unwrap();
    let oracle = Command::new("java")
        .args(["-cp", &format!("{loader}:{}", jar.display()), "fx.Versions"])
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let l = launch_report(&i, w.path(), "versions", &i.api, &jar, "main-client");
    assert_eq!(l.report["booted"], true, "{}", l.report["failed"]);
    assert!(
        strip_exact_fabric_api_strict_failures(&l.report).is_empty(),
        "{}",
        l.report["failed"]
    );
    for row in l.report["unknown_host_calls"].as_array().unwrap() {
        let key = row[0].as_str().unwrap();
        assert!(
            !key.contains("Version#parse")
                && !key.contains("VersionImpl#compareTo")
                && !key.contains("Comparable#compareTo"),
            "{row}"
        );
    }
}

fn client_report(i: &Inputs, work: &Path, jars: &[&Path]) -> Value {
    client_report_with_options(i, work, jars, None)
}

/// The `--kind main` (dedicated server) report of `jars` after Fabric API.
fn server_report(i: &Inputs, work: &Path, jars: &[&Path]) -> Value {
    let report = work.join("server-report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .current_dir(work)
        .args(["run", "--kind", "main", "--facts"])
        .arg(&i.facts)
        .args(["--cp", &i.cp, "--report-file"])
        .arg(&report)
        .arg(&i.api)
        .args(jars)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&fs::read(report).unwrap()).unwrap()
}

fn client_report_with_options(
    i: &Inputs,
    work: &Path,
    jars: &[&Path],
    opts: Option<&str>,
) -> Value {
    client_stage_report(i, work, jars, opts, "main-client")
}

fn client_stage_report(
    i: &Inputs,
    work: &Path,
    jars: &[&Path],
    opts: Option<&str>,
    kind: &str,
) -> Value {
    client_stage_report_flags(i, work, jars, opts, kind, &[])
}

fn client_stage_report_flags(
    i: &Inputs,
    work: &Path,
    jars: &[&Path],
    opts: Option<&str>,
    kind: &str,
    flags: &[&str],
) -> Value {
    let report = work.join("report.json");
    let mut cli = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    if let Some(opts) = opts {
        cli.env("DECAF_JVM_OPTS", opts);
    }
    let output = cli
        .current_dir(work)
        .args(["run", "--kind", kind, "--facts"])
        .arg(&i.facts)
        .args(["--cp", &i.cp, "--report-file"])
        .arg(&report)
        .args(flags)
        .arg(&i.api)
        .args(jars)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&fs::read(report).unwrap()).unwrap()
}

/// The report of `jar` with Fabric's registry sync alone ([`registry_sync`]). Fabric API's
/// Mixins on blocks, in its content registries, leave every block's states unread.
fn sync_report(i: &Inputs, work: &Path, jar: &Path, kind: &str, opts: Option<&str>) -> Value {
    let report = work.join("sync-report.json");
    let mut cli = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    if let Some(opts) = opts {
        cli.env("DECAF_JVM_OPTS", opts);
    }
    let output = cli
        .current_dir(work)
        .args(["run", "--kind", kind, "--facts"])
        .arg(&i.facts)
        .args(["--cp", &i.cp, "--report-file"])
        .arg(&report)
        .arg(registry_sync(i, work))
        .arg(jar)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&fs::read(report).unwrap()).unwrap()
}

/// With Fabric API, every entrypoint of `jar` stops at its own block's states, before the map of
/// points of interest is asked for anything it could answer.
fn stops_at_block_states(r: &Value, entrypoints: usize) {
    const STATES: &str =
        "counted host call net/minecraft/world/level/block/Block#getStateDefinition()";
    // `PoiHelper.register` given blocks asks them itself, and is counted for them.
    const HELPER: &str = "counted host call net/fabricmc/fabric/api/object/builder/v1/world/poi/PoiHelper#register(Lnet/minecraft/resources/Identifier;II[Lnet/minecraft/world/level/block/Block;)";
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), entrypoints, "{failed:?}");
    for text in failed {
        let text = text.as_str().unwrap();
        assert!(text.contains(STATES) || text.contains(HELPER), "{failed:?}");
    }
    assert!(
        !r["unknown_host_calls"]
            .to_string()
            .contains("decaf/PoiTypes#"),
        "{}",
        r["unknown_host_calls"]
    );
}

/// Mixin 0.17.5 generates proxies for these static @Accessor methods. The
/// original interfaces from the 198 pack throw AssertionError if left unwoven.
/// A map may neither be fabricated nor observed as a successful empty read.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims"]
fn client_accessor_proxies_count_the_actual_maps() {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let mut mods = Vec::new();
    let mut changed = Vec::new();
    let runtime = i.cp.clone();
    for (id, config, file, package, getter) in [
        (
            "creativecore",
            "creativecore.fabric.mixins.json",
            "CreativeCore_FABRIC_v2.14.25_mc26.3.jar",
            "team.creative.creativecore.mixin",
            "ArgumentTypeInfosAccessor",
        ),
        (
            "sodium",
            "sodium-common.mixins.json",
            "sodium-fabric-0.9.4+mc26.3.jar",
            "net.caffeinemc.mods.sodium.mixin",
            "features.gui.hooks.debug.DebugScreenEntriesAccessor",
        ),
    ] {
        let path = w.path().join(format!("{id}.jar"));
        let mut archive = ZipArchive::new(fs::File::open(dir.join(file)).unwrap()).unwrap();
        let name = format!("{package}.{getter}").replace('.', "/") + ".class";
        let mut bytes = Vec::new();
        archive
            .by_name(&name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let meta = json!({"schemaVersion":1, "id":id, "version":"1", "mixins":[config]});
        let mut cfg = json!({"required":true, "package":package, "compatibilityLevel":"JAVA_21"});
        cfg[if id == "creativecore" {
            "mixins"
        } else {
            "client"
        }] = json!([getter]);
        let mut files = vec![
            ("fabric.mod.json".into(), meta.to_string().into_bytes()),
            (config.into(), cfg.to_string().into_bytes()),
            (name, bytes),
        ];
        fs::write(&path, zip(files.clone())).unwrap();
        // A different @Accessor target under the same binary name must
        // stay outside the exception, even with the same config.
        let field: &[u8] = if id == "sodium" {
            b"ENTRIES_BY_ID"
        } else {
            b"BY_CLASS"
        };
        let class = &mut files.last_mut().unwrap().1;
        let start = class.windows(field.len()).position(|v| v == field).unwrap();
        class[start] = b'X';
        changed.push(zip(files));
        i.cp.push_str(&format!(":{}", path.display()));
        mods.push(path);
    }
    let jar = fixture_mod(
        w.path(),
        &i,
        "mapprobe",
        None,
        Some((
            "fx/Access.java",
            r#"package fx;
import team.creative.creativecore.mixin.ArgumentTypeInfosAccessor;
import net.caffeinemc.mods.sodium.mixin.features.gui.hooks.debug.DebugScreenEntriesAccessor;
public class Access {
    public static void arguments() { ArgumentTypeInfosAccessor.getByClass().size(); }
    public static void debug() { DebugScreenEntriesAccessor.sodium$getEntries().size(); }
}"#,
        )),
        json!({"main":["fx.Access::arguments","fx.Access::debug"]}),
    );
    i.cp = runtime;
    let r = client_report(&i, w.path(), &[&mods[0], &mods[1], &jar]);
    assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
    let failed = strip_exact_fabric_api_strict_failures(&r);
    assert_eq!(failed.len(), 2, "{}", r["failed"]);
    for field in [
        "net/minecraft/commands/synchronization/ArgumentTypeInfos#BY_CLASSLjava/util/Map;",
        "net/minecraft/client/gui/components/debug/DebugScreenEntries#ENTRIES_BY_IDLjava/util/Map;",
    ] {
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!([field, 1])),
            "{}",
            r["failed"]
        );
        assert!(
            failed.iter().any(|e| e.contains(field)),
            "{}",
            r["failed"]
        );
    }
    for (path, bytes) in mods.iter().zip(changed) {
        fs::write(path, bytes).unwrap();
    }
    let other = client_report(&i, w.path(), &[&mods[0], &mods[1], &jar]);
    assert_eq!(
        other["mixin"]["failed_transformations"], 2,
        "{}",
        other["failed"]
    );
    assert!(
        !other["unknown_host_calls"]
            .to_string()
            .contains("#BY_CLASS")
    );
    assert!(
        !other["unknown_host_calls"]
            .to_string()
            .contains("#ENTRIES_BY_ID")
    );
}

/// Sodium 0.9.4 puts its debug entries into `DebugScreenEntries.ENTRIES_BY_ID` and pops each previous
/// mapping. 26.3's `<clinit>` stores a `java.util.HashMap`, and `Identifier` hashes and compares by
/// its strings (javap), so the write returns whatever the map holds. It is counted, never answered
/// as absent. JourneyMap's real Mixin on the class keeps that, and any other Mixin ends it.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn client_debug_entries_count_identifier_writes() {
    const READ: &str =
        "net/minecraft/client/gui/components/debug/DebugScreenEntries#ENTRIES_BY_IDLjava/util/Map;";
    const WRITE: &str = "net/minecraft/client/gui/components/debug/DebugScreenEntries#ENTRIES_BY_ID.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let class = |jar: &str, name: &str| {
        let mut archive = ZipArchive::new(fs::File::open(dir.join(jar)).unwrap()).unwrap();
        let mut bytes = Vec::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        bytes
    };
    // A mod with one client Mixin and the classes given.
    let mixin_mod = |id: &str, config: &str, package: &str, mixin: &str, classes| {
        let meta = json!({"schemaVersion":1, "id":id, "version":"1", "mixins":[config]});
        let cfg = json!({"required":true, "package":package, "compatibilityLevel":"JAVA_21",
            "client":[mixin]});
        let mut files: Vec<(String, Vec<u8>)> = vec![
            ("fabric.mod.json".to_owned(), meta.to_string().into_bytes()),
            (config.to_owned(), cfg.to_string().into_bytes()),
        ];
        files.extend::<Vec<(String, Vec<u8>)>>(classes);
        let path = w.path().join(format!("{id}.jar"));
        fs::write(&path, zip(files)).unwrap();
        path
    };
    let accessor = "net/caffeinemc/mods/sodium/mixin/features/gui/hooks/debug/DebugScreenEntriesAccessor.class";
    let sodium = mixin_mod(
        "sodium",
        "sodium-common.mixins.json",
        "net.caffeinemc.mods.sodium.mixin",
        "features.gui.hooks.debug.DebugScreenEntriesAccessor",
        vec![(
            accessor.to_owned(),
            class("sodium-fabric-0.9.4+mc26.3.jar", accessor),
        )],
    );
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", sodium.display()));
    let jar = fixture_mod(
        w.path(),
        &i,
        "debugprobe",
        None,
        Some((
            "fx/Access.java",
            r#"package fx;
import net.caffeinemc.mods.sodium.mixin.features.gui.hooks.debug.DebugScreenEntriesAccessor;
import net.minecraft.client.gui.components.debug.DebugEntryNoop;
import net.minecraft.resources.Identifier;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Access {
    private static java.util.Map map() { return DebugScreenEntriesAccessor.sodium$getEntries(); }
    private static Identifier id(String path) { return Identifier.fromNamespaceAndPath("sodium", path); }
    // Sodium's own shape: one read of the map, several puts, each previous mapping discarded.
    public static void writes() {
        java.util.Map map = map();
        map.put(id("debug_full"), new DebugEntryNoop());
        map.put(id("debug_reduced"), new DebugEntryNoop());
    }
    public static void previous() {
        if (map().put(id("debug_full"), new DebugEntryNoop()) == null) return;
    }
    public static void stringKey() { map().put("sodium:debug_full", new DebugEntryNoop()); }
    public static void nullKey() { map().put(null, new DebugEntryNoop()); }
    public static void readBack() {
        java.util.Map map = map();
        map.put(id("debug_full"), new DebugEntryNoop());
        map.get(id("debug_full"));
    }
}"#,
        )),
        json!({"main":["fx.Access::writes","fx.Access::previous","fx.Access::stringKey",
            "fx.Access::nullKey","fx.Access::readBack"]}),
    );
    i.cp = runtime;
    let journeymap = "journeymap/common/mixin/client/DebugScreenEntriesMixin.class";
    let entry = "journeymap/client/ui/debug/DebugEntry.class";
    let jm = "journeymap-fabric-26.3-6.0.11.jar";
    let pinned = mixin_mod(
        "journeymap",
        "journeymap.mixins.json",
        "journeymap.common.mixin.client",
        "DebugScreenEntriesMixin",
        vec![
            (journeymap.to_owned(), class(jm, journeymap)),
            (entry.to_owned(), class(jm, entry)),
        ],
    );
    let accounted = |r: &Value| {
        assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
        let failed = r["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 4, "{}", r["failed"]);
        let calls = r["unknown_host_calls"].as_array().unwrap();
        // Two from `writes`, one each from `previous` and `readBack`.
        for call in [json!([READ, 5]), json!([WRITE, 4])] {
            assert!(calls.contains(&call), "{call}: {}", r["unknown_host_calls"]);
        }
        let refused = |text: &str| {
            failed
                .iter()
                .filter(|e| e.as_str().unwrap().contains(text))
                .count()
        };
        let used = |call: &str| format!("unknown value from counted host call {call} was used");
        assert_eq!(refused(&used(WRITE)), 1, "{}", r["failed"]);
        let put = "java/util/Map#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        assert_eq!(
            refused(&format!("{put}: {}", used(READ))),
            2,
            "{}",
            r["failed"]
        );
        let get = "java/util/Map#get(Ljava/lang/Object;)Ljava/lang/Object;";
        assert_eq!(
            refused(&format!("{get}: {}", used(READ))),
            1,
            "{}",
            r["failed"]
        );
    };
    accounted(&client_report(&i, w.path(), &[&sodium, &jar]));
    accounted(&client_report(&i, w.path(), &[&sodium, &pinned, &jar]));

    // The plain counted read: every use refuses and no write is counted.
    let refused = |r: &Value| {
        assert_eq!(r["failed"].as_array().unwrap().len(), 5, "{}", r["failed"]);
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(
            calls.contains(&json!([READ, 5])),
            "{}",
            r["unknown_host_calls"]
        );
        assert!(
            !r["unknown_host_calls"]
                .to_string()
                .contains("ENTRIES_BY_ID.put"),
            "{}",
            r["unknown_host_calls"]
        );
    };
    // The pinned Mixin without the class it calls.
    let partial = mixin_mod(
        "journeymap",
        "journeymap.mixins.json",
        "journeymap.common.mixin.client",
        "DebugScreenEntriesMixin",
        vec![(journeymap.to_owned(), class(jm, journeymap))],
    );
    refused(&client_report(&i, w.path(), &[&sodium, &partial, &jar]));
    // An unpinned Mixin on the map's class, and one on the key's.
    for (id, name, target, hook) in [
        (
            "entriesprobe",
            "EntriesMixin",
            "net.minecraft.client.gui.components.debug.DebugScreenEntries",
            r#"@Inject(method = "allEntries", at = @At("HEAD"))
    private static void head(CallbackInfoReturnable<java.util.Map> info) {}"#,
        ),
        (
            "identifierprobe",
            "KeyMixin",
            "net.minecraft.resources.Identifier",
            r#"@Inject(method = "hashCode", at = @At("HEAD"))
    private void head(CallbackInfoReturnable<Integer> info) {}"#,
        ),
    ] {
        let source = write(
            &w.path().join(format!("{id}-src/fx/other/{name}.java")),
            &format!(
                r#"package fx.other;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "{target}", remap = false)
public abstract class {name} {{
    {hook}
}}"#
            ),
        );
        let out = w.path().join(format!("{id}-classes"));
        javac(&i.cp, &[source], &out);
        let file = format!("fx/other/{name}.class");
        let bytes = fs::read(out.join(&file)).unwrap();
        let config = format!("{id}.mixins.json");
        let other = mixin_mod(id, &config, "fx.other", name, vec![(file, bytes)]);
        refused(&client_report(&i, w.path(), &[&sodium, &other, &jar]));
    }
}

/// P8 (w1220): CreativeCore 2.14.25's common config selects its static `BY_CLASS` accessor on
/// a client and on a dedicated server. 26.3's `ArgumentTypeInfos.<clinit>` makes `BY_CLASS` a
/// `java.util.HashMap` (javap), and `HashMap.put` with a `Class` key decides by identity: it
/// returns normally, with a previous mapping that depends on the host's map. So the counted
/// read takes that one write: the skipped host write is counted, and the previous mapping is a
/// placeholder. Every other use of the map, a use of the previous mapping and a key that could
/// run code all refuse, on both sides: the client jar has the same initializer.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims"]
fn common_accessor_proxy_counts_class_keyed_writes() {
    const READ: &str =
        "net/minecraft/commands/synchronization/ArgumentTypeInfos#BY_CLASSLjava/util/Map;";
    const WRITE: &str = "net/minecraft/commands/synchronization/ArgumentTypeInfos#BY_CLASS.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let config = "creativecore.fabric.mixins.json";
    let name = "team/creative/creativecore/mixin/ArgumentTypeInfosAccessor.class";
    let mut archive = ZipArchive::new(
        fs::File::open(dir.join("CreativeCore_FABRIC_v2.14.25_mc26.3.jar")).unwrap(),
    )
    .unwrap();
    let mut bytes = Vec::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let meta = json!({"schemaVersion":1, "id":"creativecore", "version":"1", "mixins":[config]});
    let cfg = json!({"required":true, "package":"team.creative.creativecore.mixin",
        "compatibilityLevel":"JAVA_21", "mixins":["ArgumentTypeInfosAccessor"]});
    let mut files = vec![
        ("fabric.mod.json".to_owned(), meta.to_string().into_bytes()),
        (config.to_owned(), cfg.to_string().into_bytes()),
        (name.to_owned(), bytes),
    ];
    let creativecore = w.path().join("creativecore.jar");
    fs::write(&creativecore, zip(files.clone())).unwrap();
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", creativecore.display()));
    let jar = fixture_mod(
        w.path(),
        &i,
        "byclassprobe",
        None,
        Some((
            "fx/Access.java",
            r#"package fx;
import team.creative.creativecore.mixin.ArgumentTypeInfosAccessor;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Access {
    // The raw Map compiles to the same invokeinterface Map.put as CreativeCore's typed call.
    private static java.util.Map map() { return ArgumentTypeInfosAccessor.getByClass(); }
    // CreativeCore's own shape: put a mod class and an unknown value (its info comes from a
    // counted call; here the map itself), discard the previous mapping.
    public static void writes() {
        java.util.Map map = map();
        map.put(Access.class, map);
    }
    public static void previous() {
        if (map().put(Access.class, "info") == null) return;
    }
    public static void stringKey() { map().put("key", "info"); }
    public static void nullKey() { map().put(null, "info"); }
    public static void size() { map().size(); }
}"#,
        )),
        json!({"main":["fx.Access::writes","fx.Access::previous","fx.Access::stringKey",
            "fx.Access::nullKey","fx.Access::size"]}),
    );
    i.cp = runtime;
    type Report = fn(&Inputs, &Path, &[&Path]) -> Value;
    let sides: [(&str, Report); 2] = [("server", server_report), ("client", client_report)];
    for (side, report) in sides {
        let r = report(&i, w.path(), &[&creativecore, &jar]);
        assert_eq!(
            r["mixin"]["failed_transformations"], 0,
            "{side}: {}",
            r["failed"]
        );
        let failed = strip_exact_fabric_api_strict_failures(&r);
        assert_eq!(failed.len(), 4, "{side}: {}", r["failed"]);
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(
            calls.contains(&json!([READ, 5])),
            "{side}: {}",
            r["unknown_host_calls"]
        );
        // `writes` and `previous` reach the put; the String and null keys are refused before it.
        assert!(
            calls.contains(&json!([WRITE, 2])),
            "{side}: {}",
            r["unknown_host_calls"]
        );
        // The previous mapping is the write's placeholder.
        assert!(
            failed.iter().any(|e| e.contains(&format!(
                "unknown value from counted host call {WRITE} was used"
            ))),
            "{side}: {}",
            r["failed"]
        );
        for (site, count) in [
            (
                "java/util/Map#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                2,
            ),
            ("java/util/Map#size()I", 1),
        ] {
            let refusal = format!("{site}: unknown value from counted host call {READ} was used");
            assert_eq!(
                failed.iter().filter(|e| e.contains(&refusal)).count(),
                count,
                "{side}: {refusal}: {}",
                r["failed"]
            );
        }
    }
    // P8 review P2-1: another selected Mixin that may change `ArgumentTypeInfos` (here a HEAD
    // `@Inject`, not an accessor) means HotSpot can't know the map `BY_CLASS` holds, so
    // both sides keep the plain counted read: all five entrypoints refuse and no write is counted.
    let mixin_src = write(
        &w.path().join("other-src/fx/other/ArgumentTypesMixin.java"),
        r#"package fx.other;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.commands.synchronization.ArgumentTypeInfos", remap = false)
public abstract class ArgumentTypesMixin {
    @Inject(method = "isClassRecognized", at = @At("HEAD"))
    private static void head(Class<?> type, CallbackInfoReturnable<Boolean> info) {}
}"#,
    );
    let other_classes = w.path().join("other-classes");
    javac(&i.cp, &[mixin_src], &other_classes);
    let other_mixin = w.path().join("argtypes.jar");
    fs::write(
        &other_mixin,
        zip(vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"argtypesprobe", "version":"1",
                    "mixins":["argtypesprobe.mixins.json"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "argtypesprobe.mixins.json".to_owned(),
                json!({"package":"fx.other", "compatibilityLevel":"JAVA_21",
                    "mixins":["ArgumentTypesMixin"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "fx/other/ArgumentTypesMixin.class".to_owned(),
                fs::read(other_classes.join("fx/other/ArgumentTypesMixin.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let plain = format!("unknown value from counted host call {READ} was used");
    for (side, report) in sides {
        let mixed = report(&i, w.path(), &[&creativecore, &other_mixin, &jar]);
        assert_eq!(
            mixed["mixin"]["failed_transformations"], 0,
            "{side}: {}",
            mixed["failed"]
        );
        let mixed_failed = strip_exact_fabric_api_strict_failures(&mixed);
        assert_eq!(mixed_failed.len(), 5, "{side}: {}", mixed["failed"]);
        assert!(
            mixed["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!([READ, 5])),
            "{side}: {}",
            mixed["unknown_host_calls"]
        );
        assert!(
            !mixed["unknown_host_calls"]
                .to_string()
                .contains("BY_CLASS.put"),
            "{side}: {}",
            mixed["unknown_host_calls"]
        );
        assert!(
            mixed_failed.iter().all(|e| e.contains(&plain)),
            "{side}: {}",
            mixed["failed"]
        );
    }
    // A different @Accessor field under the same binary name stays filtered on both sides.
    let class = &mut files.last_mut().unwrap().1;
    let start = class.windows(8).position(|v| v == b"BY_CLASS").unwrap();
    class[start] = b'X';
    fs::write(&creativecore, zip(files)).unwrap();
    for (side, report) in sides {
        let other = report(&i, w.path(), &[&creativecore, &jar]);
        // Each of the five entrypoints asks for the filtered accessor and is refused by Mixin.
        assert_eq!(
            other["mixin"]["failed_transformations"], 5,
            "{side}: {}",
            other["failed"]
        );
        let other_failed = strip_exact_fabric_api_strict_failures(&other);
        assert_eq!(other_failed.len(), 5, "{side}: {}", other["failed"]);
        assert!(
            other_failed
                .iter()
                .all(|e| e.contains("IllegalClassLoadError")),
            "{side}: {}",
            other["failed"]
        );
        assert!(
            !other["unknown_host_calls"]
                .to_string()
                .contains("#BY_CLASS")
        );
    }
}

/// The pinned shims have no initialized category order or key maps.
/// Even a discarded result must stop before allocating an empty final shim.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/KeyMapping$Category#INVENTORYLnet/minecraft/client/KeyMapping$Category; and com/mojang/blaze3d/platform/InputConstants#UNKNOWNLcom/mojang/blaze3d/platform/InputConstants$Key; (counted before downgrade_unshimmed_answer under B3/B5)"]
fn client_missing_initializers_count_the_producer() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "stateprobe",
        None,
        Some((
            "fx/State.java",
            r#"package fx;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.resources.Identifier;
import com.mojang.blaze3d.platform.InputConstants;
public class State {
    public static void inventory() { Object unused = Category.INVENTORY; }
    public static void custom() { Category.register(Identifier.parse("probe:new")); }
    public static void key() { Object unused = InputConstants.UNKNOWN; }
}"#,
        )),
        json!({"main":["fx.State::inventory","fx.State::custom","fx.State::key"]}),
    );
    let r = client_report(&i, w.path(), &[&jar]);
    assert_eq!(r["failed"].as_array().unwrap().len(), 3, "{}", r["failed"]);
    for field in [
        "net/minecraft/client/KeyMapping$Category#INVENTORYLnet/minecraft/client/KeyMapping$Category;",
        "net/minecraft/client/KeyMapping$Category#register(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/client/KeyMapping$Category;",
        "com/mojang/blaze3d/platform/InputConstants#UNKNOWNLcom/mojang/blaze3d/platform/InputConstants$Key;",
    ] {
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!([field, 1])),
            "missing {field}: {}",
            r["failed"]
        );
        assert!(
            r["failed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e.as_str().unwrap().contains(field)),
            "{}",
            r["failed"]
        );
    }
}

/// A mod with Fabric API's id and nothing in it, for [`fixture_mod`]'s dependency: a launch with it
/// has none of Fabric API's Mixins.
fn empty_fabric_api(work: &Path) -> PathBuf {
    let jar = work.join("empty-fabric-api.jar");
    let meta = json!({"schemaVersion":1, "id":"fabric-api", "version":"1"});
    fs::write(
        &jar,
        zip(vec![(
            "fabric.mod.json".to_owned(),
            meta.to_string().into_bytes(),
        )]),
    )
    .unwrap();
    jar
}

/// The Fabric client renames the dispatch thread between preLaunch and main, inside the window
/// where the client instance stands. Fabric API's own Mixins on `Minecraft` are not all read, so
/// with it neither the instance nor the name is known. A mod can change its name again. A generic
/// client launch still has an unknown thread.
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn play_client_dispatch_name_follows_the_entrypoint_window() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "threadprobe",
        None,
        Some((
            "fx/ThreadProbe.java",
            r#"package fx;
public class ThreadProbe {
    static Thread seen;
    static void check(String expected) {
        if (Thread.currentThread() != seen || !expected.equals(seen.getName()))
            throw new AssertionError(expected);
    }
    public static void before() {
        seen = Thread.currentThread();
        seen.setName("before-game");
        check("before-game");
    }
    public static void first() { seen = Thread.currentThread(); check("Render thread"); }
    public static void rename() { check("Render thread"); seen.setName("in-client"); }
    public static void after() { check("in-client"); }
}"#,
        )),
        json!({"preLaunch":["fx.ThreadProbe::before"],"main":["fx.ThreadProbe::first"],
               "client":["fx.ThreadProbe::rename","fx.ThreadProbe::after"]}),
    );
    let empty = empty_fabric_api(w.path());
    for (play, api) in [
        (false, &i.api),
        (true, &i.api),
        (false, &empty),
        (true, &empty),
    ] {
        let flags: &[&str] = if play { &["--fabric-play-client"] } else { &[] };
        let kind = if play {
            "fabric-client"
        } else {
            "preLaunch,main,client"
        };
        let known = play && *api == empty;
        let r = run_entity_probe_flags(&i, w.path(), &jar, kind, Some(api), flags);
        let probe: Vec<_> = r["entrypoint_results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["class"] == "fx.ThreadProbe")
            .map(|row| row["returned"].as_bool().unwrap())
            .collect();
        let expected: &[bool] = match (play, known) {
            (true, true) => &[true, true, true],
            (true, false) => &[false, false, false],
            (false, _) => &[true, false, false, false],
        };
        assert_eq!(probe, expected, "{}", r["failed"]);
        let counted = r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|call| call[0] == "java/lang/Thread#getName()Ljava/lang/String;");
        assert_eq!(counted, !known, "{}", r["failed"]);
    }
}

/// `Minecraft.getInstance()` where Loader 0.20.1 runs the entrypoints: inside 26.3's
/// constructor, after its one store to `instance` and before `options`, `gui` and any world.
/// `preLaunch` runs before the constructor. What the host cannot say about the client refuses.
/// `submit(Runnable)` queues, and `run` never drains it.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/Minecraft#getInstance()Lnet/minecraft/client/Minecraft;"]
fn the_client_instance_stands_from_its_entrypoints_on() {
    const GET: &str =
        "net/minecraft/client/Minecraft#getInstance()Lnet/minecraft/client/Minecraft;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "clientprobe",
        None,
        Some((
            "fx/Client.java",
            r#"package fx;
import net.minecraft.client.Minecraft;
public class Client {
    static Minecraft held;
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    public static void early() { Minecraft.getInstance(); }
    public static void hold() {
        held = Minecraft.getInstance();
        check(held != null && held == Minecraft.getInstance());
        check(held.player == null && held.level == null && held.gameMode == null);
        check(held.hitResult == null && held.options == null && held.gui == null);
        check(held.getEntityRenderDispatcher() == null);
    }
    public static void again() { check(held != null && held == Minecraft.getInstance()); }
    public static void directory() {
        java.io.File folder = held.gameDirectory;
        check(folder != null && folder == held.gameDirectory);
        check(folder.getPath().equals("/horizon/game"));
        // Virtual, like every file below it: the test looks for these on the disk.
        new java.io.File(folder, "clientprobe").mkdirs();
    }
    public static void user() { held.getUser().getName(); }
    public static void execute() { held.execute(() -> {}); }
    public static void submit() { check(!held.submit(() -> {}).isDone()); }
}"#,
        )),
        json!({"preLaunch":["fx.Client::early"], "main":["fx.Client::hold"],
            "client":["fx.Client::again","fx.Client::directory","fx.Client::user",
                      "fx.Client::execute","fx.Client::submit"]}),
    );
    let failures = |r: &Value| {
        r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap().to_owned())
            // Not Fabric API's own client entrypoints.
            .filter(|e| e.contains(" fx.Client"))
            .collect::<Vec<_>>()
    };
    // Fabric API's own Mixins on `Minecraft` are not all read, so with it no phase is answered.
    let r = run_entity_probe(&i, w.path(), &jar, "preLaunch,main,client", Some(&i.api));
    let failed = failures(&r);
    assert_eq!(failed.len(), 7, "{failed:?}");
    for (failure, phase) in failed.iter().zip(["preLaunch ", "main "]) {
        assert!(
            failure.starts_with(phase) && failure.contains(GET),
            "{failed:?}"
        );
    }
    assert_eq!(r["client_tasks"], Value::Null, "nothing was queued");

    let r = run_entity_probe(
        &i,
        w.path(),
        &jar,
        "preLaunch,main,client",
        Some(&empty_fabric_api(w.path())),
    );
    let failed = failures(&r);
    assert_eq!(failed.len(), 3, "{failed:?}");
    assert!(
        failed[0].starts_with("preLaunch ") && failed[0].contains(GET),
        "{failed:?}"
    );
    for (failure, member) in failed[1..].iter().zip(["getUser", "#execute("]) {
        assert!(
            failure.starts_with("client ") && failure.contains(member),
            "{member}: {failed:?}"
        );
    }
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0] == GET),
        "{}",
        r["unknown_host_calls"]
    );

    assert_eq!(r["client_tasks"]["pending"], 1, "{}", r["client_tasks"]);

    // Naming the game folder is no counted call, and nothing went to the real disk.
    assert!(
        !r["unknown_host_calls"]
            .to_string()
            .contains("gameDirectory"),
        "{}",
        r["unknown_host_calls"]
    );
    assert!(!Path::new("/horizon/game/clientprobe").exists());

    // A selected Mixin on the method: the one the constructor stored may not be what it returns.
    let source = write(
        &w.path().join("mixin-src/fx/other/ClientMixin.java"),
        r#"package fx.other;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.client.Minecraft", remap = false)
public abstract class ClientMixin {
    @Inject(method = "getInstance", at = @At("HEAD"))
    private static void head(CallbackInfoReturnable<Object> info) {}
}"#,
    );
    let classes = w.path().join("mixin-classes");
    javac(&i.cp, &[source], &classes);
    let edited = w.path().join("clientmixin.jar");
    fs::write(
        &edited,
        zip(vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"clientmixin", "version":"1",
                    "mixins":["clientmixin.mixins.json"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "clientmixin.mixins.json".to_owned(),
                json!({"package":"fx.other", "compatibilityLevel":"JAVA_21",
                    "client":["ClientMixin"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "fx/other/ClientMixin.class".to_owned(),
                fs::read(classes.join("fx/other/ClientMixin.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let r = client_report(&i, w.path(), &[&edited, &jar]);
    let failed = failures(&r);
    assert!(
        failed
            .iter()
            .any(|e| e.starts_with("main fx.Client") && e.contains(GET)),
        "{failed:?}"
    );
}

/// An optional local overlay after the runtime but ahead of fdcd7c055. Expected
/// registrations, numeric switch arms and messages come from local javap facts.
/// The oracle never loads game classes. Also check mod field rewrites vs direct
/// reads in a test-only observer on the parent classpath.
#[test]
#[ignore = "requires local DECAF_INPUT_TABLE and DECAF_INPUT_OVERLAY"]
fn local_input_registry() {
    check_input_registry(&std::env::var("DECAF_INPUT_OVERLAY").unwrap());
}

/// The overlay's categories stand only for the selection they were built from. With a failed
/// plugin that may name unseen Mixins (IMBlocker's state in the 198 pack), or with the vanilla
/// order while Fabric's sort is selected, each use counts its own member and refuses. The class
/// must stay initialized: a failed initializer would hide the later members' keys.
#[test]
#[ignore = "requires local DECAF_INPUT_OVERLAY and DECAF_INPUT_VANILLA; blocked by net/minecraft/client/KeyMapping$Category#INVENTORYLnet/minecraft/client/KeyMapping$Category;"]
fn local_categories_count_under_an_unresolved_selection() {
    let fabric = std::env::var("DECAF_INPUT_OVERLAY").unwrap();
    let vanilla = std::env::var("DECAF_INPUT_VANILLA").unwrap();
    let failing = Some("throw new IllegalStateException();");
    for (overlay, plugin, global) in [
        (&fabric, None, false),
        (&fabric, failing, true),
        (&vanilla, None, false),
    ] {
        let exact = overlay == &fabric && plugin.is_none();
        let mut i = inputs();
        let w = tempfile::tempdir().unwrap();
        let release = i.facts.with_file_name("shims.jar").display().to_string();
        i.cp = i.cp.replacen(&release, &format!("{overlay}:{release}"), 1);
        let jar = fixture_mod(
            w.path(),
            &i,
            "categorygate",
            plugin,
            Some((
                "fx/Gate.java",
                r#"package fx;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.resources.Identifier;
public class Gate {
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    public static void inventory() { check(Category.INVENTORY == Category.INVENTORY); }
    public static void register() {
        Identifier id = Identifier.parse("probe:new");
        Category made = Category.register(id);
        check(made.id() == id);
        try { Category.register(Identifier.parse("probe:new")); throw new AssertionError(); }
        catch (IllegalArgumentException duplicate) {
            check(duplicate.getMessage().equals("Category 'probe:new' is already registered."));
        }
    }
    public static void construct() {
        check(new Category(Identifier.parse("probe:x")).equals(new Category(Identifier.parse("probe:x"))));
    }
}"#,
            )),
            json!({"main":["fx.Gate::inventory","fx.Gate::register","fx.Gate::construct"]}),
        );
        let r = client_report(&i, w.path(), &[&jar]);
        assert_eq!(
            !r["mixin"]["selection_global"].is_null(),
            global,
            "{}",
            r["mixin"]["selection_global"]
        );
        let failed = r["failed"].as_array().unwrap();
        assert_eq!(failed.is_empty(), exact, "{failed:?}");
        let calls = r["unknown_host_calls"].as_array().unwrap();
        for member in [
            "INVENTORYLnet/minecraft/client/KeyMapping$Category;",
            "register(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/client/KeyMapping$Category;",
            "<init>(Lnet/minecraft/resources/Identifier;)V",
        ] {
            let key = format!("net/minecraft/client/KeyMapping$Category#{member}");
            assert_eq!(calls.contains(&json!([key, 1])), !exact, "{key}: {calls:?}");
            assert_eq!(
                failed.iter().any(|e| e.as_str().unwrap().contains(&key)),
                !exact,
                "{key}: {failed:?}"
            );
        }
    }
}

fn check_input_registry(overlay: &str) {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let release = i.facts.with_file_name("shims.jar").display().to_string();
    i.cp = i.cp.replacen(&release, &format!("{overlay}:{release}"), 1);
    let table: Value =
        serde_json::from_slice(&fs::read(std::env::var("DECAF_INPUT_TABLE").unwrap()).unwrap())
            .unwrap();
    let categories = table["categories"].as_array().unwrap();
    let keys = table["keys"].as_array().unwrap();
    let numeric = table["numeric"].as_array().unwrap();
    assert_eq!((categories.len(), keys.len(), numeric.len()), (8, 255, 20));
    let mut category_cases = String::new();
    for (index, row) in categories.iter().enumerate() {
        category_cases.push_str(&format!(
            "builtin({index}, Category.{}, {});\n",
            row[0].as_str().unwrap(),
            row[1]
        ));
    }
    let mut key_cases = String::new();
    for row in keys {
        let digit = numeric
            .iter()
            .find(|n| n[0] == row[1])
            .map_or(-1, |n| n[1].as_i64().unwrap());
        key_cases.push_str(&format!(
            "key(Type.{}, {}, {}, {digit});\n",
            row[0].as_str().unwrap(),
            row[1],
            row[2]
        ));
    }
    let observer = write(
        &w.path().join("observer/Order.java"),
        r#"package observer;
import java.util.List;
import net.minecraft.client.KeyMapping.Category;
public class Order {
    public static Object current(Object value) throws Exception {
        return decaf.rt.fabric.ClientKeyAccessor.currentKey(value);
    }
    public static List<?> categories() throws Exception {
        var field = Category.class.getDeclaredField("SORT_ORDER");
        field.setAccessible(true);
        return (List<?>) field.get(null);
    }
}"#,
    );
    let support = w.path().join("support");
    javac(&i.cp, &[observer], &support);
    i.cp.push_str(&format!(":{}", support.display()));
    let source = r#"package fx;
import com.mojang.blaze3d.platform.InputConstants;
import com.mojang.blaze3d.platform.InputConstants.Key;
import com.mojang.blaze3d.platform.InputConstants.Type;
import java.util.*;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.resources.Identifier;
import net.minecraft.client.KeyMapping;
public class Inputs {
    static void check(boolean value) { if (!value) throw new AssertionError(); }

    static void duplicate(Identifier id) {
        try { Category.register(id); throw new AssertionError(); }
        catch (IllegalArgumentException ex) {
            check(ex.getMessage().equals(String.format(Locale.ROOT, @DUPLICATE@, id)));
        }
    }

    static void builtin(int index, Category c, String path) throws Exception {
        check(observer.Order.categories().get(index) == c);
        check(c.id() == c.id() && c.id().equals(Identifier.withDefaultNamespace(path)));
        duplicate(Identifier.withDefaultNamespace(path));
    }

    public static void categories() throws Exception {
        @CATEGORIES@
        List<?> order = observer.Order.categories();
        check(order.size() == 8);
        Identifier id = Identifier.parse("test:z");
        Category first = Category.register(id);
        check(first.id() == id && first == order.get(8));
        Category empty = new Category(null);
        check(empty.id() == null && empty.hashCode() == 0 && empty.equals(new Category(null)));
        check(empty.toString().equals("Category[id=null]"));
        Category equal = new Category(Identifier.parse("test:z"));
        check(first != equal && first.equals(equal) && equal.equals(first));
        check(!first.equals(null) && !first.equals(id) && !first.equals(Category.INVENTORY));
        check(first.hashCode() == 31 * "test".hashCode() + "z".hashCode());
        check(first.toString().equals("Category[id=test:z]"));
        duplicate(equal.id());
        check(order.size() == 9 && order.get(8) == first);
        Category second = Category.register(Identifier.parse("aaa:z"));
        Category third = Category.register(Identifier.parse("test:a"));
        Category fourth = Category.register(Identifier.withDefaultNamespace("later"));
        check(order.get(8) == fourth && order.get(9) == second);
        check(order.get(10) == third && order.get(11) == first);
        check(order == observer.Order.categories() && order.size() == 12);
    }

    static void key(Type type, int code, String name, int digit) {
        Key k = InputConstants.getKey(name);
        check(k == type.getOrCreate(code) && k == InputConstants.getKey(new String(name)));
        check(k.getName() == name && k.toString() == name);
        check(k.getValue() == code && k.getType() == type && k.equals(k));
        check(k.hashCode() == Objects.hash(type, code));
        check(k.getNumericKeyValue().orElse(-1) == digit);
    }

    public static void keys() {
        check(InputConstants.UNKNOWN == Type.KEYBOARD.getOrCreate(0));
        check(Type.values() != Type.values() && Type.values().length == 2);
        check(Type.valueOf("MOUSE") == Type.values()[1] && Type.KEYBOARD == Type.values()[0]);
        @KEYS@
        Key a = Type.KEYBOARD.getOrCreate(-1234);
        Key b = Type.MOUSE.getOrCreate(-1234);
        check(a != b && !a.equals(b) && !a.equals(null));
        check(a.getName() == a.toString() && a.getName().equals(@K@ + ".-1234"));
        check(InputConstants.getKey(@K@ + ".-1234") == a);
        check(InputConstants.getKey(@M@ + "?-1234") == b);
        check(Type.MOUSE.getOrCreate(30).getNumericKeyValue().orElse(-1) == 1);
        // A dynamic code can replace a built-in name without replacing its code entry.
        Key one = InputConstants.getKey(@K@ + ".1");
        check(one == Type.KEYBOARD.getOrCreate(30));
        Key replacement = Type.KEYBOARD.getOrCreate(1);
        check(one != replacement && InputConstants.getKey(@K@ + ".1") == replacement);
        check(Type.KEYBOARD.getOrCreate(30) == one);
        try { InputConstants.getKey(@K@ + ".oops"); throw new AssertionError(); }
        catch (NumberFormatException ex) { check(ex.getMessage().equals("For input string: \"oops\"")); }
        try { InputConstants.getKey((String) null); throw new AssertionError(); }
        catch (NullPointerException ex) {
            check(ex.getMessage().equals("Cannot invoke \"String.startsWith(String)\" because \"name\" is null"));
        }
        try { InputConstants.getKey("bogus"); throw new AssertionError(); }
        catch (IllegalArgumentException ex) { check(ex.getMessage().equals(@UNKNOWN@ + "bogus")); }
    }

    public static void mappings() throws Exception {
        Key a = Type.KEYBOARD.getOrCreate(30), b = Type.MOUSE.getOrCreate(2);
        String name = new String("test.a");
        var first = new KeyMapping(name, 30, Category.INVENTORY);
        check(first.getName() == name && first.getCategory() == Category.INVENTORY);
        check(!first.isUnbound());
        var second = new KeyMapping("test.b", Type.MOUSE, 2, Category.INVENTORY);
        var third = new KeyMapping("test.c", Type.MOUSE, 2, Category.INVENTORY, 5);
        check(first.getDefaultKey() == a && observer.Order.current(first) == a);
        check(second.getDefaultKey() == b && observer.Order.current(second) == b);
        check(third.getDefaultKey() == b && observer.Order.current(third) == b);
        check(first.saveString() == a.getName());
        first.setKey(b);
        check(first.getDefaultKey() == a && observer.Order.current(first) == b);
        check(first.saveString() == b.getName() && observer.Order.current(second) == b);
        third.setKey(InputConstants.UNKNOWN);
        check(third.isUnbound() && third.getDefaultKey() == b);
        var ctor = KeyMapping.class.getDeclaredConstructor(String.class, int.class, Category.class);
        ctor.setAccessible(true);
        check(ctor.isAccessible());
        var reflected = ctor.newInstance("test.d", 30, Category.INVENTORY);
        check(observer.Order.current(reflected) == a && reflected.getDefaultKey() == a);
    }

    public static void otherConstructor() throws Exception {
        KeyMapping.class.getDeclaredConstructor(String.class, Type.class, int.class, Category.class)
                .setAccessible(true);
    }

    public static void display() { InputConstants.UNKNOWN.getDisplayName(); }
    public static void mouse() { Type.MOUSE.getOrCreate(1).getDisplayName(); }
    public static void label() { Category.INVENTORY.label(); }
    public static void client() { net.minecraft.client.Minecraft.getInstance(); }
}"#
        .replace("@DUPLICATE@", &table["duplicate"].to_string())
        .replace("@UNKNOWN@", &table["unknown"].to_string())
        .replace("@CATEGORIES@", &category_cases)
        .replace("@KEYS@", &key_cases)
        .replace("@K@", &table["prefixes"][0].to_string())
        .replace("@M@", &table["prefixes"][1].to_string());
    let jar = fixture_mod(
        w.path(),
        &i,
        "localkeys",
        None,
        Some(("fx/Inputs.java", &source)),
        json!({"main":["fx.Inputs::categories","fx.Inputs::keys","fx.Inputs::mappings",
                       "fx.Inputs::otherConstructor","fx.Inputs::display",
                       "fx.Inputs::mouse","fx.Inputs::label","fx.Inputs::client"]}),
    );
    let r = client_report(&i, w.path(), &[&jar]);
    assert_eq!(r["failed"].as_array().unwrap().len(), 4, "{}", r["failed"]);
    assert!(
        r["failed"]
            .to_string()
            .contains("java/lang/reflect/Constructor#setAccessible(Z)V")
    );
    for row in r["unknown_host_calls"].as_array().unwrap() {
        let key = row[0].as_str().unwrap();
        if key.starts_with("com/mojang/blaze3d/platform/InputConstants")
            || key.starts_with("net/minecraft/client/KeyMapping$Category#")
        {
            assert!(
                key.contains("#getDisplayName(") || key.contains("#label("),
                "{row}"
            );
        }
    }
    for (expected, count) in [
        ("net/minecraft/client/KeyMapping#<mappingTables>()V", 4),
        (
            "net/minecraft/client/KeyMapping#setKey(Lcom/mojang/blaze3d/platform/InputConstants$Key;)V",
            2,
        ),
        (
            "com/mojang/blaze3d/platform/InputConstants$Key#getDisplayName()Lnet/minecraft/network/chat/Component;",
            2,
        ),
        (
            "net/minecraft/client/KeyMapping$Category#label()Lnet/minecraft/network/chat/Component;",
            1,
        ),
    ] {
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!([expected, count])),
            "{}",
            r["unknown_host_calls"]
        );
    }
}

/// Exercise the shipped casts. Kuma's own classes read the fields its mixin adds: the same
/// reference on each read, and one per mapping, never a fresh KeyModifiers.none(). A cast in any
/// other class refuses, and so does every use beside a mixin on KeyMapping nobody read.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, client overlay, Fabric API and release shims; blocked by net/minecraft/client/KeyMapping$Category#INVENTORYLnet/minecraft/client/KeyMapping$Category;"]
fn client_kuma_state_follows_its_mapping_under_reviewed_mixins() {
    for other in [None, Some("mixin net.minecraft.client.KeyMapping")] {
        kuma_state(other);
    }
}

fn kuma_state(other: Option<&str>) {
    let mut i = inputs();
    let overlay = std::env::var("DECAF_INPUT_OVERLAY").unwrap();
    let release = i.facts.with_file_name("shims.jar").display().to_string();
    i.cp = i.cp.replacen(&release, &format!("{overlay}:{release}"), 1);
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let w = tempfile::tempdir().unwrap();
    let mut archive =
        ZipArchive::new(fs::File::open(dir.join("balm-fabric-26.3-26.3.0.4.jar")).unwrap())
            .unwrap();
    let mut kuma = Vec::new();
    archive
        .by_name("META-INF/jars/kuma-api-fabric-26.3.0.4.jar")
        .unwrap()
        .read_to_end(&mut kuma)
        .unwrap();
    let api = w.path().join("kuma.jar");
    fs::write(&api, kuma).unwrap();
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", api.display()));
    let probe = r#"package fx;
import net.blay09.mods.kuma.api.*;
import net.minecraft.client.KeyMapping;
import net.minecraft.resources.Identifier;
import com.mojang.blaze3d.platform.InputConstants.Type;
public class Binding {
    static void check(boolean value) { if (!value) throw new AssertionError(); }
    public static void direct() {
        Object mapping = new KeyMapping("test.direct", 30, KeyMapping.Category.INVENTORY);
        check(mapping instanceof KumaKeyMapping);
    }
    public static void read() {
        var mapping = new KeyMapping("test.kuma", 30, KeyMapping.Category.INVENTORY);
        mapping.setKey(Type.MOUSE.getOrCreate(2));
        var binding = InputBinding.of(mapping);
        check(binding.key() == Type.MOUSE.getOrCreate(2) && binding.modifiers().isEmpty());
        binding.modifiers().addModifier(KeyModifier.ALT);
        check(InputBinding.of(mapping).modifiers() == binding.modifiers());
        var second = new KeyMapping("test.second", 30, KeyMapping.Category.INVENTORY);
        check(InputBinding.of(second).modifiers().isEmpty());

        var modifiers = KeyModifiers.of(KeyModifier.CONTROL);
        var managed = Kuma.createKeyMapping(Identifier.parse("test:managed"))
                .withDefault(InputBinding.key(14, modifiers))
                .withContext(KeyConflictContext.SCREEN).build();
        check(managed.getBinding().key() == Type.KEYBOARD.getOrCreate(14));
        check(managed.getBinding().modifiers() == modifiers);

        Kuma.wrap(second).build();
        try { Kuma.wrap(second); throw new AssertionError(); }
        catch (IllegalStateException wrapped) {}
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "bindingtest",
        other,
        Some(("fx/Binding.java", probe)),
        json!({"main":["fx.Binding::direct", "fx.Binding::read"]}),
    );
    i.cp = runtime;
    let r = client_report(&i, w.path(), &[&api, &jar]);
    assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
    let failed: Vec<&str> = r["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .filter(|line| line.starts_with("main fx.Binding"))
        .collect();
    let refused = if other.is_none() { 1 } else { 2 };
    assert_eq!(failed.len(), refused, "{}", r["failed"]);
    for line in failed {
        assert!(
            line.starts_with("main fx.Binding: net.blay09.mods.kuma.api.KumaKeyMapping:")
                && line.contains("KeyMapping#<injectedInterface>"),
            "{line}"
        );
    }
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .contains(&json!([
                "net/minecraft/client/KeyMapping#<injectedInterface>()V",
                refused
            ])),
        "{}",
        r["unknown_host_calls"]
    );
}

/// Voice Chat 2.6.27 declares its three packs and hands their source to the game's repository.
/// The declaration runs, and the source which nothing delivers counts once. The same cast in
/// another mod's class is still refused.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, client overlay, Fabric API and release shims; blocked by net/minecraft/server/packs/repository/PackSource#BUILT_INLnet/minecraft/server/packs/repository/PackSource;"]
fn client_voicechat_declares_its_packs_and_counts_their_source() {
    const PACKS: &str = "net/minecraft/server/packs/repository";
    let mut i = inputs();
    let overlay = std::env::var("DECAF_INPUT_OVERLAY").unwrap();
    let release = i.facts.with_file_name("shims.jar").display().to_string();
    i.cp = i.cp.replacen(&release, &format!("{overlay}:{release}"), 1);
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let voice = dir.join("voicechat-fabric-2.6.27+26.3.jar");
    let w = tempfile::tempdir().unwrap();
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", voice.display()));
    let probe = r#"package fx;
import de.maxhenkel.voicechat.resourcepacks.IPackRepository;
import net.minecraft.client.Minecraft;
import net.minecraft.server.packs.repository.PackSource;
public class Packs {
    public static void source() {
        PackSource source = PackSource.BUILT_IN;
        if (source == null || source != PackSource.BUILT_IN || !source.equals(PackSource.BUILT_IN))
            throw new AssertionError("BUILT_IN");
    }
    public static void cast() {
        Object repository = Minecraft.getInstance().getResourcePackRepository();
        ((IPackRepository) repository).voicechat$addSource(null);
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "packprobe",
        None,
        Some(("fx/Packs.java", probe)),
        json!({"client":["fx.Packs::source", "fx.Packs::cast"]}),
    );
    i.cp = runtime;
    // main-client selects a client environment but only runs main.
    let r = client_stage_report(&i, w.path(), &[&voice, &jar], None, "fabric-client");
    let calls = r["unknown_host_calls"].as_array().unwrap();
    let add = format!("{PACKS}/PackRepository#voicechat$addSource(L{PACKS}/RepositorySource;)V");
    assert!(
        calls.contains(&json!([add, 1])),
        "failures: {}, calls: {calls:?}",
        r["failed"]
    );
    assert!(
        !r["unknown_host_calls"]
            .to_string()
            .contains("PackSource#BUILT_IN"),
        "{calls:?}"
    );
    let failed: Vec<&str> = r["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect();
    // Voice Chat's own entrypoint may still stop later, at its natives or its network.
    for line in failed
        .iter()
        .filter(|line| line.contains("FabricVoicechatClientMod"))
    {
        for passed in ["PackLocationInfo", "PackSource", "PackRepository"] {
            assert!(!line.contains(passed), "{line}");
        }
    }
    let probe: Vec<_> = failed
        .iter()
        .filter(|line| line.contains("fx.Packs"))
        .collect();
    assert_eq!(probe.len(), 1, "{failed:?}");
    assert!(probe[0].contains("getResourcePackRepository"), "{probe:?}");
}

/// Only BCLib's own initializer may use its `ItemAccessor`. The same cast, and an `instanceof`, in
/// another mod's class are refused by the filtered Mixin's name.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS with bclib-26.302.2.jar, Fabric API, runtime and release shims; blocked by net/minecraft/world/item/Items#POTIONLnet/minecraft/world/item/Item;"]
fn bclib_item_accessor_is_refused_outside_its_initializer() {
    let mut i = inputs();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let bclib = dir.join("bclib-26.302.2.jar");
    let w = tempfile::tempdir().unwrap();
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", bclib.display()));
    let probe = r#"package fx;
import net.minecraft.world.item.Items;
import org.betterx.bclib.mixin.common.ItemAccessor;
public class Remainders {
    public static void cast() {
        Object potion = Items.POTION;
        ((ItemAccessor) potion).bcl_craftingRemainingItem();
    }
    public static void test() {
        Object potion = Items.POTION;
        if (potion instanceof ItemAccessor) throw new AssertionError("instance");
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "remainderprobe",
        None,
        Some(("fx/Remainders.java", probe)),
        json!({"main":["fx.Remainders::cast", "fx.Remainders::test"]}),
    );
    i.cp = runtime;
    // BCLib requires WorldWeaver, which also supplies WunderLib.
    let wover = dir.join("worldweaver-26.302.2.jar");
    let r = server_report(&i, w.path(), &[&bclib, &wover, &jar]);
    assert!(r["failed"].is_array(), "{r}");
    let failed: Vec<&str> = r["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line.as_str().unwrap())
        .filter(|line| line.contains("fx.Remainders"))
        .collect();
    assert_eq!(failed.len(), 2, "{}", r["failed"]);
    for line in failed {
        assert!(
            line.contains(
                "unwoven game interface: mod=bclib mixin=org.betterx.bclib.mixin.common.ItemAccessor"
            ),
            "{line}"
        );
    }
}

/// How [`remainder_cells`] departs from the shipped launch.
enum RemainderCase {
    Shipped,
    /// The probe has a Mixin on `Item` with its own setter of the field.
    RivalMixin,
    /// The probe's access widener makes the field mutable.
    MutableField,
    /// One more newline in `bclib.mixins.common.json`.
    ChangedConfig,
}

const BCLIB: &str = "org.betterx.bclib.BCLib";
const REMAINDER_GET: &str = "net/minecraft/world/item/Item#bcl_craftingRemainingItem()Lnet/minecraft/world/item/ItemStackTemplate;";
const REMAINDER_SET: &str = "net/minecraft/world/item/Item#bcl_setCraftingRemainingItem(Lnet/minecraft/world/item/ItemStackTemplate;)V";

/// The real BCLib and WorldWeaver after Fabric API, with a probe whose main entrypoint is
/// `fx.RemainderCellsMod::entry`. Mods start in the order of their ids, so `id` decides whether
/// that is before or after BCLib. The probe reaches the natives through a class of the parent's.
fn remainder_cells(id: &str, entry: &str, case: RemainderCase, client: bool) -> Value {
    let mut i = inputs();
    let mods = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let mut bclib = mods.join("bclib-26.302.2.jar");
    let wover = mods.join("worldweaver-26.302.2.jar");
    let w = tempfile::tempdir().unwrap();
    let work = w.path();
    // Not `javac` above: the runtime's classes are newer than its release.
    let compile = |cp: &str, sources: &[PathBuf], out: &Path| {
        fs::create_dir_all(out).unwrap();
        let output = Command::new("javac")
            .args(["--release", "25", "-proc:none", "-cp", cp, "-d"])
            .arg(out)
            .args(sources)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    let support = work.join("support");
    let cells = write(
        &work.join("support-src/fixture/RemainderCells.java"),
        include_str!("fixtures/gamemixins/RemainderCells.java"),
    );
    compile(&i.cp, &[cells], &support);
    i.cp.push_str(&format!(":{}", support.display()));

    let mut meta = json!({
        "schemaVersion": 1, "id": id, "version": "1", "depends": {"fabric-api": "*"},
        "entrypoints": {"main": [format!("fx.RemainderCellsMod::{entry}")]},
    });
    let mut sources = vec![write(
        &work.join("probe-src/fx/RemainderCellsMod.java"),
        include_str!("fixtures/gamemixins/RemainderCellsMod.java"),
    )];
    let mut files = Vec::new();
    match case {
        RemainderCase::Shipped => {}
        RemainderCase::RivalMixin => {
            sources.push(write(
                &work.join("probe-src/fx/mixin/Rival.java"),
                r#"package fx.mixin;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStackTemplate;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.gen.Accessor;
@Mixin(value = Item.class, remap = false)
public interface Rival {
    @Mutable @Accessor("craftingRemainingItem") void rival$set(ItemStackTemplate template);
}"#,
            ));
            meta["mixins"] = json!(["fx.mixins.json"]);
            files.push((
                "fx.mixins.json".to_owned(),
                json!({"required":true, "package":"fx.mixin",
                    "compatibilityLevel":"JAVA_21", "mixins":["Rival"]})
                .to_string()
                .into_bytes(),
            ));
        }
        RemainderCase::MutableField => {
            meta["accessWidener"] = json!("fx.accesswidener");
            files.push((
                "fx.accesswidener".to_owned(),
                b"accessWidener v2 official\nmutable field net/minecraft/world/item/Item craftingRemainingItem Lnet/minecraft/world/item/ItemStackTemplate;\n".to_vec(),
            ));
        }
        RemainderCase::ChangedConfig => {
            let mut archive = ZipArchive::new(fs::File::open(&bclib).unwrap()).unwrap();
            let mut entries = Vec::new();
            let mut changed = 0;
            for index in 0..archive.len() {
                let mut entry = archive.by_index(index).unwrap();
                if entry.is_dir() {
                    continue;
                }
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                if name == "bclib.mixins.common.json" {
                    bytes.push(b'\n');
                    changed += 1;
                }
                entries.push((name, bytes));
            }
            assert_eq!(changed, 1);
            bclib = work.join("bclib-26.302.2.jar");
            fs::write(&bclib, zip(entries)).unwrap();
        }
    }
    let classes = work.join("probe-classes");
    compile(&i.cp, &sources, &classes);
    for path in walk(&classes) {
        let name = path.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.to_owned(), fs::read(&path).unwrap()));
    }
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let probe = work.join("probe.jar");
    fs::write(&probe, zip(files)).unwrap();

    let jars: [&Path; 3] = [&wover, &bclib, &probe];
    if client {
        // BCLib checks fabric-api.datagen right after the setter. Only a declared
        // play launch guarantees that it is absent on a client.
        client_stage_report_flags(
            &i,
            work,
            &jars,
            None,
            "fabric-client",
            &["--fabric-play-client"],
        )
    } else {
        server_report(&i, work, &jars)
    }
}

/// The counted calls about `Item.craftingRemainingItem` and about making a template of an item.
fn remainder_calls(r: &Value) -> BTreeMap<String, u64> {
    r["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row[0].as_str().unwrap(), row[1].as_u64().unwrap()))
        .filter(|(call, _)| {
            call.starts_with("net/minecraft/world/item/Item#")
                && call.to_lowercase().contains("craftingremain")
                || call.starts_with("net/minecraft/world/item/ItemStackTemplate#<init>(Lnet/minecraft/world/item/Item;)")
        })
        .map(|(call, count)| (call.to_owned(), count))
        .collect()
}

/// The probe's entrypoint ran to its end, and BCLib's returned or not as `returned` says.
/// Hands back BCLib's failure, empty when there is none.
fn remainder_mains(r: &Value, returned: bool, what: &str) -> String {
    assert_eq!(
        fixture_rows(r, "fx.RemainderCellsMod"),
        (vec![], vec![true]),
        "{what}: {}",
        r["failed"]
    );
    let (failed, ran) = fixture_rows(r, BCLIB);
    assert_eq!(ran, [returned], "{what}: {}", r["failed"]);
    assert_eq!(failed.len(), usize::from(!returned), "{what}: {failed:?}");
    failed.concat()
}

/// BCLib's own initializer reads the potion's empty remainder and writes the glass bottle. The
/// write is kept for the session and counted once, for the game does not get it.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS with bclib and worldweaver 26.302.2, Fabric API, runtime and release shims; blocked by net/minecraft/core/component/DataComponentType#builder()Lnet/minecraft/core/component/DataComponentType$Builder;"]
fn bclib_potion_remainder_is_kept_and_counted_once() {
    for client in [false, true] {
        let what = if client { "client" } else { "server" };
        let r = remainder_cells("zremainder", "shipped", RemainderCase::Shipped, client);
        remainder_mains(&r, true, what);
        assert_eq!(
            remainder_calls(&r),
            BTreeMap::from([(REMAINDER_SET.to_owned(), 1)]),
            "{what}"
        );
    }
}

/// BCLib writes only when its getter answers null or air. With a template there already it reads
/// that and leaves it, so the getter's answer passes through the lowered call.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS with bclib and worldweaver 26.302.2, Fabric API, runtime and release shims; blocked by net/minecraft/core/component/DataComponentType#builder()Lnet/minecraft/core/component/DataComponentType$Builder;"]
fn bclib_getter_sees_a_template_written_before_it() {
    let r = remainder_cells("aaremainder", "seeded", RemainderCase::Shipped, false);
    remainder_mains(&r, true, "seeded");
    // The native itself counts nothing.
    assert_eq!(remainder_calls(&r), BTreeMap::new());
}

/// A template of another item, and an object that is no template. Each has a launch of its own,
/// since a refused write may leave the remainder unknown.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS with bclib and worldweaver 26.302.2, Fabric API, runtime and release shims; blocked by net/minecraft/world/item/Items#STONELnet/minecraft/world/item/Item;"]
fn bclib_remainder_setter_refuses_other_operands() {
    for entry in ["refusedTemplate", "refusedObject"] {
        let r = remainder_cells("aaremainder", entry, RemainderCase::Shipped, false);
        // Whether BCLib may still write after it is the bridge's to decide.
        assert_eq!(
            fixture_rows(&r, "fx.RemainderCellsMod"),
            (vec![], vec![true]),
            "{entry}: {}",
            r["failed"]
        );
    }
}

/// Another writer of the field, or BCLib files that are not the pinned ones: its initializer stops
/// at the getter, and nothing is written.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS with bclib and worldweaver 26.302.2, Fabric API, runtime and release shims; blocked by net/minecraft/core/component/DataComponentType#builder()Lnet/minecraft/core/component/DataComponentType$Builder;"]
fn bclib_remainder_stays_refused_when_unverified() {
    for (what, entry, case) in [
        ("rival mixin", "unknown", RemainderCase::RivalMixin),
        ("mutable field", "nothing", RemainderCase::MutableField),
    ] {
        let r = remainder_cells("zremainder", entry, case, false);
        let failed = remainder_mains(&r, false, what);
        assert!(
            failed.contains("unverified BCLib crafting remainder")
                && failed.contains(REMAINDER_GET),
            "{what}: {failed}"
        );
        assert_eq!(
            remainder_calls(&r),
            BTreeMap::from([(REMAINDER_GET.to_owned(), 1)]),
            "{what}"
        );
    }
    let r = remainder_cells("zremainder", "nothing", RemainderCase::ChangedConfig, false);
    let failed = remainder_mains(&r, false, "changed config");
    assert!(
        failed.contains(
            "unwoven game interface: mod=bclib mixin=org.betterx.bclib.mixin.common.ItemAccessor"
        ),
        "{failed}"
    );
    assert_eq!(remainder_calls(&r), BTreeMap::new());
}

/// The real plugin reaches Platform before touching the utility. Read the same
/// utility independently without altering that plugin, its config or its guards.
#[test]
#[ignore = "requires DECAF_IMBLOCKER_JAR, DECAF_FABRIC_CLIENT_JAR, Fabric API, runtime and release shims"]
fn client_imblocker_protocol() {
    let mut i = inputs();
    let game = PathBuf::from(std::env::var_os("DECAF_FABRIC_CLIENT_JAR").unwrap());
    let imb = PathBuf::from(std::env::var_os("DECAF_IMBLOCKER_JAR").unwrap());
    let w = tempfile::tempdir().unwrap();
    let work = w.path();
    let support = work.join("support");
    fs::create_dir(&support).unwrap();
    i.cp.push_str(&format!(":{}", support.display()));
    let cp = i.cp.clone();
    i.cp.push_str(&format!(":{}", imb.display()));
    let probe = r#"package fx;
import io.github.reserveword.imblocker.common.IMBlockerCore;
import io.github.reserveword.imblocker.common.MinecraftClientUtil;
public class Protocol {
    public static boolean initialized;
    public static void observed() {
        if (!initialized) throw new AssertionError("onLoad did not read the protocol");
        game();
    }
    public static void game() { check(777, true, false, false); }
    public static void early() { check(-2, false, true, false); }
    public static void late() { check(778, true, true, false); }
    public static void bad() { check(Integer.MAX_VALUE, false, true, false); }
    public static void recursive() { check(Integer.MAX_VALUE, true, true, true); }
    public static void missing() { check(Integer.MAX_VALUE, false, false, false); }
    private static void check(int p, boolean sdl, boolean visible, boolean coreFirst) {
        if (coreFirst && !IMBlockerCore.IS_SDL_PRESENT) throw new AssertionError("Core first");
        if (!MinecraftClientUtil.isGameVersionReached(p)
                || p < Integer.MAX_VALUE && MinecraftClientUtil.isGameVersionReached(p+1)
                || IMBlockerCore.IS_SDL_PRESENT != sdl
                || !MinecraftClientUtil.isGameVersionReached(p)) throw new AssertionError("protocol or SDL");
        if ((net.minecraft.DetectedVersion.class.getResourceAsStream("/version.json") != null) != visible)
            throw new AssertionError("global version.json changed");
    }
}"#;
    let observer = fixture_mod(
        work,
        &i,
        "aaobserver",
        Some("fx.Protocol.game(); fx.Protocol.initialized = true;"),
        Some(("fx/Protocol.java", probe)),
        json!({}),
    );
    let class = fs::read(work.join("classes/fx/Protocol.class")).unwrap();
    let jar = |id: &str, meta: Value, mut files: Vec<(&str, Vec<u8>)>| {
        let path = work.join(format!("{id}.jar"));
        let mut doc = json!({"schemaVersion":1, "id":id, "version":"1"});
        doc.as_object_mut()
            .unwrap()
            .extend(meta.as_object().unwrap().clone());
        files.push(("fabric.mod.json", doc.to_string().into_bytes()));
        fs::write(
            &path,
            zip(files.into_iter().map(|(p, b)| (p.to_owned(), b)).collect()),
        )
        .unwrap();
        path
    };
    // What the game folder has besides the launch's own jars, for a launch with an install view.
    let install = std::cell::Cell::new(None::<&str>);
    let run = |method: &str, mods: &[&Path], late: bool| {
        let probe = jar(
            "probe",
            json!({"entrypoints":{"main":[format!("fx.Protocol::{method}")]}}),
            vec![("fx/Protocol.class", class.clone())],
        );
        let view = install.get().map(|extra| {
            let mut view = "decaf-fabric-install 1\ndir .\ndir mods\n".to_owned();
            for path in [i.api.as_path(), &imb, &probe].iter().chain(mods) {
                let name = path.file_name().unwrap().to_str().unwrap();
                let hash = Sha256::digest(fs::read(path).unwrap());
                view += &format!("file {hash:x} mods/{name}\n");
            }
            write(&work.join("install.txt"), &(view + extra))
        });
        let report = work.join("report.json");
        let mut cli = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
        cli.current_dir(work)
            .env(
                "DECAF_JVM_OPTS",
                format!("-Ddecaf.rewrite.cache={}", work.join("cache").display()),
            )
            .args([
                "run",
                "--kind",
                "fabric-client",
                "--fabric-production-client",
            ]);
        if method != "missing" {
            cli.arg("--fabric-client-version-jar").arg(&game);
        }
        if let Some(view) = &view {
            cli.arg("--fabric-install-view").arg(view);
        }
        if late {
            cli.args(["--fabric-load-late", "aa"]);
        }
        let output = cli
            .arg("--facts")
            .arg(&i.facts)
            .args(["--cp", &cp, "--report-file"])
            .arg(&report)
            .arg(&i.api)
            .arg(&imb)
            .arg(probe)
            .args(mods)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let r: Value = serde_json::from_slice(&fs::read(&report).unwrap()).unwrap();
        assert!(
            r["mixin"]["selection_global"]
                .as_str()
                .unwrap()
                .contains("IMBlockerMixinPlugin")
        );
        assert!(
            r["mixin"]["log"]
                .to_string()
                .contains("BootstrapMethodError")
        );
        r
    };
    let effects =
        "io/github/reserveword/imblocker/common/MinecraftClientUtil#<versionResourceEffects>()V";
    let check = |method: &str, mods: &[&Path], late: bool| {
        let r = run(method, mods, late);
        assert!(
            r["entrypoint_results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["class"] == "fx.Protocol" && entry["returned"] == true),
            "{method}: {}",
            r["failed"]
        );
        let calls = &r["unknown_host_calls"];
        assert_eq!(
            calls.as_array().unwrap().contains(&json!([effects, 1])),
            method != "missing"
        );
        if method != "missing" {
            // A mod resource is also visible to the interpreter's provisional
            // checks. Keep that independent count alongside the JVM read.
            let parse =
                "net/minecraft/util/GsonHelper#parse(Ljava/io/Reader;)Lcom/google/gson/JsonObject;";
            assert!(
                calls.as_array().unwrap().contains(&json!([
                    parse,
                    if matches!(method, "game" | "observed") {
                        1
                    } else {
                        2
                    }
                ])),
                "{method}: {calls}"
            );
        }
        r
    };
    check("game", &[], false);
    let warm = check("game", &[], false);
    assert!(warm["scale"]["rewrite_cache_hits"].as_u64().unwrap() > 0);
    check("missing", &[], false);
    let observed = check("observed", &[&observer], false);
    assert_eq!(observed["mixin"]["selection_counted"], true);
    let detected = "net/minecraft/DetectedVersion.class";
    let mut shadow = Vec::new();
    ZipArchive::new(fs::File::open(i.facts.with_file_name("shims.jar")).unwrap())
        .unwrap()
        .by_name(detected)
        .unwrap()
        .read_to_end(&mut shadow)
        .unwrap();
    let shadow = jar("shadow", json!({}), vec![(detected, shadow)]);
    let refused = run("game", &[&shadow], false);
    assert!(
        refused["failed"]
            .to_string()
            .contains("unverified client version class"),
        "{}",
        refused["failed"]
    );
    // Same parent class path, now an ambiguous resource. Never reuse the earlier read.
    let parent = write(&support.join("version.json"), r#"{"protocol_version":4}"#);
    let refused = run("game", &[], false);
    assert!(
        refused["failed"]
            .to_string()
            .contains("ambiguous parent provider"),
        "{}",
        refused["failed"]
    );
    fs::remove_file(parent).unwrap();
    let aa = jar(
        "aa",
        json!({}),
        vec![
            (
                "META-INF/MANIFEST.MF",
                b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n".to_vec(),
            ),
            ("version.json", br#"{"protocol_version":1}"#.to_vec()),
            (
                "META-INF/versions/25/version.json",
                br#"{"protocol_version":7,"protocol_version":-2.85} trailing"#.to_vec(),
            ),
        ],
    );
    let bb = jar(
        "bb",
        json!({}),
        vec![(
            "version.json",
            br#"{"protocol_version":4294968074}"#.to_vec(),
        )],
    );
    check("early", &[&bb, &aa], false);
    check("late", &[&bb, &aa], true);
    let refused = |method: &str, mods: &[&Path], reason: &str| {
        let r = run(method, mods, false);
        assert!(r["failed"].to_string().contains(reason), "{}", r["failed"]);
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!([effects, 1]))
        );
    };
    let nested = |child: &Path| {
        let entry = "META-INF/jars/aa.jar";
        jar(
            "zz",
            json!({"jars":[{"file":entry}]}),
            vec![(entry, fs::read(child).unwrap())],
        )
    };
    check("early", &[&bb, &nested(&aa)], false);
    // Both bb and cc are selected. A root manifest can move cc ahead of bb
    // in both layouts. The nested copy's relative link works only at Fabric's
    // processedMods location, so the private winner bb is unsafe.
    let cc = jar(
        "cc",
        json!({}),
        vec![("version.json", br#"{"protocol_version":-2}"#.to_vec())],
    );
    let link = |target: &str| {
        jar(
            "aa",
            json!({}),
            vec![(
                "META-INF/MANIFEST.MF",
                format!("Manifest-Version: 1.0\r\nClass-Path: {target}\r\n\r\n").into_bytes(),
            )],
        )
    };
    check("early", &[&bb, &cc, &link("cc.jar")], false);
    let relocated = nested(&link("../../mods/cc.jar"));
    refused(
        "late",
        &[&bb, &cc, &relocated],
        "unverified class path for client version.json",
    );
    // Even a private miss cannot prove the client is first.
    refused(
        "game",
        &[&relocated],
        "unverified class path for client version.json",
    );
    // Links to nothing. The class path is proven only by a view of the game folder, for a root
    // and for a nested copy. IMBlocker's config is in a later jar than either link.
    let gap = "unverified class path for client version.json: unproven link";
    refused("game", &[&link("gone.jar")], gap);
    refused("game", &[&nested(&link("gone.jar"))], gap);
    install.set(Some(""));
    check("game", &[&link("gone.jar ../gone.jar")], false);
    check("game", &[&nested(&link("gone.jar"))], false);
    refused(
        "late",
        &[&bb, &cc, &nested(&link("../../mods/cc.jar"))],
        "unverified class path for client version.json: relocated link",
    );
    install.set(Some("opaque gone.jar\n"));
    refused("game", &[&link("gone.jar ../gone.jar")], gap);
    install.set(None);
    let arrays = write(
        &work.join("src/org/apache/commons/lang3/ArrayUtils.java"),
        "package org.apache.commons.lang3; public class ArrayUtils {}",
    );
    let out = work.join("shadow");
    javac(&i.cp, &[arrays], &out);
    let path = "org/apache/commons/lang3/ArrayUtils.class";
    let arrays = jar(
        "arrays",
        json!({}),
        vec![(path, fs::read(out.join(path)).unwrap())],
    );
    check("late", &[&bb, &arrays], false);
    for doc in [r#"{"protocol_version":"777"}"#, "{}", "{unquoted:2}"] {
        let invalid = jar(
            "aa",
            json!({}),
            vec![("version.json", doc.as_bytes().to_vec())],
        );
        check("bad", &[&bb, &invalid], false);
        if doc.contains("777") {
            refused("bad", &[&invalid, &arrays], "unverified ArrayUtils");
        } else if doc == "{}" {
            // Missing members never call StringUtils.abbreviateMiddle.
            check("bad", &[&invalid, &arrays], false);
            check("recursive", &[&bb, &invalid], false);
        }
    }
}

/// Lattice 2.2.0 (Axiom 6.2.0) compares SharedConstants.WORLD_VERSION
/// (5023, javap -constants on 26.3) with 4764, 4883, 4998 in that order.
/// The plugin should choose only the highest applicable version.
#[test]
#[ignore = "requires DECAF_LATTICE_JAR, Fabric API, runtime and release shims"]
fn client_lattice_selects_263() {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let lattice = std::env::var("DECAF_LATTICE_JAR").unwrap();
    // Test-only parent observer: the plugin's three branch decisions alone
    // cannot distinguish 5023 from any other value at or above 4998.
    let observer = write(
        &w.path().join("observer/Version.java"),
        r#"package observer;
public class Version {
    public static int read(Class<?> plugin) throws Exception {
        var field = plugin.getDeclaredField("dataVersion");
        field.setAccessible(true);
        return field.getInt(null);
    }
}"#,
    );
    let support = w.path().join("support");
    javac(&i.cp, &[observer], &support);
    i.cp.push_str(&format!(":{}", support.display()));
    let probe = r#"package fx;
import com.moulberry.lattice.LatticeMixinConfigPlugin;
public final class LatticeProbe {
    public static void check() throws Exception {
        for (int v = 261; v <= 263; v++) {
            var plugin = new LatticeMixinConfigPlugin();
            String pkg = "com.moulberry.lattice.mixin.v" + v;
            plugin.onLoad(pkg);
            if (plugin.shouldApplyMixin("", pkg + ".MixinLatticeMultiversion") != (v == 263))
                throw new AssertionError(v);
        }
        int actual = observer.Version.read(LatticeMixinConfigPlugin.class);
        if (actual != 5023) throw new AssertionError("world_version " + actual);
        if (LatticeProbe.class.getResourceAsStream("/version.json") != null)
            throw new AssertionError("leaked a game resource");
    }
}"#;
    let runtime_cp = i.cp.clone();
    i.cp.push_str(&format!(":{lattice}"));
    let jar = fixture_mod(
        w.path(),
        &i,
        "latticeprobe",
        None,
        Some(("fx/LatticeProbe.java", probe)),
        json!({"main":["fx.LatticeProbe::check"]}),
    );
    i.cp = runtime_cp;
    let opts = format!("-Ddecaf.rewrite.cache={}", w.path().join("cache").display());
    let launch =
        || client_report_with_options(&i, w.path(), &[Path::new(&lattice), &jar], Some(&opts));
    let r = launch();
    assert_eq!(r["booted"], true, "{}", r["failed"]);
    assert_eq!(r["failed"], json!([]));
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .contains(&json!([
                "com/moulberry/lattice/LatticeMixinConfigPlugin#<versionResourceEffects>()V",
                1
            ]))
    );
    let warm = launch();
    assert!(warm["scale"]["rewrite_cache_hits"].as_u64().unwrap() > 0);
    // Keep the classpath and every class byte fixed. Change only an ordinary
    // resource in the parent, then use the same cache in both directions.
    // A visible resource may make the real plugin stop before the first
    // cache lookup. Exercise the same config gate without running a plugin.
    let stub = w.path().join("stub.jar");
    fs::write(
        &stub,
        zip(vec![
            (
                "fabric.mod.json".into(),
                json!({"schemaVersion":1,"id":"lattice","version":"1",
            "mixins":["lattice263.mixins.json"],"entrypoints":{"main":["fx.Main"]}})
                .to_string()
                .into_bytes(),
            ),
            (
                "lattice263.mixins.json".into(),
                json!({"package":"fx.mixin","mixins":[],"compatibilityLevel":"JAVA_21"})
                    .to_string()
                    .into_bytes(),
            ),
            (
                "fx/Main.class".into(),
                fs::read(w.path().join("classes/fx/Main.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let cache_probe = || {
        let r = client_report_with_options(&i, w.path(), &[&stub], Some(&opts));
        assert_eq!(r["failed"], json!([]));
        r["scale"]["rewrite_cache_hits"].as_u64().unwrap()
    };
    assert_eq!(cache_probe(), 0);
    assert!(cache_probe() > 0);
    let version = write(&support.join("version.json"), r#"{"world_version":4764}"#);
    assert_eq!(cache_probe(), 0);
    assert!(cache_probe() > 0);
    let visible = launch();
    assert_eq!(
        visible["scale"]["rewrite_cache_hits"], 0,
        "reused cache with version.json: {}",
        visible["failed"]
    );
    assert!(
        !visible["unknown_host_calls"]
            .to_string()
            .contains("<versionResourceEffects>"),
        "stale fold: {}",
        visible["failed"]
    );
    fs::remove_file(version).unwrap();
    let again = launch();
    assert_eq!(again["failed"], json!([]));
    assert!(again["scale"]["rewrite_cache_hits"].as_u64().unwrap() > 0);
    assert_eq!(again["unknown_host_calls"], r["unknown_host_calls"]);
}

#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_mod_list_stream_is_lazy() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let probe = r#"package fx;
import net.fabricmc.loader.api.FabricLoader;
import java.util.*;
public final class ModList {
    static int predicates, mappers;
    public static void check() {
        var loader = FabricLoader.getInstance();
        var mods = loader.getAllMods();
        var again = loader.getAllMods();
        var stream = mods.stream().filter(m -> {
            predicates++;
            return m.getMetadata().getId().equals("listprobe");
        }).map(m -> { mappers++; return m; });
        if (predicates != 0 || mappers != 0) throw new AssertionError("eager");
        var found = stream.findFirst().orElseThrow();
        if (mods == again || mods.getClass() != Collections.unmodifiableList(new ArrayList<>()).getClass())
            throw new AssertionError("list identity or class");
        int n = 0;
        var it = again.iterator();
        for (var m : mods) {
            if (m != it.next()) throw new AssertionError("changed mod order or identity");
            n++;
            if (found == m) break;
        }
        if (predicates != n || mappers != 1 || found != loader.getModContainer("listprobe").orElseThrow())
            throw new AssertionError("short circuit or container identity");
        try { mods.clear(); throw new AssertionError("mutable"); }
        catch (UnsupportedOperationException expected) {}
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "listprobe",
        None,
        Some(("fx/ModList.java", probe)),
        json!({"main":["fx.ModList::check"]}),
    );
    let l = launch_report(&i, w.path(), "modlist", &i.api, &jar, "main-client");
    assert_eq!(l.report["booted"], true, "{}", l.report["failed"]);
    assert!(
        strip_exact_fabric_api_strict_failures(&l.report).is_empty(),
        "{}",
        l.report["failed"]
    );
    assert!(
        !l.report["unknown_host_calls"]
            .to_string()
            .contains("java/util/stream/Stream#")
    );
}

/// The bootstrap pass runs before the launch's Mixin selection is known, so
/// `SelectItemModelProperties`' mapper is unavailable in it: run the handler through argument
/// evaluation, and count only a rejected terminal put with discarded result.
/// `SpecialModelRenderers`' mapper is modelled: the same handler registers, and nothing counts.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/renderer/special/SpecialModelRenderers#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"]
fn client_mapper_bootstrap_counts_only_unsupported_registrations() {
    for target in [
        "net.minecraft.client.renderer.special.SpecialModelRenderers",
        "net.minecraft.client.renderer.item.properties.select.SelectItemModelProperties",
    ] {
        mapper_probe(
            target,
            r#"ID_MAPPER.put(Identifier.withDefaultNamespace("test"), fx.Fixture.VALUE);"#,
            false,
            false,
        );
    }
    mapper_probe(
        SPECIAL_RENDERERS,
        r#"throw new IllegalStateException("real failure");"#,
        false,
        true,
    );
}

const SPECIAL_RENDERERS: &str = "net.minecraft.client.renderer.special.SpecialModelRenderers";

#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_mapper_runs_mod_factory() {
    mapper_probe(
        SPECIAL_RENDERERS,
        r#"ID_MAPPER.put(fx.Factory.factory("test"), Boolean.TRUE);"#,
        false,
        true,
    );
}

#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_mapper_runs_mod_initializer() {
    mapper_probe(
        SPECIAL_RENDERERS,
        r#"ID_MAPPER.put(Identifier.withDefaultNamespace("test"), fx.Fixture.VALUE);"#,
        true,
        true,
    );
}

#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_mapper_runs_enum_supplier() {
    mapper_probe(
        "net.minecraft.client.renderer.item.properties.select.SelectItemModelProperties",
        r#"ID_MAPPER.put(Identifier.withDefaultNamespace("test"),
                net.minecraft.util.StringRepresentable.fromEnum(fx.Factory::fail));"#,
        false,
        true,
    );
}

fn mapper_probe(target: &str, body: &str, initializer: bool, throws: bool) {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let probe = r#"package fx.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;
@Mixin(targets="TARGET", remap=false)
public class Mapper {
    @Shadow @Final private static LateBoundIdMapper ID_MAPPER;
    @Inject(method="bootstrap", at=@At("TAIL"))
    private static void tail(CallbackInfo info) { BODY }
}"#
    .replace("TARGET", target)
    .replace("BODY", body);
    let extra = r#"package fx;
public class Fixture { public static Object VALUE = INIT; }"#
        .replace(
            "INIT",
            if initializer {
                "Factory.factory(\"initializer\")"
            } else {
                "new Object()"
            },
        );
    let source = write(&w.path().join("src/fx/mixin/Mapper.java"), &probe);
    let fixture = write(&w.path().join("src/fx/Fixture.java"), &extra);
    let factory = write(
        &w.path().join("src/fx/Factory.java"),
        r#"package fx;
public enum Factory implements net.minecraft.util.StringRepresentable {
    EXAMPLE;
    public String getSerializedName() { return "example"; }
    public static Factory[] fail() { throw new IllegalStateException("real failure"); }
    public static net.minecraft.resources.Identifier factory(String name) { throw new IllegalStateException("real failure"); }
}"#,
    );
    let classes = w.path().join("classes");
    javac(&i.cp, &[source, fixture, factory], &classes);
    let jar = w.path().join("probe.jar");
    let files = vec![
        (
            "fabric.mod.json".into(),
            json!({"schemaVersion":1,"id":"mapperprobe","version":"1","mixins":["probe.json"]})
                .to_string()
                .into_bytes(),
        ),
        (
            "probe.json".into(),
            json!({"package":"fx.mixin","client":["Mapper"],"compatibilityLevel":"JAVA_25"})
                .to_string()
                .into_bytes(),
        ),
        (
            "fx/mixin/Mapper.class".into(),
            fs::read(classes.join("fx/mixin/Mapper.class")).unwrap(),
        ),
        (
            "fx/Factory.class".into(),
            fs::read(classes.join("fx/Factory.class")).unwrap(),
        ),
        (
            "fx/Fixture.class".into(),
            fs::read(classes.join("fx/Fixture.class")).unwrap(),
        ),
    ];
    fs::write(&jar, zip(files)).unwrap();
    let r = client_report(&i, w.path(), &[&jar]);
    assert_eq!(r["booted"], !throws, "{}", r["failed"]);
    if throws {
        assert!(
            r["failed"].to_string().contains(if initializer {
                "java/lang/ExceptionInInitializerError"
            } else {
                "real failure"
            }),
            "{}",
            r["failed"]
        );
    } else {
        let owner = target.replace('.', "/");
        let counted = target != SPECIAL_RENDERERS;
        for key in [
            format!("{owner}#bootstrap"),
            format!("{owner}#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"),
            "net/minecraft/util/ExtraCodecs$LateBoundIdMapper#put(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;".to_owned(),
        ] {
            let calls = r["unknown_host_calls"].as_array().unwrap();
            if counted {
                assert!(calls.contains(&json!([key, 1])), "{key}");
            } else {
                assert!(calls.iter().all(|call| call[0] != key.as_str()), "{key}");
            }
        }
    }
}

/// AzureLib's (`SpecialModelRenderers`) and Rechiseled's (`ItemModels`) client registrations,
/// with real JVM objects: one mapper per field, `put` returning it, and the game's null check.
/// A codec put under a second id, which the real map throws for, fails its own entrypoint only.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/renderer/item/ItemModels#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"]
fn client_entrypoints_register_into_the_item_model_mappers() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import net.minecraft.client.renderer.item.ItemModels;
import net.minecraft.client.renderer.item.properties.select.SelectItemModelProperties;
import net.minecraft.client.renderer.special.SpecialModelRenderers;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Client {
    static Identifier id(String path) { return Identifier.fromNamespaceAndPath("mapperclient", path); }
    static void check(boolean holds, String what) { if (!holds) throw new AssertionError(what); }
    static void register(LateBoundIdMapper mapper, LateBoundIdMapper again, String name) {
        check(mapper == again, name + ": one object per field");
        Object first = new Object();
        check(mapper.put(id("first"), first) == mapper, name + ": put returns this");
        check(mapper.put(id("first"), first) == again, name + ": the same pair again");
        mapper.put(id("second"), new Object());
        mapper.put(id("first"), new Object());
        mapper.put(id("third"), first);
        String message = null;
        try { mapper.put(id("absent"), null); } catch (NullPointerException e) { message = e.getMessage(); }
        check("Value for mapperclient:absent is null".equals(message), name + ": " + message);
    }
    public static void registers() {
        check((Object) ItemModels.ID_MAPPER != SpecialModelRenderers.ID_MAPPER, "two maps");
        register(ItemModels.ID_MAPPER, ItemModels.ID_MAPPER, "ItemModels");
        register(SpecialModelRenderers.ID_MAPPER, SpecialModelRenderers.ID_MAPPER, "SpecialModelRenderers");
    }
    public static void aliases() {
        LateBoundIdMapper mapper = ItemModels.ID_MAPPER;
        Object codec = new Object();
        mapper.put(id("alias_one"), codec);
        mapper.put(id("alias_two"), codec);
    }
    public static void foreign() {
        ((LateBoundIdMapper) SelectItemModelProperties.ID_MAPPER).put(id("select"), new Object());
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "mapperclient",
        None,
        Some(("fx/Client.java", source)),
        json!({"client":["fx.Client::registers","fx.Client::aliases","fx.Client::foreign"]}),
    );
    // main-client selects a client environment but only runs main.
    let r = client_stage_report(&i, w.path(), &[&jar], None, "fabric-client");
    assert_eq!(r["booted"], true, "{}", r["failed"]);
    let rows = r["entrypoint_results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["class"]
                .as_str()
                .is_some_and(|s| s.starts_with("fx.Client"))
        })
        .map(|row| {
            (
                row["stage"].as_str().unwrap(),
                row["returned"].as_bool().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [("client", true), ("client", false), ("client", false)],
        "{}",
        r["failed"]
    );
    let failed = r["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|failure| failure.as_str().unwrap())
        .filter(|failure| failure.contains("fx.Client"))
        .collect::<Vec<_>>();
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        failed[0].contains("LateBoundIdMapper#put") && !failed[0].contains("SelectItem"),
        "{failed:?}"
    );
    // The select mapper takes only what `Type.create` made.
    assert!(
        failed[1].contains("LateBoundIdMapper#put") && !failed[1].contains("ID_MAPPER"),
        "{failed:?}"
    );
}

/// Travelers Backpack's and Lootr's select properties: `Type.create` over a unit map and a
/// primitive or enum codec, put with the answer discarded. Nothing reads the registrations, so
/// each `put` stays counted, and nothing else is. What the model cannot answer fails its caller.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/renderer/item/properties/select/SelectItemModelProperties#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"]
fn client_select_properties_register_and_their_puts_count() {
    const PUT: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper#put(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import net.minecraft.client.renderer.item.properties.select.SelectItemModelProperties;
import net.minecraft.client.renderer.item.properties.select.SelectItemModelProperty;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;
import net.minecraft.util.StringRepresentable;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Client {
    enum Choice implements StringRepresentable {
        ONE;
        public String getSerializedName() { return "one"; }
    }
    static final Codec CHOICE = StringRepresentable.fromEnum(Choice::values);
    static final SelectItemModelProperty.Type NUMBER = type(Codec.INT);
    static final SelectItemModelProperty.Type CHOSEN = type(CHOICE);
    static SelectItemModelProperty.Type type(Codec codec) {
        return SelectItemModelProperty.Type.create((MapCodec) MapCodec.unit(new Object()), codec);
    }
    static Identifier id(String path) { return Identifier.fromNamespaceAndPath("selectclient", path); }
    static void check(boolean holds, String what) { if (!holds) throw new AssertionError(what); }
    public static void registers() {
        LateBoundIdMapper mapper = SelectItemModelProperties.ID_MAPPER;
        check(mapper == (Object) SelectItemModelProperties.ID_MAPPER, "one object per field");
        check(NUMBER != null && NUMBER != CHOSEN, "two types");
        check(((Object) NUMBER).getClass() == SelectItemModelProperty.Type.class, "class");
        check(NUMBER.equals(NUMBER) && !NUMBER.equals(CHOSEN) && !NUMBER.equals(null), "equals");
        mapper.put(id("number"), NUMBER);
        mapper.put(id("chosen"), CHOSEN);
        mapper.put(id("number"), NUMBER);
        String message = null;
        try { mapper.put(id("absent"), null); } catch (NullPointerException e) { message = e.getMessage(); }
        check("Value for selectclient:absent is null".equals(message), message);
    }
    public static void alias() {
        ((LateBoundIdMapper) SelectItemModelProperties.ID_MAPPER).put(id("again"), NUMBER);
    }
    public static void text() { String.valueOf((Object) CHOSEN); }
}"#;
    let run = |entries: Value| {
        let jar = fixture_mod(
            w.path(),
            &i,
            "selectclient",
            None,
            Some(("fx/Client.java", source)),
            json!({ "client": entries }),
        );
        client_stage_report(&i, w.path(), &[&jar], None, "fabric-client")
    };
    let r = run(json!(["fx.Client::registers"]));
    assert_eq!(r["booted"], true, "{}", r["failed"]);
    assert!(
        !r["failed"].to_string().contains("fx.Client"),
        "{}",
        r["failed"]
    );
    let calls = r["unknown_host_calls"].as_array().unwrap();
    assert!(calls.contains(&json!([PUT, 3])), "{calls:?}");
    for quiet in [
        "SelectItemModelProperties#ID_MAPPER",
        "SelectItemModelProperty$Type#",
    ] {
        assert!(
            calls
                .iter()
                .all(|call| !call[0].as_str().unwrap().contains(quiet)),
            "{quiet}: {calls:?}"
        );
    }
    let r = run(json!([
        "fx.Client::registers",
        "fx.Client::alias",
        "fx.Client::text"
    ]));
    let failed = r["failed"].to_string();
    assert!(failed.contains("LateBoundIdMapper#put"), "{failed}");
    assert!(
        failed.contains("SelectItemModelProperty$Type#toString"),
        "{failed}"
    );
}

/// Farmer's Delight's `skillet/is_cooking`: a `MapCodec.unit` property put with the answer
/// discarded. Nothing reads the registration, so each `put` stays counted, and the field no longer
/// is. A codec under a second id, one that is not a unit codec and a chained `put` each fail their
/// caller and stay counted.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/client/renderer/item/properties/conditional/ConditionalItemModelProperties#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"]
fn client_conditional_properties_register_and_their_puts_count() {
    const PUT: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper#put(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import com.mojang.serialization.MapCodec;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperties;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Client {
    static class Cooking implements ConditionalItemModelProperty {
        static final MapCodec<Cooking> MAP_CODEC = MapCodec.unit(new Cooking());
        public boolean get(ItemStack stack, ClientLevel level, LivingEntity owner, int seed, ItemDisplayContext context) {
            throw new AssertionError("evaluated");
        }
        public MapCodec<Cooking> type() { return MAP_CODEC; }
        public int hashCode() { throw new AssertionError("hashed"); }
        public String toString() { throw new AssertionError("printed"); }
    }
    static Identifier id(String path) { return Identifier.fromNamespaceAndPath("conditionclient", path); }
    static void check(boolean holds, String what) { if (!holds) throw new AssertionError(what); }
    public static void cooking() {
        ConditionalItemModelProperties.ID_MAPPER.put(id("skillet/is_cooking"), Cooking.MAP_CODEC);
    }
    public static void registers() {
        LateBoundIdMapper mapper = ConditionalItemModelProperties.ID_MAPPER;
        check(mapper == (Object) ConditionalItemModelProperties.ID_MAPPER, "one object per field");
        mapper.put(id("other"), MapCodec.unit(new Cooking()));
        String message = null;
        try { mapper.put(id("absent"), null); } catch (NullPointerException e) { message = e.getMessage(); }
        check("Value for conditionclient:absent is null".equals(message), message);
    }
    public static void alias() {
        ((LateBoundIdMapper) ConditionalItemModelProperties.ID_MAPPER).put(id("again"), Cooking.MAP_CODEC);
    }
    public static void foreign() {
        ((LateBoundIdMapper) ConditionalItemModelProperties.ID_MAPPER).put(id("foreign"), new Object());
    }
    public static void chained() {
        ((LateBoundIdMapper) ConditionalItemModelProperties.ID_MAPPER)
            .put(id("chain_one"), MapCodec.unit(new Cooking()))
            .put(id("chain_two"), MapCodec.unit(new Cooking()));
    }
}"#;
    let run = |entries: Value| {
        let jar = fixture_mod(
            w.path(),
            &i,
            "conditionclient",
            None,
            Some(("fx/Client.java", source)),
            json!({ "client": entries }),
        );
        client_stage_report(&i, w.path(), &[&jar], None, "fabric-client")
    };
    let quiet = |r: &Value| {
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .all(|call| {
                !call[0]
                    .as_str()
                    .unwrap()
                    .contains("ConditionalItemModelProperties#ID_MAPPER")
            })
    };
    let puts = |r: &Value| {
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call[0] == PUT)
            .map(|call| call[1].as_u64().unwrap())
    };
    let r = run(json!(["fx.Client::cooking", "fx.Client::registers"]));
    assert_eq!(r["booted"], true, "{}", r["failed"]);
    assert!(
        !r["failed"].to_string().contains("fx.Client"),
        "{}",
        r["failed"]
    );
    assert!(quiet(&r), "{}", r["unknown_host_calls"]);
    assert_eq!(puts(&r), Some(2), "{}", r["unknown_host_calls"]);

    let r = run(json!([
        "fx.Client::cooking",
        "fx.Client::alias",
        "fx.Client::foreign",
        "fx.Client::chained"
    ]));
    let failed = r["failed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|failure| failure.as_str().unwrap())
        .filter(|failure| failure.contains("fx.Client"))
        .collect::<Vec<_>>();
    assert_eq!(failed.len(), 3, "{failed:?}");
    assert!(
        failed
            .iter()
            .all(|failure| failure.contains("LateBoundIdMapper#put")),
        "{failed:?}"
    );
    assert!(quiet(&r), "{}", r["unknown_host_calls"]);
    // One each: the registration, the two refusals, and the first of the chain.
    assert_eq!(puts(&r), Some(4), "{}", r["unknown_host_calls"]);
}

/// Traveler's Backpack's tint sources: record codecs over `ExtraCodecs.ARGB_COLOR_CODEC`, put with
/// the answer discarded. Nothing reads the registration, so each `put` counts, and the field does
/// not. A codec under a second id and one with a class of the mod's fail their caller and count.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/util/ExtraCodecs#ARGB_COLOR_CODECLcom/mojang/serialization/Codec;"]
fn client_item_tint_sources_register_and_their_puts_count() {
    const PUT: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper#put(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.client.color.item.ItemTintSources;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.ExtraCodecs.LateBoundIdMapper;
@SuppressWarnings({"rawtypes", "unchecked"})
public class Client {
    static MapCodec<Integer> tint() {
        return RecordCodecBuilder.mapCodec(i -> i.group(
                ((Codec<Integer>) (Codec) ExtraCodecs.ARGB_COLOR_CODEC).fieldOf("default").forGetter((Integer v) -> v)
        ).apply(i, v -> v));
    }
    static final MapCodec<Integer> DYE = tint(), LEFT = tint(), RIGHT = tint();
    static Identifier id(String path) { return Identifier.fromNamespaceAndPath("tintclient", path); }
    public static void registers() {
        LateBoundIdMapper mapper = ItemTintSources.ID_MAPPER;
        if (mapper != (Object) ItemTintSources.ID_MAPPER) throw new AssertionError("one object per field");
        mapper.put(id("backpack_dye"), DYE);
        mapper.put(id("left_fluid"), LEFT);
        mapper.put(id("right_fluid"), RIGHT);
    }
    public static void alias() {
        ((LateBoundIdMapper) ItemTintSources.ID_MAPPER).put(id("again"), DYE);
    }
    static class Own { public int hashCode() { throw new AssertionError("hashed"); } }
    public static void foreign() {
        ((LateBoundIdMapper) ItemTintSources.ID_MAPPER).put(id("foreign"), new Own());
    }
}"#;
    let run = |entries: Value| {
        let jar = fixture_mod(
            w.path(),
            &i,
            "tintclient",
            None,
            Some(("fx/Client.java", source)),
            json!({ "client": entries }),
        );
        client_stage_report(&i, w.path(), &[&jar], None, "fabric-client")
    };
    let check = |r: &Value, puts: u64, failures: usize| {
        assert_eq!(r["booted"], true, "{}", r["failed"]);
        let failed = r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|failure| failure.as_str().unwrap())
            .filter(|failure| failure.contains("fx.Client"))
            .collect::<Vec<_>>();
        assert_eq!(failed.len(), failures, "{failed:?}");
        assert!(
            failed
                .iter()
                .all(|failure| failure.contains("LateBoundIdMapper#put")),
            "{failed:?}"
        );
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(calls.contains(&json!([PUT, puts])), "{calls:?}");
        for quiet in ["ItemTintSources#ID_MAPPER", "ExtraCodecs#ARGB_COLOR_CODEC"] {
            assert!(
                calls
                    .iter()
                    .all(|call| !call[0].as_str().unwrap().contains(quiet)),
                "{quiet}: {calls:?}"
            );
        }
    };
    check(&run(json!(["fx.Client::registers"])), 3, 0);
    let all = run(json!([
        "fx.Client::registers",
        "fx.Client::alias",
        "fx.Client::foreign"
    ]));
    check(&all, 5, 2);
}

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
/// a failed <clinit> must stay failed for the rest of that launch. `ItemStorage` and
/// `FluidStorage` ask items for themselves, and Fabric API's own Mixin on `Item` runs an
/// initializer the walk does not read, so what needs them stops at the counted call.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn transfer_initialization() {
    let inputs = inputs();
    let mut seen = Vec::new();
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
        let result = launch_report(&inputs, work.path(), mode, &inputs.api, &jar, "fabric");
        seen.push((
            mode,
            fixture_rows(&result.report, &format!("fx.TransferProbe${mode}")),
        ));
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
    check_transfer_modes(&seen);
}

/// The orders that need an item's own answer stop there. The conflicts come before it.
fn check_transfer_modes(seen: &[(&str, FixtureRows)]) {
    for (mode, (failed, returned)) in seen {
        let stops = matches!(*mode, "Forward" | "Reverse");
        assert_eq!(returned.as_slice(), [!stops], "{seen:#?}");
        assert_eq!(failed.len(), usize::from(stops), "{seen:#?}");
        assert!(
            failed
                .iter()
                .all(|text| text.contains("net/minecraft/world/item/Item#asItem()")),
            "{seen:#?}"
        );
    }
}

const REGISTER_FALLBACK: &str = "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup#registerFallback(Lnet/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup$BlockApiProvider;)V";
const ITEM_SIDED: &str = "net/fabricmc/fabric/api/transfer/v1/item/ItemStorage#SIDEDLnet/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup;";
const FLUID_SIDED: &str = "net/fabricmc/fabric/api/transfer/v1/fluid/FluidStorage#SIDEDLnet/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup;";

/// The failures of the fixture's own entrypoints, and whether each returned.
type FixtureRows = (Vec<String>, Vec<bool>);

fn fixture_rows(r: &Value, class: &str) -> FixtureRows {
    let failed = r["failed"].as_array().unwrap();
    let returned = r["entrypoint_results"].as_array().unwrap();
    (
        failed
            .iter()
            .map(|line| line.as_str().unwrap().to_owned())
            .filter(|line| line.starts_with(&format!("main {class}:")))
            .collect(),
        returned
            .iter()
            .filter(|row| row["class"] == class)
            .map(|row| row["returned"].as_bool().unwrap())
            .collect(),
    )
}

fn balm_fallback_mod(inputs: &Inputs, work: &Path) -> PathBuf {
    fixture_mod(
        work,
        inputs,
        "fallbackfixture",
        None,
        Some((
            "fx/BalmFallbackProbe.java",
            include_str!("fixtures/BalmFallbackProbe.java"),
        )),
        json!({"main":["fx.BalmFallbackProbe::items", "fx.BalmFallbackProbe::fluids"]}),
    )
}

/// Balm's main on a client. The initializers of the real `ItemStorage` and `FluidStorage` ask an
/// item for itself, and Fabric API's own Mixin on `Item` runs an initializer the walk cannot read:
/// that call counts, so neither lookup is made and neither fallback is taken.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn client_fallback_registrations_stop_at_an_item_under_fabrics_mixin() {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = balm_fallback_mod(&inputs, work.path());
    let r = client_report(&inputs, work.path(), &[&jar]);
    let (failed, returned) = fixture_rows(&r, "fx.BalmFallbackProbe");
    assert_eq!(failed.len(), 2, "{failed:?}");
    for failure in &failed {
        assert!(
            failure.contains("net/minecraft/world/item/Item#asItem()"),
            "{failure}"
        );
    }
    assert_eq!(returned, [false, false], "{}", r["failed"]);
}

/// Every initialization order the server test runs, on the client.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn client_transfer_initialization() {
    let inputs = inputs();
    let mut seen = Vec::new();
    for mode in ["Forward", "Reverse", "Conflict", "EarlyConflict"] {
        let work = tempfile::tempdir().unwrap();
        let class = format!("fx.TransferProbe${mode}");
        let jar = fixture_mod(
            work.path(),
            &inputs,
            "transferfixture",
            None,
            Some((
                "fx/TransferProbe.java",
                include_str!("fixtures/TransferProbe.java"),
            )),
            json!({"main":[class]}),
        );
        let r = client_report(&inputs, work.path(), &[&jar]);
        seen.push((mode, fixture_rows(&r, &class)));
    }
    check_transfer_modes(&seen);
}

fn mod_event_mod(inputs: &Inputs, work: &Path, mode: &str, plugin: Option<&str>) -> PathBuf {
    fixture_mod(
        work,
        inputs,
        "eventfixture",
        plugin,
        Some((
            "fx/ModEventProbe.java",
            include_str!("fixtures/ModEventProbe.java"),
        )),
        json!({"main":[format!("fx.ModEventProbe${mode}")]}),
    )
}

/// An event for a mod's own callback type: its factory, listener arrays and invoker are the
/// mod's own objects, on both sides, and nothing about it is counted.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries"]
fn mod_event_invokers_are_the_factorys_own() {
    let inputs = inputs();
    for report in [client_report, server_report] {
        for mode in ["Followed", "FollowedEmpty"] {
            let work = tempfile::tempdir().unwrap();
            let jar = mod_event_mod(&inputs, work.path(), mode, None);
            let r = report(&inputs, work.path(), &[&jar]);
            let (failed, returned) = fixture_rows(&r, &format!("fx.ModEventProbe${mode}"));
            assert_eq!(failed, Vec::<String>::new(), "{mode}");
            assert_eq!(returned, [true], "{mode}: {}", r["failed"]);
            for row in r["unknown_host_calls"].as_array().unwrap() {
                let key = row[0].as_str().unwrap();
                // Fabric API's own startup calls phase-keyed `Event#addPhaseOrdering` and
                // `Event#register(Identifier, Object)` with a counted `Identifier` under the
                // strict B3 gate; the fixture's own event factory, `Event#register(Object)`, and
                // `Event#invoker()` must remain completely uncounted.
                assert!(
                    !key.starts_with("net/fabricmc/fabric/api/event/Event")
                        || key == "net/fabricmc/fabric/api/event/Event#addPhaseOrdering(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)V"
                        || key == "net/fabricmc/fabric/api/event/Event#register(Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)V",
                    "{mode}: {row}"
                );
            }
        }
    }
}

/// What the JVM does not follow keeps the refused, counted invoker.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn unsupported_mod_events_still_refuse_their_invoker() {
    let inputs = inputs();
    for (mode, plugin) in [
        ("Phase", None),
        ("PhaseEmpty", None),
        ("Ordering", None),
        ("Foreign", None),
        ("ForeignEmpty", None),
        (
            "Mixed",
            Some("mixin net.fabricmc.fabric.impl.base.event.ArrayBackedEvent"),
        ),
        (
            "MixedEmpty",
            Some("mixin net.fabricmc.fabric.impl.base.event.ArrayBackedEvent"),
        ),
    ] {
        let work = tempfile::tempdir().unwrap();
        let jar = mod_event_mod(&inputs, work.path(), mode, plugin);
        let r = client_report(&inputs, work.path(), &[&jar]);
        let (failed, returned) = fixture_rows(&r, &format!("fx.ModEventProbe${mode}"));
        assert_eq!(returned, [false], "{mode}: {}", r["failed"]);
        assert_eq!(failed.len(), 1, "{mode}: {failed:?}");
        assert!(
            failed[0].contains("kind: FabricInvoker") && failed[0].contains("no shim class"),
            "{mode}: {failed:?}"
        );
        assert!(
            r["bridge_refusals"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row.to_string().contains("FabricInvoker")),
            "{mode}: {}",
            r["bridge_refusals"]
        );
    }
}

/// The jar `ModEvents.adapt`'s pinned class comes from.
const PUZZLES_JAR_SHA256: &str = "b62a832449faeddf8025813514c746104420cd6e7fd17ac758d190866039906b";
const PUZZLES_FACTORY: &str = "fuzs/puzzleslib/fabric/api/event/v1/core/FabricEventFactory";

/// The rewrite cache file holding `FabricEventFactory` as `ModClassLoader.find` keys a class
/// whose bytes changed before the rewrite, and its inode. A launch that misses the entry stores
/// it again in a new file.
fn adapted_puzzles_cache(dir: &Path) -> Vec<(PathBuf, u64)> {
    use std::os::unix::fs::MetadataExt;
    let key = format!("{PUZZLES_FACTORY}.class\nmixin ");
    walk(dir)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "jarcache"))
        .filter(|path| {
            fs::read(path)
                .unwrap()
                .windows(key.len())
                .any(|bytes| bytes == key.as_bytes())
        })
        .map(|path| {
            let inode = fs::metadata(&path).unwrap().ino();
            (path, inode)
        })
        .collect()
}

/// Puzzles Lib's real factories and Proxy handlers, unmodified from the pinned jar, work on the
/// mod loader's callbacks. Only `ModEvents.adapt` makes that possible, cold and from the rewrite
/// cache. With other bytes the class is left alone, and its own Proxy call throws.
#[test]
#[ignore = "requires DECAF_PUZZLESLIB_JAR, Fabric API, runtime, release shims and real libraries"]
fn client_puzzles_event_proxies_use_the_mod_loader() {
    let mut inputs = inputs();
    let puzzles = std::env::var("DECAF_PUZZLESLIB_JAR").expect("set DECAF_PUZZLESLIB_JAR");
    let bytes = fs::read(&puzzles).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        PUZZLES_JAR_SHA256,
        "{puzzles} is not Puzzles Lib 26.3.19, whose class ModEvents.adapt pins"
    );
    let work = tempfile::tempdir().unwrap();
    let class = "fx.PuzzlesEventProbe";
    let runtime = inputs.cp.clone();
    inputs.cp.push_str(&format!(":{puzzles}"));
    let jar = fixture_mod(
        work.path(),
        &inputs,
        "puzzlesfixture",
        None,
        Some((
            "fx/PuzzlesEventProbe.java",
            include_str!("fixtures/PuzzlesEventProbe.java"),
        )),
        json!({"main":[class]}),
    );
    inputs.cp = runtime;

    // The real classes the probe runs, beside it in one mod. The rest of the mod (its mixins and
    // entrypoints) has no part in this.
    let classes = work.path().join("classes");
    let mut files: Vec<(String, Vec<u8>)> = walk(&classes)
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(&classes).unwrap().to_str().unwrap();
            (name.to_owned(), fs::read(&path).unwrap())
        })
        .collect();
    let meta = json!({
        "schemaVersion": 1, "id": "puzzlesfixture", "version": "1",
        "depends": {"fabric-api": "*"}, "entrypoints": {"main": [class]},
    });
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let core = "fuzs/puzzleslib/common/api/event/v1/core";
    let mut names = vec![
        format!("{core}/EventResult.class"),
        format!("{core}/EventResultHolder.class"),
    ];
    names.extend((1..=5).map(|n| format!("{PUZZLES_FACTORY}${n}.class")));
    names.push(format!("{PUZZLES_FACTORY}.class"));
    for name in names {
        let mut bytes = Vec::new();
        archive
            .by_name(&name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        files.push((name, bytes));
    }
    fs::write(&jar, zip(files.clone())).unwrap();

    let cache = work.path().join("cache");
    let opts = format!("-Ddecaf.rewrite.cache={}", cache.display());
    let launch = || {
        let r = client_report_with_options(&inputs, work.path(), &[&jar], Some(&opts));
        let hits = r["scale"]["rewrite_cache_hits"].as_u64().unwrap();
        (fixture_rows(&r, class), hits, r)
    };
    let ((failed, returned), hits, cold) = launch();
    assert_eq!(failed, Vec::<String>::new(), "cold");
    assert_eq!(returned, [true], "cold: {}", cold["failed"]);
    assert_eq!(hits, 0, "cold");
    let stored = adapted_puzzles_cache(&cache);
    assert_eq!(stored.len(), 1, "adapted class not cached: {stored:?}");

    let ((failed, returned), hits, warm) = launch();
    assert_eq!(failed, Vec::<String>::new(), "warm");
    assert_eq!(returned, [true], "warm: {}", warm["failed"]);
    assert!(hits > 0, "warm");
    assert_eq!(adapted_puzzles_cache(&cache), stored, "warm rewrote it");
    assert_eq!(warm["unknown_host_calls"], cold["unknown_host_calls"]);

    // Only the SourceFile name changes, so the code is the same but the digest is not.
    let source = b"FabricEventFactory.java";
    let factory = &mut files.last_mut().unwrap().1;
    let at: Vec<usize> = (0..factory.len() - source.len())
        .filter(|&at| factory[at..].starts_with(source))
        .collect();
    assert_eq!(at.len(), 1, "SourceFile: {at:?}");
    factory[at[0]] = b'X';
    fs::write(&jar, zip(files)).unwrap();
    let ((failed, returned), _, other) = launch();
    assert_eq!(returned, [false], "other bytes: {}", other["failed"]);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].contains("java.lang.IllegalArgumentException")
            && failed[0].contains("is not visible from class loader"),
        "{failed:?}"
    );
    assert_eq!(adapted_puzzles_cache(&cache), stored, "other bytes adapted");
}

/// A lookup module with other bytes is not the proven one. The registration must refuse by
/// name; a mod must never go on as if its provider had been kept.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries"]
fn client_fallback_registration_refuses_an_unproven_lookup_module() {
    fn entries(bytes: Vec<u8>) -> Vec<(String, Vec<u8>)> {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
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
        files
    }
    let mut inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = balm_fallback_mod(&inputs, work.path());
    let mut api = entries(fs::read(&inputs.api).unwrap());
    let (_, lookup) = api
        .iter_mut()
        .find(|(name, _)| name.starts_with("META-INF/jars/fabric-api-lookup-api-v1-"))
        .unwrap();
    let mut changed = entries(std::mem::take(lookup));
    changed.push(("changed.txt".to_owned(), b"other bytes".to_vec()));
    *lookup = zip(changed);
    let edited = work.path().join("fabric-api-0.168.0+26.3.jar");
    fs::write(&edited, zip(api)).unwrap();
    inputs.api = edited;

    let r = client_report(&inputs, work.path(), &[&jar]);
    let (failed, returned) = fixture_rows(&r, "fx.BalmFallbackProbe");
    assert_eq!(returned, [false, false], "{}", r["failed"]);
    assert_eq!(failed.len(), 2, "{failed:?}");
    for (line, field) in failed.iter().zip([ITEM_SIDED, FLUID_SIDED]) {
        assert!(
            line.contains(REGISTER_FALLBACK) && line.contains(field),
            "{line}"
        );
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0] == field),
            "missing {field}: {}",
            r["unknown_host_calls"]
        );
    }
}

/// The local lookups do not lift the game Mixin rule. A selected Mixin that may replace
/// `Fluids.WATER` stops `FluidStorage`, whose initializer reads it. `ItemStorage` reads no
/// fluid and stops at the item under Fabric API's own Mixin, as without this one.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn client_fallback_registration_keeps_the_game_mixin_rule() {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = balm_fallback_mod(&inputs, work.path());
    let source = write(
        &work.path().join("mixin-src/fx/other/FluidsMixin.java"),
        r#"package fx.other;
import net.minecraft.world.level.material.FlowingFluid;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Mutable;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "net.minecraft.world.level.material.Fluids", remap = false)
public abstract class FluidsMixin {
    @Shadow @Final @Mutable public static FlowingFluid WATER;
    @Shadow @Final public static FlowingFluid LAVA;
    @Inject(method = "<clinit>", at = @At("TAIL"))
    private static void tail(CallbackInfo info) { WATER = LAVA; }
}"#,
    );
    let classes = work.path().join("mixin-classes");
    javac(&inputs.cp, &[source], &classes);
    let mixin = work.path().join("fluidsmixin.jar");
    fs::write(
        &mixin,
        zip(vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"fluidsmixin", "version":"1",
                    "mixins":["fluidsmixin.mixins.json"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "fluidsmixin.mixins.json".to_owned(),
                json!({"package":"fx.other", "compatibilityLevel":"JAVA_21",
                    "mixins":["FluidsMixin"]})
                .to_string()
                .into_bytes(),
            ),
            (
                "fx/other/FluidsMixin.class".to_owned(),
                fs::read(classes.join("fx/other/FluidsMixin.class")).unwrap(),
            ),
        ]),
    )
    .unwrap();
    let r = client_report(&inputs, work.path(), &[&mixin, &jar]);
    let (failed, returned) = fixture_rows(&r, "fx.BalmFallbackProbe");
    assert_eq!(returned, [false, false], "{}", r["failed"]);
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert!(
        failed[0].contains("net/minecraft/world/item/Item#asItem()"),
        "{failed:?}"
    );
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0]
                .as_str()
                .unwrap()
                .starts_with("net/minecraft/world/level/material/Fluids#")),
        "{}",
        r["unknown_host_calls"]
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/Blocks#COMPOSTERLnet/minecraft/world/level/block/Block;"]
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
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/core/registries/BuiltInRegistries#BLOCK_ENTITY_TYPELnet/minecraft/core/Registry; and net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn block_entity_builder_parent_counts_once_with_or_without_registry_sync() {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        work.path(),
        &inputs,
        "earlyblockfixture",
        None,
        Some((
            "fx/EarlyBlockBuilder.java",
            r#"package fx;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.object.builder.v1.block.entity.FabricBlockEntityTypeBuilder;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;

public final class EarlyBlockBuilder implements ModInitializer {
    public void onInitialize() {
        var type = FabricBlockEntityTypeBuilder.<BlockEntity>create(
                (pos, state) -> null, Blocks.COMPOSTER).build();
        Registry.register(BuiltInRegistries.BLOCK_ENTITY_TYPE,
                Identifier.fromNamespaceAndPath("earlyblockfixture", "type"), type);
    }
}
"#,
        )),
        json!({"main":["fx.EarlyBlockBuilder"]}),
    );
    // The real Fabric builder owns the product, and the parent shim must keep its one count
    // without aborting it. That holds in both whole server sequences, which have Fabric's
    // registry sync, and in a partial one, which has none.
    for (label, kind) in [
        ("serverblock", "fabric"),
        ("earlyblock", "preLaunch,main,server"),
        ("probeblock", "preLaunch,main"),
    ] {
        let run = launch_report(&inputs, work.path(), label, &inputs.api, &jar, kind);
        assert_eq!(
            run.counted("net/minecraft/world/level/block/entity/BlockEntityType#<init>(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V"),
            1,
            "{kind}"
        );
        assert!(
            run.report["registrations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| {
                    row["registry"] == "minecraft:block_entity_type"
                        && row["id"] == "earlyblockfixture:type"
                }),
            "{kind} builder failed: {}",
            run.report["failed"]
        );
    }
}

/// `new BlockEntityType(factory, Set.of(...))` under Fabric API's own `BlockEntityType` Mixins:
/// one retained count and a registered product in main, a refusal in the later stage.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/Blocks#COMPOSTERLnet/minecraft/world/level/block/Block;"]
fn direct_block_entity_type_registers_during_main_on_both_sides() {
    const INIT: &str = "net/minecraft/world/level/block/entity/BlockEntityType#<init>(Lnet/minecraft/world/level/block/entity/BlockEntityType$BlockEntitySupplier;Ljava/util/Set;)V";
    let i = inputs();
    for (kind, late) in [("fabric", "server"), ("fabric-client", "client")] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "plainblock",
            None,
            Some((
                "fx/PlainBlock.java",
                r#"package fx;
import java.util.Set;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.BlockEntityType;

public final class PlainBlock {
    private static BlockEntityType<BlockEntity> create() {
        return new BlockEntityType<BlockEntity>((pos, state) -> null, Set.of(Blocks.COMPOSTER));
    }
    public static void early() {
        var type = create();
        var id = Identifier.fromNamespaceAndPath("plainblock", "type");
        if (Registry.register(BuiltInRegistries.BLOCK_ENTITY_TYPE, id, type) != type)
            throw new AssertionError("registration identity");
    }
    public static void late() { create(); }
}
"#,
            )),
            json!({"main":["fx.PlainBlock::early"], (late):["fx.PlainBlock::late"]}),
        );
        let r = client_stage_report(&i, w.path(), &[&jar], None, kind);
        let rows: Vec<_> = r["entrypoint_results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| {
                row["class"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("fx.PlainBlock"))
            })
            .map(|row| {
                (
                    row["stage"].as_str().unwrap(),
                    row["returned"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(rows, [("main", true), (late, false)], "{}", r["failed"]);
        assert!(
            r["registrations"].as_array().unwrap().iter().any(|row| {
                row["registry"] == "minecraft:block_entity_type" && row["id"] == "plainblock:type"
            }),
            "{kind}: {}",
            r["registrations"]
        );
        let init = r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[0] == INIT)
            .and_then(|row| row[1].as_u64());
        assert_eq!(init, Some(2), "{kind}");
    }
}

const ADD_VALID: &str = "net/minecraft/world/level/block/entity/BlockEntityType#addValidBlock(Lnet/minecraft/world/level/block/Block;)V";
const NOT_DELIVERED: &str = "decaf/BlockEntityType#<valid block not delivered>()V";

/// javac must emit invokevirtual on the game class, as Farmer's Delight does.
/// Only javac sees this signature. The fixture jar contains just the mod.
fn sign_probe(body: &str, fabric: bool, extra_mixin: bool) -> Value {
    block_entity_type_probe(body, fabric, extra_mixin, None)
}

/// `widener` is the body of the mod's access widener. The stub has the field as Loom's widened jar
/// does.
fn block_entity_type_probe(
    body: &str,
    fabric: bool,
    extra_mixin: bool,
    widener: Option<&str>,
) -> Value {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let stub = write(
        &root.join("BlockEntityType.java"),
        r#"package net.minecraft.world.level.block.entity;
public class BlockEntityType<T extends BlockEntity> {
    public java.util.Set<net.minecraft.world.level.block.Block> validBlocks;
    public native void addValidBlock(net.minecraft.world.level.block.Block block);
    public native boolean isValid(net.minecraft.world.level.block.state.BlockState state);
}"#,
    );
    let stubs = root.join("stubs");
    javac(&inputs.cp, &[stub], &stubs);
    let classes = root.join("classes");
    let mut sources = vec![write(
        &root.join("fx/Probe.java"),
        &r#"package fx;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.entity.BlockEntityTypes;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class Probe implements net.fabricmc.api.ModInitializer {
    public void onInitialize() {
        var id = Identifier.fromNamespaceAndPath("entityprobe", "added");
        var props = BlockBehaviour.Properties.of().setId(ResourceKey.create(Registries.BLOCK, id));
        var sign = BlockEntityTypes.SIGN;
        BODY
    }
}"#
        .replace("BODY", body),
    )];
    let mut meta = json!({"schemaVersion":1,"id":"entityprobe","version":"1","entrypoints":{"main":["fx.Probe"]}});
    let mut files = Vec::new();
    if extra_mixin {
        sources.push(write(
            &root.join("fx/mixin/Edit.java"),
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(net.minecraft.world.level.block.entity.BlockEntityType.class)
public class Edit {
    @Inject(method = "isValid", at = @At("HEAD"), cancellable = true)
    private void never(CallbackInfoReturnable<Boolean> info) { info.setReturnValue(false); }
}"#,
        ));
        meta["mixins"] = json!(["edit.json"]);
        files.push((
            "edit.json".into(),
            br#"{"required":true,"package":"fx.mixin","mixins":["Edit"]}"#.to_vec(),
        ));
    }
    if let Some(widener) = widener {
        meta["accessWidener"] = json!("probe.accesswidener");
        files.push((
            "probe.accesswidener".into(),
            format!("accessWidener v2 official\n{widener}").into_bytes(),
        ));
    }
    javac(
        &format!("{}:{}", stubs.display(), inputs.cp),
        &sources,
        &classes,
    );
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        assert!(name.starts_with("fx/"));
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    let jar = root.join("probe.jar");
    fs::write(&jar, zip(files)).unwrap();
    let sync = if fabric {
        inputs.api.clone()
    } else {
        registry_sync(&inputs, root)
    };
    run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync))
}

fn sign_count(r: &Value, member: &str) -> u64 {
    r["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == member)
        .map(|row| row[1].as_u64().unwrap())
        .sum()
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn vanilla_sign_additions_return_but_are_not_delivered() {
    let r = sign_probe(
        r#"
        var block = Registry.register(BuiltInRegistries.BLOCK, id, new Block(props));
        sign.addValidBlock(block);
        sign.addValidBlock(block);
        BlockEntityTypes.HANGING_SIGN.addValidBlock(block);
        try {
            sign.addValidBlock(null);
            throw new AssertionError("missing null check");
        } catch (NullPointerException expected) {
            if (!"block".equals(expected.getMessage())) throw expected;
        }"#,
        true,
        false,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(
        sign_count(&r, NOT_DELIVERED),
        3,
        "{}",
        r["unknown_host_calls"]
    );
    assert_eq!(sign_count(&r, ADD_VALID), 0);
    let r = sign_probe(
        r#"
        var block = Registry.register(BuiltInRegistries.BLOCK, id, new Block(props));
        sign.addValidBlock(block);
        sign.isValid(block.defaultBlockState());"#,
        true,
        false,
    );
    assert_eq!(sign_count(&r, NOT_DELIVERED), 1);
    // Fabric API's Mixins on the block states are not all read, so the state itself is counted
    // and `isValid` is never reached.
    assert_eq!(
        sign_count(
            &r,
            "net/minecraft/world/level/block/Block#defaultBlockState()Lnet/minecraft/world/level/block/state/BlockState;"
        ),
        1,
        "{}",
        r["failed"]
    );
    assert_eq!(probe_results(&r), [false]);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn vanilla_sign_additions_require_the_exact_extension_and_key() {
    let add = "sign.addValidBlock(new Block(props));";
    for (body, fabric, hook) in [
        (
            "sign.addValidBlock(new Block(props) { @Override public int hashCode() { return 1; } });",
            true,
            false,
        ),
        (
            "BlockEntityTypes.CHEST.addValidBlock(new Block(props));",
            true,
            false,
        ),
        (add, true, true),
        (add, false, false),
    ] {
        let r = sign_probe(body, fabric, hook);
        assert_eq!(sign_count(&r, NOT_DELIVERED), 0, "{body}");
        assert_eq!(sign_count(&r, ADD_VALID), 1, "{body}: {}", r["failed"]);
        assert_eq!(probe_results(&r), [false]);
    }
}

const VALID_BLOCKS: &str =
    "net/minecraft/world/level/block/entity/BlockEntityType#validBlocks:Ljava/util/Set;";
const EXPOSED: &str = "decaf/BlockEntityType#<valid blocks exposed>()V";
const SET_NOT_DELIVERED: &str = "decaf/BlockEntityType#<valid blocks not delivered>()V";

/// Friends & Foes' two lines.
const OPEN_VALID_BLOCKS: &str = "accessible field net/minecraft/world/level/block/entity/BlockEntityType validBlocks Ljava/util/Set;
mutable field net/minecraft/world/level/block/entity/BlockEntityType validBlocks Ljava/util/Set;
";

fn beehive_probe(body: &str, fabric: bool, extra_mixin: bool) -> Value {
    let body = format!("var type = BlockEntityTypes.BEEHIVE;\n{body}");
    block_entity_type_probe(&body, fabric, extra_mixin, Some(OPEN_VALID_BLOCKS))
}

/// The four rows a probe of the set may count: the widened sites, the answered reads, the kept
/// writes, and `addValidBlock`.
fn beehive_counts(r: &Value) -> [u64; 4] {
    [VALID_BLOCKS, EXPOSED, SET_NOT_DELIVERED, ADD_VALID].map(|row| sign_count(r, row))
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn the_beehive_set_is_read_copied_and_stored_as_the_same_objects() {
    // `FriendsAndFoesBlockEntityTypes.lateInit`, with its steps checked.
    let r = beehive_probe(
        r#"
        var added = Registry.register(BuiltInRegistries.BLOCK, id, new BeehiveBlock(props));
        java.util.Set<Block> first = type.validBlocks;
        if (first.getClass() != java.util.HashSet.class || first.size() != 2) throw new AssertionError("set");
        if (!first.contains(Blocks.BEE_NEST) || !first.contains(Blocks.BEEHIVE)) throw new AssertionError("vanilla");
        if (first.contains(added)) throw new AssertionError("added");
        if (type.validBlocks != first) throw new AssertionError("identity");
        java.util.Set<Block> valid = new java.util.HashSet<>(type.validBlocks);
        valid.addAll(java.util.stream.Stream.of(added).filter(block -> block instanceof BeehiveBlock)
            .collect(java.util.stream.Collectors.toSet()));
        type.validBlocks = valid;
        if (type.validBlocks != valid || valid.size() != 3) throw new AssertionError("stored");
        if (!valid.contains(Blocks.BEE_NEST) || !valid.contains(added)) throw new AssertionError("copied");
        if (first.size() != 2) throw new AssertionError("copy is not separate");"#,
        true,
        false,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(
        beehive_counts(&r),
        [0, 4, 1, 0],
        "{}",
        r["unknown_host_calls"]
    );

    // A change through the reference is there on the next read. A missing receiver throws before
    // anything is asked or counted.
    let r = beehive_probe(
        r#"
        var added = Registry.register(BuiltInRegistries.BLOCK, id, new BeehiveBlock(props));
        type.validBlocks.add(added);
        if (!type.validBlocks.contains(added)) throw new AssertionError("alias");
        net.minecraft.world.level.block.entity.BlockEntityType<?> none = null;
        try {
            none.validBlocks.size();
            throw new AssertionError("read");
        } catch (NullPointerException expected) {}
        try {
            none.validBlocks = new java.util.HashSet<>();
            throw new AssertionError("write");
        } catch (NullPointerException expected) {}
        if (type.validBlocks.size() != 3) throw new AssertionError("size");"#,
        true,
        false,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(
        beehive_counts(&r),
        [0, 3, 0, 0],
        "{}",
        r["unknown_host_calls"]
    );
}

/// Farmer's Delight adds to the signs before Friends & Foes reads BEEHIVE's set.
#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn accesses_of_another_type_count_and_leave_the_beehive_set_known() {
    let r = beehive_probe(
        r#"
        var block = Registry.register(BuiltInRegistries.BLOCK, id, new Block(props));
        sign.addValidBlock(block);
        var unread = sign.validBlocks;
        BlockEntityTypes.CHEST.validBlocks = new java.util.HashSet<>();
        if (type.validBlocks.size() != 2) throw new AssertionError("size");"#,
        true,
        false,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(
        beehive_counts(&r),
        [2, 1, 0, 0],
        "{}",
        r["unknown_host_calls"]
    );
    assert_eq!(sign_count(&r, NOT_DELIVERED), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn the_beehive_set_is_not_answered_once_it_may_have_changed_unseen() {
    // An unsupported add throws. Catch it so the following field read is
    // actually exercised. The count below also checks that the add ran.
    const ADD: &str =
        "try { type.addValidBlock(new BeehiveBlock(props)); } catch (Error refused) {}";
    let read_then_add = format!("type.validBlocks.size(); {ADD}");
    let mut failures = Vec::new();
    // The setup, and what it and the read after it count.
    for (before, fabric, hook, counts) in [
        (ADD, true, false, [1, 0, 0, 1]),
        // An answered read does not outlive an unseen change either.
        (read_then_add.as_str(), true, false, [1, 1, 0, 1]),
        ("type.validBlocks = null;", true, false, [2, 0, 0, 0]),
        (
            "type.validBlocks = java.util.Set.of();",
            true,
            false,
            [2, 0, 0, 0],
        ),
        // A kept write before a lost one.
        (
            "type.validBlocks = new java.util.HashSet<>(); type.validBlocks = new java.util.LinkedHashSet<>();",
            true,
            false,
            [2, 0, 1, 0],
        ),
        (
            r#"try {
                net.minecraft.world.level.block.entity.BlockEntityType.class
                    .getDeclaredField("validBlocks").setAccessible(true);
            } catch (Throwable refused) {}"#,
            true,
            false,
            [1, 0, 0, 0],
        ),
        ("", true, true, [1, 0, 0, 0]),
        ("", false, false, [1, 0, 0, 0]),
    ] {
        // The report retains the first refusal, which may be the add or
        // reflection. Only issue a second read if the first one produced
        // a placeholder and its use failed at the expected site.
        let after = r#"
            try { type.validBlocks.size(); }
            catch (Error e) {
                if (e.getMessage() != null && e.getMessage().contains("BlockEntityType#validBlocks")) {
                    type.validBlocks.size();
                }
                throw e;
            }"#;
        let r = beehive_probe(&format!("{before}\n{after}"), fabric, hook);
        let mut expected = counts;
        expected[0] += 1;
        let actual = beehive_counts(&r);
        if actual != expected || probe_results(&r) != [false] {
            failures.push(format!(
                "{before} fabric={fabric} hook={hook}: {actual:?} expected {expected:?}, {}",
                r["failed"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and real libraries; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn the_beehive_set_stays_closed_without_a_widener() {
    let r = block_entity_type_probe(
        r#"
        try {
            BlockEntityTypes.BEEHIVE.validBlocks.size();
            throw new AssertionError("open");
        } catch (IllegalAccessError expected) {}"#,
        true,
        false,
        None,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(beehive_counts(&r), [0; 4], "{}", r["unknown_host_calls"]);
}

fn conflict_jar(
    inputs: &Inputs,
    root: &Path,
    class: &str,
    source: &str,
    methods: &[&str],
) -> PathBuf {
    let classes = root.join("classes");
    let source = write(&root.join(format!("fx/{class}.java")), source);
    javac(&inputs.cp, &[source], &classes);
    let mains: Vec<_> = methods
        .iter()
        .map(|method| format!("fx.{class}::{method}"))
        .collect();
    let meta = json!({
        "schemaVersion": 1, "id": "conflict", "version": "1",
        "entrypoints": {"main": mains}
    });
    let class = format!("fx/{class}.class");
    let jar = root.join("conflict.jar");
    fs::write(
        &jar,
        zip(vec![
            ("fabric.mod.json".into(), meta.to_string().into_bytes()),
            (class.clone(), fs::read(classes.join(class)).unwrap()),
        ]),
    )
    .unwrap();
    jar
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_builder_rejects_duplicate_keys_and_products_before_binding() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let jar = conflict_jar(
        &inputs,
        root,
        "EntityConflict",
        include_str!("fixtures/EntityConflict.java"),
        &["setup", "duplicateId", "duplicateProduct", "finish"],
    );
    let sync = registry_sync(&inputs, root);
    let report = run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync));
    let rows = report["registrations"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{report}");
    for (row, id) in rows.iter().zip(["conflict:first", "conflict:second"]) {
        assert_eq!(row["registry"], "minecraft:entity_type");
        assert_eq!(row["id"], id);
        assert_eq!(row["typed"], false);
    }
    assert_eq!(
        probe_results(&report),
        [true, false, false, true],
        "{report}"
    );
    let failed = report["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 2, "{report}");
    let base = &sync_baseline()["unknown_host_call_count"];
    assert_eq!(
        report["unknown_host_call_count"].as_u64().unwrap(),
        base.as_u64().unwrap() + 2,
        "{report}"
    );
    let calls = probe_calls(&report);
    assert_eq!(
        calls.iter().filter_map(|(_, n)| *n).sum::<u64>(),
        2,
        "{report}"
    );
    for (failure, (name, ty)) in failed.iter().zip([
        ("registerForHolder", "ResourceKey"),
        ("register", "Identifier"),
    ]) {
        let call = format!(
            "net/minecraft/core/Registry#{name}(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/{ty};"
        );
        assert!(failure.as_str().unwrap().contains(&call), "{failure}");
        assert!(
            report["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0].as_str().unwrap().starts_with(&call) && row[1] == 1),
            "{report}"
        );
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/core/registries/BuiltInRegistries#BLOCK_ENTITY_TYPELnet/minecraft/core/Registry; and net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn block_entity_builder_rejects_duplicate_keys_and_products_with_or_without_sync() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let jar = conflict_jar(
        &inputs,
        root,
        "BlockEntityConflict",
        include_str!("fixtures/BlockEntityConflict.java"),
        &["key", "value", "vanillaKey", "vanillaValue"],
    );

    let early = "preLaunch,main,server";
    let api = Some(inputs.api.as_path());
    for (mode, kind, api) in [
        ("shim", early, None),
        ("loader", early, api),
        ("sync", "fabric", api),
    ] {
        let report = run_entity_probe(&inputs, root, &jar, kind, api);
        let rows = report["registrations"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{mode}: {rows:?}");
        for (row, id) in rows.iter().zip(["conflict:same_key", "conflict:original"]) {
            assert_eq!(row["registry"], "minecraft:block_entity_type");
            assert_eq!(row["id"], id);
        }
        let failed = report["failed"].as_array().unwrap();
        let expected = [
            ("register", "net/minecraft/resources/Identifier"),
            ("registerForHolder", "net/minecraft/resources/Identifier"),
            ("register", "java/lang/String"),
            ("registerForHolder", "net/minecraft/resources/ResourceKey"),
        ];
        assert_eq!(failed.len(), expected.len(), "{mode}: {failed:?}");
        for (failure, (name, ty)) in failed.iter().zip(expected) {
            let call =
                format!("net/minecraft/core/Registry#{name}(Lnet/minecraft/core/Registry;L{ty};");
            assert!(
                failure.as_str().unwrap().contains(&call),
                "{mode}: {failure}"
            );
            assert!(
                report["unknown_host_calls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| { row[0].as_str().unwrap().starts_with(&call) && row[1] == 1 }),
                "{mode}: {call}"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime, release shims and DFU; blocked by net/minecraft/world/level/block/Blocks#COMPOSTERLnet/minecraft/world/level/block/Block;"]
fn block_entity_builder_early_registration_lifetime() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let source = write(
        &root.join("fx/BlockEntityLifetime.java"),
        include_str!("fixtures/BlockEntityLifetime.java"),
    );
    javac(&inputs.cp, &[source], &classes);
    let jar = root.join("lifetime.jar");
    for (mode, api) in [("loader", Some(inputs.api.as_path())), ("shim", None)] {
        let meta = json!({
            "schemaVersion": 1, "id": "lifetime", "version": "1",
            "entrypoints": {"main": [
                format!("fx.BlockEntityLifetime::{mode}"),
                "fx.BlockEntityLifetime::holder"
            ]}
        });
        let class = "fx/BlockEntityLifetime.class";
        fs::write(
            &jar,
            zip(vec![
                ("fabric.mod.json".into(), meta.to_string().into_bytes()),
                (class.into(), fs::read(classes.join(class)).unwrap()),
            ]),
        )
        .unwrap();
        // A partial sequence has no registry sync. With it, as in the whole one, the registry
        // keeps an unregistered product until the freeze, so the fixture's discarded product
        // rightly stays alive.
        let report = run_entity_probe(&inputs, root, &jar, "preLaunch,main", api);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{mode}: {failed:?}");
        assert!(
            failed[0]
                .as_str()
                .unwrap()
                .contains("BlockEntityType#builtInRegistryHolder"),
            "{mode}: {failed:?}"
        );
        assert!(
            report["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| {
                    row[0]
                        .as_str()
                        .unwrap()
                        .contains("BlockEntityType#builtInRegistryHolder")
                        && row[1] == 1
                })
        );
        let registrations = report["registrations"].as_array().unwrap();
        for name in ["first", "second", "mapped", "via_holder"] {
            let id = format!("lifetime:{name}");
            assert!(
                registrations
                    .iter()
                    .any(|row| row["registry"] == "minecraft:block_entity_type" && row["id"] == id),
                "{mode}: {id}"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/core/registries/BuiltInRegistries#registerSimple(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/core/registries/BuiltInRegistries$RegistryBootstrap;)Lnet/minecraft/core/Registry;"]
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
    let mut sources = vec![source];
    if minimal() {
        // Registry extends Keyable. javac needs its name to resolve reg.key().
        // This compile-only interface stays out of the fixture and launch.
        sources.push(write(
            &work.join("api/com/mojang/serialization/Keyable.java"),
            "package com.mojang.serialization; public interface Keyable {}",
        ));
    }
    javac(&i.cp, &sources, &api);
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
    if minimal() {
        // Without DFU the JVM cannot link Registry. Assert the exact stage
        // and cause before expecting any registerSimple call or write.
        const PRE: &str = "preLaunch fx.Reg: getEntrypoint() of preLaunch fx.Reg::probe: java.lang.NoClassDefFoundError: com/mojang/serialization/Keyable";
        const MAIN: &str =
            "main fx.Reg: java.lang.NoClassDefFoundError: com/mojang/serialization/Keyable";
        const SERVER: &str =
            "server fx.Reg: java.lang.NoClassDefFoundError: com/mojang/serialization/Keyable";
        const MESSAGE: &str = "com/mojang/brigadier/Message";
        for (kind, expected) in [
            ("preLaunch", &[PRE][..]),
            ("main", &[CODEC, MESSAGE, MAIN]),
            ("fabric", &[CODEC, MESSAGE, MAIN, SERVER]),
        ] {
            let run = launch_report(&i, work, kind, &i.api, &jar, kind);
            let failures = run.report["failed"].as_array().unwrap();
            assert_eq!(failures.len(), expected.len(), "{kind}: {failures:?}");
            for (failure, cause) in failures.iter().zip(expected) {
                assert!(
                    failure.as_str().unwrap().contains(cause),
                    "{kind}: {failure}"
                );
            }
            assert_eq!(run.counted(REGISTER), 0, "{kind}");
            assert_eq!(run.report["registrations"], json!([]), "{kind}");
        }
        return;
    }
    let main = launch(&i, work, "main", &i.api, &jar, "main");
    assert_eq!(main.counted(REGISTER), 0);
    let server = launch(&i, work, "server", &i.api, &jar, "fabric");
    // Conservative boundary. Registry Sync 8.0.7 actually defers freeze past
    // server entrypoints too. Only main is verified for the current answer.
    assert_eq!(server.counted(REGISTER), 1);
    let early = launch(&i, work, "early", &i.api, &jar, "preLaunch");
    assert_eq!(early.counted(REGISTER), 1);
    // The pinned registry sync alone is no proof on a client: this selection was not reviewed.
    let client = launch_report(&i, work, "client", &i.api, &jar, "main-client");
    assert_eq!(client.counted(REGISTER), 1, "{}", client.report);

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
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/core/registries/BuiltInRegistries#REGISTRYLnet/minecraft/core/Registry;"]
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

/// The Fabric API modules that delay the registry freeze: registry sync and what it depends on.
/// None has a Mixin on `EntityType`, its builder or `BlockEntityType`, whose getters would then
/// count. The whole Fabric API has.
const SYNC_MODULES: [&str; 3] = [
    "fabric-api-base",
    "fabric-networking-api-v1",
    "fabric-registry-sync-v0",
];

/// A mod that nests the original archives of [`SYNC_MODULES`], as Fabric API does. The loader
/// recognizes the pinned registry sync only as a nested archive. `EntityType$Builder.build`
/// returns a product only in a launch with it.
fn registry_sync(inputs: &Inputs, root: &Path) -> PathBuf {
    let audit: Value = serde_json::from_str(include_str!("../data/fabric-api-audit.json")).unwrap();
    let mut api = ZipArchive::new(Cursor::new(fs::read(&inputs.api).unwrap())).unwrap();
    let mut nested = Vec::new();
    let mut files = Vec::new();
    for id in SYNC_MODULES {
        let pin = &audit["modules"][id];
        let file = format!("META-INF/jars/{}", pin["jar"].as_str().unwrap());
        let mut bytes = Vec::new();
        api.by_name(&file).unwrap().read_to_end(&mut bytes).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            pin["sha256"].as_str().unwrap(),
            "{id}"
        );
        nested.push(json!({"file": file}));
        files.push((file, bytes));
    }
    let meta = json!({
        "schemaVersion": 1, "id": "entityprobe-sync", "version": "1", "jars": nested
    });
    files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
    let jar = root.join("registry-sync.jar");
    fs::write(&jar, zip(files)).unwrap();
    jar
}

/// The launch of [`registry_sync`] with a mod that has no code. Fabric's three initializers there
/// are audited and always count, so no launch with it is `ran-clean`.
fn sync_baseline() -> &'static Value {
    static BASELINE: OnceLock<Value> = OnceLock::new();
    BASELINE.get_or_init(|| {
        let inputs = inputs();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let meta = json!({"schemaVersion": 1, "id": "entityprobe", "version": "1"});
        let jar = root.join("probe.jar");
        let files = vec![("fabric.mod.json".into(), meta.to_string().into_bytes())];
        fs::write(&jar, zip(files)).unwrap();
        let sync = registry_sync(&inputs, root);
        let r = run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync));
        assert_eq!(r["verdict"], "ran-hollow", "{r}");
        assert_eq!(r["failed"], json!([]), "{r}");
        assert_eq!(r["registrations"], json!([]), "{r}");
        let rows = r["unknown_host_calls"].as_array().unwrap();
        for member in [
            "net/fabricmc/fabric/impl/networking/CommonPacketsImpl#init()V",
            "net/fabricmc/fabric/impl/networking/NetworkingImpl#init()V",
            "net/fabricmc/fabric/impl/registry/sync/FabricRegistryInit#onInitialize()V",
        ] {
            assert!(rows.contains(&json!([member, 1])), "{member}: {r}");
        }
        // A call the probes make must not be able to hide in the baseline.
        for row in rows {
            let member = row[0].as_str().unwrap();
            assert!(
                !member.starts_with("net/minecraft/world/entity/")
                    && !member.starts_with("net/minecraft/resources/")
                    && !member.starts_with("net/minecraft/core/Registry#"),
                "{r}"
            );
        }
        r
    })
}

/// What `r` counted beyond [`sync_baseline`], in order. All of the baseline has to be there.
fn probe_calls(r: &Value) -> Vec<(String, Option<u64>)> {
    let counts = |r: &Value| -> BTreeMap<String, u64> {
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row[0].as_str().unwrap().to_owned(),
                    row[1].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let mut calls = counts(r);
    for (member, n) in counts(sync_baseline()) {
        let left = calls
            .remove(&member)
            .and_then(|found| found.checked_sub(n))
            .unwrap_or_else(|| panic!("{member} is not counted {n} times: {r}"));
        if left != 0 {
            calls.insert(member, left);
        }
    }
    calls
        .into_iter()
        .map(|(member, n)| (member, Some(n)))
        .collect()
}

/// Whether each entrypoint of the probe returned, without those of Fabric's modules.
fn probe_results(r: &Value) -> Vec<bool> {
    r["entrypoint_results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["class"].as_str().unwrap().starts_with("fx."))
        .map(|row| row["returned"].as_bool().unwrap())
        .collect()
}

/// `ran-clean` for the probe alone in a launch with [`registry_sync`]: every entrypoint of it
/// returned, and nothing is counted or refused that [`sync_baseline`] does not have. `failed` is
/// all that failed in the launch.
fn assert_probe_ran(r: &Value, failed: &[&str]) {
    let base = sync_baseline();
    assert_eq!(r["failed"], json!(failed), "{r}");
    for field in [
        "unknown_host_calls",
        "unknown_host_call_count",
        "bridge_refusals",
        "bridge_poisoned",
        "outside_context_refusals",
        "reentrant_bridge_refusals",
        "report_refused",
    ] {
        assert_eq!(r[field], base[field], "{field}: {r}");
    }
    let returned = probe_results(r);
    assert!(!returned.is_empty() && returned.iter().all(|&ok| ok), "{r}");
    let verdict = if failed.is_empty() {
        "ran-hollow"
    } else {
        "ran-partial"
    };
    assert_eq!(r["verdict"], verdict, "{r}");
}

/// The one failure of a launch whose freeze finds products that nothing registered, in the order
/// they were built.
fn freeze_failure(names: &str) -> String {
    format!(
        "registry freeze: java.lang.IllegalStateException: Some intrusive holders were not \
         registered: no registration seen for {names}"
    )
}

/// Run the release shims with Sponge and [`registry_sync`], without Fabric API's own EntityType
/// mixins.
#[test]
#[ignore = "needs pinned Fabric and Minecraft inputs; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn door_probe_direct_template() {
    let report = entity_probe(
        r#"
        for (String name : new String[]{"oak", "iron"}) {
            var id = Identifier.fromNamespaceAndPath("entityprobe", name);
            var props = net.minecraft.world.level.block.state.BlockBehaviour.Properties.of()
                .setId(ResourceKey.create(Registries.BLOCK, id));
            var type = name.equals("oak")
                ? net.minecraft.world.level.block.state.properties.BlockSetType.OAK
                : net.minecraft.world.level.block.state.properties.BlockSetType.IRON;
            var door = new net.minecraft.world.level.block.DoorBlock(type, props);
            Registry.register(BuiltInRegistries.BLOCK, id, door);
        }
        "#,
        "",
    );
    assert_eq!(report["failed"], json!([]));
    // Both constructors still contribute one counted call each. Only the
    // declaration is supported, via the matching Sunrise door template.
    assert!(
        report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0].as_str().is_some_and(
                |name| name.starts_with("net/minecraft/world/level/block/DoorBlock#<init>")
            ) && row[1] == 2)
    );
    let rows = report["registrations"].as_array().unwrap();
    for name in ["entityprobe:oak", "entityprobe:iron"] {
        let row = rows.iter().find(|row| row["id"] == name).unwrap();
        assert_eq!(row["registry"], "minecraft:block");
        assert_eq!(row["typed"], true, "{row} {}", report["unknown_host_calls"]);
    }
}

/// Fabric's `BlockItemTracker` hands a registered item `Item.BY_BLOCK`. An item's own
/// `registerBlocks` (Farmer's Delight's tomato seeds) runs inside the registration and may file
/// other blocks of its mod. Any other use of the map is refused, and vanilla's rows with it.
#[test]
#[ignore = "needs pinned Fabric and Minecraft inputs; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn an_items_own_register_blocks_runs_when_it_is_registered() {
    const MEMBERS: &str = r#"
    static net.minecraft.world.level.block.Block block(String name) {
        return new net.minecraft.world.level.block.Block(
            net.minecraft.world.level.block.state.BlockBehaviour.Properties.of().setId(
                ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("entityprobe", name))));
    }
    static final net.minecraft.world.level.block.Block FIRST = block("first"), SECOND = block("second");
    static final java.util.List<String> RAN = new java.util.ArrayList<>();
    static class Seeds extends net.minecraft.world.item.BlockItem {
        Seeds() {
            super(FIRST, new net.minecraft.world.item.Item.Properties().setId(ResourceKey.create(
                Registries.ITEM, Identifier.fromNamespaceAndPath("entityprobe", "seeds"))));
        }
        void more(java.util.Map<net.minecraft.world.level.block.Block, net.minecraft.world.item.Item> map) {}
        @Override public void registerBlocks(
                java.util.Map<net.minecraft.world.level.block.Block, net.minecraft.world.item.Item> map,
                net.minecraft.world.item.Item item) {
            super.registerBlocks(map, item);
            if (item != this) throw new AssertionError("another item");
            more(map);
            RAN.add("rows");
        }
    }
    static void add(Seeds seeds) {
        Registry.register(BuiltInRegistries.ITEM, Identifier.fromNamespaceAndPath("entityprobe", "seeds"), seeds);
        RAN.add("registered");
    }
    "#;
    let run = |body: &str| entity_probe_with(body, "", MEMBERS, "");

    let filed = run(r#"
        Seeds seeds = new Seeds() {
            @Override void more(java.util.Map<net.minecraft.world.level.block.Block, net.minecraft.world.item.Item> map) {
                if (map.put(SECOND, this) != null) throw new AssertionError("a row before");
            }
        };
        add(seeds);
        if (!RAN.equals(java.util.List.of("rows", "registered"))) throw new AssertionError(RAN);
        if (FIRST.asItem() != seeds || SECOND.asItem() != seeds) throw new AssertionError("rows");
    "#);
    assert_eq!(probe_results(&filed), [true], "{filed}");
    assert_eq!(filed["failed"], json!([]), "{filed}");
    let calls = probe_calls(&filed);
    assert!(
        !calls
            .iter()
            .any(|(call, _)| call.contains("BY_BLOCK") || call.contains("asItem")),
        "{calls:?}"
    );

    // The game's exception is the mod's own.
    let thrown = run(r#"
        try {
            add(new Seeds() {
                @Override void more(java.util.Map<net.minecraft.world.level.block.Block, net.minecraft.world.item.Item> map) {
                    throw new IllegalStateException("own");
                }
            });
        } catch (IllegalStateException e) {
            if (!"own".equals(e.getMessage())) throw e;
            RAN.add("thrown");
        }
        if (!RAN.equals(java.util.List.of("thrown"))) throw new AssertionError(RAN);
    "#);
    assert_eq!(probe_results(&thrown), [true], "{thrown}");

    for (more, used) in [
        (
            "map.put(net.minecraft.world.level.block.Blocks.MELON, this);",
            "Item.BY_BLOCK.put of a row the host cannot keep",
        ),
        (
            "if (map.size() == 0) RAN.clear();",
            "java/util/Map#size()I: unknown value from counted host call net/minecraft/world/item/Item#BY_BLOCK",
        ),
        (
            "if (map.put(FIRST, this) == this) RAN.clear();",
            "unknown value from counted host call net/minecraft/world/item/Item#BY_BLOCK.put",
        ),
    ] {
        let seeds = format!(
            "new Seeds() {{ @Override void more(java.util.Map<net.minecraft.world.level.block.Block, net.minecraft.world.item.Item> map) {{ {more} }} }}"
        );
        let refused = run(&format!("add({seeds});"));
        assert_eq!(probe_results(&refused), [false], "{more}: {refused}");
        assert!(
            refused["failed"][0].as_str().unwrap().contains(used),
            "{more}: {refused}"
        );
    }
}

fn entity_probe(body: &str, config_name: &str) -> Value {
    entity_probe_with(
        body,
        config_name,
        "",
        r#"
@Mixin(net.minecraft.world.entity.EntityDimensions.class)
public class Width {
    @Overwrite public float width() { return 99f; }
}"#,
    )
}

fn entity_probe_with(body: &str, config_name: &str, members: &str, hook: &str) -> Value {
    entity_probe_selection(body, config_name, members, hook, None, None, &["fx.Probe"])
}

fn entity_probe_selection(
    body: &str,
    config_name: &str,
    members: &str,
    hook: &str,
    plugin: Option<&str>,
    inject_into: Option<&str>,
    mains: &[&str],
) -> Value {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let source = write(
        &root.join("fx/Probe.java"),
        &r#"package fx;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;
import net.minecraft.world.flag.*;
import org.spongepowered.asm.mixin.Mixins;
public class Probe implements ModInitializer {
    static EntityType<?> register(EntityType.Builder<?> builder, String name) {
        var id = Identifier.fromNamespaceAndPath("entityprobe", name);
        var type = builder.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, type);
        return type;
    }
    MEMBERS
    public void onInitialize() { BODY }
}"#
        .replace("MEMBERS", members)
        .replace("BODY", body),
    );
    let mut sources = vec![source];
    if !config_name.is_empty() {
        sources.push(write(
            &root.join("fx/mixin/Width.java"),
            &format!(
                r#"package fx.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
{hook}"#
            ),
        ));
    }
    if let Some(plugin) = plugin {
        sources.push(write(&root.join("fx/Decision.java"), plugin));
    }
    if inject_into.is_some() {
        sources.push(write(
            &root.join("fx/Extra.java"),
            r#"package fx; public interface Extra {
    Object INIT = new Object();
    default boolean extra() { return true; }
}"#,
        ));
    }
    javac(&inputs.cp, &sources, &classes);
    let mut meta =
        json!({"schemaVersion":1,"id":"entityprobe","version":"1","entrypoints":{"main":mains}});
    let mut config = json!({"required":true,"package":"fx.mixin","compatibilityLevel":"JAVA_21","mixins":["Width"]});
    if plugin.is_some() {
        config["plugin"] = json!("fx.Decision");
    }
    if !config_name.is_empty() {
        meta["mixins"] = json!([config_name]);
    }
    if inject_into.is_some() {
        meta["accessWidener"] = json!("probe.classtweaker");
    }
    let jar = root.join("probe.jar");
    let start = json!({
        "required":true, "package":"fx.start", "compatibilityLevel":"JAVA_21", "mixins":[]
    });
    let mut files = vec![
        ("fabric.mod.json".into(), meta.to_string().into_bytes()),
        ("start.json".into(), start.to_string().into_bytes()),
        ("width.json".into(), config.to_string().into_bytes()),
    ];
    if let Some(owner) = inject_into {
        files.push((
            "probe.classtweaker".into(),
            format!("classTweaker v2 official\ninject-interface {owner} fx/Extra\n").into_bytes(),
        ));
    }
    // Include nested fixture classes such as the stateful entity factory.
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    fs::write(&jar, zip(files)).unwrap();
    let sync = registry_sync(&inputs, root);
    run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync))
}

fn run_entity_probe(
    inputs: &Inputs,
    root: &Path,
    jar: &Path,
    kind: &str,
    api: Option<&Path>,
) -> Value {
    run_entity_probe_flags(inputs, root, jar, kind, api, &[])
}

fn run_entity_probe_flags(
    inputs: &Inputs,
    root: &Path,
    jar: &Path,
    kind: &str,
    api: Option<&Path>,
    flags: &[&str],
) -> Value {
    run_entity_probe_output(inputs, root, jar, kind, api, flags).0
}

/// The report and stderr.
fn run_entity_probe_output(
    inputs: &Inputs,
    root: &Path,
    jar: &Path,
    kind: &str,
    api: Option<&Path>,
    flags: &[&str],
) -> (Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
        .env("DECAF_JVM_OPTS", "-XX:+UseSerialGC -Xmx160m")
        .current_dir(root)
        .args(["run", "--kind", kind])
        .args(flags)
        .arg("--facts")
        .arg(&inputs.facts)
        .arg("--cp")
        .arg(&inputs.cp)
        .arg(jar)
        .args(api)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let report = out
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice(line).ok())
        .unwrap_or_else(|| panic!("{stderr}"));
    (report, stderr)
}

const ENTITY_DECISION: &str = r#"package fx;
import java.util.*;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.*;
public class Decision implements IMixinConfigPlugin {
    public void onLoad(String pkg) {}
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { OBSERVE return false; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String a, ClassNode b, String c, IMixinInfo d) {}
    public void postApply(String a, ClassNode b, String c, IMixinInfo d) {}
}"#;

// Better Archeology calls Builder.of inside an eager supplier. Naturalist
// constructs the builder first. Both mains must actually reach their item writes.
const ENTITY_ORDER: &str = r#"
    public interface Capacity { int getInitialSpawnCap(); }
    static EntityType<?> eager(java.util.function.Supplier<EntityType<?>> s) { return s.get(); }
    static final class Bomb {
        static final EntityType<?> TYPE = eager(() ->
            register(EntityType.Builder.of(null, MobCategory.MISC).sized(2, 3), "bomb"));
    }
    static final class Alligator {
        static final EntityType.Builder<?> BUILDER = EntityType.Builder.of(null, MobCategory.CREATURE);
        static final EntityType<?> TYPE = eager(() -> register(BUILDER, "alligator"));
    }
    static void after(EntityType<?> type, MobCategory category, String name) {
        var id = Identifier.fromNamespaceAndPath("entityprobe", name);
        if (type.getCategory() != category || !type.canSpawnFarFromPlayer()
                || BuiltInRegistries.ENTITY_TYPE.getValue(id) != type) throw new AssertionError(name);
        var key = ResourceKey.create(Registries.ITEM, id);
        var props = new net.minecraft.world.item.Item.Properties().setId(key);
        Registry.register(BuiltInRegistries.ITEM, id, new net.minecraft.world.item.Item(props));
    }
    public static class Second implements ModInitializer {
        public void onInitialize() { after(Alligator.TYPE, MobCategory.CREATURE, "alligator"); }
    }
"#;

const CAPACITY_HOOK: &str = r#"
@Mixin(net.minecraft.world.entity.MobCategory.class)
public class Width implements fx.Probe.Capacity {
    @Shadow @Final private int max;
    @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
    private void cap(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(max + 1); }
    public int getInitialSpawnCap() { return max; }
    EXTRA
}"#;

fn entity_order(members: &str, hook: &str, plugin: Option<&str>) -> Value {
    entity_probe_selection(
        r#"after(Bomb.TYPE, MobCategory.MISC, "bomb");"#,
        if hook.is_empty() { "" } else { "width.json" },
        members,
        hook,
        plugin,
        None,
        &["fx.Probe", "fx.Probe$Second"],
    )
}

fn assert_factories_counted(r: &Value) {
    assert_eq!(r["registrations"], json!([]), "{r}");
    assert_eq!(r["bridge_poisoned"], Value::Null, "{r}");
    let of = "net/minecraft/world/entity/EntityType$Builder#of(";
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 2, "{r}");
    for (failure, entry) in failed.iter().zip(["fx.Probe:", "fx.Probe$Second:"]) {
        let message = failure.as_str().unwrap();
        assert!(message.contains(entry) && message.contains(of), "{r}");
    }
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0].as_str().unwrap().starts_with(of) && row[1] == 2),
        "{r}"
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_category_capacity_preserves_both_initializers() {
    for hook in [String::new(), CAPACITY_HOOK.replace("EXTRA", "")] {
        let r = entity_order(ENTITY_ORDER, &hook, None);
        assert_probe_ran(&r, &[]);
        if !hook.is_empty() {
            assert_eq!(
                r["mixin"]["filtered_game_mixins"]["entityprobe"]["fx.mixin.Width"],
                json!(["net.minecraft.world.entity.MobCategory"]),
                "{r}"
            );
        }
        assert_eq!(
            r["registrations"],
            json!([
                {"registry":"minecraft:entity_type","id":"entityprobe:bomb","type":null,"typed":false},
                {"registry":"minecraft:item","id":"entityprobe:bomb","type":"item","typed":true},
                {"registry":"minecraft:entity_type","id":"entityprobe:alligator","type":null,"typed":false},
                {"registry":"minecraft:item","id":"entityprobe:alligator","type":"item","typed":true}
            ]),
            "{r}"
        );
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn entity_probe_category_capacity_requires_unchanged_initialization() {
    for extra in [
        r#"@Inject(method="<init>", at=@At("RETURN")) private void init(CallbackInfo ci) {}"#,
        r#"@Inject(method="<clinit>", at=@At("TAIL")) private static void init(CallbackInfo ci) {}"#,
        // No field effects. The Mixin constructor can still throw.
        "public Width() { throw null; }",
        r#"@Inject(method="$values", at=@At("HEAD")) private static void v(CallbackInfoReturnable<?> ci) {}"#,
    ] {
        let r = entity_order(ENTITY_ORDER, &CAPACITY_HOOK.replace("EXTRA", extra), None);
        assert_factories_counted(&r);
    }
    // The codec helper can gain an initializer independently of the enum.
    assert_factories_counted(&entity_probe_selection(
        r#"after(Bomb.TYPE, MobCategory.MISC, "bomb");"#,
        "width.json",
        ENTITY_ORDER,
        &CAPACITY_HOOK.replace("EXTRA", ""),
        None,
        Some("net/minecraft/util/StringRepresentable$EnumCodec"),
        &["fx.Probe", "fx.Probe$Second"],
    ));
    let members = ENTITY_ORDER.replace(
        "int getInitialSpawnCap();",
        "Object INIT = new Object(); default int getInitialSpawnCap() { return 0; }",
    );
    assert_factories_counted(&entity_order(
        &members,
        &CAPACITY_HOOK.replace("EXTRA", ""),
        None,
    ));
}

#[test]
#[ignore = "requires pinned Fabric runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_category_capacity_cold_helpers() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    // A default-bearing interface can read MISC during fromEnum or later
    // while the builder initializes Vec3. Distinguish no read (-2) from
    // both the original capacity (-1) and the edited capacity (0).
    let probe = write(
        &root.join("fx/Probe.java"),
        r#"package fx;
import net.minecraft.world.entity.*;
public class Probe {
    public interface Capacity { int getInitialSpawnCap(); }
    public interface Extra {
        int INIT = (Probe.cap = MobCategory.MISC.getMaxInstancesPerChunk());
        default boolean extra() { return true; }
    }
    static int cap = -2;
    static void check(Object builder) {
        if (builder == null || cap != -2) throw new AssertionError(cap);
    }
    public static void of() { check(EntityType.Builder.of(null, MobCategory.MISC)); }
    public static void nothing() { check(EntityType.Builder.createNothing(MobCategory.CREATURE)); }
}"#,
    );
    let width = write(
        &root.join("fx/mixin/Width.java"),
        &format!(
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
{}
@Mixin(net.minecraft.core.UUIDUtil.class)
class Uuid implements fx.Probe.Extra {{}}"#,
            CAPACITY_HOOK.replace("EXTRA", "")
        ),
    );
    javac(&inputs.cp, &[probe, width], &classes);

    #[derive(Debug)]
    enum HelperEdit {
        Clean,
        Mixin,
        Inject(&'static str),
    }
    let factory_edits = [
        HelperEdit::Clean,
        HelperEdit::Inject("net/minecraft/world/phys/Vec3$1"),
        HelperEdit::Inject("net/minecraft/network/codec/StreamCodec$1"),
    ];
    let capacity_edits = [
        HelperEdit::Mixin,
        HelperEdit::Inject("net/minecraft/util/StringRepresentable$EnumCodec"),
        HelperEdit::Inject("net/minecraft/nbt/NbtOps"),
        HelperEdit::Inject("net/minecraft/core/UUIDUtil"),
        HelperEdit::Inject("net/minecraft/network/codec/StreamCodec"),
        HelperEdit::Inject("net/minecraft/network/codec/StreamEncoder"),
        HelperEdit::Inject("net/minecraft/network/codec/StreamDecoder"),
        HelperEdit::Inject("net/minecraft/core/UUIDUtil$1"),
        HelperEdit::Inject("net/minecraft/util/ExtraCodecs$2"),
    ];
    let plain = factory_edits.iter().map(|edit| (false, edit));
    let hooked = factory_edits
        .iter()
        .chain(&capacity_edits)
        .map(|edit| (true, edit));
    for (hook, edit) in plain.chain(hooked) {
        let mut meta = json!({
            "schemaVersion": 1, "id": "entityprobe", "version": "1",
            "entrypoints": {"preLaunch": ["fx.Probe::of", "fx.Probe::nothing"]}
        });
        let mut config = json!({
            "required": true, "package": "fx.mixin", "compatibilityLevel": "JAVA_21",
            "mixins": ["Width"]
        });
        let mut files = Vec::new();
        if let HelperEdit::Inject(owner) = edit {
            meta["accessWidener"] = json!("probe.classtweaker");
            files.push((
                "probe.classtweaker".into(),
                format!("classTweaker v2 official\ninject-interface {owner} fx/Probe$Extra\n")
                    .into_bytes(),
            ));
        } else if matches!(edit, HelperEdit::Mixin) {
            config["mixins"] = json!(["Width", "Uuid"]);
        }
        for entry in walk(&classes) {
            let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
            files.push((name.into(), fs::read(&entry).unwrap()));
        }
        if hook {
            meta["mixins"] = json!(["width.json"]);
            files.push(("width.json".into(), config.to_string().into_bytes()));
        }
        files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
        let jar = root.join("probe.jar");
        fs::write(&jar, zip(files)).unwrap();
        let r = run_entity_probe(&inputs, root, &jar, "preLaunch,main", None);
        let selected = &r["mixin"]["filtered_game_mixins"]["entityprobe"];
        if hook {
            assert_eq!(
                selected["fx.mixin.Width"],
                json!(["net.minecraft.world.entity.MobCategory"]),
                "{r}"
            );
        } else {
            assert!(selected["fx.mixin.Width"].is_null(), "{r}");
        }
        assert_eq!(r["entrypoint_results"].as_array().unwrap().len(), 2, "{r}");
        if matches!(edit, HelperEdit::Clean) {
            assert_eq!(r["verdict"], "ran-clean", "{r}");
            assert_eq!(r["unknown_host_call_count"], 0, "{r}");
            continue;
        }
        if matches!(edit, HelperEdit::Mixin) {
            assert_eq!(
                selected["fx.mixin.Uuid"],
                json!(["net.minecraft.core.UUIDUtil"]),
                "{r}"
            );
        }
        assert_eq!(r["unknown_host_call_count"], 2, "hook={hook} {edit:?}: {r}");
        assert_eq!(r["failed"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(r["bridge_poisoned"], Value::Null, "{r}");
        assert_eq!(r["registrations"], json!([]), "{r}");
        for (i, method) in ["of", "createNothing"].iter().enumerate() {
            let site = format!("net/minecraft/world/entity/EntityType$Builder#{method}(");
            let failure = r["failed"][i].as_str().unwrap();
            assert!(
                failure.starts_with("preLaunch fx.Probe:") && failure.contains(&site),
                "{r}"
            );
            assert!(
                r["unknown_host_calls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row[0].as_str().unwrap().starts_with(&site) && row[1] == 1),
                "{r}"
            );
        }
    }
}

/// What Carpet, ServerCore and Friends & Foes put on `MobCategory` in the Fabric 198 pack, with
/// other names.
const CATEGORY_TRIO: &str = r#"
@Mixin(MobCategory.class)
class Carpet implements fx.Probe.InitialCap {
    @Shadow @Final private int max;
    @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
    private void cap(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(max + 1); }
    public int initialCap() { return max; }
}
@Mixin(value=MobCategory.class, priority=900)
class Core implements fx.Probe.Capacity {
    @Shadow @Final @Mutable private int max;
    @Shadow @Final @Mutable private int despawnDistance;
    @Unique private int original;
    @Unique private int current;
    @Unique private int interval;
    @Inject(method="<init>", at=@At("RETURN"))
    private void created(String constant, int ordinal, String name, String shortName, int cap,
            boolean friendly, boolean persistent, int distance, CallbackInfo ci) {
        this.original = cap;
        this.current = cap;
        this.interval = persistent ? 400 : 1;
    }
    @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
    private void cap(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(current); }
    public int original() { return original; }
}
@Mixin(MobCategory.class)
enum Friends {
    GLARES("glares", "GL", 15, true, false, 128),
    RASCALS("rascals", "RA", 15, true, false, 128);
    @Shadow Friends(String name, String shortName, int cap, boolean friendly,
            boolean persistent, int distance) {}
}"#;

/// Call both factories, then cast a category to `Core`'s interface, each in its own `preLaunch`
/// entrypoint. `extra` is one more Mixin, named `Extra`.
fn category_trio(source: &str, extra: &str, loader: &str, plugin: Option<&str>) -> Value {
    category_probe(source, extra, loader, plugin, &["of", "nothing", "cast"])
}

/// [`category_trio`] with these methods of the probe as its `preLaunch` entrypoints. The report
/// gets the lines stderr has about the enum's constants, as `category_lines`.
fn category_probe(
    source: &str,
    extra: &str,
    loader: &str,
    plugin: Option<&str>,
    methods: &[&str],
) -> Value {
    category_probe_with(source, extra, loader, plugin, methods, None)
}

/// [`category_probe`] with one more jar nested in the probe's.
fn category_probe_with(
    source: &str,
    extra: &str,
    loader: &str,
    plugin: Option<&str>,
    methods: &[&str],
    nested: Option<Vec<u8>>,
) -> Value {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let mut sources = vec![
        write(
            &root.join("fx/Probe.java"),
            r#"package fx;
import net.minecraft.world.entity.*;
public class Probe {
    public interface InitialCap { int initialCap(); }
    public interface Capacity { int original(); }
    static void check(Object builder) { if (builder == null) throw new AssertionError(); }
    public static void of() {
        check(EntityType.Builder.of(null, MobCategory.MISC));
        check(EntityType.Builder.of(null, MobCategory.CREATURE));
    }
    public static void nothing() { check(EntityType.Builder.createNothing(MobCategory.MISC)); }
    public static void cast() { ((Capacity) (Object) MobCategory.MONSTER).original(); }
    static void same(Object expected, Object actual) {
        if (!expected.equals(actual)) throw new AssertionError(expected + " is not " + actual);
    }
    public static void added() {
        var all = MobCategory.values();
        same("[MONSTER, CREATURE, AMBIENT, AXOLOTLS, UNDERGROUND_WATER_CREATURE, WATER_CREATURE, "
                + "WATER_AMBIENT, MISC, GLARES, RASCALS]", java.util.Arrays.toString(all));
        for (int i = 0; i < all.length; i++) {
            same(i, all[i].ordinal());
            if (MobCategory.valueOf(all[i].name()) != all[i]
                    || MobCategory.class.getEnumConstants()[i] != all[i]) throw new AssertionError(all[i]);
        }
        same(10, java.util.EnumSet.allOf(MobCategory.class).size());
        var glares = MobCategory.valueOf("GLARES");
        same("glares", glares.getName());
        same("glares", glares.getSerializedName());
        same("GL", glares.getDebugAbbreviation());
        same("RA", MobCategory.valueOf("RASCALS").getDebugAbbreviation());
        same(true, glares.isFriendly());
        same(false, glares.isPersistent());
        same(32, glares.getNoDespawnDistance());
        check(EntityType.Builder.of(null, glares));
        check(EntityType.Builder.createNothing(MobCategory.valueOf("RASCALS")));
        missing("MORE");
    }
    static void missing(String name) {
        try {
            MobCategory.valueOf(name);
        } catch (IllegalArgumentException expected) {
            same("No enum constant net.minecraft.world.entity.MobCategory." + name, expected.getMessage());
            return;
        }
        throw new AssertionError(name);
    }
    public static void capacity() { MobCategory.valueOf("GLARES").getMaxInstancesPerChunk(); }
    public static void vanilla() { same(8, MobCategory.values().length); missing("GLARES"); }
}"#,
        ),
        write(
            &root.join("fx/mixin/Mixins.java"),
            &format!(
                r#"package fx.mixin;
import net.minecraft.world.entity.MobCategory;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
{source}
{extra}"#
            ),
        ),
    ];
    let mut config = json!({
        "required": true, "package": "fx.mixin", "compatibilityLevel": "JAVA_21",
        "mixins": ["Carpet", "Core", "Friends"]
    });
    if !extra.is_empty() {
        config["mixins"]
            .as_array_mut()
            .unwrap()
            .push(json!("Extra"));
    }
    if let Some(plugin) = plugin {
        sources.push(write(&root.join("fx/Decision.java"), plugin));
        config["plugin"] = json!("fx.Decision");
    }
    javac(&inputs.cp, &sources, &classes);
    let mut meta = json!({
        "schemaVersion": 1, "id": "entityprobe", "version": "1",
        "depends": {"fabricloader": loader}, "mixins": ["category.json"],
        "entrypoints": {
            "preLaunch": methods.iter().map(|m| format!("fx.Probe::{m}")).collect::<Vec<_>>()
        }
    });
    if nested.is_some() {
        meta["jars"] = json!([{"file": "META-INF/jars/nested.jar"}]);
    }
    let mut files = vec![
        ("fabric.mod.json".into(), meta.to_string().into_bytes()),
        ("category.json".into(), config.to_string().into_bytes()),
    ];
    if let Some(jar) = nested {
        files.push(("META-INF/jars/nested.jar".into(), jar));
    }
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    let jar = root.join("probe.jar");
    fs::write(&jar, zip(files)).unwrap();
    let (mut r, stderr) = run_entity_probe_output(&inputs, root, &jar, "preLaunch,main", None, &[]);
    r["category_lines"] = stderr
        .lines()
        .filter(|line| line.starts_with("decaf: MobCategory"))
        .collect();
    if plugin.is_none() {
        for mixin in ["Carpet", "Core", "Friends"] {
            assert_eq!(
                r["mixin"]["filtered_game_mixins"]["entityprobe"][format!("fx.mixin.{mixin}")],
                json!(["net.minecraft.world.entity.MobCategory"]),
                "{r}"
            );
        }
    }
    assert_eq!(
        r["entrypoint_results"].as_array().unwrap().len(),
        methods.len(),
        "{r}"
    );
    assert_eq!(r["bridge_poisoned"], Value::Null, "{r}");
    r
}

/// How often the report counts either factory.
fn category_factory_counts(r: &Value) -> Vec<u64> {
    ["of(", "createNothing("]
        .iter()
        .map(|method| {
            let site = format!("net/minecraft/world/entity/EntityType$Builder#{method}");
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row[0].as_str().unwrap().starts_with(&site))
                .map(|row| row[1].as_u64().unwrap())
                .sum()
        })
        .collect()
}

#[test]
#[ignore = "requires pinned Fabric runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_category_trio_leaves_the_factories_alone() {
    let r = category_trio(CATEGORY_TRIO, "", ">=0.19.0", None);
    assert_eq!(category_factory_counts(&r), [0, 0], "{r}");
    // Only the factories are proven. The pack's next stop is this cast, in ServerCore's
    // IMobCategory, and it still refuses.
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{r}");
    let message = failed[0].as_str().unwrap();
    for part in [
        "unwoven game interface: mod=entityprobe mixin=fx.mixin.Core",
        "target=net.minecraft.world.entity.MobCategory",
        "observation=fx/Probe$Capacity",
    ] {
        assert!(message.contains(part), "{part}: {r}");
    }
}

/// Friends & Foes reads its categories with `valueOf`, which only the woven enum answers.
#[test]
#[ignore = "requires pinned Fabric runtime and release shims"]
fn entity_probe_category_extension_adds_the_mixins_constants() {
    const MOB_CATEGORY_GET_NAME: &str =
        "net/minecraft/world/entity/MobCategory#getName()Ljava/lang/String;";
    let r = category_probe(CATEGORY_TRIO, "", ">=0.19.0", None, &["added"]);
    // `MobCategory.valueOf("GLARES")` / `"RASCALS"` still resolve on the woven enum, and
    // `MobCategory#getName()` is now counted under the strict B3 gate (`MobCategory.<clinit>`
    // is unknown). Assert that exact single refusal and nothing else.
    assert_eq!(
        r["failed"],
        json!([format!(
            "preLaunch fx.Probe: encoding an answer: unknown value from counted host call {MOB_CATEGORY_GET_NAME} was used"
        )]),
        "{r}"
    );
    assert_eq!(
        r["category_lines"],
        json!(["decaf: MobCategory has added constants: GLARES RASCALS"]),
        "{r}"
    );
    assert_eq!(r["unknown_host_call_count"], 1, "{r}");
    assert_eq!(
        r["unknown_host_calls"],
        json!([[MOB_CATEGORY_GET_NAME, 1]]),
        "{r}"
    );
    // Two of the Mixins hook the capacity, so an added constant's stays counted.
    let r = category_probe(CATEGORY_TRIO, "", ">=0.19.0", None, &["capacity"]);
    let capacity = "net/minecraft/world/entity/MobCategory#getMaxInstancesPerChunk()I";
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row[0] == capacity),
        "{r}"
    );
}

/// With MixinSquared and no adjuster, nothing has loaded its adjuster registrar when the launch
/// opens. The audit of its live extensions must not be the first to, with the bridge state borrowed.
#[test]
#[ignore = "requires DECAF_FACTORY_HELPER_JARS, pinned Fabric runtime and release shims"]
fn entity_probe_category_extension_with_unloaded_extension_registrars() {
    const MOB_CATEGORY_GET_NAME: &str =
        "net/minecraft/world/entity/MobCategory#getName()Ljava/lang/String;";
    let jars = PathBuf::from(std::env::var_os("DECAF_FACTORY_HELPER_JARS").unwrap());
    let pack = jars.join("c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar");
    let mut archive = ZipArchive::new(fs::File::open(pack).unwrap()).unwrap();
    let mut squared = Vec::new();
    let mut entry = archive
        .by_name("META-INF/jars/mixinsquared-fabric-0.3.7-beta.1.jar")
        .unwrap();
    entry.read_to_end(&mut squared).unwrap();
    let r = category_probe_with(
        CATEGORY_TRIO,
        "",
        ">=0.19.0",
        None,
        &["added"],
        Some(squared),
    );
    assert_eq!(r["reentrant_bridge_refusals"], 0, "{r}");
    assert_eq!(
        r["category_lines"],
        json!(["decaf: MobCategory has added constants: GLARES RASCALS"]),
        "{r}"
    );
    assert_eq!(
        r["failed"],
        json!([format!(
            "preLaunch fx.Probe: encoding an answer: unknown value from counted host call {MOB_CATEGORY_GET_NAME} was used"
        )]),
        "{r}"
    );
}

/// Without the whole proof the enum keeps its eight constants. Mixin itself leaves out the enum
/// Mixin its plugin refuses, and there the answer is Java's.
#[test]
#[ignore = "requires pinned Fabric runtime and release shims"]
fn entity_probe_category_extension_needs_the_proof() {
    let refuses = ENTITY_DECISION.replace("OBSERVE", "");
    let applies = ENTITY_DECISION.replace("OBSERVE return false;", "return true;");
    let calls = CATEGORY_TRIO.replace("this.current = cap;", "this.current = name.length();");
    assert_ne!(calls, CATEGORY_TRIO);
    for (what, source, loader, plugin) in [
        (
            "plugin leaves it out",
            CATEGORY_TRIO,
            ">=0.19.0",
            Some(refuses.as_str()),
        ),
        (
            "unknown plugin",
            CATEGORY_TRIO,
            ">=0.19.0",
            Some(applies.as_str()),
        ),
        ("compat 17000", CATEGORY_TRIO, ">=0.18.4", None),
        (
            "constructor hook that calls",
            calls.as_str(),
            ">=0.19.0",
            None,
        ),
    ] {
        let r = category_probe(source, "", loader, plugin, &["vanilla"]);
        assert_eq!(r["failed"], json!([]), "{what}: {r}");
        let lines = r["category_lines"].as_array().unwrap();
        // The refusing plugin may leave the enum without a Mixin, and then nothing is said.
        assert!(
            lines.len() == 1 || what == "plugin leaves it out" && lines.is_empty(),
            "{what}: {r}"
        );
        for line in lines {
            let line = line.as_str().unwrap();
            assert!(
                line.starts_with("decaf: MobCategory keeps its own constants: "),
                "{what}: {line}"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric runtime and release shims"]
fn entity_probe_category_trio_refuses_any_other_edit() {
    let changed = |from: &str, to: &str| {
        assert_eq!(CATEGORY_TRIO.matches(from).count(), 1, "{from}");
        CATEGORY_TRIO.replace(from, to)
    };
    let applies = ENTITY_DECISION.replace("OBSERVE return false;", "return true;");
    let trio = CATEGORY_TRIO.to_owned();
    for (what, source, extra, loader, plugin) in [
        // Mixin throws on an enum Mixin below fabric-compat 17001, and MobCategory never loads.
        ("compat 17000", trio.clone(), "", ">=0.18.4", None),
        (
            "unknown plugin",
            trio.clone(),
            "",
            ">=0.19.0",
            Some(applies.as_str()),
        ),
        (
            "constructor hook that calls",
            changed("this.current = cap;", "this.current = name.length();"),
            "",
            ">=0.19.0",
            None,
        ),
        (
            "constant with a vanilla name",
            changed("GLARES(", "MISC("),
            "",
            ">=0.19.0",
            None,
        ),
        (
            "constructor hook in another class",
            trio.clone(),
            r#"@Mixin(MobCategory.class) class Extra {
                @Inject(method="<init>", at=@At("RETURN")) private void any(CallbackInfo ci) {}
            }"#,
            ">=0.19.0",
            None,
        ),
        (
            "second enum Mixin",
            trio.clone(),
            r#"@Mixin(MobCategory.class) enum Extra {
                MORE("more", "MO", 1, true, false, 128);
                @Shadow Extra(String name, String shortName, int cap, boolean friendly,
                        boolean persistent, int distance) {}
            }"#,
            ">=0.19.0",
            None,
        ),
        (
            "shared field name",
            trio.clone(),
            r#"@Mixin(MobCategory.class) class Extra {
                @Unique private int original;
                @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"))
                private void cap(CallbackInfoReturnable<Integer> ci) {}
            }"#,
            ">=0.19.0",
            None,
        ),
    ] {
        let r = category_trio(&source, extra, loader, plugin);
        // `of` stops its entrypoint at the first call.
        assert_eq!(category_factory_counts(&r), [1, 1], "{what}: {r}");
        assert_eq!(r["failed"].as_array().unwrap().len(), 3, "{what}: {r}");
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn entity_probe_factory_independent_companions_and_uncertain_votes() {
    let counted = ENTITY_DECISION.replace("OBSERVE", "Math.random();");
    for hook in [
        CAPACITY_HOOK.replace("EXTRA", ""),
        r#"@Mixin(net.minecraft.util.Util.class)
public class Width {
    @Inject(method="makeExecutor", at=@At("HEAD"))
    private static void hook(CallbackInfoReturnable<?> ci) {}
}"#
        .into(),
    ] {
        let r = entity_order(ENTITY_ORDER, &hook, Some(&counted));
        assert_eq!(
            r["mixin"]["plugin_decisions"]["mixins"]["fx.mixin.Width"],
            json!(["fx.Decision", false, []]),
            "{r}"
        );
        assert_factories_counted(&r);
    }
    let vector = r#"@Mixin(net.minecraft.world.phys.Vec3.class)
public class Width {
    @Shadow @Final @Mutable public double x;
    public void move(double value) { x = value; }
}"#;
    assert_factories_counted(&entity_order(ENTITY_ORDER, vector, None));
}

/// The files of the Fabric 198 pack that the proofs of `helper_mixins` read, by jar.
const PACK_HELPERS: &[(&str, &[&str])] = &[
    (
        "cicada-lib-0.15.3+26.3.jar",
        &[
            "nl/enjarai/cicada/mixin/Vec3dMixin.class",
            "nl/enjarai/cicada/util/duck/ConvertibleVec3d.class",
        ],
    ),
    (
        "DistantHorizons-3.4.0-26.3-fabric-neoforge.jar",
        &[
            "com/seibel/distanthorizons/fabric/mixins/server/MixinTracingExecutor.class",
            "com/seibel/distanthorizons/fabric/mixins/server/MixinUtilBackgroundThread.class",
            "DistantHorizons.fabric.mixins-refmap.json",
        ],
    ),
    (
        "modernfix-5.27.21-build.1.jar",
        &[
            "org/embeddedt/modernfix/common/mixin/feature/cause_lag_by_disabling_threads/UtilMixin.class",
            "org/embeddedt/modernfix/common/mixin/perf/thread_priorities/UtilMixin.class",
            "org/embeddedt/modernfix/util/SingleThreadedWorkerService.class",
            "org/embeddedt/modernfix/platform/ModernFixPlatformHooks.class",
            "org/embeddedt/modernfix/platform/PlatformHookLoader.class",
            "org/embeddedt/modernfix/platform/fabric/ModernFixPlatformHooksImpl.class",
        ],
    ),
    (
        "lithium-fabric-0.26.5+mc26.3.jar",
        &[
            "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin.class",
            "net/caffeinemc/mods/lithium/common/util/math/CompactSineLUT.class",
        ],
    ),
    (
        "mcwifipnp-2.1.4-26.3-fabric.jar",
        &["io/github/satxm/mcwifipnp/mixin/MixinUUIDUtil.class"],
    ),
];

/// Call both factories, the members that take floats and a `build` that throws for its null key,
/// then two members no proof covers, in a mod that carries [`PACK_HELPERS`] byte for byte. Its hook
/// on `MobCategory` makes the proof for that enum depend on `UUIDUtil`. `change` edits its jar first.
fn pack_helpers(change: impl Fn(&mut BTreeMap<String, Vec<u8>>)) -> Value {
    let inputs = inputs();
    let jars = PathBuf::from(std::env::var_os("DECAF_FACTORY_HELPER_JARS").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let sources = [
        write(
            &root.join("fx/Probe.java"),
            r#"package fx;
import net.minecraft.world.entity.*;
public class Probe {
    static void check(Object builder) { if (builder == null) throw new AssertionError(); }
    public static void of() { check(EntityType.Builder.of(null, MobCategory.MISC)); }
    public static void nothing() { check(EntityType.Builder.createNothing(MobCategory.MISC)); }
    public static void floats() {
        var builder = EntityType.Builder.of(null, MobCategory.MISC);
        if (builder.sized(1, 1) != builder || builder.ridingOffset(0.5F) != builder
                || builder.nameTagOffset(1) != builder
                || builder.passengerAttachments(0.5F, 1) != builder) throw new AssertionError();
        if (EntityDimensions.scalable(1, 2).fixed() || !EntityDimensions.fixed(1, 2).fixed()
                || EntityDimensions.scalable(1, 2).height() != 2) throw new AssertionError();
    }
    public static void point() {
        EntityType.Builder.of(null, MobCategory.MISC).vehicleAttachment(null);
    }
    public static void build() {
        var builder = EntityType.Builder.of(null, MobCategory.MISC);
        try { builder.build(null); } catch (NullPointerException expected) { return; }
        throw new AssertionError();
    }
    public static void scale() { EntityDimensions.scalable(1, 2).scale(2); }
}"#,
        ),
        write(
            &root.join("fx/mixin/Extra.java"),
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.util.Util") class Extra {}
@Mixin(targets = "net.minecraft.util.Util$1") class Ticker {}
@Mixin(targets = "net.minecraft.core.UUIDUtil") class Uuid {}
@Mixin(targets = "net.minecraft.core.UUIDUtil$1") class UuidStream {}
@Mixin(net.minecraft.world.entity.MobCategory.class) class Capacity {
    @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
    private void cap(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(1); }
}"#,
        ),
    ];
    javac(&inputs.cp, &sources, &classes);
    let mut files = BTreeMap::new();
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.insert(name.to_owned(), fs::read(&entry).unwrap());
    }
    for (jar, names) in PACK_HELPERS {
        let mut archive = ZipArchive::new(fs::File::open(jars.join(jar)).unwrap()).unwrap();
        for name in *names {
            let mut bytes = Vec::new();
            let mut entry = archive.by_name(name).unwrap();
            entry.read_to_end(&mut bytes).unwrap();
            files.insert((*name).to_owned(), bytes);
        }
    }
    let mut configs = Vec::new();
    for (name, package, mixins, refmap) in [
        (
            "cicada.json",
            "nl.enjarai.cicada.mixin",
            &["Vec3dMixin"][..],
            None,
        ),
        (
            "dh.json",
            "com.seibel.distanthorizons.fabric.mixins",
            &[
                "server.MixinTracingExecutor",
                "server.MixinUtilBackgroundThread",
            ],
            Some("DistantHorizons.fabric.mixins-refmap.json"),
        ),
        (
            "modernfix.json",
            "org.embeddedt.modernfix.common.mixin",
            &[
                "feature.cause_lag_by_disabling_threads.UtilMixin",
                "perf.thread_priorities.UtilMixin",
            ],
            None,
        ),
        (
            "lithium.json",
            "net.caffeinemc.mods.lithium.mixin",
            &["math.sine_lut.MthMixin"],
            None,
        ),
        (
            "mcwifipnp.json",
            "io.github.satxm.mcwifipnp.mixin",
            &["MixinUUIDUtil"],
            None,
        ),
        ("category.json", "fx.mixin", &["Capacity"], None),
        ("extra.json", "fx.mixin", &[], None),
    ] {
        let mut config = json!({
            "required": true, "package": package, "compatibilityLevel": "JAVA_25",
            "mixins": mixins
        });
        if let Some(refmap) = refmap {
            config["refmap"] = json!(refmap);
        }
        files.insert(name.to_owned(), config.to_string().into_bytes());
        configs.push(name);
    }
    let meta = json!({
        "schemaVersion": 1, "id": "entityprobe", "version": "1", "mixins": configs,
        "accessWidener": "probe.accesswidener",
        "entrypoints": {"preLaunch": [
            "fx.Probe::of", "fx.Probe::nothing", "fx.Probe::floats",
            "fx.Probe::point", "fx.Probe::build", "fx.Probe::scale"
        ]}
    });
    files.insert("fabric.mod.json".into(), meta.to_string().into_bytes());
    files.insert(
        "probe.accesswidener".into(),
        b"accessWidener v1 official\naccessible field net/minecraft/util/Mth SIN [F\n".to_vec(),
    );
    change(&mut files);
    let jar = root.join("probe.jar");
    fs::write(&jar, zip(files.into_iter().collect())).unwrap();
    let r = run_entity_probe(&inputs, root, &jar, "preLaunch,main", None);
    assert_eq!(r["entrypoint_results"].as_array().unwrap().len(), 6, "{r}");
    assert_eq!(r["bridge_poisoned"], Value::Null, "{r}");
    r
}

#[test]
#[ignore = "requires DECAF_FACTORY_HELPER_JARS, pinned Fabric runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_pack_helpers_leave_the_factories_and_float_calls_alone() {
    let r = pack_helpers(|_| {});
    let selected = &r["mixin"]["filtered_game_mixins"]["entityprobe"];
    for (mixin, target) in [
        (
            "nl.enjarai.cicada.mixin.Vec3dMixin",
            "net.minecraft.world.phys.Vec3",
        ),
        (
            "org.embeddedt.modernfix.common.mixin.perf.thread_priorities.UtilMixin",
            "net.minecraft.util.Util",
        ),
        (
            "com.seibel.distanthorizons.fabric.mixins.server.MixinTracingExecutor",
            "net.minecraft.TracingExecutor",
        ),
        (
            "net.caffeinemc.mods.lithium.mixin.math.sine_lut.MthMixin",
            "net.minecraft.util.Mth",
        ),
        (
            "io.github.satxm.mcwifipnp.mixin.MixinUUIDUtil",
            "net.minecraft.core.UUIDUtil",
        ),
        (
            "fx.mixin.Capacity",
            "net.minecraft.world.entity.MobCategory",
        ),
    ] {
        assert_eq!(selected[mixin], json!([target]), "{r}");
    }
    assert_eq!(category_factory_counts(&r), [0, 0], "{r}");
    let failed = r["failed"].as_array().unwrap();
    let stops = [
        "EntityType$Builder#vehicleAttachment(",
        "EntityDimensions#scale(",
    ];
    assert_eq!(failed.len(), stops.len(), "{r}");
    for (message, stop) in failed.iter().zip(stops) {
        assert!(message.as_str().unwrap().contains(stop), "{stop}: {r}");
    }
    // The helper proof covers the factories and their float setters. Lithium's
    // separate table initializer is still skipped at loader open and must count.
    assert_eq!(
        r["fabric_boot"]["after_open"]["cause"]["member"],
        "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin#onClassInit(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V",
        "{r}"
    );
    assert_eq!(r["unknown_host_call_count"], stops.len() + 1, "{r}");
    assert_eq!(
        r["unknown_host_calls"],
        json!([
            ["net/minecraft/util/Mth#<clinit>", 1],
            [
                "net/minecraft/world/entity/EntityDimensions#scale(F)Lnet/minecraft/world/entity/EntityDimensions;",
                1
            ],
            [
                "net/minecraft/world/entity/EntityType$Builder#vehicleAttachment(Lnet/minecraft/world/phys/Vec3;)Lnet/minecraft/world/entity/EntityType$Builder;",
                1
            ]
        ]),
        "{r}"
    );
}

#[test]
#[ignore = "requires DECAF_FACTORY_HELPER_JARS, pinned Fabric runtime and release shims"]
fn entity_probe_pack_helpers_refuse_any_other_file() {
    type Files = BTreeMap<String, Vec<u8>>;
    fn list(files: &mut Files, mixin: &str) {
        let config = files.get_mut("extra.json").unwrap();
        let mut json: Value = serde_json::from_slice(config).unwrap();
        json["mixins"] = json!([mixin]);
        *config = json.to_string().into_bytes();
    }
    // Only the SourceFile text of a class differs.
    fn touch(files: &mut Files, class: &str) {
        let bytes = files.get_mut(class).unwrap();
        let at = bytes.windows(5).position(|w| w == b".java").unwrap();
        bytes[at + 1] = b'J';
    }
    type Edit = fn(&mut Files);
    let cases: [(&str, Edit); 10] = [
        // `CompactSineLUT.<clinit>` throws without it, and then so does `Util.<clinit>`.
        ("no widened field", |files| {
            files.insert(
                "probe.accesswidener".into(),
                b"accessWidener v1 official\n".to_vec(),
            );
        }),
        ("another refmap", |files| {
            files
                .get_mut("DistantHorizons.fabric.mixins-refmap.json")
                .unwrap()
                .push(b'\n');
        }),
        ("another Mixin on Util", |files| list(files, "Extra")),
        ("a Mixin on a class Util initializes", |files| {
            list(files, "Ticker")
        }),
        ("another Vec3 Mixin file", |files| {
            touch(files, "nl/enjarai/cicada/mixin/Vec3dMixin.class")
        }),
        ("another interface file", |files| {
            touch(files, "nl/enjarai/cicada/util/duck/ConvertibleVec3d.class")
        }),
        ("another executor file", |files| {
            touch(
                files,
                "org/embeddedt/modernfix/util/SingleThreadedWorkerService.class",
            )
        }),
        ("another Mixin on UUIDUtil", |files| list(files, "Uuid")),
        ("a Mixin on a class UUIDUtil initializes", |files| {
            list(files, "UuidStream")
        }),
        ("another UUIDUtil Mixin file", |files| {
            touch(files, "io/github/satxm/mcwifipnp/mixin/MixinUUIDUtil.class")
        }),
    ];
    for (what, change) in cases {
        let r = pack_helpers(change);
        // Three more entrypoints stop at their own `of`.
        assert_eq!(category_factory_counts(&r), [4, 1], "{what}: {r}");
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_category_capacity_live_selection() {
    let hook = CAPACITY_HOOK.replace("EXTRA", "");
    let changing = ENTITY_DECISION
        .replace("OBSERVE return false;", "return true;")
        .replace("IMixinInfo d) {}", "IMixinInfo d) { b.methods.clear(); }");
    assert_factories_counted(&entity_order(ENTITY_ORDER, &hook, Some(&changing)));
    let r = entity_probe_with(
        r#"
        var a = register(EntityType.Builder.createNothing(MobCategory.MONSTER), "before");
        if (a.canSpawnFarFromPlayer()) throw new AssertionError();
        Mixins.addConfiguration("start.json");
        register(EntityType.Builder.of(null, MobCategory.CREATURE), "after");
        "#,
        "width.json",
        ENTITY_ORDER,
        &hook,
    );
    assert_eq!(r["registrations"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["registrations"][0]["id"], "entityprobe:before", "{r}");
    assert!(
        r["failed"][0]
            .as_str()
            .unwrap()
            .contains("EntityType$Builder#of("),
        "{r}"
    );
}

/// `--fabric-epoch-ladder` names the check that refused each factory and every other companion a
/// Mixin reaches, in check order. The launch is otherwise the one without the flag.
#[test]
#[ignore = "requires pinned Fabric runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_refusals_name_the_first_check() {
    const CATEGORY: &str = "net/minecraft/world/entity/MobCategory";
    const VEC3: &str = "net/minecraft/world/phys/Vec3";
    const UTIL: &str = "net/minecraft/util/Util";
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let probe = write(
        &root.join("fx/Probe.java"),
        r#"package fx;
import net.minecraft.world.entity.*;
public class Probe {
    public interface Capacity { int getInitialSpawnCap(); }
    public static void of() { EntityType.Builder.of(null, MobCategory.MISC); }
    public static void late() {
        org.spongepowered.asm.mixin.Mixins.addConfiguration("late.json");
        EntityType.Builder.createNothing(MobCategory.CREATURE);
    }
}"#,
    );
    let mixins = write(
        &root.join("fx/mixin/Width.java"),
        &format!(
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.*;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.*;
{}
@Mixin(net.minecraft.world.entity.MobCategory.class)
class Second {{
    @Unique private int seen;
    @Inject(method="<init>", at=@At("RETURN")) private void init(CallbackInfo ci) {{ seen = 1; }}
}}
@Mixin(net.minecraft.world.phys.Vec3.class)
class Vector {{ public double twice(double value) {{ return value * 2; }} }}
@Mixin(net.minecraft.util.Util.class)
class Pool {{
    @Inject(method="makeExecutor", at=@At("HEAD"))
    private static void hook(CallbackInfoReturnable<?> ci) {{}}
}}"#,
            CAPACITY_HOOK.replace("EXTRA", "")
        ),
    );
    javac(&inputs.cp, &[probe, mixins], &classes);
    let run = |entry: &str, mixins: &[&str], flags: &[&str]| {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for entry in walk(&classes) {
            let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
            files.push((name.into(), fs::read(&entry).unwrap()));
        }
        let meta = json!({
            "schemaVersion": 1, "id": "entityprobe", "version": "1",
            "entrypoints": {"main": [entry]}, "mixins": ["probe.json"]
        });
        files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
        for (name, package, listed) in [
            ("probe.json", "fx.mixin", mixins),
            ("late.json", "fx.late", &[]),
        ] {
            let config = json!({
                "required": true, "package": package, "compatibilityLevel": "JAVA_21",
                "mixins": listed
            });
            files.push((name.into(), config.to_string().into_bytes()));
        }
        let jar = root.join("probe.jar");
        fs::write(&jar, zip(files)).unwrap();
        run_entity_probe_flags(&inputs, root, &jar, "fabric", None, flags)
    };
    type Case<'a> = (
        &'a str,
        &'a [&'a str],
        Option<(&'a str, &'a str)>,
        &'a [(&'a str, usize)],
    );
    let cases: [Case; 6] = [
        ("fx.Probe::of", &["Width"], None, &[]),
        (
            "fx.Probe::of",
            &["Second"],
            Some(("capacity_edit_unproven", CATEGORY)),
            &[(CATEGORY, 1)],
        ),
        (
            "fx.Probe::of",
            &["Width", "Second", "Vector", "Pool"],
            Some(("capacity_edit_not_single", CATEGORY)),
            &[(CATEGORY, 2), (VEC3, 1), (UTIL, 1)],
        ),
        // A proven category lets the call reach the next owner.
        (
            "fx.Probe::of",
            &["Width", "Vector", "Pool"],
            Some(("mixin_targeted", VEC3)),
            &[(CATEGORY, 1), (VEC3, 1), (UTIL, 1)],
        ),
        (
            "fx.Probe::of",
            &["Pool"],
            Some(("mixin_targeted", UTIL)),
            &[(UTIL, 1)],
        ),
        ("fx.Probe::late", &["Width"], Some(("selection_", "")), &[]),
    ];
    for (entry, mixins, first, touched) in cases {
        let plain = run(entry, mixins, &[]);
        let r = run(entry, mixins, &["--fabric-epoch-ladder"]);
        assert!(plain.get("fabric_entity_factory_refusals").is_none());
        for field in [
            "verdict",
            "failed",
            "entrypoint_results",
            "registrations",
            "unknown_host_calls",
            "unknown_host_call_count",
            "bridge_poisoned",
        ] {
            assert_eq!(plain[field], r[field], "{mixins:?} {field}");
        }
        assert_eq!(
            plain["mixin"]["filtered_game_mixins"],
            r["mixin"]["filtered_game_mixins"]
        );
        let refusals = &r["fabric_entity_factory_refusals"];
        let rows = refusals["rows"].as_array().unwrap();
        let Some((check, owner)) = first else {
            assert_eq!(refusals["refused"], 0, "{r}");
            assert_eq!(r["verdict"], "ran-clean", "{r}");
            continue;
        };
        assert_eq!(refusals["refused"], 1, "{r}");
        assert_eq!(rows[0]["slot"], "0", "{r}");
        assert_eq!(rows[0]["owner"].as_str().unwrap_or(""), owner, "{r}");
        if owner.is_empty() {
            // Whether a class load has read the late config again decides which check it is.
            assert!(rows[0]["check"].as_str().unwrap().starts_with(check), "{r}");
            continue;
        }
        assert_eq!(rows[0]["check"], check, "{r}");
        let found: Vec<_> = rows[0]["touched"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["owner"].as_str().unwrap(),
                    c["mixins"].as_array().unwrap().len(),
                )
            })
            .collect();
        assert_eq!(found, touched, "{r}");
    }
}

/// `--fabric-epoch-ladder` names the check that refused `build` and every other class it could
/// not get past, apart from the factory report. The launch is otherwise the one without the flag.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_build_refusals_name_every_blocker() {
    const TYPE: &str = "net/minecraft/world/entity/EntityType";
    const IDENTIFIER: &str = "net/minecraft/resources/Identifier";
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let probe = write(
        &root.join("fx/Probe.java"),
        r#"package fx;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;
public class Probe {
    static void build(boolean late) {
        var id = Identifier.fromNamespaceAndPath("entityprobe", "one");
        var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
        var builder = EntityType.Builder.createNothing(MobCategory.MISC);
        if (late) org.spongepowered.asm.mixin.Mixins.addConfiguration("late.json");
        var type = builder.build(key);
        net.minecraft.core.Registry.register(
                net.minecraft.core.registries.BuiltInRegistries.ENTITY_TYPE, id, type);
    }
    public static void now() { build(false); }
    public static void late() { build(true); }
}"#,
    );
    let mixins = write(
        &root.join("fx/mixin/Type.java"),
        r#"package fx.mixin;
import org.spongepowered.asm.mixin.*;
@Mixin(net.minecraft.world.entity.EntityType.class)
public class Type { public double twice(double value) { return value * 2; } }
@Mixin(net.minecraft.resources.Identifier.class)
class Name { public double twice(double value) { return value * 2; } }"#,
    );
    javac(&inputs.cp, &[probe, mixins], &classes);
    let sync = registry_sync(&inputs, root);
    let run = |entry: &str, mixins: &[&str], flags: &[&str], api: Option<&Path>| {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for entry in walk(&classes) {
            let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
            files.push((name.into(), fs::read(&entry).unwrap()));
        }
        let meta = json!({
            "schemaVersion": 1, "id": "entityprobe", "version": "1",
            "entrypoints": {"main": [entry]}, "mixins": ["probe.json"]
        });
        files.push(("fabric.mod.json".into(), meta.to_string().into_bytes()));
        for (name, package, listed) in [
            ("probe.json", "fx.mixin", mixins),
            ("late.json", "fx.late", &[]),
        ] {
            let config = json!({
                "required": true, "package": package, "compatibilityLevel": "JAVA_21",
                "mixins": listed
            });
            files.push((name.into(), config.to_string().into_bytes()));
        }
        let jar = root.join("probe.jar");
        fs::write(&jar, zip(files)).unwrap();
        run_entity_probe_flags(&inputs, root, &jar, "fabric", api, flags)
    };
    // The blocked classes in check order, with the one Mixin on each. The first refused.
    type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a str)]);
    let cases: [Case; 5] = [
        ("fx.Probe::now", &[], &[]),
        ("fx.Probe::now", &["Type"], &[(TYPE, "fx/mixin/Type")]),
        ("fx.Probe::now", &["Name"], &[(IDENTIFIER, "fx/mixin/Name")]),
        (
            "fx.Probe::now",
            &["Name", "Type"],
            &[(TYPE, "fx/mixin/Type"), (IDENTIFIER, "fx/mixin/Name")],
        ),
        ("fx.Probe::late", &[], &[]),
    ];
    for (synced, api) in [(false, None), (true, Some(sync.as_path()))] {
        for (entry, mixins, blocked) in cases {
            let plain = run(entry, mixins, &[], api);
            let r = run(entry, mixins, &["--fabric-epoch-ladder"], api);
            assert!(plain.get("fabric_entity_build_refusals").is_none());
            for field in [
                "verdict",
                "failed",
                "entrypoint_results",
                "registrations",
                "unknown_host_calls",
                "unknown_host_call_count",
                "bridge_poisoned",
            ] {
                assert_eq!(plain[field], r[field], "{mixins:?} synced={synced} {field}");
            }
            assert_eq!(r["fabric_entity_factory_refusals"]["refused"], 0, "{r}");
            let builds = &r["fabric_entity_build_refusals"];
            let late = entry.ends_with("late");
            if synced && blocked.is_empty() && !late {
                assert_eq!(builds["refused"], 0, "{r}");
                assert_eq!(builds["blocker_sets"], json!([]), "{r}");
                assert_probe_ran(&plain, &[]);
                assert_eq!(r["registrations"].as_array().unwrap().len(), 1, "{r}");
                assert_eq!(r["registrations"][0]["id"], "entityprobe:one", "{r}");
                continue;
            }
            // Without registry sync bootstrap froze the registry, and the real `build` throws.
            let frozen = json!({
                "owner": null, "checks": ["registry_phase"], "mixins": null, "exact": false
            });
            assert_eq!(r["registrations"], json!([]), "{r}");
            assert_ne!(r["verdict"], "ran-clean", "{r}");
            assert_eq!(builds["refused"], 1, "{r}");
            let row = &builds["rows"][0];
            assert_eq!(row["blockers"], 0, "{r}");
            assert_eq!(row["call"], json!([]), "{r}");
            let set = &builds["blocker_sets"][0];
            if late {
                let check = row["check"].as_str().unwrap();
                assert!(check.starts_with("selection_"), "{r}");
                assert_eq!(row["owner"], Value::Null, "{r}");
                assert_eq!(set[0]["checks"], json!([check]), "{r}");
                assert_eq!(row["unchecked"][0], "builder_owner", "{r}");
                continue;
            }
            // Registry sync has Mixins of its own on other companions. Each has a proof, which the
            // report does not check again.
            let unchecked = if synced {
                json!(["helper_proof"])
            } else {
                json!([])
            };
            assert_eq!(row["unchecked"], unchecked, "{r}");
            let Some(first) = blocked.first() else {
                assert_eq!(row["check"], "registry_phase", "{r}");
                assert_eq!(row["owner"], Value::Null, "{r}");
                assert_eq!(set, &json!([frozen]), "{r}");
                continue;
            };
            assert_eq!(row["check"], "mixin_targeted", "{r}");
            assert_eq!(row["owner"], first.0, "{r}");
            let expected: Vec<_> = blocked
                .iter()
                .map(|(owner, mixin)| {
                    json!({
                        "owner": owner, "checks": ["mixin_targeted", "host_selection_hooked"],
                        "mixins": [mixin], "exact": true
                    })
                })
                .chain((!synced).then_some(frozen))
                .collect();
            assert_eq!(set, &json!(expected), "{r}");
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn entity_probe_default_interface_initializer_on_companion_counts() {
    let r = entity_probe_selection(
        r#"register(EntityType.Builder.createNothing(MobCategory.MISC), "injected");"#,
        "",
        "",
        "",
        None,
        Some("net/minecraft/world/phys/Vec3"),
        &["fx.Probe"],
    );
    assert_eq!(r["registrations"], json!([]), "{r}");
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row[0]
                    .as_str()
                    .unwrap()
                    .contains("EntityType$Builder#createNothing(")
                    && row[1] == 1
            }),
        "{r}"
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_declined_companion_requires_a_clean_plugin_window() {
    for observation in ["", "Math.random();"] {
        let r = entity_probe_selection(
            r#"register(EntityType.Builder.createNothing(MobCategory.MISC), "decision");"#,
            "width.json",
            "",
            r#"@Mixin(net.minecraft.world.entity.EntityDimensions.class)
public class Width { @Overwrite public float width() { return 99f; } }"#,
            Some(&ENTITY_DECISION.replace("OBSERVE", observation)),
            None,
            &["fx.Probe"],
        );
        let decisions = &r["mixin"]["plugin_decisions"];
        assert_eq!(decisions["installed"], true, "{r}");
        if observation.is_empty() {
            assert_eq!(
                decisions["removed"]["entityprobe"],
                json!(["fx.mixin.Width"]),
                "{r}"
            );
            assert_probe_ran(&r, &[]);
            assert_eq!(r["registrations"][0]["id"], "entityprobe:decision", "{r}");
        } else {
            assert_eq!(
                decisions["verdicts"]["fx.Decision"], "counted in its own window",
                "{r}"
            );
            assert_eq!(r["registrations"], json!([]), "{r}");
            assert!(
                r["unknown_host_calls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row[0]
                        .as_str()
                        .unwrap()
                        .contains("EntityType$Builder#createNothing(")
                        && row[1] == 1),
                "{r}"
            );
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityDimensions#scalable(FF)Lnet/minecraft/world/entity/EntityDimensions;"]
fn entity_probe_late_configuration() {
    // A counted primitive ends this entrypoint. Exercise the factory and
    // a pre-existing record independently, in fresh Sponge sessions.
    for (call, method) in [
        ("d.width()", "width()F"),
        (
            "EntityDimensions.scalable(2,3)",
            "scalable(FF)Lnet/minecraft/world/entity/EntityDimensions;",
        ),
    ] {
        let r = entity_probe(
            &format!(
                r#"
            var d = EntityDimensions.scalable(2,3);
            Mixins.addConfiguration("width.json");
            if (Mixins.getUnvisitedCount() != 1) throw new AssertionError("expected queued config");
            {call};
        "#
            ),
            "start.json",
        );
        let calls = r["unknown_host_calls"].as_array().unwrap();
        let key = format!("net/minecraft/world/entity/EntityDimensions#{method}");
        assert!(calls.iter().any(|row| row[0] == key && row[1] == 1), "{r}");
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn entity_probe_width_overwrite() {
    let r = entity_probe(
        r#"
        var type = register(EntityType.Builder.createNothing(MobCategory.MISC).sized(2,3), "one");
        type.getWidth();
    "#,
        "width.json",
    );
    assert_eq!(
        r["mixin"]["filtered_game_mixins"]["entityprobe"]["fx.mixin.Width"],
        json!(["net.minecraft.world.entity.EntityDimensions"]),
        "{r}"
    );
    assert!(r["unknown_host_calls"].as_array().unwrap().iter().any(|row|
        row[0] == "net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"
    ), "{r}");
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_stored_fields() {
    let r = entity_probe(
        r#"
        var b = EntityType.Builder.createNothing(MobCategory.MISC).sized(2,3);
        var a = register(b, "one");
        var c = register(b.sized(4,5), "two");
        var d = a.getDimensions();
        var loot = a.getDefaultLootTable();
        var id = a.getDescriptionId();
        if (d != a.getDimensions()) throw new AssertionError("dimensions");
        if (loot != a.getDefaultLootTable() || loot.isEmpty()) throw new AssertionError("loot");
        if (id != a.getDescriptionId()) throw new AssertionError("description");
        if (id != a.toString()) throw new AssertionError("toString");
        if (d == c.getDimensions() || loot == c.getDefaultLootTable()) throw new AssertionError("alias");
        if (d.width() != 2 || c.getDimensions().width() != 4) throw new AssertionError("snapshot");
    "#,
        "",
    );
    assert_probe_ran(&r, &[]);
}

/// A frequently executed implicit throw may lose its message under HotSpot's fast-throw
/// optimization. The VM setting used by the entity bridge must stay stable.
#[test]
#[ignore = "requires pinned Fabric runtime and release shims"]
fn entity_null_detail_setting_survives_repeated_queries() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let probe = write(
        &w.path().join("NullDetailProbe.java"),
        r#"package decaf.rt;
public class NullDetailProbe {
    public static void main(String[] args) {
        boolean expected = Boolean.parseBoolean(args[0]);
        for (int n = 0; n < 100_000; n++) {
            if (Carriers.hasImplicitNullDetails() != expected)
                throw new AssertionError("wrong null message setting on iteration " + n);
        }
    }
}"#,
    );
    javac(&i.cp, &[probe], w.path());
    let cp = format!("{}:{}", w.path().display(), i.cp);
    for (flag, expected) in [("+", "true"), ("-", "false")] {
        let result = Command::new("java")
            .args([
                "-Xbatch",
                "-XX:TieredStopAtLevel=4",
                "-XX:+OmitStackTraceInFastThrow",
            ])
            .arg(format!("-XX:{flag}ShowCodeDetailsInExceptionMessages"))
            .args(["-cp", &cp, "decaf.rt.NullDetailProbe", expected])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "expected {expected}, {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

/// BetterNether's `NetherEntities.register`: an access widener opens `Builder.dimensions`, and
/// the mod writes it between two setters. The write has no result to refuse. Before the host
/// forgot the size, a product built afterwards answered the replaced one, uncounted.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_written_dimensions_are_not_stale() {
    const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
    const DIMS: &str = "Lnet/minecraft/world/entity/EntityDimensions;";
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    // The shim keeps the field private. Only these stubs let javac emit the plain `putfield`
    // that a mod compiled against widened classes contains.
    let stubs = root.join("stubs");
    let widened = [
        write(
            &root.join("src/net/minecraft/world/entity/EntityDimensions.java"),
            "package net.minecraft.world.entity; public class EntityDimensions {}",
        ),
        write(
            &root.join("src/net/minecraft/world/entity/EntityType.java"),
            r#"package net.minecraft.world.entity;
public class EntityType { public static class Builder { public EntityDimensions dimensions; } }"#,
        ),
        write(
            &root.join("src/fx/Size.java"),
            r#"package fx;
import net.minecraft.world.entity.*;
public class Size {
    public static void write(EntityType.Builder b, EntityDimensions d) { b.dimensions = d; }
}"#,
        ),
    ];
    javac("", &widened, &stubs);
    fs::create_dir_all(classes.join("fx")).unwrap();
    fs::copy(stubs.join("fx/Size.class"), classes.join("fx/Size.class")).unwrap();
    let probe = write(
        &root.join("fx/Probe.java"),
        r#"package fx;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;
public class Probe implements ModInitializer {
    static EntityType<?> register(EntityType.Builder<?> builder, String name) {
        var id = Identifier.fromNamespaceAndPath("entityprobe", name);
        var type = builder.build(ResourceKey.create(Registries.ENTITY_TYPE, id));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id, type);
        return type;
    }
    static void size(EntityType<?> type, float width, float height) {
        var d = type.getDimensions();
        if (type.getWidth() != width || type.getHeight() != height || d.width() != width
                || d.height() != height || d.fixed()) throw new AssertionError("known size");
    }
    static void unknown(Runnable read) {
        try { read.run(); } catch (Error counted) { return; }
        throw new AssertionError("answered a replaced size");
    }
    static void checkNull(NullPointerException error, String site) {
        try { int unused = ((int[]) null).length; }
        catch (NullPointerException control) {
            if (control.getMessage() == null ? error.getMessage() != null
                    : error.getMessage() == null || !error.getMessage().contains(site))
                throw new AssertionError("wrong failure at " + site + ": " + error);
        }
    }
    public void onInitialize() {
        var fixed = EntityDimensions.fixed(4, 5);
        try { Size.write(null, fixed); throw new AssertionError("null builder"); }
        catch (NullPointerException expected) {}
        var b = EntityType.Builder.createNothing(MobCategory.MISC).sized(2, 3).clientTrackingRange(7);
        var old = register(b, "old");
        Size.write(b, fixed);
        var changed = register(b.fireImmune(), "changed");
        var eyed = register(b.eyeHeight(1), "eyed");
        Size.write(b, null);
        try { b.build(null); throw new AssertionError("null key"); }
        catch (NullPointerException expected) { checkNull(expected, "\"name\" is null"); }
        try { register(b, "invalid"); throw new AssertionError("null size"); }
        catch (NullPointerException expected) { checkNull(expected, "withAttachments("); }
        try { b.eyeHeight(1); throw new AssertionError("null size accepted by eyeHeight"); }
        catch (NullPointerException expected) { checkNull(expected, "withEyeHeight("); }
        var fresh = Identifier.fromNamespaceAndPath("entityprobe", "entities/invalid");
        if (ResourceKey.create(Registries.LOOT_TABLE, fresh).identifier() != fresh)
            throw new AssertionError("failed build interned loot");
        var reset = register(b.sized(8, 9), "reset");
        var sibling = register(EntityType.Builder.createNothing(MobCategory.MISC).sized(6, 7), "sibling");
        size(old, 2, 3);
        size(reset, 8, 9);
        size(sibling, 6, 7);
        if (changed.clientTrackingRange() != 7 || !changed.fireImmune() || old.fireImmune())
            throw new AssertionError("other settings");
        // The loot key still belongs to the build, so a later Identifier loses.
        var late = Identifier.fromNamespaceAndPath("entityprobe", "entities/changed");
        var key = ResourceKey.create(Registries.LOOT_TABLE, late);
        if ((Object) changed.getDefaultLootTable().orElseThrow() != key || key.identifier() == late)
            throw new AssertionError("loot");
        unknown(() -> changed.getDimensions());
        unknown(() -> eyed.getDimensions());
        unknown(() -> changed.getWidth());
        unknown(() -> changed.getHeight());
    }
}"#,
    );
    let cp = format!("{}:{}", inputs.cp, classes.display());
    javac(&cp, &[probe], &classes);
    let meta = json!({"schemaVersion":1,"id":"entityprobe","version":"1",
        "accessWidener":"probe.accesswidener","entrypoints":{"main":["fx.Probe"]}});
    let widener =
        format!("accessWidener v2 official\naccessible field {BUILDER} dimensions {DIMS}\n");
    let mut files = vec![
        ("fabric.mod.json".into(), meta.to_string().into_bytes()),
        ("probe.accesswidener".into(), widener.into_bytes()),
    ];
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    let jar = root.join("probe.jar");
    fs::write(&jar, zip(files)).unwrap();
    let sync = registry_sync(&inputs, root);
    let r = run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync));
    assert!(!r["failed"].to_string().contains("AssertionError"), "{r}");
    assert!(!r["failed"].to_string().contains("registry freeze"), "{r}");
    assert_eq!(r["registrations"].as_array().unwrap().len(), 5, "{r}");
    let calls = probe_calls(&r);
    let entity = "net/minecraft/world/entity/EntityType";
    assert_eq!(
        calls,
        [
            (format!("{entity}#getDimensions(){DIMS}"), Some(2)),
            (format!("{entity}#getHeight()F"), Some(1)),
            (format!("{entity}#getWidth()F"), Some(1)),
            (format!("{BUILDER}#dimensions:{DIMS}"), Some(2)),
        ],
        "{r}"
    );
}

/// A widened write of `Builder.lootTable` has no result to refuse either. Before the host forgot
/// the default, `build` interned it, uncounted, and a later caller's Identifier lost.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_written_loot_table_stops_the_build() {
    const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
    const DIMS: &str = "Lnet/minecraft/world/entity/EntityDimensions;";
    const NAME: &str = "Lnet/minecraft/resources/DependantName;";
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    // As above: only these stubs let javac emit the plain `putfield`.
    let stubs = root.join("stubs");
    let widened = [
        write(
            &root.join("src/net/minecraft/resources/DependantName.java"),
            "package net.minecraft.resources; public interface DependantName {}",
        ),
        write(
            &root.join("src/net/minecraft/world/entity/EntityDimensions.java"),
            "package net.minecraft.world.entity; public class EntityDimensions {}",
        ),
        write(
            &root.join("src/net/minecraft/world/entity/EntityType.java"),
            r#"package net.minecraft.world.entity;
public class EntityType { public static class Builder {
    public EntityDimensions dimensions;
    public net.minecraft.resources.DependantName lootTable;
} }"#,
        ),
        write(
            &root.join("src/fx/Loot.java"),
            r#"package fx;
import net.minecraft.resources.DependantName;
import net.minecraft.world.entity.*;
public class Loot {
    public static void write(EntityType.Builder b, DependantName n) { b.lootTable = n; }
    public static DependantName read(EntityType.Builder b) { return b.lootTable; }
    public static void size(EntityType.Builder b, EntityDimensions d) { b.dimensions = d; }
}"#,
        ),
    ];
    javac("", &widened, &stubs);
    fs::create_dir_all(classes.join("fx")).unwrap();
    fs::copy(stubs.join("fx/Loot.class"), classes.join("fx/Loot.class")).unwrap();
    let probe = write(
        &root.join("fx/Probe.java"),
        r#"package fx;
import java.util.Optional;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.object.builder.v1.entity.FabricEntityType;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.entity.*;
public class Probe implements ModInitializer {
    static Identifier id(String name) { return Identifier.fromNamespaceAndPath("entityprobe", name); }
    static ResourceKey<EntityType<?>> key(String name) { return ResourceKey.create(Registries.ENTITY_TYPE, id(name)); }
    static EntityType<?> register(EntityType.Builder<?> b, String name) {
        var type = b.build(key(name));
        Registry.register(BuiltInRegistries.ENTITY_TYPE, id(name), type);
        return type;
    }
    // Whether nothing holds the default loot key, so a later caller's Identifier wins.
    static boolean free(String name) {
        var late = id("entities/" + name);
        return ResourceKey.create(Registries.LOOT_TABLE, late).identifier() == late;
    }
    static void stopped(EntityType.Builder<?> b, String name) {
        boolean built = true;
        try { b.build(key(name)); } catch (Error counted) { built = false; }
        if (built) throw new AssertionError("built with an unknown loot table");
        if (!free(name)) throw new AssertionError("a stopped build interned its default loot key");
    }
    static void fails(EntityType.Builder<?> b, ResourceKey<EntityType<?>> key, String site) {
        try { b.build(key); }
        catch (NullPointerException error) {
            try { int unused = ((int[]) null).length; }
            catch (NullPointerException control) {
                if (control.getMessage() == null ? error.getMessage() != null
                        : error.getMessage() == null || !error.getMessage().contains(site))
                    throw new AssertionError("wrong failure at " + site + ": " + error);
            }
            return;
        }
        throw new AssertionError("built although " + site);
    }
    public void onInitialize() {
        DependantName<EntityType<?>, Optional<?>> none = key -> Optional.empty();
        try { Loot.write(null, none); throw new AssertionError("null builder"); }
        catch (NullPointerException expected) {}
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        var old = register(b, "old");
        Loot.write(b, none);
        stopped(b, "written");
        stopped(b.sized(1, 1).fireImmune(), "still");
        // Java reads the key, then the size, then the loot table. noLootTable restores only that.
        Loot.write(b, null);
        Loot.size(b, null);
        fails(b, null, "\"name\" is null");
        fails(b.noLootTable(), key("nulled"), "\"this.dimensions\" is null");
        Loot.write(b, null);
        fails(b.sized(1, 1), key("nulled"), "\"this.lootTable\" is null");
        if (!free("nulled")) throw new AssertionError("a failed build interned its default loot key");
        Loot.size(b, EntityDimensions.fixed(4, 5));
        var empty = register(b.noLootTable(), "empty");
        if (empty.getDefaultLootTable().isPresent() || !free("empty")) throw new AssertionError("noLootTable");
        Loot.write(b, none);
        stopped(b, "again");
        // The counted read answers a placeholder, which replaces the null and may be null itself.
        Loot.write(b, null);
        Loot.write(b, Loot.read(b));
        stopped(b, "opaque");
        // A counted factory answers a placeholder builder, which may be any live one.
        var live = EntityType.Builder.createNothing(MobCategory.MISC);
        b.noLootTable();
        Loot.write(FabricEntityType.Builder.createMob(null, MobCategory.MISC, null), null);
        stopped(live, "aliased");
        stopped(b, "aliased_too");
        register(live.noLootTable(), "restored");
        var sibling = register(EntityType.Builder.createNothing(MobCategory.MISC), "sibling");
        if (free("old") || old.getDefaultLootTable().isEmpty()
                || free("sibling") || sibling.getDefaultLootTable().isEmpty())
            throw new AssertionError("other products");
        // The report names a swallowed refusal and hides any later assertion. Only a probe that
        // ran to its end registers this.
        register(b.noLootTable(), "done");
    }
}"#,
    );
    let cp = format!("{}:{}", inputs.cp, classes.display());
    javac(&cp, &[probe], &classes);
    let meta = json!({"schemaVersion":1,"id":"entityprobe","version":"1",
        "accessWidener":"probe.accesswidener","entrypoints":{"main":["fx.Probe"]}});
    let widener = format!(
        "accessWidener v2 official\naccessible field {BUILDER} lootTable {NAME}\n\
         accessible field {BUILDER} dimensions {DIMS}\n"
    );
    let mut files = vec![
        ("fabric.mod.json".into(), meta.to_string().into_bytes()),
        ("probe.accesswidener".into(), widener.into_bytes()),
    ];
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    let jar = root.join("probe.jar");
    fs::write(&jar, zip(files)).unwrap();
    let sync = registry_sync(&inputs, root);
    let r = run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync));
    assert!(!r["failed"].to_string().contains("AssertionError"), "{r}");
    assert!(!r["failed"].to_string().contains("registry freeze"), "{r}");
    let registered: Vec<_> = r["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        registered,
        ["old", "empty", "restored", "sibling", "done"].map(|name| format!("entityprobe:{name}")),
        "{r}"
    );
    let calls = probe_calls(&r);
    let fabric = "net/fabricmc/fabric/api/object/builder/v1/entity/FabricEntityType$Builder";
    assert_eq!(
        calls,
        [
            (
                format!(
                    "{fabric}#createMob(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;Ljava/util/function/UnaryOperator;)L{BUILDER};"
                ),
                Some(1)
            ),
            (
                format!(
                    "{BUILDER}#build(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;"
                ),
                Some(6)
            ),
            (format!("{BUILDER}#dimensions:{DIMS}"), Some(2)),
            (format!("{BUILDER}#lootTable:{NAME}"), Some(8)),
        ],
        "{r}"
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_feature_sets() {
    let r = entity_probe(
        r#"
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        var base = register(b, "base");
        var a = register(b.requiredFeatures(FeatureFlags.VANILLA), "one");
        var c = register(b, "two");
        var next = register(b.requiredFeatures(FeatureFlags.VANILLA), "three");
        var set = a.requiredFeatures();
        if (set == FeatureFlags.VANILLA_SET || !set.equals(FeatureFlags.VANILLA_SET)
                || base.requiredFeatures() != FeatureFlags.VANILLA_SET || set != a.requiredFeatures()
                || set != c.requiredFeatures() || set == next.requiredFeatures())
            throw new AssertionError("setter identity");
    "#,
        "",
    );
    assert_probe_ran(&r, &[]);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/flag/FeatureFlags#TRADE_REBALANCELnet/minecraft/world/flag/FeatureFlag;"]
fn entity_probe_trade_set() {
    let r = entity_probe(
        r#"
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        var trade = register(b.requiredFeatures(FeatureFlags.TRADE_REBALANCE), "trade");
        if (trade.requiredFeatures() != trade.requiredFeatures()
                || !trade.requiredFeatures().contains(FeatureFlags.TRADE_REBALANCE))
            throw new AssertionError("trade");
    "#,
        "",
    );
    assert_probe_ran(&r, &[]);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/flag/FeatureFlags#TRADE_REBALANCELnet/minecraft/world/flag/FeatureFlag;"]
fn entity_probe_refused_feature_setter_leaves_no_stale_set() {
    let r = entity_probe_with(
        r#"
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        refused(() -> b.requiredFeatures(FeatureFlags.TRADE_REBALANCE));
        var later = register(b.sized(2,3), "later");
        if (later.getWidth() != 2) throw new AssertionError("dimensions");
        register(EntityType.Builder.createNothing(MobCategory.MISC), "other");
        refused(later::requiredFeatures);
    "#,
        "width.json",
        r#"static void refused(java.util.function.Supplier<?> call) {
        try { call.get(); }
        catch (Error refused) { return; }
        throw new AssertionError("answered a refused call");
    }"#,
        r#"@Mixin(net.minecraft.world.flag.FeatureFlagRegistry.class)
public abstract class Width {
    @Inject(method="subset", at=@At("HEAD"), cancellable=true)
    private void guard(net.minecraft.world.flag.FeatureFlag[] flags,
            CallbackInfoReturnable<net.minecraft.world.flag.FeatureFlagSet> ci) {
        ci.setReturnValue(net.minecraft.world.flag.FeatureFlagSet.of());
    }
}"#,
    );
    assert_eq!(
        r["mixin"]["filtered_game_mixins"]["entityprobe"]["fx.mixin.Width"],
        json!(["net.minecraft.world.flag.FeatureFlagRegistry"]),
        "{r}"
    );
    assert!(!r.to_string().contains("AssertionError"), "{r}");
    for member in [
        "EntityType$Builder#requiredFeatures([Lnet/minecraft/world/flag/FeatureFlag;)Lnet/minecraft/world/entity/EntityType$Builder;",
        "EntityType#requiredFeatures()Lnet/minecraft/world/flag/FeatureFlagSet;",
    ] {
        let key = format!("net/minecraft/world/entity/{member}");
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(
            calls.iter().any(|row| row[0] == key && row[1] == 1),
            "{member}: {r}"
        );
    }
    assert_eq!(r["registrations"].as_array().unwrap().len(), 2, "{r}");
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#of(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_factory_follows_each_owner() {
    check_factory_owners("", "");
    let capacity = CAPACITY_HOOK
        .replace("EXTRA", "")
        .replace(" implements fx.Probe.Capacity", "");
    check_factory_owners("width.json", &capacity);
}

fn check_factory_owners(config: &str, hook: &str) {
    let r = entity_probe_with(
        r#"
        var one = new Owners("one");
        var two = new Owners("two");
        var cycle = discardedCycle();
        collect();
        // The registry holds an unregistered product until the freeze, and with it the factory.
        if (cycle.get() == null) throw new AssertionError("lost pending factory cycle");
        one.checkFactory("builder");
        two.checkFactory("builder");
        one.build(false);
        two.build(true);
        collect();
        one.checkProduct();
        two.checkProduct();
        one.register(false);
        two.register(true);
        collect();
        one.checkRegistered();
        two.checkRegistered();
        one.checkSibling();
        two.checkSibling();
        if (cycle.get() == null) throw new AssertionError("lost pending factory cycle");
        "#,
        config,
        r#"
        // Temporary allocations alone can leave a promoted builder or
        // sibling uncollected. Turn over a bounded live set on the 160 MiB heap.
        static final byte[][] pressure = new byte[80][];
        static void collect() {
            for (int i = 0; i < 1024; ++i) pressure[i % pressure.length] = new byte[512 * 1024];
        }
        static final class Factory implements EntityType.EntityFactory<Entity> {
            final String name;
            Object back;
            Factory(String name) { this.name = name; }
            public Entity create(EntityType<Entity> type, net.minecraft.world.level.Level level) {
                throw new AssertionError("factory invoked");
            }
        }
        static java.lang.ref.WeakReference<Factory> discardedCycle() {
            var owners = new Owners("cycle");
            owners.factory.get().back = owners.builder.build(owners.key);
            return owners.factory;
        }
        static final class Owners {
            final ResourceKey<EntityType<?>> key;
            final java.lang.ref.WeakReference<Factory> factory;
            final java.lang.ref.WeakReference<?> originalBuilder;
            EntityType.Builder<Entity> builder;
            EntityType<Entity> product;
            java.lang.ref.WeakReference<?> discarded, registered;
            Owners(String name) {
                key = ResourceKey.create(Registries.ENTITY_TYPE,
                        Identifier.fromNamespaceAndPath("entityprobe", name));
                var f = new Factory(name);
                factory = new java.lang.ref.WeakReference<>(f);
                builder = EntityType.Builder.of(f, MobCategory.MISC).sized(2, 3);
                originalBuilder = new java.lang.ref.WeakReference<>(builder);
            }
            void checkFactory(String phase) {
                var f = factory.get();
                if (f == null || !f.name.equals(key.identifier().getPath()))
                    throw new AssertionError("lost factory at " + phase);
            }
            void build(boolean keepSecond) {
                var first = builder.build(key);
                var second = builder.fireImmune().build(key);
                product = keepSecond ? second : first;
                discarded = new java.lang.ref.WeakReference<>(keepSecond ? first : second);
                builder = null;
            }
            void checkProduct() {
                if (originalBuilder.get() != null) throw new AssertionError("retained builder");
                checkSibling();
                checkFactory("unregistered product");
            }
            void checkSibling() {
                if (discarded.get() == null) throw new AssertionError("lost pending sibling");
            }
            void register(boolean holder) {
                if (holder) Registry.registerForHolder(BuiltInRegistries.ENTITY_TYPE, key, product);
                else Registry.register(BuiltInRegistries.ENTITY_TYPE, key.identifier(), product);
                registered = new java.lang.ref.WeakReference<>(product);
                product = null;
            }
            void checkRegistered() {
                var t = BuiltInRegistries.ENTITY_TYPE.getValue(key.identifier());
                if (t == null || t != registered.get()) throw new AssertionError("lost product");
                checkFactory("registered product");
            }
        }
        "#,
        hook,
    );
    // The products Java dropped: the cycle's, and one of each pair.
    let dropped =
        freeze_failure("entity.entityprobe.cycle, entity.entityprobe.one, entity.entityprobe.two");
    assert_probe_ran(&r, &[&dropped]);
    let registered: Vec<_> = r["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(registered, ["entityprobe:one", "entityprobe:two"], "{r}");
}

#[test]
#[ignore = "requires pinned Fabric runtime and release shims; blocked by net/minecraft/tags/TagKey#create(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/tags/TagKey;"]
fn entity_factories_retain_prelaunch_tags_before_explicit_reads() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let source = write(
        &root.join("fx/EarlyBuilderTags.java"),
        include_str!("fixtures/EarlyBuilderTags.java"),
    );
    javac(&inputs.cp, &[source], &classes);
    let class = "fx/EarlyBuilderTags.class";
    for method in ["of", "createNothing"] {
        let meta = json!({
            "schemaVersion": 1, "id": "earlybuilder", "version": "1",
            "entrypoints": {"preLaunch": [format!("fx.EarlyBuilderTags::{method}")]}
        });
        let jar = root.join(format!("{method}.jar"));
        fs::write(
            &jar,
            zip(vec![
                ("fabric.mod.json".into(), meta.to_string().into_bytes()),
                (class.into(), fs::read(classes.join(class)).unwrap()),
            ]),
        )
        .unwrap();
        let report = run_entity_probe(&inputs, root, &jar, "preLaunch,main", None);
        assert_eq!(report["verdict"], "ran-clean", "{method}: {report}");
        assert_eq!(report["entrypoint_results"][0]["returned"], true);
        assert_eq!(report["unknown_host_call_count"], 0);
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn string_entity_registration_keeps_the_winning_key_across_gc() {
    let report = entity_probe_with(
        r#"
        var fresh = publish("entityprobe:fresh", false);
        var early = publish("entityprobe:early", true);
        for (int i = 0; i < 1024; ++i) pressure = new byte[512 * 1024];
        if (fresh.get() != ResourceKey.create(Registries.ENTITY_TYPE, Identifier.parse("entityprobe:fresh"))
                || early.get() != ResourceKey.create(Registries.ENTITY_TYPE, Identifier.parse("entityprobe:early")))
            throw new AssertionError("lost registered key");
        "#,
        "",
        r#"
        static volatile byte[] pressure;
        static java.lang.ref.WeakReference<?> publish(String text, boolean early) {
            var registry = BuiltInRegistries.ENTITY_TYPE;
            var owner = Registries.ENTITY_TYPE;
            var product = EntityType.Builder.createNothing(MobCategory.MISC).noSave()
                    .build(ResourceKey.create(owner, Identifier.parse("entityprobe:build")));
            var first = Identifier.parse(text);
            var live = early ? ResourceKey.create(owner, first) : null;
            if (Registry.register(registry, text, product) != product)
                throw new AssertionError("wrong product");
            var late = Identifier.parse(text);
            var key = ResourceKey.create(owner, late);
            var stored = registry.getKey(product);
            if (key.identifier() == late || key.identifier() != stored
                    || stored != registry.getKey(product) || !stored.equals(late))
                throw new AssertionError("wrong location " + text);
            if (early && (key != live || stored != first))
                throw new AssertionError("replaced live key");
            return new java.lang.ref.WeakReference<>(key);
        }
        "#,
        "",
    );
    assert_probe_ran(&report, &[]);
    let rows = report["registrations"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["id"], "entityprobe:fresh");
    assert_eq!(rows[1]["id"], "entityprobe:early");
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn registered_entity_and_block_entity_keys_survive_gc_in_their_own_registry() {
    let inputs = inputs();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let classes = root.join("classes");
    let source = write(
        &root.join("fx/EntityRegistrationKeys.java"),
        include_str!("fixtures/EntityRegistrationKeys.java"),
    );
    javac(&inputs.cp, &[source], &classes);
    // Entrypoints run in the order of the mod ids. This one comes before Fabric's own, which count.
    let meta = json!({
        "schemaVersion": 1, "id": "entitykeys", "version": "1",
        "entrypoints": {"main": ["fx.EntityRegistrationKeys"]}
    });
    let mut files = vec![("fabric.mod.json".into(), meta.to_string().into_bytes())];
    for entry in walk(&classes) {
        let name = entry.strip_prefix(&classes).unwrap().to_str().unwrap();
        files.push((name.into(), fs::read(&entry).unwrap()));
    }
    let jar = root.join("keys.jar");
    fs::write(&jar, zip(files)).unwrap();

    let sync = registry_sync(&inputs, root);
    let report = run_entity_probe(&inputs, root, &jar, "fabric", Some(&sync));
    assert_probe_ran(&report, &[]);
    // A retry must not replay the write, even on first materialization.
    let rows = report["registrations"].as_array().unwrap();
    assert_eq!(rows.len(), 4, "{rows:?}");
    for (pair, registry) in rows
        .chunks(2)
        .zip(["minecraft:entity_type", "minecraft:block_entity_type"])
    {
        for (row, id) in pair.iter().zip(["keyfixture:direct", "keyfixture:holder"]) {
            assert_eq!(row["registry"], registry);
            assert_eq!(row["id"], id);
        }
    }
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_registry_roots_survive_gc() {
    let r = entity_probe_with(
        r#"
        var one = snapshot("one", false);
        var two = snapshot("two", true);
        var discarded = unregistered();
        for (int i = 0; i < 1024; ++i) pressure = new byte[512 * 1024];
        // The registry holds it until the freeze, which then fails.
        if (discarded.get() == null) throw new AssertionError("lost pending product");
        check("one", one);
        check("two", two);
        "#,
        "",
        r#"
        static volatile byte[] pressure;
        static java.lang.ref.WeakReference<?> unregistered() {
            var b = EntityType.Builder.createNothing(MobCategory.MISC);
            var id = Identifier.fromNamespaceAndPath("entityprobe", "discard");
            return new java.lang.ref.WeakReference<>(b.build(ResourceKey.create(Registries.ENTITY_TYPE, id)));
        }
        // End the frame that owns the product before applying GC pressure.
        static Object[] snapshot(String name, boolean holder) {
            var b = EntityType.Builder.createNothing(MobCategory.MISC).sized(2,3)
                    .requiredFeatures(FeatureFlags.TRADE_REBALANCE);
            var id = Identifier.fromNamespaceAndPath("entityprobe", name);
            var key = ResourceKey.create(Registries.ENTITY_TYPE, id);
            var t = b.build(key);
            if (holder) Registry.registerForHolder(BuiltInRegistries.ENTITY_TYPE, key, t);
            else Registry.register(BuiltInRegistries.ENTITY_TYPE, id, t);
            return new Object[]{t.getDimensions(), t.getDescriptionId(), t.getDefaultLootTable(), t.requiredFeatures()};
        }
        static void check(String name, Object[] refs) {
            var id = Identifier.fromNamespaceAndPath("entityprobe", name);
            var t = BuiltInRegistries.ENTITY_TYPE.getValue(id);
            if (t.getDimensions() != refs[0] || t.getDescriptionId() != refs[1]
                    || t.getDefaultLootTable() != refs[2] || t.requiredFeatures() != refs[3]
                    || t.toString() != refs[1] || t.getDimensions().width() != 2)
                throw new AssertionError(name);
        }
        "#,
        "",
    );
    assert_probe_ran(&r, &[&freeze_failure("entity.entityprobe.discard")]);
    let registered: Vec<_> = r["registrations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(registered, ["entityprobe:one", "entityprobe:two"], "{r}");
}

fn assert_intrusive_hook_stops_build(owner: &str, hook: &str) {
    let body = r#"
        var b = EntityType.Builder.createNothing(MobCategory.MISC);
        armed = true;
        register(b, "intrusive");
    "#;
    let members = "public static boolean armed;";
    let clean = entity_probe_with(body, "", members, "");
    assert_probe_ran(&clean, &[]);
    assert_eq!(
        clean["registrations"].as_array().unwrap().len(),
        1,
        "{clean}"
    );

    let r = entity_probe_with(body, "width.json", members, hook);
    assert_eq!(
        r["mixin"]["filtered_game_mixins"]["entityprobe"]["fx.mixin.Width"],
        json!([owner]),
        "{r}"
    );
    assert_eq!(r["registrations"], json!([]), "{r}");
    let site = "net/minecraft/world/entity/EntityType$Builder#build(";
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{r}");
    assert!(failed[0].as_str().unwrap().contains(site), "{r}");
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row[0].as_str().unwrap().starts_with(site) && row[1] == 1 }),
        "{r}"
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_intrusive_holder_hook_stops_build_before_registration() {
    assert_intrusive_hook_stops_build(
        "net.minecraft.core.Holder$Reference",
        r#"@Mixin(net.minecraft.core.Holder.Reference.class)
public abstract class Width {
    @Inject(method="createIntrusive", at=@At("HEAD"))
    private static void check(CallbackInfoReturnable<?> ci) {
        if (fx.Probe.armed) throw new AssertionError();
    }
}"#,
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_concrete_registry_hook_stops_build_before_registration() {
    // ENTITY_TYPE uses DefaultedMappedRegistry. A Mixin may introduce
    // createIntrusiveHolder here even though vanilla only inherits it.
    assert_intrusive_hook_stops_build(
        "net.minecraft.core.DefaultedMappedRegistry",
        r#"@Mixin(net.minecraft.core.DefaultedMappedRegistry.class)
public abstract class Width<T> extends net.minecraft.core.MappedRegistry<T> {
    private Width(net.minecraft.resources.ResourceKey<? extends net.minecraft.core.Registry<T>> key,
                  com.mojang.serialization.Lifecycle lifecycle) {
        super(key, lifecycle, true);
    }

    @Override
    public net.minecraft.core.Holder.Reference<T> createIntrusiveHolder(T value) {
        if (fx.Probe.armed) throw new AssertionError();
        return super.createIntrusiveHolder(value);
    }
}"#,
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/EntityType$Builder#createNothing(Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;"]
fn entity_probe_transitive_hooks_count() {
    for (target, hook, body, method) in [
        (
            "net.minecraft.util.Util",
            r#"@Overwrite public static String makeDescriptionId(String prefix, net.minecraft.resources.Identifier id) { return "custom"; }"#,
            r#"register(EntityType.Builder.createNothing(MobCategory.MISC), "one");"#,
            "EntityType$Builder#createNothing",
        ),
        (
            "net.minecraft.resources.Identifier",
            r#"@Overwrite public net.minecraft.resources.Identifier withPrefix(String prefix) { return (net.minecraft.resources.Identifier)(Object)this; }"#,
            r#"register(EntityType.Builder.createNothing(MobCategory.MISC), "one");"#,
            "EntityType$Builder#build",
        ),
        (
            "net.minecraft.util.Util",
            r#"@Inject(method="makeEnumMap", at=@At("HEAD")) private static void guard(Class<?> c, java.util.function.Function<?,?> f, CallbackInfoReturnable<java.util.Map<?,?>> ci) { throw new AssertionError(); }"#,
            "EntityDimensions.fixed(2,3);",
            "EntityDimensions#fixed",
        ),
        (
            "net.minecraft.world.phys.Vec3",
            r#"@Inject(method="<init>(DDD)V", at=@At("RETURN")) private void guard(double x, double y, double z, CallbackInfo ci) { throw new AssertionError(); }"#,
            "EntityDimensions.scalable(2,3);",
            "EntityDimensions#scalable",
        ),
        (
            "net.minecraft.world.phys.Vec3",
            // A throwing TAIL callback aborts bootstrap before the builder
            // can run. A no-op still invalidates the initialization proof.
            r#"@Inject(method="<clinit>", at=@At("TAIL")) private static void guard(CallbackInfo ci) {}"#,
            "EntityType.Builder.createNothing(MobCategory.MISC).passengerAttachments(71.25f);",
            "EntityType$Builder#createNothing",
        ),
    ] {
        let r = entity_probe_with(
            body,
            "width.json",
            "",
            &format!("@Mixin({target}.class) public abstract class Width {{ {hook} }}"),
        );
        assert_eq!(
            r["mixin"]["filtered_game_mixins"]["entityprobe"]["fx.mixin.Width"],
            json!([target]),
            "{r}"
        );
        let prefix = format!("net/minecraft/world/entity/{method}(");
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0].as_str().unwrap().starts_with(&prefix) && row[1] == 1),
            "{r}"
        );
    }
}

/// The fallback name and the installed world's data format are different facts.
/// The adjacent reads need neither the identity of BUILT_IN nor that of a DataVersion.
#[test]
#[ignore = "requires real Fabric API, runtime and release shims; blocked by net/minecraft/DetectedVersion#BUILT_INLnet/minecraft/WorldVersion;"]
fn immediate_version_queries_keep_the_fallback_distinct_on_either_side() {
    let i = inputs();
    for (server, unresolved) in [(false, false), (false, true), (true, false), (true, true)] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "versionreads",
            unresolved.then_some("throw new IllegalStateException();"),
            Some((
                "fx/Versions.java",
                r#"package fx;
import net.minecraft.DetectedVersion;
import net.minecraft.SharedConstants;
import net.minecraft.WorldVersion;
public final class Versions {
    public static void builtin() {
        if (DetectedVersion.BUILT_IN.name() != "Development Version") throw new AssertionError();
    }
    public static void data() {
        if (SharedConstants.getCurrentVersion().dataVersion().version() != 5023) throw new AssertionError();
    }
    public static void escaped() {
        WorldVersion v = DetectedVersion.BUILT_IN;
        v.name();
    }
    public static void fresh() {
        DetectedVersion.tryDetectVersion().dataVersion().version();
    }
    public static void nullReceiver() {
        try {
            ((WorldVersion)null).dataVersion().version();
            throw new AssertionError();
        } catch (NullPointerException expected) {}
    }
}"#,
            )),
            json!({"main":["fx.Versions::builtin","fx.Versions::data","fx.Versions::escaped","fx.Versions::fresh","fx.Versions::nullReceiver"]}),
        );
        let r = if server {
            server_report(&i, w.path(), &[&jar])
        } else {
            client_report(&i, w.path(), &[&jar])
        };
        let failed = r["failed"].as_array().unwrap();
        let builtin = "net/minecraft/DetectedVersion#BUILT_INLnet/minecraft/WorldVersion;";
        let data = "net/minecraft/WorldVersion#dataVersion()Lnet/minecraft/world/level/storage/DataVersion;";
        let each = if unresolved { 2 } else { 1 };
        assert_eq!(!r["mixin"]["selection_global"].is_null(), unresolved);
        assert_eq!(failed.len(), 2 * each, "{failed:?}");
        for key in [builtin, data] {
            assert_eq!(
                failed
                    .iter()
                    .filter(|s| s.as_str().unwrap().contains(key))
                    .count(),
                each,
                "{failed:?}"
            );
            assert!(
                r["unknown_host_calls"]
                    .as_array()
                    .unwrap()
                    .contains(&json!([key, each])),
                "{}",
                r["unknown_host_calls"]
            );
        }
    }
}

/// The game detects its version after `preLaunch`, where `getCurrentVersion` still throws.
#[test]
#[ignore = "requires real Fabric API, runtime and release shims; blocked by net/minecraft/SharedConstants#getCurrentVersion()Lnet/minecraft/WorldVersion;"]
fn the_data_version_is_not_answered_before_the_game_detects_it() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "earlyversion",
        None,
        Some((
            "fx/Early.java",
            r#"package fx;
import net.minecraft.SharedConstants;
public final class Early {
    public static void data() {
        if (SharedConstants.getCurrentVersion().dataVersion().version() != 5023) throw new AssertionError();
    }
}"#,
        )),
        json!({"preLaunch":["fx.Early::data"],"main":["fx.Early::data"]}),
    );
    let r = client_stage_report(&i, w.path(), &[&jar], None, "preLaunch,main,server");
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].as_str().unwrap().starts_with("preLaunch "),
        "{failed:?}"
    );
    let data =
        "net/minecraft/WorldVersion#dataVersion()Lnet/minecraft/world/level/storage/DataVersion;";
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .contains(&json!([data, 1])),
        "{}",
        r["unknown_host_calls"]
    );
}

/// `References`' constants are single objects that name their type. One the mod makes itself
/// isn't answered. The expected texts are the real 26.3 server class's.
#[test]
#[ignore = "requires real Fabric API, runtime and release shims; blocked by net/minecraft/util/datafix/fixes/References#LEVELLcom/mojang/datafixers/DSL$TypeReference;"]
fn data_fixer_type_references_answer_their_names_on_either_side() {
    let i = inputs();
    let made = "net/minecraft/util/datafix/fixes/References#reference(Ljava/lang/String;)Lcom/mojang/datafixers/DSL$TypeReference;";
    for server in [false, true] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "typereferences",
            None,
            Some((
                "fx/Types.java",
                r#"package fx;
import com.mojang.datafixers.DSL.TypeReference;
import net.minecraft.util.datafix.fixes.References;
public final class Types {
    private static void check(boolean value) { if (!value) throw new AssertionError(); }
    private static void is(TypeReference type, String name) {
        check(type.typeName().equals(name) && type.toString().equals("@" + name));
        check(String.valueOf(type).equals("@" + name) && ("" + type).equals("@" + name));
        check(type.equals(type) && !type.equals(name) && type.hashCode() == type.hashCode());
    }
    public static void constants() {
        is(References.LEVEL, "level");
        is(References.BLOCK_ENTITY, "block_entity");
        is(References.SAVED_DATA_MAP_INDEX, "saved_data/idcounts");
        is(References.WORLD_GEN_SETTINGS, "world_gen_settings");
        TypeReference first = References.ITEM_STACK;
        check(first == References.ITEM_STACK && first != References.ITEM_NAME);
        check(!first.equals(References.ITEM_NAME));
        var types = new java.util.HashMap<TypeReference, String>();
        types.put(References.CHUNK, "chunk");
        check(types.get(References.CHUNK).equals("chunk") && types.get(References.POI_CHUNK) == null);
    }
    public static void own() {
        References.reference("fx:own").typeName();
    }
}"#,
            )),
            json!({"main":["fx.Types::constants","fx.Types::own"]}),
        );
        let r = if server {
            server_report(&i, w.path(), &[&jar])
        } else {
            client_report(&i, w.path(), &[&jar])
        };
        let failed = r["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].as_str().unwrap().contains(made), "{failed:?}");
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(calls.contains(&json!([made, 1])), "{calls:?}");
        assert_eq!(
            calls
                .iter()
                .filter(|row| row[0].as_str().unwrap().contains("fixes/References"))
                .count(),
            1,
            "{calls:?}"
        );
    }
}

/// `VersionPredicate.parse` of one semantic term tests an installed mod's version as Loader does,
/// on both sides. Two terms, a wildcard and any read of the predicate itself stay counted, and a
/// null version (Loader throws) gives no answer.
#[test]
#[ignore = "requires real Fabric API, runtime and release shims"]
fn a_single_term_version_predicate_tests_an_installed_version() {
    let i = inputs();
    let parse = "net/fabricmc/loader/api/metadata/version/VersionPredicate#parse(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;";
    for server in [false, true] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "singlepredicate",
            None,
            Some((
                "fx/Versions.java",
                r#"package fx;
import java.util.function.Predicate;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;
public final class Versions {
    private static void check(boolean value) { if (!value) throw new AssertionError(); }
    private static Version loader() {
        return FabricLoader.getInstance().getModContainer("fabricloader").orElseThrow().getMetadata().getVersion();
    }
    public static void single() throws Exception {
        Version v = loader();
        check(v.getFriendlyString().equals("0.20.1"));
        for (String text : new String[]{">=0.20.1", ">=0.7.0", "<0.21", "0.20.1", "~0.20.0", " ^0.1 "})
            check(VersionPredicate.parse(text).test(v));
        for (String text : new String[]{">0.20.1", "<=0.20.0", "=0.20", ">=1", "~0.19.9"})
            check(!VersionPredicate.parse(text).test(v));
        VersionPredicate p = VersionPredicate.parse(">=0.7.0");
        check(p != VersionPredicate.parse(">=0.7.0") && p instanceof VersionPredicate.PredicateTerm);
        Predicate<Version> old = p.negate();
        check(!old.test(v) && p.and(x -> true).test(v));
    }
    public static void two() throws Exception { VersionPredicate.parse(">=0.7.0 <1").test(loader()); }
    public static void wildcard() throws Exception { VersionPredicate.parse("0.x").test(loader()); }
    public static void missing() throws Exception { VersionPredicate.parse(">=1").test(null); }
    public static void same() throws Exception {
        if (VersionPredicate.parse(">=1").equals(VersionPredicate.parse(">=1"))) System.out.println("equal");
    }
}"#,
            )),
            json!({"main":["fx.Versions::single","fx.Versions::two","fx.Versions::wildcard","fx.Versions::missing","fx.Versions::same"]}),
        );
        let r = if server {
            server_report(&i, w.path(), &[&jar])
        } else {
            client_report(&i, w.path(), &[&jar])
        };
        let failed = strip_exact_fabric_api_strict_failures(&r);
        assert_eq!(failed.len(), 4, "{failed:?}");
        // In order: `two`, `wildcard`, `missing`, `same`. `single` returned.
        for (row, why) in failed.iter().zip([parse, parse, "#test(", "#equals("]) {
            assert!(
                row.starts_with("main fx.Versions: ") && row.contains(why),
                "{failed:?}"
            );
        }
        let calls = r["unknown_host_calls"].as_array().unwrap();
        assert!(calls.contains(&json!([parse, 2])), "{calls:?}");
    }
}

/// `WorkerAnswers.java`: a mod thread gets the launch's loader and the pinned game's version name.
/// The version object, and a version a mod jar shadows, keep their refusal.
#[test]
#[ignore = "requires real Fabric API, runtime and release shims"]
fn a_mod_thread_reads_the_loader_and_the_detected_version() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "workerreads",
        None,
        Some((
            "fx/Workers.java",
            r#"package fx;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.DetectedVersion;
import net.minecraft.WorldVersion;
public final class Workers {
    interface Body { void run() throws Throwable; }
    private static void onThread(Body body) throws Throwable {
        Throwable[] failed = new Throwable[1];
        Thread t = new Thread(() -> { try { body.run(); } catch (Throwable e) { failed[0] = e; } });
        t.start();
        t.join();
        if (failed[0] != null) throw failed[0];
    }
    public static void loader() throws Throwable {
        FabricLoader mine = FabricLoader.getInstance();
        onThread(() -> {
            FabricLoader loader = FabricLoader.getInstance();
            if (loader != mine || !loader.isModLoaded("workerreads") || loader.isModLoaded("absent")
                    || loader.getEntrypoints("absent", Object.class).size() != 0) throw new AssertionError();
        });
    }
    public static void version() throws Throwable {
        onThread(() -> {
            String name = DetectedVersion.tryDetectVersion().name();
            if (!name.equals("26.3") || name == "26.3") throw new AssertionError(name);
        });
    }
    public static void object() throws Throwable {
        onThread(() -> {
            WorldVersion version = DetectedVersion.tryDetectVersion();
            version.name();
        });
    }
}"#,
        )),
        json!({"main":["fx.Workers::loader","fx.Workers::version","fx.Workers::object"]}),
    );
    let failures = |jar: &Path| {
        let r = server_report(&i, w.path(), &[jar]);
        let failed = strip_exact_fabric_api_strict_failures(&r);
        assert!(
            failed
                .iter()
                .all(|f| f.contains("bridge call from mod thread")),
            "{failed:?}"
        );
        failed.len()
    };
    let exact = failures(&jar);
    // B7 routes `DetectedVersion.tryDetectVersion()` through the strict game-member gate
    // (`DetectedVersion.<clinit>` is unknown under B3), so `loader` passes on the mod thread
    // while both `version` and `object` refuse on the mod thread (2 main + 2 worker entries = 4),
    // whether or not a mod jar shadows `version.json`.
    assert_eq!(exact, 4);
    let mut files = vec![("version.json".to_owned(), br#"{"name":"other"}"#.to_vec())];
    let mut archive = zip::ZipArchive::new(fs::File::open(&jar).unwrap()).unwrap();
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at).unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        files.push((entry.name().unwrap().into_owned(), bytes));
    }
    let shadowed = w.path().join("shadowed.jar");
    fs::write(&shadowed, zip(files)).unwrap();
    assert_eq!(failures(&shadowed), exact);
}

const POI_STATES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes#registerBlockStates(Lnet/minecraft/core/Holder;Ljava/util/Set;)V";

fn poi_calls(r: &Value) -> u64 {
    r["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row[0] == POI_STATES)
        .map(|row| row[1].as_u64().unwrap())
        .sum()
}

/// A mod's static `@Invoker` interface loads as on Fabric. Its proxy counts the private game
/// method and refuses, on both sides: the host never ran that method, so the call must not
/// return. Shapes the shim cannot vouch for keep Mixin's own load refusal.
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn static_invoker_proxies_refuse_at_the_call() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let header = r#"package fx.invoke;
import java.util.Set;
import net.minecraft.core.Holder;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;
"#;
    let src = w.path().join("src");
    let mut sources = Vec::new();
    for (name, body) in [
        // Balm's shape (an inflected name) and Friends and Foes' (an explicit one).
        (
            "Inflected",
            "@Invoker static void callRegisterBlockStates(Holder<?> h, Set<?> s) { throw new AssertionError(); }",
        ),
        (
            "Named",
            "@Invoker(\"registerBlockStates\") static void other(Holder<?> h, Set<?> s) { throw new AssertionError(); }",
        ),
        // No such method, and a descriptor the shim does not declare.
        (
            "Absent",
            "@Invoker(\"registerNothing\") static void other(Holder<?> h, Set<?> s) { throw new AssertionError(); }",
        ),
        (
            "Shape",
            "@Invoker(\"registerBlockStates\") static void other(Set<?> s) { throw new AssertionError(); }",
        ),
        // One unsupported method keeps the whole interface out.
        (
            "Mixed",
            "@Invoker(\"registerBlockStates\") static void other(Holder<?> h, Set<?> s) { throw new AssertionError(); }
             @Invoker(\"registerNothing\") static void nothing() { throw new AssertionError(); }",
        ),
    ] {
        sources.push(write(
            &src.join(format!("fx/invoke/{name}.java")),
            &format!("{header}@Mixin(value = PoiTypes.class, remap = false) public interface {name} {{ {body} }}"),
        ));
    }
    sources.push(write(
        &src.join("fx/Calls.java"),
        r#"package fx;
import fx.invoke.*;
public class Calls {
    // Reached only if a refused void call returned.
    private static void returned() { throw new AssertionError("invoker returned"); }
    public static void inflected() { Inflected.callRegisterBlockStates(null, null); returned(); }
    public static void named() { Named.other(null, null); returned(); }
    // The parent shim still lacks the interface Fabric adds to PoiTypes.
    public static void observed() {
        Inflected.class.isAssignableFrom(net.minecraft.world.entity.ai.village.poi.PoiTypes.class);
        returned();
    }
    public static void absent() { Absent.other(null, null); returned(); }
    public static void shape() { Shape.other(null); returned(); }
    public static void mixed() { Mixed.other(null, null); returned(); }
}"#,
    ));
    let classes = w.path().join("classes");
    javac(&i.cp, &sources, &classes);
    let jar = |file: &str, listed: &[&str], entries: &[&str], refmap: bool| {
        let mut config = json!({"required":true, "package":"fx.invoke",
            "compatibilityLevel":"JAVA_21", "mixins":listed});
        if refmap {
            config["refmap"] = json!("fx.refmap.json");
        }
        let entries: Vec<String> = entries.iter().map(|e| format!("fx.Calls::{e}")).collect();
        let mut files = vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"invokerprobe", "version":"1",
                    "mixins":["fx.invoke.json"], "entrypoints":{"main":entries}})
                .to_string()
                .into_bytes(),
            ),
            ("fx.invoke.json".to_owned(), config.to_string().into_bytes()),
            ("fx.refmap.json".to_owned(), br#"{"mappings":{}}"#.to_vec()),
        ];
        for class in listed
            .iter()
            .map(|n| format!("fx/invoke/{n}.class"))
            .chain(["fx/Calls.class".to_owned()])
        {
            let bytes = fs::read(classes.join(&class)).unwrap();
            files.push((class, bytes));
        }
        let path = w.path().join(file);
        fs::write(&path, zip(files)).unwrap();
        path
    };
    let exact = jar(
        "exact.jar",
        &["Inflected", "Named"],
        &["inflected", "named", "observed"],
        false,
    );
    for r in [
        server_report(&i, w.path(), &[&exact]),
        client_report(&i, w.path(), &[&exact]),
    ] {
        assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
        let failed = strip_exact_fabric_api_strict_failures(&r);
        assert_eq!(failed.len(), 3, "{}", r["failed"]);
        assert_eq!(poi_calls(&r), 2, "{}", r["unknown_host_calls"]);
        for source in [
            "fx/invoke/Inflected#callRegisterBlockStates",
            "fx/invoke/Named#other",
        ] {
            let refusal =
                format!("{source}: unknown value from counted host call {POI_STATES} was used");
            assert!(
                failed.iter().any(|e| e.contains(&refusal)),
                "{refusal}: {}",
                r["failed"]
            );
        }
        assert!(
            failed
                .iter()
                .any(|e| e.contains("unwoven game interface")
                    && e.contains("fx.invoke.Inflected")),
            "{}",
            r["failed"]
        );
        assert!(
            !failed.iter().any(|e| e.contains("invoker returned")),
            "{}",
            r["failed"]
        );
    }

    // Unsupported shapes, and a refmap that could rename the target, stay filtered.
    let other = jar(
        "other.jar",
        &["Absent", "Shape", "Mixed"],
        &["absent", "shape", "mixed"],
        false,
    );
    let refmap = jar(
        "refmap.jar",
        &["Inflected", "Named"],
        &["inflected", "named"],
        true,
    );
    for (path, count) in [(&other, 3), (&refmap, 2)] {
        let r = server_report(&i, w.path(), &[path]);
        assert_eq!(
            r["mixin"]["failed_transformations"], count,
            "{}",
            r["failed"]
        );
        let failed = strip_exact_fabric_api_strict_failures(&r);
        assert_eq!(failed.len(), count, "{}", r["failed"]);
        assert!(
            failed
                .iter()
                .all(|e| e.contains("IllegalClassLoadError")),
            "{}",
            r["failed"]
        );
        assert_eq!(poi_calls(&r), 0, "{}", r["unknown_host_calls"]);
    }
}

/// VillagersPlus's access widener row opens the release shim's private `getBlockStates` before
/// the class is defined, so a call reaches the bridge's route. The method reference would refuse
/// at a site the planner counts. `null` has no states, so the route counts both calls.
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn poi_block_states_row_opens_the_release_shim() {
    const STATES: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes#getBlockStates(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    // javac needs the method public, as Loom's widened jar has it.
    let stub = w.path().join("stub");
    javac(
        &i.cp,
        &[write(
            &w.path().join("stub-src/PoiTypes.java"),
            r#"package net.minecraft.world.entity.ai.village.poi;
public class PoiTypes {
    public static java.util.Set<?> getBlockStates(net.minecraft.world.level.block.Block block) { return null; }
}"#,
        )],
        &stub,
    );
    let classes = w.path().join("classes");
    javac(
        &format!("{}:{}", stub.display(), i.cp),
        &[write(
            &w.path().join("src/fx/Poi.java"),
            r#"package fx;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
public class Poi {
    public static void run() {
        java.util.function.Function<Block, Object> states = PoiTypes::getBlockStates;
        states.apply(null);
        PoiTypes.getBlockStates(null);
    }
}"#,
        )],
        &classes,
    );
    let mut metadata = json!({"schemaVersion":1, "id":"poistates", "version":"1",
        "entrypoints":{"main":["fx.Poi::run"]}});
    for widened in [true, false] {
        if widened {
            metadata["accessWidener"] = json!("poi.accesswidener");
        } else {
            metadata.as_object_mut().unwrap().remove("accessWidener");
        }
        let jar = w.path().join(format!("poi-{widened}.jar"));
        fs::write(
            &jar,
            zip(vec![
                ("fabric.mod.json".to_owned(), metadata.to_string().into_bytes()),
                (
                    "poi.accesswidener".to_owned(),
                    b"accessWidener v2 official\naccessible method net/minecraft/world/entity/ai/village/poi/PoiTypes getBlockStates (Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;\n".to_vec(),
                ),
                (
                    "fx/Poi.class".to_owned(),
                    fs::read(classes.join("fx/Poi.class")).unwrap(),
                ),
            ]),
        )
        .unwrap();
        let r = server_report(&i, w.path(), &[&jar]);
        let calls: u64 = r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row[0] == STATES)
            .map(|row| row[1].as_u64().unwrap())
            .sum();
        let failed = strip_exact_fabric_api_strict_failures(&r);
        if widened {
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(calls, 2, "{}", r["unknown_host_calls"]);
        } else {
            assert_eq!(failed.len(), 1, "{failed:?}");
            assert!(failed[0].contains("IllegalAccessError"), "{failed:?}");
            assert_eq!(calls, 0, "{}", r["unknown_host_calls"]);
        }
    }
}

/// A selected handler in `Block.registerDefaultState`, of the shape Snow! Real Magic! has: it returns
/// for a state without its own property. The guard asks the game, whose code the handler's walk does
/// not have, so the handler may change any block's default state: the constructor of every block
/// counts, with the guard and without it.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn an_unread_default_state_handler_counts_every_block() {
    let i = inputs();
    for guard in ["if (state.hasProperty(Layers.LAYERS)) ", ""] {
        let w = tempfile::tempdir().unwrap();
        let classes = w.path().join("classes");
        javac(
            &i.cp,
            &[
                write(
                    &w.path().join("src/fx/Layers.java"),
                    r#"package fx;
import net.minecraft.world.level.block.state.properties.IntegerProperty;
public interface Layers {
    IntegerProperty LAYERS = IntegerProperty.create("layers", 0, 8);
}"#,
                ),
                write(
                    &w.path().join("src/fx/mixin/BlockMixin.java"),
                    &r#"package fx.mixin;
import fx.Layers;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(value = Block.class, remap = false)
public abstract class BlockMixin {
    @Shadow private BlockState defaultBlockState;
    @Inject(method = "registerDefaultState", at = @At("RETURN"))
    private void fx$layers(BlockState state, CallbackInfo ci) {
        GUARD{ this.defaultBlockState = (BlockState) state.setValue(Layers.LAYERS, 0); }
    }
}"#
                    .replace("GUARD", guard),
                ),
                write(
                    &w.path().join("src/fx/Blocks.java"),
                    r#"package fx;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class Blocks {
    static BlockBehaviour.Properties named(String name) {
        return BlockBehaviour.Properties.of().setId(
            ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("defaults", name)));
    }
    static final class Lamp extends Block {
        Lamp(String name) { super(named(name)); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.LIT);
        }
    }
    static final class Pile extends Block {
        Pile(String name) { super(named(name)); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(Layers.LAYERS);
        }
    }
    public static void lamps() { new Lamp("first"); new Lamp("second"); }
    public static void pile() { new Pile("pile"); }
}"#,
                ),
            ],
            &classes,
        );
        let metadata = json!({"schemaVersion":1, "id":"defaults", "version":"1",
            "mixins":["defaults.mixins.json"],
            "entrypoints":{"main":["fx.Blocks::lamps", "fx.Blocks::pile"]}});
        let config = json!({"required":true, "package":"fx.mixin", "compatibilityLevel":"JAVA_21",
            "mixins":["BlockMixin"]});
        let mut files = vec![
            (
                "fabric.mod.json".to_owned(),
                metadata.to_string().into_bytes(),
            ),
            (
                "defaults.mixins.json".to_owned(),
                config.to_string().into_bytes(),
            ),
        ];
        for path in walk(&classes) {
            let name = path.strip_prefix(&classes).unwrap().to_str().unwrap();
            files.push((name.to_owned(), fs::read(&path).unwrap()));
        }
        let jar = w.path().join("defaults.jar");
        fs::write(&jar, zip(files)).unwrap();
        let r = server_report(&i, w.path(), &[&jar]);
        let counted = r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| {
                row[0]
                    == "net/minecraft/world/level/block/Block#<init>(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V"
            })
            .map_or(0, |row| row[1].as_u64().unwrap());
        assert_eq!(counted, 3, "{guard:?}: {r}");
    }
}

/// A mod whose access widener opens `TYPE_BY_STATE` and puts its own states there, as
/// VillagersPlus does. Every other use of the map, and of an unknown previous holder, refuses.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn poi_map_field_row_keeps_a_mods_own_puts() {
    const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    // javac needs the field public, as Loom's widened jar has it.
    let stub = w.path().join("stub");
    javac(
        &i.cp,
        &[write(
            &w.path().join("stub-src/PoiTypes.java"),
            r#"package net.minecraft.world.entity.ai.village.poi;
public class PoiTypes {
    public static java.util.Map<Object, Object> TYPE_BY_STATE;
}"#,
        )],
        &stub,
    );
    let classes = w.path().join("classes");
    javac(
        &format!("{}:{}", stub.display(), i.cp),
        &[write(
            &w.path().join("src/fx/Poi.java"),
            r#"package fx;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class Poi {
    static final class Stone extends Block {
        Stone(BlockBehaviour.Properties properties) { super(properties); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.LIT);
        }
    }
    static final class Held extends Holder.Reference<PoiType> {
        Held() { super(Type.STAND_ALONE, null, null, null); }
    }
    static java.util.List<BlockState> stone(String name) {
        var key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("poimap", name));
        return new Stone(BlockBehaviour.Properties.of().setId(key)).getStateDefinition().getPossibleStates();
    }
    public static void puts() {
        Object first = new Held(), second = new Held();
        var states = stone("first");
        states.forEach(state -> {
            if (PoiTypes.TYPE_BY_STATE.put(state, first) != null) throw new AssertionError("held");
        });
        if (PoiTypes.TYPE_BY_STATE.put(states.get(1), second) != first) throw new AssertionError("lost");
    }
    public static void reads() {
        PoiTypes.TYPE_BY_STATE.get(stone("second").get(0));
    }
    // The refused read left the map unseen, so the put stands and its answer is unknown.
    public static void ignored() {
        PoiTypes.TYPE_BY_STATE.put(stone("third").get(0), new Held());
    }
    public static void previous() {
        if (PoiTypes.TYPE_BY_STATE.put(stone("fourth").get(0), new Held()) == null) return;
        throw new AssertionError("answered");
    }
}"#,
        )],
        &classes,
    );
    let metadata = json!({"schemaVersion":1, "id":"poimap", "version":"1",
        "accessWidener":"poi.accesswidener",
        "entrypoints":{"main":["fx.Poi::puts", "fx.Poi::reads", "fx.Poi::ignored", "fx.Poi::previous"]}});
    let mut files = vec![
        (
            "fabric.mod.json".to_owned(),
            metadata.to_string().into_bytes(),
        ),
        (
            "poi.accesswidener".to_owned(),
            format!(
                "accessWidener v2 official\naccessible field {POI} TYPE_BY_STATE Ljava/util/Map;\n"
            )
            .into_bytes(),
        ),
    ];
    for name in ["Poi", "Poi$Stone", "Poi$Held"] {
        let name = format!("fx/{name}.class");
        let bytes = fs::read(classes.join(&name)).unwrap();
        files.push((name, bytes));
    }
    let jar = w.path().join("poimap.jar");
    fs::write(&jar, zip(files)).unwrap();
    for r in [
        server_report(&i, w.path(), &[&jar]),
        client_report(&i, w.path(), &[&jar]),
    ] {
        stops_at_block_states(&r, 4);
    }
    for r in [
        sync_report(&i, w.path(), &jar, "main", None),
        sync_report(&i, w.path(), &jar, "main-client", None),
    ] {
        let failed: Vec<&str> = r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect();
        assert_eq!(failed.len(), 2, "{failed:?}");
        assert!(
            failed[0].contains("java/util/Map#get")
                && failed[0].contains(&format!(
                    "unknown value from counted host call {POI}#TYPE_BY_STATE:Ljava/util/Map; was used"
                )),
            "{failed:?}"
        );
        assert!(
            failed[1].contains(&format!(
                "unknown value from counted host call {POI}#TYPE_BY_STATE.put("
            )),
            "{failed:?}"
        );
        let calls = r["unknown_host_calls"].as_array().unwrap();
        for (call, times) in [
            (format!("{POI}#TYPE_BY_STATE:Ljava/util/Map;"), 6),
            (
                format!(
                    "{POI}#TYPE_BY_STATE.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
                ),
                2,
            ),
            ("decaf/PoiTypes#<states not delivered>()V".to_owned(), 5),
        ] {
            assert!(calls.contains(&json!([call, times])), "{call}: {calls:?}");
        }
    }
}

/// A read of `TYPE_BY_STATE` counts, except where the mod's bytecode gives the value to one kept
/// `put` and to nothing else. The value is not the game's `HashMap`, and JDK code that gets it from
/// any other read can tell.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn poi_map_reads_count_wherever_more_than_a_kept_put_sees_the_map() {
    const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    // Each method, and how many reads it makes.
    const SEEN: [(&str, u64); 19] = [
        ("identitySet", 2),
        ("identityMap", 2),
        ("compareAndSet", 2),
        ("isInstance", 1),
        ("optional", 1),
        ("cast", 1),
        ("array", 1),
        ("checkedList", 1),
        ("getClassOf", 1),
        ("identityHash", 2),
        ("weak", 2),
        ("callback", 1),
        ("local", 1),
        ("used", 1),
        ("through", 1),
        ("chosen", 1),
        // These puts are proved, and not kept.
        ("nullHolder", 1),
        ("nested", 2),
        // The refused put left the map unseen.
        ("after", 1),
    ];
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    // javac needs the field public, as Loom's widened jar has it.
    let stub = w.path().join("stub");
    javac(
        &i.cp,
        &[write(
            &w.path().join("stub-src/PoiTypes.java"),
            r#"package net.minecraft.world.entity.ai.village.poi;
public class PoiTypes {
    public static java.util.Map<Object, Object> TYPE_BY_STATE;
}"#,
        )],
        &stub,
    );
    let classes = w.path().join("classes");
    javac(
        &format!("{}:{}", stub.display(), i.cp),
        &[
            write(
                &w.path().join("src/fx/mixin/PoiMixin.java"),
                r#"package fx.mixin;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(value = PoiTypes.class, remap = false)
public abstract class PoiMixin {
    @Inject(method = "<clinit>", at = @At("RETURN"))
    private static void fx$filled(CallbackInfo ci) {}
}"#,
            ),
            write(
                &w.path().join("src/fx/Poi.java"),
                r#"package fx;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Function;
import java.util.function.Predicate;
import java.util.function.ToIntFunction;
import java.util.stream.Stream;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class Poi {
    static final class Stone extends Block {
        Stone(BlockBehaviour.Properties properties) { super(properties); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.LIT);
        }
    }
    static final class Held extends Holder.Reference<PoiType> {
        Held() { super(Type.STAND_ALONE, null, null, null); }
    }
    static final Object HELD = new Held();
    static Object kept;
    static List<BlockState> stone(String name) {
        var key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("poiseen", name));
        return new Stone(BlockBehaviour.Properties.of().setId(key)).getStateDefinition().getPossibleStates();
    }
    static Object thrown() { throw new IllegalStateException("argument"); }

    // Five proved reads and four writes: the last put's argument throws.
    public static void puts() {
        stone("first").forEach(state -> PoiTypes.TYPE_BY_STATE.put(state, HELD));
        for (BlockState state : stone("second")) PoiTypes.TYPE_BY_STATE.put(state, new Held());
        try {
            PoiTypes.TYPE_BY_STATE.put("never", thrown());
        } catch (IllegalStateException expected) {
        }
    }

    public static void identitySet() {
        var set = Collections.newSetFromMap(new IdentityHashMap<Object, Boolean>());
        set.add(PoiTypes.TYPE_BY_STATE);
        set.add(PoiTypes.TYPE_BY_STATE);
        kept = set.size();
    }
    public static void identityMap() {
        var map = new IdentityHashMap<Object, Object>();
        map.put(PoiTypes.TYPE_BY_STATE, "");
        kept = map.containsKey(PoiTypes.TYPE_BY_STATE);
    }
    public static void compareAndSet() {
        var reference = new AtomicReference<Object>(PoiTypes.TYPE_BY_STATE);
        kept = reference.compareAndSet(PoiTypes.TYPE_BY_STATE, null);
    }
    public static void isInstance() {
        Predicate<Object> hash = HashMap.class::isInstance;
        kept = hash.test(PoiTypes.TYPE_BY_STATE);
    }
    public static void optional() {
        kept = Optional.<Object>of(PoiTypes.TYPE_BY_STATE).filter(HashMap.class::isInstance).isPresent();
    }
    public static void cast() {
        Function<Object, Object> hash = HashMap.class::cast;
        kept = hash.apply(PoiTypes.TYPE_BY_STATE);
    }
    public static void array() {
        kept = Stream.of(PoiTypes.TYPE_BY_STATE).toArray(HashMap[]::new);
    }
    @SuppressWarnings({"unchecked", "rawtypes"})
    public static void checkedList() {
        List list = Collections.checkedList(new ArrayList<HashMap>(), HashMap.class);
        list.add(PoiTypes.TYPE_BY_STATE);
    }
    public static void getClassOf() {
        Function<Object, Object> type = Object::getClass;
        kept = type.apply(PoiTypes.TYPE_BY_STATE);
    }
    public static void identityHash() {
        ToIntFunction<Object> hash = System::identityHashCode;
        kept = hash.applyAsInt(PoiTypes.TYPE_BY_STATE) == hash.applyAsInt(PoiTypes.TYPE_BY_STATE);
    }
    public static void weak() {
        var reference = new WeakReference<Object>(PoiTypes.TYPE_BY_STATE);
        kept = reference.refersTo(PoiTypes.TYPE_BY_STATE);
    }
    // Never run, so nothing else would count it.
    public static void callback() {
        Map<Object, Object> map = PoiTypes.TYPE_BY_STATE;
        kept = (Runnable) () -> map.put("never", HELD);
    }
    public static void local() {
        var map = PoiTypes.TYPE_BY_STATE;
        map.put(stone("third").getFirst(), HELD);
    }
    public static void used() {
        if (PoiTypes.TYPE_BY_STATE.put(stone("fourth").getFirst(), HELD) != null) throw new AssertionError();
    }
    public static void through() {
        Objects.requireNonNull(PoiTypes.TYPE_BY_STATE).put(stone("fifth").getFirst(), HELD);
    }
    public static void chosen() {
        (kept == HELD ? new HashMap<Object, Object>() : PoiTypes.TYPE_BY_STATE).put(stone("sixth").getFirst(), HELD);
    }

    public static void nullHolder() { PoiTypes.TYPE_BY_STATE.put(stone("seventh").getFirst(), null); }
    public static void nested() { PoiTypes.TYPE_BY_STATE.put(stone("eighth").getFirst(), PoiTypes.TYPE_BY_STATE); }
    public static void after() { PoiTypes.TYPE_BY_STATE.put(stone("ninth").getFirst(), HELD); }
}"#,
            ),
        ],
        &classes,
    );
    // The jar with these entrypoints, and with the Mixin if asked.
    let jar = |name: &str, entrypoints: &[&str], mixin: bool| {
        let named: Vec<String> = entrypoints
            .iter()
            .map(|method| format!("fx.Poi::{method}"))
            .collect();
        let mut metadata = json!({"schemaVersion":1, "id":"poiseen", "version":"1",
            "accessWidener":"poi.accesswidener", "entrypoints":{"main":named}});
        let config = json!({"required":true, "package":"fx.mixin", "compatibilityLevel":"JAVA_21",
            "mixins":["PoiMixin"]});
        if mixin {
            metadata["mixins"] = json!(["poiseen.mixins.json"]);
        }
        let mut files = vec![
            ("fabric.mod.json".to_owned(), metadata.to_string().into_bytes()),
            (
                "poi.accesswidener".to_owned(),
                format!("accessWidener v2 official\naccessible field {POI} TYPE_BY_STATE Ljava/util/Map;\n")
                    .into_bytes(),
            ),
        ];
        let mut names = vec!["Poi", "Poi$Stone", "Poi$Held"];
        if mixin {
            files.push((
                "poiseen.mixins.json".to_owned(),
                config.to_string().into_bytes(),
            ));
            names.push("mixin/PoiMixin");
        }
        for name in names {
            let name = format!("fx/{name}.class");
            let bytes = fs::read(classes.join(&name)).unwrap();
            files.push((name, bytes));
        }
        let path = w.path().join(name);
        fs::write(&path, zip(files)).unwrap();
        path
    };
    let count = |r: &Value, call: &str| {
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[0] == call)
            .map_or(0, |row| row[1].as_u64().unwrap())
    };
    let read = format!("{POI}#TYPE_BY_STATE:Ljava/util/Map;");
    let states = "decaf/PoiTypes#<states not delivered>()V";

    let puts = jar("puts.jar", &["puts"], false);
    for r in [
        server_report(&i, w.path(), &[&puts]),
        client_report(&i, w.path(), &[&puts]),
    ] {
        stops_at_block_states(&r, 1);
    }
    for r in [
        sync_report(&i, w.path(), &puts, "main", None),
        sync_report(&i, w.path(), &puts, "main-client", None),
    ] {
        assert_eq!(r["failed"], json!([]), "{r}");
        assert_eq!((count(&r, &read), count(&r, states)), (0, 4), "{r}");
    }
    // Without the guards nothing refuses a placeholder, so the read says it. It answers null.
    let r = sync_report(
        &i,
        w.path(),
        &puts,
        "main-client",
        Some("-Ddecaf.placeholders.unguarded=true"),
    );
    assert_eq!((count(&r, &read), count(&r, states)), (1, 0), "{r}");
    // An unread Mixin on `PoiTypes`: the first put is not kept.
    let mixed = jar("mixed.jar", &["puts"], true);
    let r = sync_report(&i, w.path(), &mixed, "main", None);
    assert_eq!((count(&r, &read), count(&r, states)), (1, 0), "{r}");

    // Every one alone, so that none hides another.
    let mut wrong = Vec::new();
    for (method, reads) in SEEN {
        if method == "after" {
            continue;
        }
        let seen = jar("seen.jar", &["puts", method], false);
        let r = sync_report(&i, w.path(), &seen, "main", None);
        let found = count(&r, &read);
        if found != reads {
            wrong.push(format!("{method}: {found}, not {reads}: {}", r["failed"]));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let all: Vec<&str> = std::iter::once("puts")
        .chain(SEEN.map(|(method, _)| method))
        .collect();
    let r = sync_report(&i, w.path(), &jar("all.jar", &all, false), "main", None);
    let total: u64 = SEEN.iter().map(|(_, reads)| reads).sum();
    assert_eq!(count(&r, &read), total, "{}", r["failed"]);
}

/// `PoiTypes.register` (Magnum Torch, through Puzzles Lib) and Fabric API's `PoiHelper.register`
/// (Chef's Delight, and Beautify with the states themselves) on a mod's own blocks. The map's puts hand back what the calls left there.
#[test]
#[ignore = "requires Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn poi_type_registrations_keep_the_registrys_holder_and_every_state() {
    const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    // The release shim opens `register`, but not the field.
    let stub = w.path().join("stub");
    javac(
        &i.cp,
        &[write(
            &w.path().join("stub-src/PoiTypes.java"),
            r#"package net.minecraft.world.entity.ai.village.poi;
import java.util.Map;
import java.util.Set;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.state.BlockState;
public class PoiTypes {
    public static Map<Object, Object> TYPE_BY_STATE;
    public static PoiType register(Registry<PoiType> registry, ResourceKey<PoiType> key,
            Set<BlockState> states, int maxTickets, int validRange) { return null; }
}"#,
        )],
        &stub,
    );
    let classes = w.path().join("classes");
    javac(
        &format!("{}:{}", stub.display(), i.cp),
        &[write(
            &w.path().join("src/fx/Poi.java"),
            r#"package fx;
import com.google.common.collect.ImmutableSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import net.fabricmc.fabric.api.object.builder.v1.world.poi.PoiHelper;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class Poi {
    static final class Stone extends Block {
        Stone(BlockBehaviour.Properties properties) { super(properties); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.LIT);
        }
    }
    static final class Held extends Holder.Reference<PoiType> {
        Held() { super(Type.STAND_ALONE, null, null, null); }
    }
    static Identifier id(String name) { return Identifier.fromNamespaceAndPath("poireg", name); }
    static ResourceKey<PoiType> key(String name) {
        return ResourceKey.create(Registries.POINT_OF_INTEREST_TYPE, id(name));
    }
    static Block stone(String name) {
        return new Stone(BlockBehaviour.Properties.of().setId(ResourceKey.create(Registries.BLOCK, id(name))));
    }
    static List<BlockState> states(Block block) { return block.getStateDefinition().getPossibleStates(); }
    static PoiType register(String name, Set<BlockState> states) {
        return PoiTypes.register(BuiltInRegistries.POINT_OF_INTEREST_TYPE, key(name), states, 2, 3);
    }
    static void check(boolean held, String what) { if (!held) throw new AssertionError(what); }
    // The registry's own holder, which it hands out again as the same object.
    static Object holder(String name) {
        var holder = BuiltInRegistries.POINT_OF_INTEREST_TYPE.getOrThrow(key(name));
        check(holder == BuiltInRegistries.POINT_OF_INTEREST_TYPE.getOrThrow(key(name)), "holder " + name);
        return holder;
    }
    static void held(BlockState state, Object holder, String what) {
        check(PoiTypes.TYPE_BY_STATE.put(state, new Held()) == holder, what);
    }
    public static void registers() {
        var states = states(stone("one"));
        PoiType type = register("one", ImmutableSet.copyOf(states));
        check(type.matchingStates().size() == 2 && type.is(states.get(0)) && type.is(states.get(1)), "states");
        check(type.maxTickets() == 2 && type.validRange() == 3, "numbers");
        check(BuiltInRegistries.POINT_OF_INTEREST_TYPE.getValue(id("one")) == type, "registered type");
        for (BlockState state : states) held(state, holder("one"), "one");
    }
    public static void helper() {
        Block first = stone("first"), second = stone("second");
        PoiType type = PoiHelper.register(id("helper"), 4, 5, first, second, first);
        check(type.matchingStates().size() == 4, "helper states");
        check(type.maxTickets() == 4 && type.validRange() == 5, "helper numbers");
        check(BuiltInRegistries.POINT_OF_INTEREST_TYPE.getValue(id("helper")) == type, "helper type");
        for (BlockState state : states(first)) held(state, holder("helper"), "first");
        for (BlockState state : states(second)) held(state, holder("helper"), "second");
    }
    // Beautify and Better Archeology pass the states themselves.
    public static void given() {
        var states = states(stone("given"));
        PoiType type = PoiHelper.register(id("given"), 6, 7, ImmutableSet.copyOf(states));
        check(type.matchingStates().equals(Set.copyOf(states)), "given states");
        check(type.maxTickets() == 6 && type.validRange() == 7, "given numbers");
        check(BuiltInRegistries.POINT_OF_INTEREST_TYPE.getValue(id("given")) == type, "given type");
        for (BlockState state : states) held(state, holder("given"), "given");
    }
    // The second type is registered, takes the state before the duplicate and the duplicate, and
    // never reaches the last one.
    public static void twice() {
        var old = states(stone("old"));
        var fresh = states(stone("fresh"));
        register("old", Set.of(old.get(0)));
        var mixed = new LinkedHashSet<BlockState>(List.of(fresh.get(0), old.get(0), fresh.get(1)));
        boolean threw = false;
        try {
            register("fresh", mixed);
        } catch (Throwable duplicate) {
            threw = true;
        }
        check(threw, "a second type was accepted");
        held(fresh.get(0), holder("fresh"), "before the duplicate");
        held(old.get(0), holder("fresh"), "the duplicate");
        held(fresh.get(1), null, "after the duplicate");
    }
    // An iterable of the mod's own runs the mod's code in the game. The host counts the call.
    public static void own() {
        var states = states(stone("own"));
        PoiHelper.register(id("own"), 1, 1, (Iterable<BlockState>) states::iterator).maxTickets();
        throw new AssertionError("answered");
    }
    // The game throws on a second registration of a key. The host counts it, and the map is unseen.
    public static void again() {
        register("one", Set.copyOf(states(stone("again"))));
        if (PoiTypes.TYPE_BY_STATE.put(states(stone("last")).get(0), new Held()) == null) return;
        throw new AssertionError("answered");
    }
}"#,
        )],
        &classes,
    );
    let metadata = |methods: &[&str]| {
        let named: Vec<String> = methods.iter().map(|m| format!("fx.Poi::{m}")).collect();
        json!({"schemaVersion":1, "id":"poireg", "version":"1",
            "accessWidener":"poi.accesswidener", "entrypoints":{"main":named}})
    };
    // `helper`, `given` and `own` call Fabric API.
    let every = metadata(&["registers", "helper", "given", "own", "twice", "again"]);
    let vanilla = metadata(&["registers", "twice", "again"]);
    let mut files = vec![(
        "poi.accesswidener".to_owned(),
        format!(
            "accessWidener v2 official\naccessible field {POI} TYPE_BY_STATE Ljava/util/Map;\n"
        )
        .into_bytes(),
    )];
    for name in ["Poi", "Poi$Stone", "Poi$Held"] {
        let name = format!("fx/{name}.class");
        let bytes = fs::read(classes.join(&name)).unwrap();
        files.push((name, bytes));
    }
    let [every, vanilla] =
        [("poireg.jar", every), ("poivanilla.jar", vanilla)].map(|(name, metadata)| {
            let jar = w.path().join(name);
            let mut files = files.clone();
            files.push((
                "fabric.mod.json".to_owned(),
                metadata.to_string().into_bytes(),
            ));
            fs::write(&jar, zip(files)).unwrap();
            jar
        });
    for r in [
        server_report(&i, w.path(), &[&every]),
        client_report(&i, w.path(), &[&every]),
    ] {
        stops_at_block_states(&r, 6);
    }
    for r in [
        sync_report(&i, w.path(), &vanilla, "main", None),
        sync_report(&i, w.path(), &vanilla, "main-client", None),
    ] {
        let failed: Vec<&str> = r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|text| text.as_str().unwrap())
            .collect();
        assert_eq!(failed.len(), 2, "{failed:?}");
        // The duplicate's text is not supported yet (`balm_poi_invoker_records_a_mods_own_states`).
        assert!(failed[0].contains("StateHolder#toString"), "{failed:?}");
        assert!(
            failed[1].contains(&format!("{POI}#TYPE_BY_STATE.put(")),
            "{failed:?}"
        );
        let calls: Vec<(&str, u64)> = r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row[0].as_str().unwrap(), row[1].as_u64().unwrap()))
            .filter(|(call, _)| call.contains("/poi/Poi") || call.contains("decaf/PoiTypes#"))
            .collect();
        let register = format!(
            "{POI}#register(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/util/Set;II)Lnet/minecraft/world/entity/ai/village/poi/PoiType;"
        );
        let put = format!(
            "{POI}#TYPE_BY_STATE.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
        );
        let read = format!("{POI}#TYPE_BY_STATE:Ljava/util/Map;");
        let mut wanted = vec![
            // Three answered registrations and six puts.
            ("decaf/PoiTypes#<states not delivered>()V", 9),
            ("decaf/PoiTypes#<type not delivered>()V", 3),
            (read.as_str(), 6),
            (register.as_str(), 1),
            (put.as_str(), 1),
        ];
        wanted.sort_unstable();
        let mut calls = calls;
        calls.sort_unstable();
        assert_eq!(calls, wanted, "{}", r["unknown_host_calls"]);
    }
}

/// A jar with Balm 26.3.0.4's original `PoiTypesAccessor` alone.
fn balm_poi_accessor(work: &Path) -> PathBuf {
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let name = "net/blay09/mods/balm/fabric/internal/mixin/PoiTypesAccessor.class";
    let mut bytes = Vec::new();
    ZipArchive::new(fs::File::open(dir.join("balm-fabric-26.3-26.3.0.4.jar")).unwrap())
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let config = "balm.fabric.mixins.json";
    let balm = work.join("balm.jar");
    fs::write(
        &balm,
        zip(vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"balm", "version":"1", "mixins":[config]})
                    .to_string()
                    .into_bytes(),
            ),
            (
                config.to_owned(),
                json!({"required":true, "package":"net.blay09.mods.balm.fabric.internal.mixin",
                    "compatibilityLevel":"JAVA_21", "mixins":["PoiTypesAccessor"]})
                .to_string()
                .into_bytes(),
            ),
            (name.to_owned(), bytes),
        ]),
    )
    .unwrap();
    balm
}

/// Balm 26.3.0.4's original `PoiTypesAccessor`, which Waystones reaches when it registers its
/// point of interest.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims"]
fn balm_poi_invoker_refuses_at_the_call() {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let balm = balm_poi_accessor(w.path());
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", balm.display()));
    let probe = fixture_mod(
        w.path(),
        &i,
        "poiprobe",
        None,
        Some((
            "fx/Access.java",
            r#"package fx;
import net.blay09.mods.balm.fabric.internal.mixin.PoiTypesAccessor;
public class Access {
    public static void states() { PoiTypesAccessor.callRegisterBlockStates(null, null); }
}"#,
        )),
        json!({"main":["fx.Access::states"]}),
    );
    i.cp = runtime;
    let r = client_report(&i, w.path(), &[&balm, &probe]);
    assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
    let failed = strip_exact_fabric_api_strict_failures(&r);
    assert_eq!(failed.len(), 1, "{}", r["failed"]);
    assert!(failed[0].contains(POI_STATES), "{}", r["failed"]);
    assert_eq!(poi_calls(&r), 1, "{}", r["unknown_host_calls"]);
}

/// The same accessor with states of the mod's own block, as Balm's registrar passes them. The
/// call returns, and what the live world does not get is counted under its own key.
/// The separate duplicate probe reaches the unsupported text needed for the exception.
/// Even a caught refusal must be reported as a failure of that entrypoint.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/state/BlockBehaviour$Properties#of()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"]
fn balm_poi_invoker_records_a_mods_own_states() {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let balm = balm_poi_accessor(w.path());
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", balm.display()));
    let probe = fixture_mod(
        w.path(),
        &i,
        "poiprobe",
        None,
        Some((
            "fx/Access.java",
            r#"package fx;
import java.util.Set;
import net.blay09.mods.balm.fabric.internal.mixin.PoiTypesAccessor;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class Access {
    static final class Stone extends Block {
        Stone(BlockBehaviour.Properties properties) { super(properties); }
        @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.LIT);
        }
    }
    static final class Held extends Holder.Reference<PoiType> {
        Held() { super(Type.STAND_ALONE, null, null, null); }
    }
    static Set<BlockState> stone(String name) {
        var key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("poiprobe", name));
        var block = new Stone(BlockBehaviour.Properties.of().setId(key));
        return new PoiType(Set.copyOf(block.getStateDefinition().getPossibleStates()), 1, 1).matchingStates();
    }
    public static void states() {
        PoiTypesAccessor.callRegisterBlockStates(new Held(), stone("first"));
        PoiTypesAccessor.callRegisterBlockStates(new Held(), stone("second"));
    }
    public static void twice() {
        var states = stone("third");
        PoiTypesAccessor.callRegisterBlockStates(new Held(), states);
        for (int again = 0; again < 2; again++) {
            boolean threw = false;
            try {
                PoiTypesAccessor.callRegisterBlockStates(new Held(), states);
            } catch (Throwable duplicate) {
                threw = true;
            }
            if (!threw) throw new AssertionError("a second type was accepted");
        }
    }
}"#,
        )),
        json!({"main":["fx.Access::states", "fx.Access::twice"]}),
    );
    i.cp = runtime;
    for r in [
        server_report(&i, w.path(), &[&balm, &probe]),
        client_report(&i, w.path(), &[&balm, &probe]),
    ] {
        assert_eq!(
            r["failed"],
            json!([
                "main fx.Access: counted opaque result: net/minecraft/world/level/block/state/StateHolder#toString()Ljava/lang/String;"
            ])
        );
        assert!(r["unknown_host_calls"].as_array().unwrap().contains(&json!(["net/minecraft/world/level/block/state/StateHolder#toString()Ljava/lang/String;", 2])),"{}", r["unknown_host_calls"]);
        assert_eq!(poi_calls(&r), 0, "{}", r["unknown_host_calls"]);
        assert!(
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .contains(&json!(["decaf/PoiTypes#<states not delivered>()V", 5])),
            "{}",
            r["unknown_host_calls"]
        );
    }
}

const PACK: &str = "net/fabricmc/fabric/impl/resource/pack/ModNioPackResources";
const PACK_CREATE: &str = "net/fabricmc/fabric/impl/resource/pack/ModNioPackResources#create(Ljava/lang/String;Lnet/fabricmc/loader/api/ModContainer;Ljava/lang/String;Lnet/minecraft/server/packs/PackType;Lnet/fabricmc/fabric/api/resource/v1/pack/PackActivationType;Z)Lnet/fabricmc/fabric/impl/resource/pack/ModNioPackResources;";

/// The pack probe's launch, with a pack folder in its jar and maybe a Mixin.
fn pack_files(label: &str, entry: &str, plugin: Option<&str>) -> Launch {
    let inputs = inputs();
    let work = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        work.path(),
        &inputs,
        "packfixture",
        plugin,
        Some((
            "fx/PackFilesProbe.java",
            include_str!("fixtures/PackFilesProbe.java"),
        )),
        json!({"main":[entry]}),
    );
    add_pack(&jar, &[]);
    launch_report(&inputs, work.path(), label, &inputs.api, &jar, "fabric")
}

/// Adds the probes' pack folder, and `more`, to `jar`.
fn add_pack(jar: &Path, more: &[(&str, &str)]) {
    let mut files = Vec::new();
    {
        let mut archive = ZipArchive::new(fs::File::open(jar).unwrap()).unwrap();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            files.push((entry.name().unwrap().into_owned(), bytes));
        }
    }
    for (name, text) in [
        ("packs/one/pack.mcmeta", "{\"pack\":1}"),
        ("packs/one/data/ns/k/a.json", "pack a"),
        ("packs/one/data/ns/k/sub/c.json", "pack c"),
        ("data/ns/k/a.json", "mod a"),
        ("data/ns/k/b.json", "mod b"),
    ]
    .iter()
    .chain(more)
    {
        files.push(((*name).to_owned(), text.as_bytes().to_vec()));
    }
    fs::write(jar, zip(files)).unwrap();
}

const FUSION_PACK: &str = "com.supermartijn642.fusion.mixin.fabric.ModNioPackResourcesMixin";
const ACCESSOR_PACK: &str = "team.creative.creativecore.mixin.ModNioResourcePackAccessor";

/// The client report of the pack probe beside the 198 pack's own two mixins on the pack class.
/// `edit` changes Fusion's mixin, `third` puts one more mixin there, and `more` adds files to the
/// probe's jar.
fn pack_mixins(edit: bool, third: bool, more: &[(&str, &str)]) -> Value {
    let probe = (
        "fx/PackMixinsProbe.java",
        include_str!("fixtures/PackMixinsProbe.java"),
    );
    pack_mixins_probe(
        edit.then_some(FUSION_MIXIN_EDIT),
        third.then_some(PACK),
        more,
        probe,
        "fx.PackMixinsProbe",
    )
}

/// Fusion's mixin then looks for another file. Its name, shape and target stay the same.
const FUSION_MIXIN_EDIT: (&str, &str) = ("/ModNioPackResourcesMixin.class", "pack.mcmeta");

/// [`pack_mixins`] with the entrypoint `entry` of another probe. It is compiled against the real
/// Resource Loader module, which has members the shims lack. `edit` changes the first letter of a
/// text in one class of Fusion, and `third` puts one more mixin on that type.
fn pack_mixins_probe(
    edit: Option<(&str, &str)>,
    third: Option<&str>,
    more: &[(&str, &str)],
    source: (&str, &str),
    entry: &str,
) -> Value {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let runtime = i.cp.clone();
    let mut mods = Vec::new();
    for (id, file, config, prefixes, body) in [
        (
            "creativecore",
            "CreativeCore_FABRIC_v2.14.25_mc26.3.jar",
            "creativecore.fabric.mixins.json",
            &["team/creative/creativecore/mixin/ModNioResourcePackAccessor.class"][..],
            json!({"required":true, "package":"team.creative.creativecore.mixin",
                "compatibilityLevel":"JAVA_21", "minVersion":"0.8",
                "mixins":["ModNioResourcePackAccessor"]}),
        ),
        (
            "fusion",
            "fusion-1.3.17-fabric-mc26.3.jar",
            "fusion.mixins.json",
            &[
                "com/supermartijn642/fusion/mixin/FusionMixinPlugin.class",
                "com/supermartijn642/fusion/mixin/fabric/ModNioPackResourcesMixin.class",
                "com/supermartijn642/fusion/resources/FusionPackMetadata",
                "com/supermartijn642/fusion/util/CodecHelper",
            ][..],
            json!({"required":true, "package":"com.supermartijn642.fusion.mixin",
                "compatibilityLevel":"JAVA_17", "minVersion":"0.8",
                "plugin":"com.supermartijn642.fusion.mixin.FusionMixinPlugin",
                "client":["fabric.ModNioPackResourcesMixin"], "injectors":{"defaultRequire":1}}),
        ),
    ] {
        let meta = json!({"schemaVersion":1, "id":id, "version":"1", "mixins":[config]});
        let mut files = vec![
            ("fabric.mod.json".to_owned(), meta.to_string().into_bytes()),
            (config.to_owned(), body.to_string().into_bytes()),
        ];
        let mut archive = ZipArchive::new(fs::File::open(dir.join(file)).unwrap()).unwrap();
        for n in 0..archive.len() {
            let mut entry = archive.by_index(n).unwrap();
            let name = entry.name().unwrap().into_owned();
            if !name.ends_with(".class") || !prefixes.iter().any(|p| name.starts_with(p)) {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if let Some((_, text)) = edit.filter(|(class, _)| name.ends_with(class)) {
                let at = bytes.windows(text.len()).position(|v| v == text.as_bytes());
                bytes[at.unwrap()] = b'X';
            }
            files.push((name, bytes));
        }
        assert!(files.len() > 2, "{file}");
        let path = w.path().join(format!("{id}.jar"));
        fs::write(&path, zip(files)).unwrap();
        i.cp.push_str(&format!(":{}", path.display()));
        mods.push(path);
    }
    let plugin = third.map(|target| format!("mixin {}", target.replace('/', ".")));
    i.cp = format!("{}:{}", resource_loader(&i, w.path()).display(), i.cp);
    let probe = fixture_mod(
        w.path(),
        &i,
        "packfixture",
        plugin.as_deref(),
        Some(source),
        json!({"main":[entry]}),
    );
    i.cp = runtime;
    add_pack(&probe, more);
    client_report(&i, w.path(), &[&mods[0], &mods[1], &probe])
}

/// The probe's own failure rows, and the calls counted for the pack class.
fn pack_rows(r: &Value) -> (Vec<&str>, Vec<(&str, u64)>) {
    let failed = r["failed"].as_array().unwrap().iter();
    let calls = r["unknown_host_calls"].as_array().unwrap().iter();
    (
        failed
            .filter_map(Value::as_str)
            .filter(|row| row.contains("fx.PackMixinsProbe"))
            .collect(),
        calls
            .map(|row| (row[0].as_str().unwrap(), row[1].as_u64().unwrap()))
            .filter(|(member, _)| member.starts_with(PACK))
            .collect(),
    )
}

/// Whether the probe's entrypoint `class` failed, and with `why`.
fn pack_failure(launch: &Launch, class: &str, why: &str) -> bool {
    launch.report["failed"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .any(|row| row.contains(class) && row.contains(why))
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn pack_files_read_the_mods_own_folder() {
    let l = pack_files("packfiles", "fx.PackFilesProbe", None);
    assert!(
        !pack_failure(&l, "fx.PackFilesProbe", ""),
        "{:?}",
        l.report["failed"]
    );
    // Three calls, one pack. Nothing hands that pack to the game, so it counts.
    assert_eq!(l.counted(PACK_CREATE), 1, "{}", l.report);
    for row in l.report["unknown_host_calls"].as_array().unwrap() {
        let member = row[0].as_str().unwrap();
        assert!(
            member == PACK_CREATE
                || !member.starts_with(PACK)
                    && !member.starts_with("net/minecraft/server/packs/Pack")
                    && !member.starts_with("net/minecraft/server/packs/resources/IoSupplier")
                    && !member.starts_with("net/minecraft/util/FileUtil")
                    && !member.starts_with("java/nio/file/Files#walkFileTree"),
            "{member}"
        );
    }
}

/// The pack's visitor may call `SimpleFileVisitor`'s constructor. A mod's own still may not.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_mods_own_file_visitor_stays_refused() {
    let class = "fx.PackFilesProbe$OwnVisitor";
    let l = pack_files("ownvisitor", class, None);
    assert!(
        pack_failure(&l, class, "java/nio/file/SimpleFileVisitor#<init>()V"),
        "{:?}",
        l.report["failed"]
    );
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_packs_location_counts_and_refuses() {
    let class = "fx.PackFilesProbe$Location";
    let l = pack_files("packlocation", class, None);
    assert!(
        pack_failure(&l, class, "ModNioPackResources#location"),
        "{:?}",
        l.report["failed"]
    );
    let member = format!("{PACK}#location()Lnet/minecraft/server/packs/PackLocationInfo;");
    assert_eq!(l.counted(&member), 1, "{}", l.report);
    assert_eq!(l.counted(PACK_CREATE), 1, "{}", l.report);
}

/// CristelLib's bootstrap in the 198 pack: Fusion and CreativeCore both have a mixin on the pack
/// class. Both stay applied. The pack is still not delivered, so `create` counts.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_packs_two_pinned_mixins_stay_applied() {
    let r = pack_mixins(false, false, &[]);
    let (failed, counted) = pack_rows(&r);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(counted, [(PACK_CREATE, 1)]);
    assert_eq!(r["mixin"]["failed_transformations"], 0);
}

/// Fusion's own handler runs: with a `pack.mcmeta` in the mod's root it asks the game's
/// `ResourceMetadata` for its section. The game would run Fusion's codec on one, which has no
/// answer here. An unapplied handler would make the pack.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims"]
fn fusions_pack_handler_runs_and_its_metadata_read_is_not_guessed() {
    let r = pack_mixins(
        false,
        false,
        &[(
            "pack.mcmeta",
            "{\"fusion\":{\"overrides_folder\":\"packs/one\"}}",
        )],
    );
    let (failed, counted) = pack_rows(&r);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(
        failed[0].contains("ResourceMetadata#getSection: a fusion section"),
        "{failed:?}"
    );
    assert_eq!(sign_count(&r, METADATA_SECTION), 1);
    assert_eq!(sign_count(&r, METADATA_READ), 0);
    assert!(counted.is_empty(), "{counted:?}");
}

/// Other bytes under Fusion's name, or a third mixin, refuse the class and name every mixin on it.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims"]
fn an_unpinned_mixin_beside_the_pinned_ones_refuses_the_pack_files() {
    for (edit, third) in [(true, false), (false, true)] {
        let r = pack_mixins(edit, third, &[]);
        let (failed, counted) = pack_rows(&r);
        let more = if third { ", fx.mixin.LookupMixin" } else { "" };
        let why = format!("may change {PACK} ({FUSION_PACK}{more}, {ACCESSOR_PACK})");
        assert!(
            failed.len() == 1 && failed[0].contains(&why),
            "{edit} {third}: {failed:?}"
        );
        let load = format!("{PACK}#<load>()V");
        assert!(
            counted.iter().any(|(member, _)| *member == load),
            "{counted:?}"
        );
        assert!(
            counted.iter().all(|(member, _)| *member != PACK_CREATE),
            "{counted:?}"
        );
    }
}

/// A Mixin on the pack class, or on a type whose body the pack class folds, refuses the class.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_mixin_on_the_pack_files_refuses_them() {
    for (label, target) in [
        ("packmixin", PACK),
        ("packtypemixin", "net/minecraft/server/packs/PackType"),
        (
            "packdefaultsmixin",
            "net/fabricmc/fabric/impl/resource/pack/ModPackResourcesUtil",
        ),
    ] {
        let plugin = format!("mixin {}", target.replace('/', "."));
        let l = pack_files(label, "fx.PackFilesProbe", Some(&plugin));
        assert!(
            pack_failure(&l, "fx.PackFilesProbe", &format!("may change {target}")),
            "{label}: {:?}",
            l.report["failed"]
        );
        assert_eq!(l.counted(PACK_CREATE), 0, "{label}");
    }
}

const BUILTIN_PACK: &str = "net/fabricmc/fabric/api/resource/v1/ResourceLoader#registerBuiltinPack(Lnet/minecraft/resources/Identifier;Ljava/lang/String;Lnet/fabricmc/loader/api/ModContainer;Lnet/minecraft/network/chat/Component;Lnet/fabricmc/fabric/api/resource/v1/pack/PackActivationType;)Z";
const BUILTIN_PROBE: (&str, &str) = (
    "fx/BuiltinPacksProbe.java",
    include_str!("fixtures/BuiltinPacksProbe.java"),
);
/// The probe's folders. The first is Enchanting Infuser's shape.
const BUILTIN_FOLDERS: [(&str, &str); 6] = [
    (
        "data/packfixture/datapacks/treasure/pack.mcmeta",
        "{\"pack\":1}",
    ),
    (
        "data/packfixture/datapacks/treasure/data/ns/tags/enchantment/a.json",
        "{}",
    ),
    ("packs/assets/assets/ns/a.json", "{}"),
    ("packs/both/assets/ns/a.json", "{}"),
    ("packs/both/data/ns/a.json", "{}"),
    ("packs/empty/pack.mcmeta", "{\"pack\":1}"),
];

const RESOURCE_MODULE: &str = "META-INF/jars/fabric-resource-loader-v1-3.1.2+5d24f3835d.jar";

/// Fabric API's own Resource Loader module, out of the pinned jar.
fn resource_loader(i: &Inputs, work: &Path) -> PathBuf {
    let mut bytes = Vec::new();
    ZipArchive::new(fs::File::open(&i.api).unwrap())
        .unwrap()
        .by_name(RESOURCE_MODULE)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let path = work.join("resource-loader.jar");
    fs::write(&path, bytes).unwrap();
    path
}

// Modify the class that Fabric actually selects. A second copy in the fixture
// can lose the loader's resource ordering and exercise the original bytes.
fn replace_pack_entry(bytes: Vec<u8>, name: &str, change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut files = Vec::new();
    for n in 0..archive.len() {
        let mut entry = archive.by_index(n).unwrap();
        if entry.is_dir() {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        files.push((entry.name().unwrap().into_owned(), data));
    }
    let mut matches = files.iter_mut().filter(|(key, _)| key == name);
    change(&mut matches.next().expect("missing pinned file").1);
    assert!(matches.next().is_none());
    zip(files)
}

/// The built-in pack probe with an optional Mixin or a changed selected module class.
fn builtin_packs(
    label: &str,
    entries: &[&str],
    target: Option<&str>,
    changed: Option<&str>,
) -> Launch {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let runtime = i.cp.clone();
    let module = resource_loader(&i, w.path());
    i.cp = format!("{}:{runtime}", module.display());
    let plugin = target.map(|target| format!("mixin {}", target.replace('/', ".")));
    let entries: Vec<String> = entries
        .iter()
        .map(|entry| format!("fx.BuiltinPacksProbe::{entry}"))
        .collect();
    let jar = fixture_mod(
        w.path(),
        &i,
        "packfixture",
        plugin.as_deref(),
        Some(BUILTIN_PROBE),
        json!({"main":entries}),
    );
    i.cp = runtime;
    add_pack(&jar, &BUILTIN_FOLDERS);
    if let Some(owner) = changed {
        let api = replace_pack_entry(fs::read(&i.api).unwrap(), RESOURCE_MODULE, |module| {
            *module =
                replace_pack_entry(std::mem::take(module), &format!("{owner}.class"), |bytes| {
                    // Change only the SourceFile name, keeping the class loadable.
                    let source = b"ResourceLoaderImpl.java";
                    let at = bytes
                        .windows(source.len())
                        .position(|w| w == source)
                        .unwrap();
                    bytes[at] = b'X';
                });
        });
        i.api = w.path().join("changed-fabric-api.jar");
        fs::write(&i.api, api).unwrap();
    }
    launch_report(&i, w.path(), label, &i.api, &jar, "fabric")
}

/// The built-in pack probe's failure rows.
fn builtin_failures(r: &Value) -> Vec<&str> {
    let failed = r["failed"].as_array().unwrap().iter();
    failed
        .filter_map(Value::as_str)
        .filter(|row| row.contains("fx.BuiltinPacksProbe"))
        .collect()
}

/// Fabric's answers, with one count for each pack that the game's repository never gets.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_sub_path_pack_is_answered_and_each_pack_counts() {
    for (label, entries, packs) in [
        ("builtindata", &["data"][..], 1),
        ("builtinnone", &["none"][..], 0),
        ("builtinall", &["data", "more", "none"][..], 4),
    ] {
        let l = builtin_packs(label, entries, None, None);
        let failed = builtin_failures(&l.report);
        assert!(failed.is_empty(), "{label}: {failed:?}");
        assert_eq!(l.counted(BUILTIN_PACK), packs, "{label}");
        assert_eq!(l.counted(PACK_CREATE), packs, "{label}");
    }
}

/// None of these is answered, and none runs the mod's own container or name.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_sub_path_pack_with_other_operands_is_refused() {
    for (entry, why, counts) in [
        ("nullPath", "a null argument", 1),
        ("nullName", "a null argument", 1),
        // The host counts the text it cannot print before this refuses.
        ("styledName", "MutableComponent#toString", 0),
        ("ownName", "BuiltinPacksProbe$Name argument", 1),
        ("ownContainer", "a mod's own ModContainer", 1),
        ("proxyContainer", "a mod's own ModContainer", 1),
    ] {
        let l = builtin_packs(&format!("builtin{entry}"), &[entry], None, None);
        let failed = builtin_failures(&l.report);
        assert!(
            failed.len() == 1 && failed[0].contains(why),
            "{entry}: {failed:?}"
        );
        assert_eq!(l.counted(BUILTIN_PACK), counts, "{entry}");
        assert_eq!(l.counted(PACK_CREATE), 0, "{entry}");
    }
}

/// The name's text alone does not show whose contents it has. Fabric's hash of these throws.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_name_that_only_prints_as_a_literal_is_not_answered() {
    let l = builtin_packs("builtincontents", &["ownContents"], None, None);
    let failed = builtin_failures(&l.report);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(l.counted(PACK_CREATE), 0);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_sub_path_packs_own_exception_reaches_the_mod() {
    let l = builtin_packs("builtinbadpath", &["badPath"], None, None);
    let failed = builtin_failures(&l.report);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(l.counted(BUILTIN_PACK), 0);
    assert_eq!(l.counted(PACK_CREATE), 0);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_mixin_on_a_sub_path_packs_call_refuses_it() {
    for (label, target) in [
        (
            "builtinapi",
            "net/fabricmc/fabric/api/resource/v1/ResourceLoader",
        ),
        (
            "builtinimpl",
            "net/fabricmc/fabric/impl/resource/ResourceLoaderImpl",
        ),
        ("builtinname", "net/minecraft/network/chat/MutableComponent"),
        ("builtinpack", PACK),
    ] {
        let l = builtin_packs(label, &["data"], Some(target), None);
        let failed = builtin_failures(&l.report);
        assert!(
            failed.len() == 1 && failed[0].contains(&format!("may change {target}")),
            "{label}: {failed:?}"
        );
        assert_eq!(l.counted(PACK_CREATE), 0, "{label}");
    }
}

/// With another module class selected the call is left alone, so the missing shim member shows. This
/// is also what the call did before it was followed.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_sub_path_pack_of_another_module_does_not_link() {
    let l = builtin_packs(
        "builtinshadow",
        &["data"],
        None,
        Some("net/fabricmc/fabric/impl/resource/ResourceLoaderImpl"),
    );
    let failed = builtin_failures(&l.report);
    assert!(
        failed.len() == 1 && failed[0].contains("NoSuchMethodError"),
        "{failed:?}"
    );
    assert_eq!(l.counted(BUILTIN_PACK), 0);
    assert_eq!(l.counted(PACK_CREATE), 0);
}

const METADATA_READ: &str = "net/minecraft/server/packs/resources/ResourceMetadata#fromJsonStream(Ljava/io/InputStream;)Lnet/minecraft/server/packs/resources/ResourceMetadata;";
const METADATA_SECTION: &str = "net/minecraft/server/packs/resources/ResourceMetadata#getSection(Lnet/minecraft/server/packs/metadata/MetadataSectionType;)Ljava/util/Optional;";
const SECTION_TYPE_INIT: &str = "net/minecraft/server/packs/metadata/MetadataSectionType#<init>(Ljava/lang/String;Lcom/mojang/serialization/Codec;)V";
/// Enchanting Infuser 26.3.1's own `pack.mcmeta`.
const INFUSER_META: &str = "{\n  \"pack\": {\n    \"description\": \"Resources for Enchanting Infuser\",\n    \"max_format\": 121,\n    \"min_format\": 121\n  }\n}";

/// The built-in pack probe beside Fusion, with `meta` as the `pack.mcmeta` in its mod's root.
fn fusion_metadata(meta: &str, edit: Option<(&str, &str)>, third: Option<&str>) -> Value {
    let mut files = BUILTIN_FOLDERS.to_vec();
    files.push(("pack.mcmeta", meta));
    let entry = "fx.BuiltinPacksProbe::data";
    pack_mixins_probe(edit, third, &files, BUILTIN_PROBE, entry)
}

/// Fusion's handler runs before the answer, on each of the two `create` calls. It reads a root
/// `pack.mcmeta` as the game does, and one without a section for Fusion changes nothing.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn fusions_handler_decides_a_sub_path_pack() {
    let entry = "fx.BuiltinPacksProbe::data";
    let r = pack_mixins_probe(None, None, &BUILTIN_FOLDERS, BUILTIN_PROBE, entry);
    let failed = builtin_failures(&r);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(sign_count(&r, BUILTIN_PACK), 1);
    assert_eq!(sign_count(&r, PACK_CREATE), 1);
    assert_eq!(sign_count(&r, SECTION_TYPE_INIT), 0);

    let r = fusion_metadata(INFUSER_META, None, None);
    let failed = builtin_failures(&r);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(sign_count(&r, BUILTIN_PACK), 1);
    assert_eq!(sign_count(&r, PACK_CREATE), 1);
    assert_eq!(sign_count(&r, METADATA_READ), 0);
    assert_eq!(sign_count(&r, METADATA_SECTION), 0);
    // Fusion's own class made its section type, once. That constructor stays counted.
    assert_eq!(sign_count(&r, SECTION_TYPE_INIT), 1);

    // Fusion's mixin with other bytes, then a third mixin beside the pinned two.
    for (edit, third) in [(Some(FUSION_MIXIN_EDIT), None), (None, Some(PACK))] {
        let r = pack_mixins_probe(edit, third, &BUILTIN_FOLDERS, BUILTIN_PROBE, entry);
        let failed = builtin_failures(&r);
        assert!(
            failed.len() == 1 && failed[0].contains(&format!("may change {PACK}")),
            "{edit:?} {third:?}: {failed:?}"
        );
        assert_eq!(sign_count(&r, BUILTIN_PACK), 0, "{edit:?} {third:?}");
    }
}

/// The game parses one strict JSON value and does not look past it. Fusion catches the game's
/// parse exceptions itself. A section for Fusion is never guessed, a null one included.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_root_pack_metadata_is_parsed_as_the_game_parses_it() {
    for (meta, answered) in [
        ("", true),
        ("[]", true),
        ("null", true),
        // Gson's default strictness would take this literal and go on to the section.
        ("{\"pack\":TRUE,\"fusion\":{}}", true),
        ("{\"pack\":true,\"fusion\":{}}", false),
        ("{\"fusion\":null}", false),
        ("{\"fusion\":{}} trailing", false),
    ] {
        let r = fusion_metadata(meta, None, None);
        let failed = builtin_failures(&r);
        assert_eq!(sign_count(&r, METADATA_READ), 0, "{meta}");
        if answered {
            assert!(failed.is_empty(), "{meta}: {failed:?}");
        } else {
            assert!(
                failed.len() == 1 && failed[0].contains("ResourceMetadata#getSection"),
                "{meta}: {failed:?}"
            );
        }
        // Fusion's section class is initialized only after the parse returned.
        let parsed = u64::from(!answered);
        assert_eq!(sign_count(&r, SECTION_TYPE_INIT), parsed, "{meta}");
        let packs = u64::from(answered);
        assert_eq!(sign_count(&r, METADATA_SECTION), 1 - packs, "{meta}");
        assert_eq!(sign_count(&r, BUILTIN_PACK), packs, "{meta}");
        assert_eq!(sign_count(&r, PACK_CREATE), packs, "{meta}");
    }
}

/// Another section class, or a Mixin on a type the read follows, refuses it before it starts.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn a_changed_pack_metadata_read_is_refused() {
    const SECTION: &str = "com/supermartijn642/fusion/resources/FusionPackMetadataSection";
    let edit = ("/FusionPackMetadataSection.class", "minimum_version");
    let mut cases = vec![(Some(edit), None, "another section or shim".to_owned())];
    for target in [
        "net/minecraft/util/GsonHelper",
        "net/minecraft/server/packs/metadata/MetadataSectionType",
        "net/minecraft/server/packs/resources/ResourceMetadata",
        "net/minecraft/server/packs/resources/ResourceMetadata$2",
        SECTION,
    ] {
        cases.push((None, Some(target), format!("may change {target}")));
    }
    for (edit, third, why) in cases {
        let r = fusion_metadata(INFUSER_META, edit, third);
        let failed = builtin_failures(&r);
        assert!(
            failed.len() == 1 && failed[0].contains(&why),
            "{why}: {failed:?}"
        );
        assert_eq!(sign_count(&r, METADATA_READ), 1, "{why}");
        assert_eq!(sign_count(&r, BUILTIN_PACK), 0, "{why}");
        assert_eq!(sign_count(&r, PACK_CREATE), 0, "{why}");
    }
}

/// CristelLib's mixin on `ResourceLoaderImpl` hooks another method. Only its pinned bytes pass.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, pinned Fabric API, runtime and release shims; blocked by net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;"]
fn cristellibs_pinned_mixin_leaves_a_sub_path_pack_alone() {
    const MIXIN: &str = "de/cristelknight/cristellib/mixin/ResourceLoaderImplMixin.class";
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    for edit in [false, true] {
        let mut i = inputs();
        let w = tempfile::tempdir().unwrap();
        let mut bytes = Vec::new();
        ZipArchive::new(fs::File::open(dir.join("cristellib-fabric-26.3-3.1.13.jar")).unwrap())
            .unwrap()
            .by_name(MIXIN)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        if edit {
            // It then hooks the head of the same method.
            let at = bytes.windows(4).position(|v| v == b"TAIL").unwrap();
            bytes[at..at + 4].copy_from_slice(b"HEAD");
        }
        let config = "cristellib.fabric.mixins.json";
        let meta = json!({"schemaVersion":1, "id":"cristellib", "version":"1", "mixins":[config]});
        let body = json!({"required":true, "package":"de.cristelknight.cristellib.mixin",
            "compatibilityLevel":"JAVA_25", "minVersion":"0.8",
            "mixins":["ResourceLoaderImplMixin"], "injectors":{"defaultRequire":1}});
        let cristel = w.path().join("cristellib.jar");
        let files = vec![
            ("fabric.mod.json".to_owned(), meta.to_string().into_bytes()),
            (config.to_owned(), body.to_string().into_bytes()),
            (MIXIN.to_owned(), bytes),
        ];
        fs::write(&cristel, zip(files)).unwrap();
        let runtime = i.cp.clone();
        i.cp = format!("{}:{runtime}", resource_loader(&i, w.path()).display());
        let probe = fixture_mod(
            w.path(),
            &i,
            "packfixture",
            None,
            Some(BUILTIN_PROBE),
            json!({"main":["fx.BuiltinPacksProbe::data"]}),
        );
        i.cp = runtime;
        add_pack(&probe, &BUILTIN_FOLDERS);
        let r = client_report(&i, w.path(), &[&cristel, &probe]);
        let failed = builtin_failures(&r);
        if edit {
            assert!(
                failed.len() == 1 && failed[0].contains("may change net/fabricmc/fabric/impl"),
                "{failed:?}"
            );
            assert_eq!(sign_count(&r, PACK_CREATE), 0);
        } else {
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(sign_count(&r, BUILTIN_PACK), 1);
            assert_eq!(sign_count(&r, PACK_CREATE), 1);
        }
    }
}

const BEACON_READ: &str =
    "net/minecraft/world/level/block/entity/BeaconBlockEntity#BEACON_EFFECTSLjava/util/List;";
const BEACON_ACCESSOR: &str =
    "com/faboslav/friendsandfoes/common/mixin/BeaconBlockEntityAccessor.class";

/// The rows a probe of the beacon's effect tables may count: the plain read, the kept writes of the
/// list and the set, the answered reads of the set and of a stored list, and the two writes that
/// were not kept.
fn beacon_counts(r: &Value) -> [u64; 7] {
    [
        BEACON_READ,
        "decaf/BeaconBlockEntity#<beacon effects not delivered>()V",
        "decaf/BeaconBlockEntity#<valid effects not delivered>()V",
        "decaf/BeaconBlockEntity#<valid effects exposed>()V",
        "decaf/BeaconBlockEntity#<beacon effects exposed>()V",
        "net/minecraft/world/level/block/entity/BeaconBlockEntity#BEACON_EFFECTS:Ljava/util/List;",
        "net/minecraft/world/level/block/entity/BeaconBlockEntity#VALID_EFFECTS:Ljava/util/Set;",
    ]
    .map(|row| sign_count(r, row))
}

/// `body` in an entrypoint beside a jar with the original accessor of Friends & Foes 5.0.6 alone.
/// `changed` makes its bytes other than the pinned ones. `hook` adds a Mixin on the block entity.
fn beacon_probe(body: &str, client: bool, changed: bool, hook: bool) -> Value {
    let source = r#"package fx;
import com.faboslav.friendsandfoes.common.mixin.BeaconBlockEntityAccessor;
import java.util.*;
import net.minecraft.core.Holder;
import net.minecraft.world.effect.*;
import net.minecraft.world.level.block.entity.BeaconBlockEntity;
public class Beacon {
    static final class Extra extends MobEffect {
        Extra() { super(MobEffectCategory.BENEFICIAL, 0x119922); }
    }
    static void check(boolean ok, String what) { if (!ok) throw new AssertionError(what); }
    public static void run() {
        Holder<MobEffect> added = MobEffects.GLOWING;
        BODY
    }
}"#
    .replace("BODY", body);
    accessor_probe(
        BEACON_ACCESSOR,
        ("fx/Beacon.java", &source),
        "fx.Beacon::run",
        client,
        changed.then_some("beaconEffects"),
        hook.then_some("mixin net.minecraft.world.level.block.entity.BeaconBlockEntity"),
    )
}

/// The probe `source` with its entrypoint `entry`, beside a jar that holds the class file `accessor`
/// of Friends & Foes 5.0.6 alone. `changed` names a constant whose first byte is replaced. `hook` is
/// [`fixture_mod`]'s plugin.
fn accessor_probe(
    accessor: &str,
    source: (&str, &str),
    entry: &str,
    client: bool,
    changed: Option<&str>,
    hook: Option<&str>,
) -> Value {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let dir = PathBuf::from(std::env::var_os("DECAF_CLIENT_MODS").unwrap());
    let mut bytes = Vec::new();
    ZipArchive::new(fs::File::open(dir.join("friendsandfoes-fabric-5.0.6+mc26.3.jar")).unwrap())
        .unwrap()
        .by_name(accessor)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let config = "friendsandfoes-common.mixins.json";
    let jar = |bytes: Vec<u8>| {
        zip(vec![
            (
                "fabric.mod.json".to_owned(),
                json!({"schemaVersion":1, "id":"friendsandfoes", "version":"1", "mixins":[config]})
                    .to_string()
                    .into_bytes(),
            ),
            (
                config.to_owned(),
                json!({"required":true, "package":"com.faboslav.friendsandfoes.common.mixin",
                    "compatibilityLevel":"JAVA_25",
                    "mixins":[Path::new(accessor).file_stem().unwrap().to_str().unwrap()]})
                .to_string()
                .into_bytes(),
            ),
            (accessor.to_owned(), bytes),
        ])
    };
    let owner = w.path().join("friendsandfoes.jar");
    fs::write(&owner, jar(bytes.clone())).unwrap();
    let runtime = i.cp.clone();
    i.cp.push_str(&format!(":{}", owner.display()));
    let probe = fixture_mod(
        w.path(),
        &i,
        "beaconprobe",
        hook,
        Some(source),
        json!({"main":[entry]}),
    );
    i.cp = runtime;
    if let Some(text) = changed {
        let text = text.as_bytes();
        let at = bytes.windows(text.len()).position(|v| v == text).unwrap();
        bytes[at] = b'x';
        fs::write(&owner, jar(bytes)).unwrap();
    }
    if client {
        client_report(&i, w.path(), &[&owner, &probe])
    } else {
        server_report(&i, w.path(), &[&owner, &probe])
    }
}

#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/core/Registry#registerForHolder(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"]
fn the_beacon_effect_tables_keep_a_mod_registered_holder() {
    let r = beacon_probe(
        r#"
        var id = net.minecraft.resources.Identifier.fromNamespaceAndPath("beaconprobe", "extra");
        var effect = new Extra();
        Holder<MobEffect> mine = net.minecraft.core.Registry.registerForHolder(
                net.minecraft.core.registries.BuiltInRegistries.MOB_EFFECT, id, (MobEffect)effect);
        check(mine.value() == effect, "registered value");
        var tiers = new ArrayList<>(BeaconBlockEntity.BEACON_EFFECTS);
        var first = new ArrayList<>(tiers.get(0));
        first.add(mine);
        tiers.set(0, List.copyOf(first));
        BeaconBlockEntityAccessor.friendsandfoes$setBeaconEffects(List.copyOf(tiers));
        var valid = new HashSet<>(BeaconBlockEntityAccessor.friendsandfoes$getValidEffects());
        check(valid.add(mine), "new holder");
        BeaconBlockEntityAccessor.friendsandfoes$setValidEffects(valid);
        check(BeaconBlockEntity.BEACON_EFFECTS.get(0).get(2) == mine, "list holder");
        boolean found = false;
        for (var h : BeaconBlockEntityAccessor.friendsandfoes$getValidEffects()) found |= h == mine;
        check(found, "set holder");"#,
        false,
        false,
        false,
    );
    assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
    assert_eq!(
        beacon_counts(&r),
        [0, 1, 1, 2, 1, 0, 0],
        "{}",
        r["unknown_host_calls"]
    );
}

#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims"]
fn the_beacon_effect_tables_refuse_to_copy_an_unproven_set() {
    let r = beacon_probe(
        "new HashSet<>(BeaconBlockEntityAccessor.friendsandfoes$getValidEffects());",
        false,
        false,
        true,
    );
    let field =
        "net/minecraft/world/level/block/entity/BeaconBlockEntity#VALID_EFFECTSLjava/util/Set;";
    assert_eq!(probe_results(&r), [false], "{}", r["failed"]);
    assert_eq!(sign_count(&r, field), 1, "{}", r["unknown_host_calls"]);
    let failed = r["failed"].to_string();
    assert!(
        failed.contains(field) && !failed.contains("ClassCastException"),
        "{failed}"
    );
    assert_eq!(beacon_counts(&r), [0; 7], "{}", r["unknown_host_calls"]);
}

/// `FriendsAndFoesStatusEffects.registerBeaconEffects`, with its steps checked.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/entity/BeaconBlockEntity#BEACON_EFFECTSLjava/util/List;"]
fn the_beacon_effect_tables_are_read_copied_and_stored_as_the_same_objects() {
    for client in [false, true] {
        let r = beacon_probe(
            r#"
        List<List<Holder<MobEffect>>> first = BeaconBlockEntity.BEACON_EFFECTS;
        check(first.equals(List.of(List.of(MobEffects.SPEED, MobEffects.HASTE),
            List.of(MobEffects.RESISTANCE, MobEffects.JUMP_BOOST),
            List.of(MobEffects.STRENGTH), List.of(MobEffects.REGENERATION))), "vanilla");
        check(first == BeaconBlockEntity.BEACON_EFFECTS, "identity");
        try { first.add(List.of()); throw new AssertionError("mutable"); }
        catch (UnsupportedOperationException expected) {}
        var tiers = new ArrayList<>(BeaconBlockEntity.BEACON_EFFECTS);
        var tier = new ArrayList<>(tiers.get(0));
        check(!tier.contains(added), "absent");
        tier.add(added);
        tiers.set(0, List.copyOf(tier));
        var stored = List.copyOf(tiers);
        BeaconBlockEntityAccessor.friendsandfoes$setBeaconEffects(stored);
        // The set was made from vanilla's list, whatever the list's field holds now.
        Set<Holder<MobEffect>> vanilla = BeaconBlockEntityAccessor.friendsandfoes$getValidEffects();
        check(vanilla.getClass() == HashSet.class && vanilla.size() == 6, "set");
        for (var row : first) check(vanilla.containsAll(row), "members");
        check(vanilla == BeaconBlockEntityAccessor.friendsandfoes$getValidEffects(), "set identity");
        var valid = new HashSet<>(vanilla);
        valid.add(added);
        var view = Collections.unmodifiableSet(valid);
        BeaconBlockEntityAccessor.friendsandfoes$setValidEffects(view);
        check(BeaconBlockEntity.BEACON_EFFECTS == stored, "stored list");
        check(BeaconBlockEntityAccessor.friendsandfoes$getValidEffects() == view, "stored set");
        check(vanilla.size() == 6 && view.size() == 7, "copies");"#,
            client,
            false,
            false,
        );
        assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
        assert_eq!(
            beacon_counts(&r),
            [0, 1, 1, 3, 1, 0, 0],
            "{}",
            r["unknown_host_calls"]
        );
    }
}

#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/world/level/block/entity/BeaconBlockEntity#BEACON_EFFECTSLjava/util/List;"]
fn the_beacon_effect_tables_are_not_answered_once_they_may_have_changed_unseen() {
    const READ: &str = "BeaconBlockEntity.BEACON_EFFECTS.size();";
    let mut failures = Vec::new();
    for (body, changed, hook, counts) in [
        // Another Mixin on the class, and accessor bytes nobody read.
        (READ, false, true, [1, 0, 0, 0, 0, 0, 0]),
        (READ, true, false, [1, 0, 0, 0, 0, 0, 0]),
        // A write that is not kept refuses, and ends the answers when a mod catches that.
        (
            "try { BeaconBlockEntityAccessor.friendsandfoes$setBeaconEffects(null); } catch (Error refused) {}
             BeaconBlockEntity.BEACON_EFFECTS.size();",
            false,
            false,
            [1, 0, 0, 0, 0, 1, 0],
        ),
        (
            "BeaconBlockEntity.BEACON_EFFECTS.size();
             try { BeaconBlockEntityAccessor.friendsandfoes$setValidEffects(null); } catch (Error refused) {}
             BeaconBlockEntity.BEACON_EFFECTS.size();",
            false,
            false,
            [1, 0, 0, 0, 0, 0, 1],
        ),
        (
            r#"try { BeaconBlockEntity.class.getDeclaredField("VALID_EFFECTS").setAccessible(true); }
             catch (Throwable refused) {}
             BeaconBlockEntity.BEACON_EFFECTS.size();"#,
            false,
            false,
            [1, 0, 0, 0, 0, 0, 0],
        ),
    ] {
        let r = beacon_probe(body, false, changed, hook);
        let actual = beacon_counts(&r);
        if actual != counts || probe_results(&r) != [false] {
            failures.push(format!(
                "{body} changed={changed} hook={hook}: {actual:?} expected {counts:?}, {}",
                r["failed"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

const GIFT_ACCESSOR: &str = "com/faboslav/friendsandfoes/common/mixin/GiveGiftToHeroAccessor.class";

/// The rows a probe of the villagers' gifts may count: a read that is not answered, the kept
/// writes, the answered reads, and the writes that were not kept.
fn gift_counts(r: &Value) -> [u64; 4] {
    [
        "net/minecraft/world/entity/ai/behavior/GiveGiftToHero#GIFTSLjava/util/Map;",
        "decaf/GiveGiftToHero#<gifts not delivered>()V",
        "decaf/GiveGiftToHero#<gifts exposed>()V",
        "net/minecraft/world/entity/ai/behavior/GiveGiftToHero#GIFTS:Ljava/util/Map;",
    ]
    .map(|row| sign_count(r, row))
}

/// As [`beacon_probe`], for the accessor of `GiveGiftToHero.GIFTS`.
fn gift_probe(body: &str, client: bool, changed: bool, hook: bool) -> Value {
    let source = r#"package fx;
import com.faboslav.friendsandfoes.common.mixin.GiveGiftToHeroAccessor;
import java.util.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.*;
import net.minecraft.world.entity.npc.villager.VillagerProfession;
import net.minecraft.world.level.storage.loot.LootTable;
public class Gifts {
    static void check(boolean ok, String what) { if (!ok) throw new AssertionError(what); }
    static ResourceKey<VillagerProfession> profession(Identifier id) {
        return ResourceKey.create(Registries.VILLAGER_PROFESSION, id);
    }
    static ResourceKey<LootTable> table(Identifier id) {
        return ResourceKey.create(Registries.LOOT_TABLE, id);
    }
    static Identifier mine(String path) { return Identifier.fromNamespaceAndPath("giftprobe", path); }
    static Identifier vanilla(String path) { return Identifier.withDefaultNamespace(path); }
    public static void run() {
        BODY
    }
}"#
    .replace("BODY", body);
    accessor_probe(
        GIFT_ACCESSOR,
        ("fx/Gifts.java", &source),
        "fx.Gifts::run",
        client,
        changed.then_some("gifts"),
        hook.then_some("mixin net.minecraft.world.entity.ai.behavior.GiveGiftToHero"),
    )
}

/// `FriendsAndFoesVillagerProfessions.registerGifts`, with its steps checked.
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/ai/behavior/GiveGiftToHero#GIFTSLjava/util/Map;"]
fn the_villager_gifts_are_read_copied_and_stored_as_the_same_objects() {
    for client in [false, true] {
        let r = gift_probe(
            r#"
        var first = GiveGiftToHeroAccessor.friendsandfoes$getGifts();
        // Fabric API's hook left a HashMap.
        check(first.getClass() == HashMap.class && first.size() == 13, "vanilla");
        check(first == GiveGiftToHeroAccessor.friendsandfoes$getGifts(), "identity");
        for (String name : List.of("armorer", "butcher", "cartographer", "cleric", "farmer",
                "fisherman", "fletcher", "leatherworker", "librarian", "mason", "shepherd",
                "toolsmith", "weaponsmith")) {
            check(first.get(profession(vanilla(name)))
                    == table(vanilla("gameplay/hero_of_the_village/" + name + "_gift")), name);
        }
        check(!first.containsKey(profession(vanilla("nitwit"))), "nitwit");
        var gifts = new HashMap<>(first);
        var key = profession(mine("beekeeper"));
        var gift = table(mine("gameplay/hero_of_the_village/beekeeper_gift"));
        check(gifts.put(key, gift) == null, "new row");
        GiveGiftToHeroAccessor.friendsandfoes$setGifts(gifts);
        var stored = GiveGiftToHeroAccessor.friendsandfoes$getGifts();
        check(stored == gifts && stored.size() == 14 && stored.get(key) == gift, "stored");
        check(first.size() == 13, "copy");"#,
            client,
            false,
            false,
        );
        assert_eq!(probe_results(&r), [true], "{}", r["failed"]);
        assert_eq!(gift_counts(&r), [0, 1, 3, 0], "{}", r["unknown_host_calls"]);
    }
}

#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims; blocked by net/minecraft/world/entity/ai/behavior/GiveGiftToHero#GIFTSLjava/util/Map;"]
fn the_villager_gifts_are_not_answered_once_they_may_have_changed_unseen() {
    const READ: &str = "GiveGiftToHeroAccessor.friendsandfoes$getGifts().size();";
    let after = |change: &str| format!("try {{ {change} }} catch (Throwable refused) {{}} {READ}");
    let mut failures = Vec::new();
    for (body, changed, hook, counts) in [
        // Another Mixin on the class.
        (READ.to_owned(), false, true, [1, 0, 0, 0]),
        // Accessor bytes nobody read keep the ordinary filter, so its class does not load.
        (READ.to_owned(), true, false, [0, 0, 0, 0]),
        (
            after("GiveGiftToHeroAccessor.friendsandfoes$setGifts(null);"),
            false,
            false,
            [1, 0, 0, 1],
        ),
        (
            format!(
                "{READ} {}",
                after("GiveGiftToHeroAccessor.friendsandfoes$setGifts(null);")
            ),
            false,
            false,
            [1, 0, 1, 1],
        ),
        // Fabric API puts in the same map.
        (
            after(
                "net.fabricmc.fabric.api.registry.VillagerInteractionRegistries.registerGiftLootTable(\
                 profession(mine(\"a\")), table(mine(\"b\")));",
            ),
            false,
            false,
            [1, 0, 0, 0],
        ),
        (
            after(
                "net.minecraft.world.entity.ai.behavior.GiveGiftToHero.class\
                 .getDeclaredField(\"GIFTS\").setAccessible(true);",
            ),
            false,
            false,
            [1, 0, 0, 0],
        ),
    ] {
        let r = gift_probe(&body, false, changed, hook);
        let actual = gift_counts(&r);
        if actual != counts || probe_results(&r) != [false] {
            failures.push(format!(
                "{body} changed={changed} hook={hook}: {actual:?} expected {counts:?}, {}",
                r["failed"]
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
