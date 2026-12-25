//! Combined r20 and calls regression tests. Explicit --ignored runs require the pinned inputs.
//! A counted Properties writer can advance the file epoch before any audited entry.
//!
//! **What marks the file root here.** Every launch with Fabric API opens with the root
//! unknown, before any entrypoint: real Fabric API has callbacks in `Bootstrap.bootStrap()`
//! ([`RUNS_IN_BOOTSTRAP`]), which Decaf does not run: it counts them, or leaves out the ones
//! whose effect no mod can read without a count. Either way they mark the root. The tests check
//! that mark ([`Launch::assert_marked_by_bootstrap`]) and, separately, which entrypoint would
//! have set the epoch first ([`Launch::first_entry_setter`]), which is what the audit decides.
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

/// Fabric API 0.168's `<clinit>` `TAIL` callbacks. Real Fabric runs all four in
/// `Bootstrap.bootStrap()`: their target classes are in the measured server and client orders
/// (`bootstrap_clinit_order_26_3*.txt`), which end before the first entrypoint. Decaf has no
/// class for them, so it runs none, and each one alone marks the file root: all four reach game
/// members, which a selected Mixin may hook with any file effect.
///
/// The number is how often a launch counts the callback, from what the pinned module's bytes do
/// (`javap -c -p`):
///
/// * `initShapeCache` registers a `RegistryEntryAddedCallback` listener on the block registry.
///   Each later block registration runs it, `BlockState.initCache()` on every new state, and so
///   the mod's own shape, light and fluid methods. Decaf does not run that listener: counted.
/// * `storeVanillaHandlers` copies the serializers into Fabric API's private `VANILLA_HANDLERS`.
/// * `injectCodec` replaces `Ingredient.CODEC`, and `modifyCodec` `TheEndBiomeSource.CODEC`.
///
/// The last three change only what is counted where a mod reads it, so the callback itself is
/// not (`loader/bootstrap_unobservable.rs`, which pins the modules, and
/// `fabric_api_bootstrap_callbacks_are_counted_at_the_read`, which checks the reads).
///
/// The recorded cause names another callback, `TheEndBiomeSourceMixin#clearLookup`, because the
/// pass counts what it cannot order before it takes the ordered ones. That is Decaf's order, not
/// the game's: `clearLookup` hooks `TheEndBiomeSource.create`, which a production 26.3 server
/// first calls when it decodes the world presets, after the `main` entrypoints. So no test pins
/// that name; these four are why the mark is right.
const RUNS_IN_BOOTSTRAP: [(&str, u64); 4] = [
    (
        "object/builder/EntityDataSerializersMixin#storeVanillaHandlers",
        0,
    ),
    ("registry/sync/BlocksMixin#initShapeCache", 1),
    ("recipe/ingredient/IngredientMixin#injectCodec", 0),
    ("biome/TheEndBiomeSourceMixin#modifyCodec", 0),
];
const FABRIC_MIXINS: &str = "net/fabricmc/fabric/mixin/";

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
        let config = if let Some(tail) = body.strip_prefix("tail:") {
            // A TAIL callback into `DataComponents.<clinit>`, which the
            // resolve-time bootstrap pass runs (bootstrap_mixins.rs), as
            // bettercombat's does on the 198 pack.
            sources.push(write(
                &src.join("fx/mixin/Tail.java"),
                &r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin(targets = "net.minecraft.core.component.DataComponents", remap = false)
public abstract class Tail {
    @Inject(method = "<clinit>", at = @At("TAIL"))
    private static void tail(CallbackInfo info) { BODY }
}"#
                .replace("BODY", tail),
            ));
            json!({"mixins":["Tail"]})
        } else if body == "identifier" {
            // A no-op HEAD inject into `Identifier.toString`, standing in
            // for c2me's `MixinIdentifier` (an `@Overwrite` of it).
            sources.push(write(
                &src.join("fx/mixin/IdMixin.java"),
                r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.resources.Identifier", remap = false)
public abstract class IdMixin {
    @Inject(method = "toString", at = @At("HEAD"))
    private void probe(CallbackInfoReturnable<String> info) {}
}"#,
            ));
            json!({"mixins":["IdMixin"]})
        } else if let Some(field) = body.strip_prefix("accessor:") {
            // A static getter of a private game field: `<binary owner>#<field>`, a `Map`.
            let (owner, field) = field.split_once('#').unwrap();
            sources.push(write(
                &src.join("fx/mixin/MapAccessor.java"),
                &r#"package fx.mixin;
@org.spongepowered.asm.mixin.Mixin(targets = "OWNER", remap = false)
public interface MapAccessor {
    @org.spongepowered.asm.mixin.gen.Accessor("FIELD")
    static java.util.Map<?, ?> map() { throw new AssertionError(); }
}"#
                .replace("OWNER", owner)
                .replace("FIELD", field),
            ));
            json!({"mixins":["MapAccessor"]})
        } else if body == "mixin" {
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

/// One launch's evidence: the report, the audit's stderr lines, and the first traced epoch.
struct Launch {
    report: Value,
    /// `Entrypoints`'s audit lines: member -> reason.
    epoch_members: Vec<(String, String)>,
    /// The process's first epoch in Decaf's order, not the game's: it can come from the
    /// pre-launch config-plugin analysis or the bootstrap pass, whose marks do not carry over
    /// as they are. [`Launch::opened_by`] is the live one.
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
        .args(["run", "--kind", kind])
        // The ladder records every attempt to set the epoch, by slot. The CLI takes it for a
        // whole-server launch only.
        .args((kind == "fabric").then_some("--fabric-epoch-ladder"))
        .arg("--facts")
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

    /// `member tier` of the live root mark once the launch is open, before any entrypoint.
    fn opened_by(&self) -> String {
        let open = &self.report["fabric_boot"]["after_open"];
        assert_eq!(open["root_unknown"], true, "{open}");
        let cause = &open["cause"];
        format!(
            "{} {}",
            cause["member"].as_str().unwrap(),
            cause["operand_tier"].as_str().unwrap()
        )
    }

    /// The ladder's attempts as `(slot, "member tier")`, in order. `--kind fabric` only.
    fn attempts(&self) -> Vec<(&str, String)> {
        self.report["fabric_epoch_ladder"]["rows"]
            .as_array()
            .expect("the epoch ladder is recorded for --kind fabric")
            .iter()
            .map(|row| {
                let text = |key: &str| row[key].as_str().unwrap();
                (text("slot"), format!("{} {}", text("member"), text("tier")))
            })
            .collect()
    }

    /// The first attempt any entrypoint made to set the epoch. The bootstrap mark comes first
    /// in every launch, so this is what still shows whether an audited entry was exempt.
    fn first_entry_setter(&self) -> Option<String> {
        self.attempts()
            .into_iter()
            .find(|(slot, _)| slot.parse::<usize>().is_ok())
            .map(|(_, member)| member)
    }

    /// The four callbacks real Fabric runs in bootstrap are counted as [`RUNS_IN_BOOTSTRAP`]
    /// says. With the ladder, each one, counted or left out, also attempted the mark itself,
    /// before the launch opened.
    fn assert_bootstrap_counted(&self, label: &str) {
        for (callback, times) in RUNS_IN_BOOTSTRAP {
            let key = format!(
                "{FABRIC_MIXINS}{callback}(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V"
            );
            assert_eq!(self.counted(&key), times, "{label}: {key}");
            if self.report["fabric_epoch_ladder"].is_object() {
                let row = ("bootstrap", format!("{key} Other"));
                assert!(self.attempts().contains(&row), "{label}: {row:?}");
            }
        }
    }

    /// The launch opened with the root unknown because of the bootstrap callbacks.
    fn assert_marked_by_bootstrap(&self, label: &str) {
        self.assert_bootstrap_counted(label);
        let cause = self.opened_by();
        assert!(cause.starts_with(FABRIC_MIXINS), "{label}: {cause}");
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
    launch.assert_marked_by_bootstrap(label);
    // Vetoed, the first entry sets the epoch like any counted call.
    if launch.report["fabric_epoch_ladder"].is_object() {
        assert_eq!(launch.first_entry_setter().as_deref(), Some(LOOKUP));
    }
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
    l.assert_marked_by_bootstrap("baseline");
    // The audited lookup entry runs first and does not set the epoch.
    assert_eq!(
        l.first_entry_setter().as_deref(),
        Some(independent_setter())
    );
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn between_lookup_and_biome() {
    let (i, w, jar) = fixture(EARLY, None);
    let l = launch(&i, w.path(), "early", &i.api, &jar, "fabric");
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
    // The probe runs before any entrypoint sets the epoch, but after bootstrap marked the
    // root, so its read is counted. Without Fabric API it is answered
    // (`active_loader_and_prepared_inputs`).
    l.assert_marked_by_bootstrap("early");
    assert_eq!(l.counted(PROBE), 1);
    assert_eq!(
        l.first_entry_setter().as_deref(),
        Some(independent_setter())
    );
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
    // Fabric runs the config plugin before bootstrap, so the plugin's write made the mark.
    l.assert_bootstrap_counted("prior");
    assert_eq!(
        l.opened_by(),
        "java/lang/System#setProperties(Ljava/util/Properties;)V Other"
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
    if writes {
        // Fabric runs the config plugin before bootstrap: its write made the live mark, and the
        // bootstrap callbacks found the root unknown. (The trace names the bootstrap pass first,
        // which Decaf runs ahead of selection.)
        l.assert_bootstrap_counted(label);
        assert_eq!(l.opened_by(), format!("{SETTER} Other"), "{label}");
    } else {
        l.assert_marked_by_bootstrap(label);
    }
    if label == "reset" {
        // The process trace also includes pre-launch config-plugin analysis. That run's mark
        // does not reach the launch, where `setProperties(null)` is modelled.
        assert_eq!(
            l.counted("java/lang/System#setProperties(Ljava/util/Properties;)V"),
            1
        );
        assert_eq!(
            l.first_epoch.as_deref(),
            Some("java/lang/System#setProperties(Ljava/util/Properties;)V Pure")
        );
    }
    assert_eq!(l.first_entry_setter().as_deref(), Some(LOOKUP), "{label}");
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
    // The plugin's write made the live mark (`property_case`), and no entrypoint ran.
    assert_eq!(l.opened_by(), format!("{SETTER} Other"));
    assert_eq!(l.first_entry_setter(), None);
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
    l.assert_marked_by_bootstrap("declaration");
    assert_eq!(l.first_entry_setter().as_deref(), Some(LOOKUP));
    assert_eq!(l.counted(PROBE), 1);
}

#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn repeated_stage() {
    let (i, w, jar) = fixture("r20fixture", None);
    let l = launch(&i, w.path(), "repeat", &i.api, &jar, "main,main");
    l.assert_counts("repeat", 2);
    l.assert_epoch_members("repeat", &AUDITED.repeat(2), "server main phase");
    l.assert_marked_by_bootstrap("repeat");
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
            horizon_native_java::epoch_ladder::enable("start");
            let (start, mut session) =
                embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
            let ladder = horizon_native_java::epoch_ladder::take().unwrap();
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
                let lookup = LOOKUP.strip_suffix(" Other").unwrap();
                assert_eq!(count(lookup), 1);
                // Only the changed root loses the audit's exemption: its lookup entry sets the
                // epoch. The file probe cannot tell the two apart, because Fabric API's
                // bootstrap callbacks already marked the root (`RUNS_IN_BOOTSTRAP`).
                assert_eq!(
                    ladder
                        .rows
                        .iter()
                        .filter(|row| row.member == lookup)
                        .count(),
                    usize::from(mutate),
                    "{}: {ladder:?}",
                    path.display()
                );
                assert_eq!(count(PROBE), 1, "{}: {counts:?}", path.display());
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
        assert_eq!(l.report["failed"], json!([]));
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
    assert_eq!(l.report["failed"], json!([]));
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
    let report = work.join("report.json");
    let mut cli = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    if let Some(opts) = opts {
        cli.env("DECAF_JVM_OPTS", opts);
    }
    let output = cli
        .current_dir(work)
        .args(["run", "--kind", "main-client", "--facts"])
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
    assert_eq!(r["failed"].as_array().unwrap().len(), 2, "{}", r["failed"]);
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
            r["failed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e.as_str().unwrap().contains(field)),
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

/// P8 (w1220): CreativeCore 2.14.25's common config selects its static `BY_CLASS` accessor on
/// a dedicated server as well. 26.3's `ArgumentTypeInfos.<clinit>` makes `BY_CLASS` a
/// `java.util.HashMap` (javap), and `HashMap.put` with a `Class` key decides by identity: it
/// returns normally, with a previous mapping that depends on the host's map. So the counted
/// read takes that one write: the skipped host write is counted, and the previous mapping is a
/// placeholder. Every other use of the map, a use of the previous mapping and a key that could
/// run code all refuse. The client keeps its plain counted read (no client jar was checked).
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, Fabric API, runtime and release shims"]
fn server_accessor_proxy_counts_class_keyed_writes() {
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
    // CreativeCore's own shape: put a mod class, discard the previous mapping.
    public static void writes() { map().put(Access.class, "info"); }
    public static void previous() {
        if (map().put(Access.class, "info") == null) return;
    }
    public static void stringKey() { map().put("key", "info"); }
    public static void size() { map().size(); }
}"#,
        )),
        json!({"main":["fx.Access::writes","fx.Access::previous","fx.Access::stringKey","fx.Access::size"]}),
    );
    i.cp = runtime;
    let r = server_report(&i, w.path(), &[&creativecore, &jar]);
    assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
    let failed = r["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 3, "{}", r["failed"]);
    let calls = r["unknown_host_calls"].as_array().unwrap();
    assert!(
        calls.contains(&json!([READ, 4])),
        "{}",
        r["unknown_host_calls"]
    );
    // `writes` and `previous` reach the put; the String key is refused before it.
    assert!(
        calls.contains(&json!([WRITE, 2])),
        "{}",
        r["unknown_host_calls"]
    );
    let text = |e: &Value| e.as_str().unwrap().to_owned();
    // The previous mapping is the write's placeholder.
    assert!(
        failed.iter().any(|e| text(e).contains(&format!(
            "unknown value from counted host call {WRITE} was used"
        ))),
        "{}",
        r["failed"]
    );
    for site in [
        "java/util/Map#put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        "java/util/Map#size()I",
    ] {
        let refusal = format!("{site}: unknown value from counted host call {READ} was used");
        assert!(
            failed.iter().any(|e| text(e).contains(&refusal)),
            "{refusal}: {}",
            r["failed"]
        );
    }
    // The same launch on a client: the plain counted read refuses CreativeCore's put too.
    let client = client_report(&i, w.path(), &[&creativecore, &jar]);
    assert_eq!(
        client["failed"].as_array().unwrap().len(),
        4,
        "{}",
        client["failed"]
    );
    assert!(
        !client["unknown_host_calls"]
            .to_string()
            .contains("BY_CLASS.put")
    );
    // P8 review P2-1: another selected Mixin that may change `ArgumentTypeInfos` (here a HEAD
    // `@Inject`, not an accessor) means HotSpot can't know the map `BY_CLASS` holds, so the
    // server keeps the plain counted read: all four entrypoints refuse and no write is counted.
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
    let mixed = server_report(&i, w.path(), &[&creativecore, &other_mixin, &jar]);
    assert_eq!(
        mixed["mixin"]["failed_transformations"], 0,
        "{}",
        mixed["failed"]
    );
    let mixed_failed = mixed["failed"].as_array().unwrap();
    assert_eq!(mixed_failed.len(), 4, "{}", mixed["failed"]);
    assert!(
        mixed["unknown_host_calls"]
            .as_array()
            .unwrap()
            .contains(&json!([READ, 4])),
        "{}",
        mixed["unknown_host_calls"]
    );
    assert!(
        !mixed["unknown_host_calls"]
            .to_string()
            .contains("BY_CLASS.put"),
        "{}",
        mixed["unknown_host_calls"]
    );
    let plain = format!("unknown value from counted host call {READ} was used");
    assert!(
        mixed_failed.iter().all(|e| text(e).contains(&plain)),
        "{}",
        mixed["failed"]
    );
    // A different @Accessor field under the same binary name stays filtered on the server.
    let class = &mut files.last_mut().unwrap().1;
    let start = class.windows(8).position(|v| v == b"BY_CLASS").unwrap();
    class[start] = b'X';
    fs::write(&creativecore, zip(files)).unwrap();
    let other = server_report(&i, w.path(), &[&creativecore, &jar]);
    // Each of the four entrypoints asks for the filtered accessor and is refused by Mixin.
    assert_eq!(
        other["mixin"]["failed_transformations"], 4,
        "{}",
        other["failed"]
    );
    assert!(
        other["failed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| text(e).contains("IllegalClassLoadError")),
        "{}",
        other["failed"]
    );
    assert!(
        !other["unknown_host_calls"]
            .to_string()
            .contains("#BY_CLASS")
    );
}

/// The pinned shims have no initialized category order, key maps or client.
/// `Minecraft.getInstance()` stays counted at the producer while exact client key & category
/// carriers (`Category.INVENTORY`, `Category.register`, `InputConstants.UNKNOWN`) now resolve
/// with zero counted calls on the pinned `fdcd7c055` shims (Wave 2 Lane W2-F).
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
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
    public static void inventory() {
        Category inv = Category.INVENTORY;
        if (!inv.id().equals(Identifier.withDefaultNamespace("inventory"))) throw new AssertionError();
    }
    public static void custom() {
        Identifier id = Identifier.parse("probe:new");
        Category c = Category.register(id);
        if (c.id() != id) throw new AssertionError();
    }
    public static void key() {
        if (InputConstants.UNKNOWN != InputConstants.Type.KEYBOARD.getOrCreate(0)) throw new AssertionError();
    }
    public static void client() { net.minecraft.client.Minecraft.getInstance(); }
}"#,
        )),
        json!({"main":["fx.State::inventory","fx.State::custom","fx.State::key","fx.State::client"]}),
    );
    let r = client_report(&i, w.path(), &[&jar]);
    assert_eq!(r["failed"].as_array().unwrap().len(), 1, "{}", r["failed"]);
    let mc = "net/minecraft/client/Minecraft#getInstance()Lnet/minecraft/client/Minecraft;";
    assert!(
        r["unknown_host_calls"]
            .as_array()
            .unwrap()
            .contains(&json!([mc, 1])),
        "missing {mc}: {}",
        r["unknown_host_calls"]
    );
    assert!(
        r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e.as_str().unwrap().contains(mc)),
        "{}",
        r["failed"]
    );
    for row in r["unknown_host_calls"].as_array().unwrap() {
        let key = row[0].as_str().unwrap();
        assert!(
            !key.starts_with("com/mojang/blaze3d/platform/InputConstants")
                && !key.starts_with("net/minecraft/client/KeyMapping$Category#"),
            "unexpected counted client key/category call: {row}"
        );
    }
}

/// Exact JVM-owned `KeyMapping`, `KeyMapping$Category`, `InputConstants`, `InputConstants$Type`,
/// `InputConstants$Key`, `ToggleKeyMapping`, `KeyEvent`, and `KeyMappingHelper` carriers on the
/// pinned `fdcd7c055` shims (no local overlay required).
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_exact_key_category_and_mapping_carriers() {
    let mut i = inputs();
    let w = tempfile::tempdir().unwrap();
    let observer = write(
        &w.path().join("observer/Keys.java"),
        r#"package observer;
public class Keys {
    public static Object current(Object value) throws Exception {
        return decaf.rt.fabric.ClientKeyAccessor.currentKey(value);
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
import net.fabricmc.fabric.api.client.keymapping.v1.KeyMappingHelper;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.client.ToggleKeyMapping;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.resources.Identifier;
public class ClientKeysProbe {
    static void check(boolean v) { if (!v) throw new AssertionError(); }

    static void duplicateCategory(Identifier id) {
        try { Category.register(id); throw new AssertionError("expected duplicate IAE"); }
        catch (IllegalArgumentException ex) {
            check(ex.getMessage().equals(String.format(Locale.ROOT, "Category '%s' is already registered.", id)));
        }
    }

    public static void categories() {
        Category[] builtins = {
            Category.MOVEMENT, Category.MISC, Category.MULTIPLAYER, Category.GAMEPLAY,
            Category.INVENTORY, Category.CREATIVE, Category.SPECTATOR, Category.DEBUG
        };
        String[] paths = {
            "movement", "misc", "multiplayer", "gameplay",
            "inventory", "creative", "spectator", "debug"
        };
        for (int idx = 0; idx < builtins.length; idx++) {
            Category c = builtins[idx];
            check(c.id() == c.id());
            check(c.id().equals(Identifier.withDefaultNamespace(paths[idx])));
            check(c.toString().equals("Category[id=minecraft:" + paths[idx] + "]"));
            duplicateCategory(Identifier.withDefaultNamespace(paths[idx]));
        }
        check(Category.INVENTORY == Category.INVENTORY);
        Identifier id = Identifier.parse("probe:z");
        Category first = Category.register(id);
        check(first.id() == id);
        Category empty = new Category(null);
        check(empty.id() == null && empty.hashCode() == 0 && empty.equals(new Category(null)));
        check(empty.toString().equals("Category[id=null]"));
        check(!empty.equals(first) && !first.equals(empty));
        Category equal = new Category(Identifier.parse("probe:z"));
        check(first != equal && first.equals(equal) && equal.equals(first));
        check(!first.equals(null) && !first.equals(id) && !first.equals(Category.INVENTORY));
        check(first.hashCode() == 31 * "probe".hashCode() + "z".hashCode());
        check(first.toString().equals("Category[id=probe:z]"));
        duplicateCategory(equal.id());
    }

    public static void inputKeys() {
        check(InputConstants.UNKNOWN == Type.KEYBOARD.getOrCreate(0));
        check(Type.values() != Type.values() && Type.values().length == 2);
        check(Type.valueOf("MOUSE") == Type.MOUSE && Type.KEYBOARD == Type.values()[0]);
        Object[][] samples = {
            {Type.KEYBOARD, 0, "key.keyboard.unknown", -1},
            {Type.KEYBOARD, 4, "key.keyboard.a", -1},
            {Type.KEYBOARD, 6, "key.keyboard.c", -1},
            {Type.KEYBOARD, 30, "key.keyboard.1", 1},
            {Type.KEYBOARD, 39, "key.keyboard.0", 0},
            {Type.KEYBOARD, 89, "key.keyboard.keypad.1", 1},
            {Type.KEYBOARD, 98, "key.keyboard.keypad.0", 0},
            {Type.KEYBOARD, 99, "key.keyboard.keypad.period", -1},
            {Type.KEYBOARD, 100, "key.keyboard.world.1", -1},
            {Type.KEYBOARD, 115, "key.keyboard.f24", -1},
            {Type.KEYBOARD, 220, "key.keyboard.keypad.decimal", -1},
            {Type.KEYBOARD, 262, "key.keyboard.media.play", -1},
            {Type.KEYBOARD, 290, "key.keyboard.end.call", -1},
            {Type.MOUSE, 1, "key.mouse.left", -1},
            {Type.MOUSE, 2, "key.mouse.middle", -1},
            {Type.MOUSE, 3, "key.mouse.right", -1},
            {Type.MOUSE, 8, "key.mouse.8", -1},
        };
        for (Object[] row : samples) {
            Type type = (Type) row[0];
            int code = (Integer) row[1];
            String name = (String) row[2];
            int digit = (Integer) row[3];
            Key k = InputConstants.getKey(name);
            check(k == type.getOrCreate(code) && k == InputConstants.getKey(new String(name)));
            check(k.getName() == name && k.toString() == name);
            check(k.getValue() == code && k.getType() == type && k.equals(k));
            check(k.hashCode() == Objects.hash(type, code));
            check(k.getNumericKeyValue().orElse(-1) == digit);
        }
        // KeyEvent lookup
        check(InputConstants.getKey(new KeyEvent(6, 67, 0)) == Type.KEYBOARD.getOrCreate(6));
        // Dynamic keys & separator-agnostic parsing & NAME_MAP overwrite
        Key a = Type.KEYBOARD.getOrCreate(-1234);
        Key b = Type.MOUSE.getOrCreate(-1234);
        check(a != b && !a.equals(b) && !a.equals(null) && !a.equals("key.keyboard.-1234"));
        check(a.getName() == a.toString() && a.getName().equals("key.keyboard.-1234"));
        check(InputConstants.getKey("key.keyboard.-1234") == a);
        check(InputConstants.getKey("key.mouse?-1234") == b);
        check(Type.MOUSE.getOrCreate(30).getNumericKeyValue().orElse(-1) == 1);
        Key one = InputConstants.getKey("key.keyboard.1");
        check(one == Type.KEYBOARD.getOrCreate(30));
        Key replacement = Type.KEYBOARD.getOrCreate(1);
        check(one != replacement && InputConstants.getKey("key.keyboard.1") == replacement);
        check(Type.KEYBOARD.getOrCreate(30) == one);
        try { InputConstants.getKey("key.keyboard.oops"); throw new AssertionError(); }
        catch (NumberFormatException ex) { check(ex.getMessage().equals("For input string: \"oops\"")); }
        try { InputConstants.getKey((String) null); throw new AssertionError(); }
        catch (NullPointerException ex) {
            check(ex.getMessage().equals("Cannot invoke \"String.startsWith(String)\" because \"name\" is null"));
        }
        try { InputConstants.getKey("bogus"); throw new AssertionError(); }
        catch (IllegalArgumentException ex) { check(ex.getMessage().equals("Unknown key name: bogus")); }
    }

    public static void mappings() throws Exception {
        Key a = Type.KEYBOARD.getOrCreate(30), b = Type.MOUSE.getOrCreate(2);
        String name = new String("key.probe.first");
        var first = new KeyMapping(name, 30, Category.INVENTORY);
        check(first.getName() == name && first.getCategory() == Category.INVENTORY);
        check(!first.isUnbound() && first.getDefaultKey() == a);
        check(observer.Keys.current(first) == a && first.saveString() == a.getName());
        check(first.matches(a) && !first.matches(b));
        check(first.matches(new KeyEvent(30, 49, 0)) && !first.matches(new KeyEvent(6, 67, 0)));
        var second = new KeyMapping("key.probe.second", Type.MOUSE, 2, Category.MISC);
        var third = new KeyMapping("key.probe.third", Type.MOUSE, 2, Category.MISC, 5);
        var toggle = new ToggleKeyMapping("key.probe.toggle", 6, Category.MOVEMENT, () -> true, false);
        check(second.getDefaultKey() == b && observer.Keys.current(second) == b);
        check(third.getDefaultKey() == b && toggle.getDefaultKey() == Type.KEYBOARD.getOrCreate(6));
        first.setKey(b);
        check(first.getDefaultKey() == a && observer.Keys.current(first) == b);
        check(first.saveString() == b.getName() && first.matches(b) && !first.matches(a));
        third.setKey(InputConstants.UNKNOWN);
        check(third.isUnbound() && !third.matches(InputConstants.UNKNOWN));
        // KeyMappingHelper & KeyMappingRegistryImpl registration & getBoundKeyOf & null/duplicate guards
        check(KeyMappingHelper.registerKeyMapping(first) == first);
        check(KeyMappingHelper.getBoundKeyOf(first) == b);
        check(KeyMappingHelper.registerKeyMapping(toggle) == toggle);
        check(net.fabricmc.fabric.impl.client.keymapping.KeyMappingRegistryImpl.registerKeyMapping(second) == second);
        try { KeyMappingHelper.registerKeyMapping(null); throw new AssertionError(); }
        catch (NullPointerException ex) { check(ex.getMessage().equals("key mapping cannot be null")); }
        try { KeyMappingHelper.registerKeyMapping(first); throw new AssertionError(); }
        catch (IllegalArgumentException ex) { check(ex.getMessage().contains("twice: key.probe.first")); }
        var dupName = new KeyMapping("key.probe.first", 6, Category.MISC);
        try { KeyMappingHelper.registerKeyMapping(dupName); throw new AssertionError(); }
        catch (IllegalArgumentException ex) { check(ex.getMessage().contains("equal ID: key.probe.first!")); }
    }

    public static void displayCounted() { InputConstants.UNKNOWN.getDisplayName(); }
    public static void labelCounted() { Category.INVENTORY.label(); }
    public static void translatedCounted() {
        new KeyMapping("key.probe.tr", 6, Category.MISC).getTranslatedKeyMessage();
    }
    public static void sameCountedBecauseFabricMixinHooksIt() {
        var x = new KeyMapping("key.probe.same1", 6, Category.MISC);
        var y = new KeyMapping("key.probe.same2", 6, Category.MISC);
        if (x.same(y)) throw new AssertionError("expected counted false, not vanilla true");
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "clientkeys",
        None,
        Some(("fx/ClientKeysProbe.java", source)),
        json!({"main":[
            "fx.ClientKeysProbe::categories",
            "fx.ClientKeysProbe::inputKeys",
            "fx.ClientKeysProbe::mappings",
            "fx.ClientKeysProbe::displayCounted",
            "fx.ClientKeysProbe::labelCounted",
            "fx.ClientKeysProbe::translatedCounted",
            "fx.ClientKeysProbe::sameCountedBecauseFabricMixinHooksIt"
        ]}),
    );
    let r = client_report(&i, w.path(), &[&jar]);
    let failed = r["failed"].as_array().unwrap();
    // All 7 probe entrypoints return cleanly (`same` is hooked by Fabric API's KeyMappingMixin,
    // so it counts and returns neutral false instead of answering vanilla true; display/label/
    // translated return counted Component placeholders discarded by void callers).
    assert_eq!(
        failed,
        &Vec::<Value>::new(),
        "unexpected failures: {failed:?}"
    );
    let results = r["entrypoint_results"].as_array().unwrap();
    let probe_ok = results
        .iter()
        .filter(|e| e["class"] == "fx.ClientKeysProbe" && e["returned"] == true)
        .count();
    assert_eq!(
        probe_ok, 7,
        "expected all 7 probe entrypoints to return: {results:?}"
    );
    let unknown = r["unknown_host_calls"].as_array().unwrap();
    for expected in [
        "com/mojang/blaze3d/platform/InputConstants$Key#getDisplayName()Lnet/minecraft/network/chat/Component;",
        "net/minecraft/client/KeyMapping$Category#label()Lnet/minecraft/network/chat/Component;",
        "net/minecraft/client/KeyMapping#getTranslatedKeyMessage()Lnet/minecraft/network/chat/Component;",
        "net/minecraft/client/KeyMapping#same(Lnet/minecraft/client/KeyMapping;)Z",
    ] {
        assert!(
            unknown.iter().any(|row| row[0].as_str() == Some(expected)),
            "expected counted call {expected} missing from {unknown:?}"
        );
    }
    for row in unknown {
        let key = row[0].as_str().unwrap();
        if key.starts_with("com/mojang/blaze3d/platform/InputConstants")
            || key.starts_with("net/minecraft/client/KeyMapping")
            || key.starts_with("net/fabricmc/fabric/api/client/keymapping/")
        {
            assert!(
                key.contains("#getDisplayName(")
                    || key.contains("#label(")
                    || key.contains("#getTranslatedKeyMessage(")
                    || key.contains("#same("),
                "unexpected counted client-key call: {row}"
            );
        }
    }
}

/// Decaf iron honesty rule: any unpinned selected Mixin targeting a modelled client-key method
/// MUST cause that method (and any producer depending on it) to count & refuse rather than
/// silently returning vanilla answers.
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
fn client_key_mixin_targets_count_honestly() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let src = w.path().join("mxsrc");
    let sources = vec![
        write(
            &src.join("fx/mixin/HookKeyNameMixin.java"),
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "com.mojang.blaze3d.platform.InputConstants$Key", remap = false)
public abstract class HookKeyNameMixin {
    @Inject(method = "getName", at = @At("HEAD"))
    private void hookName(CallbackInfoReturnable<String> cir) {}
}"#,
        ),
        write(
            &src.join("fx/mixin/HookCategoryRegisterMixin.java"),
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.client.KeyMapping$Category", remap = false)
public abstract class HookCategoryRegisterMixin {
    @Inject(method = "register(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/client/KeyMapping$Category;", at = @At("RETURN"))
    private static void hookRegister(net.minecraft.resources.Identifier id, CallbackInfoReturnable<Object> cir) {}
}"#,
        ),
        write(
            &src.join("fx/mixin/HookKeyMappingDefaultMixin.java"),
            r#"package fx.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(targets = "net.minecraft.client.KeyMapping", remap = false)
public abstract class HookKeyMappingDefaultMixin {
    @Inject(method = "isDefault", at = @At("HEAD"))
    private void hookIsDefault(CallbackInfoReturnable<Boolean> cir) {}
}"#,
        ),
        write(
            &src.join("fx/Probe.java"),
            r#"package fx;
import com.mojang.blaze3d.platform.InputConstants;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.KeyMapping.Category;
import net.minecraft.resources.Identifier;
public class Probe {
    public static void hookedKeyName() {
        String s = InputConstants.UNKNOWN.getName();
        if (s != null && s.isEmpty()) throw new AssertionError();
    }
    public static void unhookedKeyValue() {
        if (InputConstants.UNKNOWN.getValue() != 0) throw new AssertionError();
    }
    public static void hookedCategoryRegister() {
        Category.register(Identifier.parse("mx:custom"));
    }
    public static void hookedCategoryConstant() {
        Object unused = Category.INVENTORY;
    }
    public static void hookedIsDefault() {
        var m = new KeyMapping("key.mx.a", 6, null);
        if (m.isDefault()) throw new AssertionError("expected counted refusal");
    }
    public static void unhookedGetName() {
        var m = new KeyMapping("key.mx.b", 6, null);
        if (!"key.mx.b".equals(m.getName())) throw new AssertionError();
    }
}"#,
        ),
    ];
    let classes = w.path().join("mxclasses");
    javac(&i.cp, &sources, &classes);
    let mut files = vec![
        (
            "fabric.mod.json".into(),
            serde_json::to_vec(&json!({
                "schemaVersion": 1,
                "id": "keymixinhonesty",
                "version": "1",
                "depends": {"fabric-api": "*"},
                "mixins": ["keymixinhonesty.mixins.json"],
                "entrypoints": {
                    "main": [
                        "fx.Probe::hookedKeyName",
                        "fx.Probe::unhookedKeyValue",
                        "fx.Probe::hookedCategoryRegister",
                        "fx.Probe::hookedCategoryConstant",
                        "fx.Probe::hookedIsDefault",
                        "fx.Probe::unhookedGetName"
                    ]
                }
            }))
            .unwrap(),
        ),
        (
            "keymixinhonesty.mixins.json".into(),
            serde_json::to_vec(&json!({
                "required": true,
                "package": "fx.mixin",
                "compatibilityLevel": "JAVA_21",
                "client": [
                    "HookKeyNameMixin",
                    "HookCategoryRegisterMixin",
                    "HookKeyMappingDefaultMixin"
                ]
            }))
            .unwrap(),
        ),
    ];
    for entry in [
        "fx/Probe.class",
        "fx/mixin/HookKeyNameMixin.class",
        "fx/mixin/HookCategoryRegisterMixin.class",
        "fx/mixin/HookKeyMappingDefaultMixin.class",
    ] {
        files.push((entry.into(), fs::read(classes.join(entry)).unwrap()));
    }
    let jar = w.path().join("keymixinhonesty.jar");
    fs::write(&jar, zip(files)).unwrap();
    let r = client_report(&i, w.path(), &[&jar]);
    let failed = r["failed"].as_array().unwrap();
    let unknown = r["unknown_host_calls"].as_array().unwrap();
    // 2 unhooked probes (`unhookedKeyValue`, `unhookedGetName`) succeed; the 4 hooked probes
    // count (`hookedKeyName` discards a counted String placeholder, while the other 3 refuse).
    let probe_ok = r["entrypoint_results"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["class"] == "fx.Probe" && e["returned"] == true)
        .count();
    assert!(
        probe_ok >= 2,
        "expected unhooked probes to return cleanly: failed={failed:?}"
    );
    assert!(
        !failed
            .iter()
            .any(|e| e.as_str().unwrap().contains("AssertionError")),
        "unexpected AssertionError in mixin honesty test: {failed:?}"
    );
    // Every hooked method MUST count!
    for expected in [
        "com/mojang/blaze3d/platform/InputConstants$Key#getName()Ljava/lang/String;",
        "net/minecraft/client/KeyMapping$Category#register(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/client/KeyMapping$Category;",
        "net/minecraft/client/KeyMapping$Category#INVENTORYLnet/minecraft/client/KeyMapping$Category;",
        "net/minecraft/client/KeyMapping#isDefault()Z",
    ] {
        assert!(
            unknown.iter().any(|row| row[0].as_str() == Some(expected)),
            "hooked member {expected} was NOT counted! unknown={unknown:?}, failed={failed:?}"
        );
    }
}

/// An optional local overlay after the runtime but ahead of fdcd7c055. Expected
/// registrations, numeric switch arms and messages come from local javap facts.
/// The oracle never loads game classes. Also check mod field rewrites vs direct
/// reads in a test-only observer on the parent classpath.
#[test]
#[ignore = "requires local DECAF_INPUT_TABLE and DECAF_INPUT_OVERLAY"]
fn local_input_registry() {
    check_input_registry(&std::env::var("DECAF_INPUT_OVERLAY").unwrap(), true);
    if let Ok(vanilla) = std::env::var("DECAF_INPUT_VANILLA") {
        check_input_registry(&vanilla, false);
    }
}

fn check_input_registry(overlay: &str, fabric: bool) {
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
        if (@FABRIC@) {
            check(order.get(8) == fourth && order.get(9) == second);
            check(order.get(10) == third && order.get(11) == first);
        } else {
            check(order.get(8) == first && order.get(9) == second);
            check(order.get(10) == third && order.get(11) == fourth);
        }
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
        .replace("@FABRIC@", if fabric { "true" } else { "false" })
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
    assert_eq!(r["failed"].as_array().unwrap().len(), 5, "{}", r["failed"]);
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
        (
            "net/minecraft/client/Minecraft#getInstance()Lnet/minecraft/client/Minecraft;",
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

/// Exercise the shipped cast/invoke pair. The next call reads a separate
/// mixin field. It must refuse rather than return a fresh KeyModifiers.none().
#[test]
#[ignore = "requires DECAF_CLIENT_MODS, client overlay, Fabric API and release shims"]
fn client_kuma_reads_current_key_before_counting_injected_modifiers() {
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
import net.blay09.mods.kuma.api.InputBinding;
import net.minecraft.client.KeyMapping;
import com.mojang.blaze3d.platform.InputConstants.Type;
public class Binding {
    public static void read() {
        var mapping = new KeyMapping("test.kuma", 30, KeyMapping.Category.INVENTORY);
        mapping.setKey(Type.MOUSE.getOrCreate(2));
        InputBinding.of(mapping);
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "bindingtest",
        None,
        Some(("fx/Binding.java", probe)),
        json!({"main":["fx.Binding::read"]}),
    );
    i.cp = runtime;
    let r = client_report(&i, w.path(), &[&api, &jar]);
    assert_eq!(r["mixin"]["failed_transformations"], 0, "{}", r["failed"]);
    assert!(
        r["failed"].as_array().unwrap().iter().any(|line| {
            let msg = line.as_str().unwrap();
            msg.starts_with("main fx.Binding: net.blay09.mods.kuma.api.KumaKeyMapping:")
                && msg.contains("KeyMapping#<injectedInterface>")
        }),
        "{}",
        r["failed"]
    );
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
    assert_eq!(l.report["failed"], json!([]));
    assert!(
        !l.report["unknown_host_calls"]
            .to_string()
            .contains("java/util/stream/Stream#")
    );
}

/// Both vanilla mappers are unavailable. Run the handler through argument
/// evaluation, and count only a rejected terminal put with discarded result.
#[test]
#[ignore = "requires Fabric API, runtime and release shims"]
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
        for key in [
            format!("{owner}#bootstrap"),
            format!("{owner}#ID_MAPPERLnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;"),
            "net/minecraft/util/ExtraCodecs$LateBoundIdMapper#put(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;".to_owned(),
        ] {
            assert!(r["unknown_host_calls"].as_array().unwrap().contains(&json!([key, 1])), "{key}");
        }
    }
}

// Omit the weaver explicitly to exercise both the side gate and unknown rows.
fn without_weaver(kind: &str, why: &str) {
    let (mut i, w, jar) = fixture("r20fixture", None);
    i.cp =
        i.cp.split(':')
            .filter(|p| !p.contains("sponge-mixin-"))
            .collect::<Vec<_>>()
            .join(":");
    let l = launch_report(&i, w.path(), kind, &i.api, &jar, kind);
    // No weaver, so Mixin's selection is unknown and no codec constant is
    // vanilla's for sure (`clinit_hooks.rs`): the two Fabric API initializers
    // that build on `Identifier`'s codecs stop at their first use of the
    // counted constant, as the minimal class path's runs do.
    let failed = l.report["failed"].as_array().unwrap();
    let text = |f: &Value| f.as_str().unwrap().to_owned();
    assert_eq!(failed.len(), 2, "{kind}: {failed:?}");
    assert!(
        failed.iter().map(text).any(|f| f.contains("BiomeModifiersImpl")
            && f.ends_with("counted host call net/minecraft/resources/Identifier#CODECLcom/mojang/serialization/Codec; was used")),
        "{kind}: {failed:?}"
    );
    assert!(
        failed.iter().map(text).any(|f| f.contains("ModProtocolInit")
            && f.ends_with("counted host call net/minecraft/resources/Identifier#STREAM_CODECLnet/minecraft/network/codec/StreamCodec; was used")),
        "{kind}: {failed:?}"
    );
    veto(kind, &l, why);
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

/// The registry epoch (`registry_epoch.rs`) on a real Fabric API 0.168.0
/// launch. The loader opens it (the whole Mixin plan is Fabric API's own), but
/// Fabric API's bootstrap is counted before any mod initializer runs:
/// `Bootstrap#bootStrap`, `BuiltInRegistries#createContents`/`freeze`, its
/// own initializers and its game-side Mixin hooks (`BlocksMixin`). Each of
/// those could have registered entries the host never saw, so the epoch is
/// closed by the time a mod asks, and a block-registry miss stays counted. The
/// epoch's exact answer is pinned by the hnj unit tests.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn registry_epoch_is_closed_by_fabric_api_bootstrap_counts() {
    // The minimal class path stops Fabric API's own initializers earlier.
    if minimal() {
        return;
    }
    const OPTIONAL: &str = "net/minecraft/core/DefaultedMappedRegistry#getOptional(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;";
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
public class Epoch {
    public static void probe() {
        BuiltInRegistries.BLOCK.getOptional(Identifier.fromNamespaceAndPath("epochprobe", "missing"));
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "epochprobe",
        None,
        Some(("fx/Epoch.java", source)),
        json!({"main":["fx.Epoch::probe"]}),
    );
    let main = launch_report(&i, w.path(), "epoch", &i.api, &jar, "main");
    // The plan is Fabric API's own (the probe mod carries no Mixin), so
    // Plan::open offered the epoch; the counts below are what closed it.
    assert_eq!(
        main.report["fabric_boot"]["registry_epoch_offered"], true,
        "{}",
        main.report
    );
    let failed = main.report["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{}", main.report);
    assert!(
        failed[0].as_str().unwrap().contains(OPTIONAL),
        "{}",
        main.report
    );
    assert_eq!(main.counted(OPTIONAL), 1, "{}", main.report);
    // What closed it: counted bootstrap work ahead of every mod.
    for member in [
        "net/minecraft/server/Bootstrap#bootStrap",
        "net/minecraft/core/registries/BuiltInRegistries#createContents",
    ] {
        assert!(main.counted(member) > 0, "{member}: {}", main.report);
    }
}

/// F1-A: Fabric API 0.168.0's `IngredientMixin` (fabric-recipe-api-v1)
/// hooks `Ingredient.<clinit>`: `injectCodec` at TAIL replaces `CODEC` with a
/// codec that also reads custom ingredients, and two
/// `@ModifyExpressionValue`s wrap both stream codecs. Game Mixins are never
/// woven on HotSpot, so the vanilla codec the host used to build for
/// `Ingredient.CODEC` (`DfuCodecs.buildIngredientCodec`) was a wrong answer
/// in every Fabric API launch. With the selected plan read after Mixin's
/// selection (`clinit_hooks.rs`) the read is counted, while a codec constant
/// of a class no selected Mixin targets (`Identifier.CODEC`) is still
/// answered. Disabling the gate turns the first count into an answer.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_codec_constant_of_a_hooked_class_is_counted() {
    if minimal() {
        return;
    }
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let source = r#"package fx;
public class Codecs {
    public static void probe() {
        Object ingredient = net.minecraft.world.item.crafting.Ingredient.CODEC;
        Object identifier = net.minecraft.resources.Identifier.CODEC;
        if (ingredient == null || identifier == null) throw new AssertionError("null codec");
    }
}"#;
    let jar = fixture_mod(
        w.path(),
        &i,
        "codecprobe",
        None,
        Some(("fx/Codecs.java", source)),
        json!({"main":["fx.Codecs::probe"]}),
    );
    let main = launch_report(&i, w.path(), "codecs", &i.api, &jar, "main");
    let counted = |needle: &str| -> u64 {
        main.report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row[0].as_str().is_some_and(|key| key.contains(needle)))
            .map(|row| row[1].as_u64().unwrap())
            .sum()
    };
    assert!(
        counted("net/minecraft/world/item/crafting/Ingredient#CODEC") > 0,
        "{}",
        main.report
    );
    assert_eq!(
        counted("net/minecraft/resources/Identifier#CODEC"),
        0,
        "{}",
        main.report
    );
}

/// F1 review P2-2: the resolve-time bootstrap pass runs before Mixin's
/// selection exists, so it reads the vanilla codec models. A callback that
/// reads `Ingredient.CODEC` there got vanilla's codec while Fabric API's
/// `IngredientMixin` is selected. Once `Plan::open` settles the selection,
/// that read is counted under its own key, and a read of a class the
/// selection leaves alone (`Identifier.CODEC`, with Fabric API alone) is not.
/// The callback must really have run in the pass (not counted as
/// `DataComponents#<clinit>`). Settling without counting fails this test
/// (revert (f)).
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn a_hooked_codec_the_bootstrap_pass_read_is_counted_at_open() {
    if minimal() {
        return;
    }
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "passcodec",
        Some(
            r#"tail:Object ingredient = net.minecraft.world.item.crafting.Ingredient.CODEC;
        Object identifier = net.minecraft.resources.Identifier.CODEC;
        if (ingredient == null || identifier == null) throw new IllegalStateException("null codec");"#,
        ),
        None,
        json!({"main":["fx.Main"]}),
    );
    let main = launch_report(&i, w.path(), "passcodec", &i.api, &jar, "main");
    let counted = |needle: &str| -> u64 {
        main.report["unknown_host_calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row[0].as_str().is_some_and(|key| key.contains(needle)))
            .map(|row| row[1].as_u64().unwrap())
            .sum()
    };
    const PASS: &str = "(answered by the resolve-time pass before Mixin's selection)";
    assert_eq!(main.report["booted"], true, "{}", main.report);
    assert_eq!(
        counted("net/minecraft/core/component/DataComponents#<clinit>"),
        0,
        "the callback was counted, not run: {}",
        main.report
    );
    assert_eq!(
        counted(&format!(
            "net/minecraft/world/item/crafting/Ingredient#CODEC{PASS}"
        )),
        1,
        "{}",
        main.report
    );
    assert_eq!(
        counted(&format!("net/minecraft/resources/Identifier#CODEC{PASS}")),
        0,
        "{}",
        main.report
    );
}

/// F1 review P1-1: the host answers `Identifier.toString()` with a fresh
/// String, as vanilla does; c2me's applied `MixinIdentifier` caches it per
/// instance, so with a selected Mixin on `Identifier` the call is counted.
/// Fabric API alone targets no `Identifier` member: answered, uncounted.
/// Disabling the host gate fails the second half (revert (g)).
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn identifier_to_string_is_counted_under_an_identifier_mixin() {
    if minimal() {
        return;
    }
    const TO_STRING: &str = "net/minecraft/resources/Identifier#toString()Ljava/lang/String;";
    let source = r#"package fx;
public class Ids {
    public static void probe() {
        net.minecraft.resources.Identifier id =
            net.minecraft.resources.Identifier.fromNamespaceAndPath("idprobe", "x");
        String text = id.toString();
    }
}"#;
    let i = inputs();
    for (mixin, counted) in [(None, false), (Some("identifier"), true)] {
        let w = tempfile::tempdir().unwrap();
        let jar = fixture_mod(
            w.path(),
            &i,
            "idprobe",
            mixin,
            Some(("fx/Ids.java", source)),
            json!({"main":["fx.Ids::probe"]}),
        );
        let main = launch_report(&i, w.path(), "ids", &i.api, &jar, "main");
        assert_eq!(main.report["booted"], true, "{}", main.report);
        // Fabric API's own entrypoints may call it too: at least the probe's.
        assert_eq!(
            main.counted(TO_STRING) > 0,
            counted,
            "mixin {mixin:?}: {}",
            main.report
        );
    }
}

/// `jar` with every class named `*/{class}.class` in it, or in a jar nested in it, renaming its
/// member `from` to the equally long `to`.
fn renamed_member(jar: &[u8], class: &str, from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut archive = ZipArchive::new(Cursor::new(jar)).unwrap();
    let mut files = Vec::new();
    for n in 0..archive.len() {
        let mut entry = archive.by_index(n).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.ends_with('/') {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name.ends_with(".jar") {
            bytes = renamed_member(&bytes, class, from, to);
        } else if name.ends_with(&format!("/{class}.class")) {
            let mut at = 0;
            while let Some(found) = bytes[at..]
                .windows(from.len())
                .position(|w| w == from.as_bytes())
            {
                bytes[at + found..at + found + to.len()].copy_from_slice(to.as_bytes());
                at += found + to.len();
            }
        }
        files.push((name, bytes));
    }
    zip(files)
}

/// The entries of `jar`, with those of `drop`'s keys taken out of its `fabric.mod.json`.
fn without_metadata(jar: &[u8], drop: &[&str]) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(jar)).unwrap();
    let mut files = Vec::new();
    for n in 0..archive.len() {
        let mut entry = archive.by_index(n).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name.ends_with('/') {
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "fabric.mod.json" {
            let mut meta: Value = serde_json::from_slice(&bytes).unwrap();
            for key in drop {
                meta.as_object_mut().unwrap().remove(*key);
            }
            bytes = serde_json::to_vec(&meta).unwrap();
        }
        files.push((name, bytes));
    }
    zip(files)
}

/// The jar nested in `jar` whose path contains `name`.
fn nested_jar(jar: &[u8], name: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(jar)).unwrap();
    for n in 0..archive.len() {
        let mut entry = archive.by_index(n).unwrap();
        if entry.name().unwrap().contains(name) {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            return bytes;
        }
    }
    panic!("no nested {name}");
}

/// F1 item 1: the proof behind the modelled c2me cache (`IdentifierText.java`), on two modules
/// of the real c2me 0.4.2-alpha.0.126 jar: `opts.allocs` as it is, and `base` for the classes
/// its plugin extends, without `base`'s own Mixins and entrypoint (whose plugin wants natives and
/// the game's netty). With c2me alone the probe sees one String per instance, and
/// `Identifier.CODEC` encodes that same String. Each
/// change to the plan the proof doesn't know puts the count back, and the probe's use of the
/// placeholder is refused:
///
/// * another Mixin into `Identifier` (revert: answering null from `unpinned` for it);
/// * other bytes in c2me's Mixin, here its cache field renamed (revert: no digest check);
/// * a Mixin extension from a config plugin (revert: `extensions` answering null);
/// * the same extension from a `preLaunch` entrypoint, after the first check. Texts were
///   answered from the cache by then, so that is counted by name (revert: no recheck).
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims, and DECAF_C2ME_JAR"]
fn c2me_identifier_cache_is_proven_or_counted() {
    const TO_STRING: &str = "net/minecraft/resources/Identifier#toString()Ljava/lang/String;";
    const LATE: &str = "net/minecraft/resources/Identifier#toString(cached before a preLaunch entrypoint changed Mixin's extensions)Ljava/lang/String;";
    const EXTENSION: &str = r#"
        var transformer = (org.spongepowered.asm.mixin.transformer.IMixinTransformer)
                org.spongepowered.asm.mixin.MixinEnvironment.getDefaultEnvironment().getActiveTransformer();
        ((org.spongepowered.asm.mixin.transformer.ext.Extensions) transformer.getExtensions()).add(
                new org.spongepowered.asm.mixin.transformer.ext.IExtension() {
            public boolean checkActive(org.spongepowered.asm.mixin.MixinEnvironment e) { return true; }
            public void preApply(org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext c) {}
            public void postApply(org.spongepowered.asm.mixin.transformer.ext.ITargetClassContext c) {}
            public void export(org.spongepowered.asm.mixin.MixinEnvironment e, String n, boolean f,
                    org.objectweb.asm.tree.ClassNode c) {}
        });"#;
    let source = r#"package fx;
import net.minecraft.resources.Identifier;
public class Ids implements net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint {
    public void onPreLaunch() { PRE }
    public static void probe() {
        Identifier id = Identifier.fromNamespaceAndPath("idprobe", "x");
        Identifier equal = Identifier.fromNamespaceAndPath("idprobe", "x");
        String text = id.toString();
        if (!text.equals("idprobe:x")) throw new AssertionError("text " + text);
        if (id.toString() != text) throw new AssertionError("no cache");
        if (equal.toString() == text) throw new AssertionError("a shared cache");
        // The codec encodes through the same toString, before or after a direct call.
        if (encoded(id) != text) throw new AssertionError("the codec encoded another String");
        var json = Identifier.CODEC.encodeStart(com.mojang.serialization.JsonOps.INSTANCE, id).getOrThrow();
        if (json.getAsString() != text) throw new AssertionError("the codec's JSON holds another String");
        Identifier first = Identifier.parse("idprobe:encoded");
        Object kept = encoded(first);
        if (first.toString() != kept) throw new AssertionError("no cache after an encode");
        Identifier decoded = Identifier.CODEC
                .parse(com.mojang.serialization.JavaOps.INSTANCE, text).getOrThrow();
        if (decoded.toString() == text) throw new AssertionError("a decoded instance shares a cache");
        if (decoded.toString() != decoded.toString()) throw new AssertionError("a decoded instance has no cache");
    }
    private static Object encoded(Identifier id) {
        return Identifier.CODEC.encodeStart(com.mojang.serialization.JavaOps.INSTANCE, id).getOrThrow();
    }
}"#;
    let i = inputs();
    let whole = fs::read(std::env::var_os("DECAF_C2ME_JAR").expect("set DECAF_C2ME_JAR")).unwrap();
    let base = without_metadata(
        &nested_jar(&whole, "c2me-fabric-base-"),
        &["mixins", "entrypoints", "accessWidener"],
    );
    let c2me = nested_jar(&whole, "c2me-fabric-opts-allocs-");
    let changed = renamed_member(&c2me, "MixinIdentifier", "cachedString", "cachedStrinG");
    assert_ne!(c2me, changed);
    for (label, mixin, early, jar, verdict) in [
        ("cached", None, false, &c2me, "cached"),
        (
            "mixin",
            Some("identifier"),
            false,
            &c2me,
            "unpinned fx.mixin.IdMixin",
        ),
        (
            "bytes",
            None,
            false,
            &changed,
            "changed com.ishland.c2me.opts.allocs.mixin.MixinIdentifier",
        ),
        (
            "extension",
            Some(EXTENSION),
            false,
            &c2me,
            "extension fx.mixin.DumpPlugin$1",
        ),
        ("late", None, true, &c2me, "cached"),
    ] {
        let w = tempfile::tempdir().unwrap();
        let probe = fixture_mod(
            w.path(),
            &i,
            "idprobe",
            mixin,
            Some((
                "fx/Ids.java",
                &source.replace("PRE", if early { EXTENSION } else { "" }),
            )),
            json!({"preLaunch":["fx.Ids"],"main":["fx.Ids::probe"]}),
        );
        let target = w.path().join("c2me-opts-allocs.jar");
        fs::write(&target, jar).unwrap();
        let base_jar = w.path().join("c2me-base.jar");
        fs::write(&base_jar, &base).unwrap();
        let report = w.path().join("report.json");
        let output = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"))
            .current_dir(w.path())
            .args(["run", "--kind", "preLaunch,main,server", "--facts"])
            .arg(&i.facts)
            .args(["--cp", &i.cp, "--report-file"])
            .arg(&report)
            .args([&i.api, &base_jar, &target, &probe])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        let r: Value = serde_json::from_slice(
            &fs::read(&report).unwrap_or_else(|e| panic!("{label}: {e}: {stderr}")),
        )
        .unwrap();
        assert_eq!(
            r["fabric_boot"]["identifier_text"], verdict,
            "{label}: {}: {stderr}",
            r["failed"]
        );
        let failed = r["failed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f.as_str().unwrap().contains("fx.Ids"));
        let counted = |key: &str| {
            r["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0] == key)
        };
        let proven = label == "cached";
        assert_eq!(failed, !proven, "{label}: {}", r["failed"]);
        if !proven {
            assert!(counted(TO_STRING), "{label}: {}", r["unknown_host_calls"]);
        }
        assert_eq!(
            counted(LATE),
            label == "late",
            "{label}: {}",
            r["unknown_host_calls"]
        );
    }
}

/// F1-B: five of Fabric API's bootstrap callbacks change only what a mod can't read without a
/// count (`loader/bootstrap_unobservable.rs`), so a launch counts none of them. Two halves:
///
/// * they are left out for the pinned modules only. With one byte changed in each module all
///   five are counted again (revert: `callbacks` ignoring the digest);
/// * the reads the proofs name are counted, each on its own. If one of them gets a model, the
///   model has to know what the callback did, and this fails.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn fabric_api_bootstrap_callbacks_are_counted_at_the_read() {
    if minimal() {
        return;
    }
    const CALLBACKS: [&str; 5] = [
        "net/minecraft/world/entity/ai/behavior/GiveGiftToHero#<clinit>",
        "net/minecraft/world/entity/ai/attributes/DefaultAttributes#<clinit>*",
        "net/fabricmc/fabric/mixin/object/builder/EntityDataSerializersMixin#storeVanillaHandlers(",
        "net/fabricmc/fabric/mixin/recipe/ingredient/IngredientMixin#injectCodec(",
        "net/fabricmc/fabric/mixin/biome/TheEndBiomeSourceMixin#modifyCodec(",
    ];
    const READS: [&str; 12] = [
        "net/minecraft/world/item/crafting/Ingredient#CODEC",
        "net/minecraft/world/item/crafting/Ingredient#CONTENTS_STREAM_CODEC",
        "net/minecraft/world/level/biome/TheEndBiomeSource#CODEC",
        "net/minecraft/world/entity/ai/attributes/DefaultAttributes#getSupplier(",
        "net/minecraft/world/entity/ai/attributes/DefaultAttributes#hasSupplier(",
        "net/minecraft/network/syncher/EntityDataSerializers#registerSerializer(",
        "net/minecraft/network/syncher/EntityDataSerializers#getSerializer(",
        "net/fabricmc/fabric/api/registry/VillagerInteractionRegistries#registerGiftLootTable(",
        "net/fabricmc/fabric/api/object/builder/v1/entity/FabricDefaultAttributeRegistry#register(",
        "net/fabricmc/fabric/api/object/builder/v1/entity/FabricEntityDataRegistry#register(",
        "net/fabricmc/fabric/api/object/builder/v1/entity/FabricEntityDataRegistry#get(",
        "net/fabricmc/fabric/api/recipe/v1/ingredient/CustomIngredientSerializer#get(",
    ];
    let source = r#"package fx;
import net.fabricmc.fabric.api.object.builder.v1.entity.*;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.ai.attributes.*;
public class Reads {
    static Object kept;
    public static void probe() {
        Identifier id = Identifier.fromNamespaceAndPath("reads", "x");
        for (Runnable read : new Runnable[] {
                () -> kept = net.minecraft.world.item.crafting.Ingredient.CODEC,
                () -> kept = net.minecraft.world.item.crafting.Ingredient.CONTENTS_STREAM_CODEC,
                () -> kept = net.minecraft.world.level.biome.TheEndBiomeSource.CODEC,
                () -> kept = DefaultAttributes.getSupplier(null),
                () -> DefaultAttributes.hasSupplier(null),
                () -> net.minecraft.network.syncher.EntityDataSerializers.registerSerializer(null),
                () -> kept = net.minecraft.network.syncher.EntityDataSerializers.getSerializer(0),
                () -> net.fabricmc.fabric.api.registry.VillagerInteractionRegistries
                        .registerGiftLootTable(null, null),
                () -> FabricDefaultAttributeRegistry.register(null, (AttributeSupplier) null),
                () -> FabricEntityDataRegistry.register(id, null),
                () -> kept = FabricEntityDataRegistry.get(id),
                () -> kept = net.fabricmc.fabric.api.recipe.v1.ingredient.CustomIngredientSerializer.get(id)}) {
            // Each on its own: a placeholder may refuse its use.
            try { read.run(); } catch (Throwable refused) { }
        }
    }
}"#;
    let i = inputs();
    let mut changed = fs::read(&i.api).unwrap();
    for (class, from, to) in [
        (
            "GiveGiftToHeroAccessor",
            "fabric_getGifts",
            "fabric_getGiftz",
        ),
        ("DefaultAttributesAccessor", "getRegistry", "getRegistrz"),
        ("IngredientMixin", "onHeadEquals", "onHeadEqualz"),
        ("TheEndBiomeSourceMixin", "clearLookup", "clearLookuq"),
    ] {
        let next = renamed_member(&changed, class, from, to);
        assert_ne!(next, changed, "{class}");
        changed = next;
    }
    let w = tempfile::tempdir().unwrap();
    let other = w.path().join("fabric-api-changed.jar");
    fs::write(&other, &changed).unwrap();
    let probe = fixture_mod(
        w.path(),
        &i,
        "reads",
        None,
        Some(("fx/Reads.java", source)),
        json!({"main":["fx.Reads::probe"]}),
    );
    for (label, api, left_out) in [("pinned", &i.api, true), ("changed", &other, false)] {
        let main = launch_report(&i, w.path(), label, api, &probe, "main");
        let counted = |key: &str| {
            main.report["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0].as_str().unwrap().starts_with(key))
        };
        for key in CALLBACKS {
            assert_eq!(counted(key), !left_out, "{label} {key}: {}", main.report);
        }
        let missed: Vec<_> = READS.iter().filter(|key| !counted(key)).collect();
        assert!(missed.is_empty(), "{label} {missed:?}: {}", main.report);
    }
    // A mod's own accessor to either replaced map is refused before it hands the map out.
    for field in [
        "net.minecraft.world.entity.ai.behavior.GiveGiftToHero#GIFTS",
        "net.minecraft.world.entity.ai.attributes.DefaultAttributes#SUPPLIERS",
    ] {
        let w = tempfile::tempdir().unwrap();
        let probe = fixture_mod(
            w.path(),
            &i,
            "reads",
            Some(&format!("accessor:{field}")),
            Some((
                "fx/Own.java",
                "package fx; public class Own { public static void probe() { fx.mixin.MapAccessor.map(); } }",
            )),
            json!({"main":["fx.Own::probe"]}),
        );
        let main = launch_report(&i, w.path(), "accessor", &i.api, &probe, "main");
        let failed = main.report["failed"].to_string();
        eprintln!("{field}: {failed}");
        assert!(failed.contains("main fx.Own: "), "{field}: {}", main.report);
    }
}

/// The other side of the loader's plan gate (P6 review P2-1). One more
/// selected Mixin, here an empty one into a Fabric API class that touches no
/// registry, changes the plan's hash away from Fabric API 0.168.0's own, and
/// `Plan::open` must not offer the registry epoch: any other plan may carry a
/// Mixin that changes what bootstrap registers or how a lookup reads the map.
/// Deleting the `if fabric_api_only` gate in `Plan::open` offers it here and
/// fails this test.
#[test]
#[ignore = "requires pinned Fabric API, runtime and release shims"]
fn registry_epoch_is_not_offered_to_another_plan() {
    let i = inputs();
    let w = tempfile::tempdir().unwrap();
    let jar = fixture_mod(
        w.path(),
        &i,
        "epochplan",
        Some("mixin"),
        None,
        json!({"main":["fx.Main"]}),
    );
    let main = launch_report(&i, w.path(), "epochplan", &i.api, &jar, "main");
    assert_eq!(
        main.report["fabric_boot"]["registry_epoch_offered"], false,
        "{}",
        main.report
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
