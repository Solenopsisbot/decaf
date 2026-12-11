//! H10 in-game r5, review B5: the reviewer's `ri4` dual-loader probe, kept as a test.
//!
//! A jar with a `fabric.mod.json` that names no Mixin config and a `META-INF/neoforge.mods.toml`
//! whose `[[mixins]]` names one (`dual.neoforge.mixins.json`, a Mixin on `dual.Target.side` in
//! its own package `dual.nfmixin`). Real Fabric Loader reads Mixin configs only from
//! `fabric.mod.json`, so on a Fabric launch the NeoForge config is nobody's: the entrypoint runs
//! as written (`DUAL_SIDE=fabric`) and nothing is counted.
//!
//! Before the fix (`loader/fabric_view.rs`), the launch's interpreter-side model read the
//! NeoForge config and the start counted `dual/Target#<load>()V`, so a clean jar read hollow.
//! Reverting the Fabric view makes this test fail on that count. `embed_ticks`'
//! `a_dual_loader_jar_on_fabric_weaves_only_its_fabric_mixins` runs through the `ticks` command,
//! whose report doesn't show this count, so the probe's own path is kept here: the JVM in this
//! test's process, the start's host read directly.
//!
//! Its own test binary: a process holds one JVM, and `embed_ticks` already makes one in-process.
//!
//! Inputs as `embed_ticks` (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`).
use decaf_hotspot::embed;
use decaf_hotspot::vm::{Vm, VmConfig};
use serde_json::json;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::{ZipWriter, write::SimpleFileOptions};

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Inputs {
    facts: PathBuf,
    cp: String,
    resolver: String,
}

/// `embed_ticks`' inputs: the release's shims in place of the build's shim jar.
fn inputs() -> Option<Inputs> {
    let shims = std::env::var_os("DECAF_MODMETA_SHIMS");
    let cp = std::env::var("DECAF_FABRIC_CP").ok();
    let resolver = std::env::var("DECAF_FABRIC_RESOLVER_CP").ok();
    let (Some(shims), Some(cp), Some(resolver)) = (shims, cp, resolver) else {
        assert!(
            std::env::var_os("DECAF_REQUIRE_MODMETA").is_none(),
            "DECAF_REQUIRE_MODMETA is set but DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP or \
             DECAF_FABRIC_RESOLVER_CP is not"
        );
        eprintln!(
            "skipped: needs DECAF_MODMETA_SHIMS, DECAF_FABRIC_CP and DECAF_FABRIC_RESOLVER_CP"
        );
        return None;
    };
    let shims = PathBuf::from(shims);
    let cp = std::iter::once(shims.join("shims.jar").to_str().unwrap().to_owned())
        .chain(
            cp.split(':')
                .filter(|entry| !entry.is_empty() && !entry.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
    Some(Inputs {
        facts: shims.join("facts.txt"),
        cp,
        resolver,
    })
}

fn javac(classpath: &str, sources: &[PathBuf], out: &Path) {
    let compiled = Command::new("javac")
        .args(["--release", "21", "-nowarn", "-cp", classpath, "-d"])
        .arg(out)
        .args(sources)
        .output()
        .expect("javac");
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

fn sources(dir: &Path, files: &[(&str, &str)]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|(name, text)| {
            let path = dir.join(format!("{name}.java"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        })
        .collect()
}

/// The probe's classes. `ModInitializer` is a compile-only stand-in: the shims answer it.
const SOURCES: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "dual/Target",
        r#"package dual;
public class Target {
    public static String side() { return "fabric"; }
}
"#,
    ),
    (
        "dual/nfmixin/NeoForgeOnlyMixin",
        r#"package dual.nfmixin;
import dual.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = Target.class, remap = false)
public class NeoForgeOnlyMixin {
    @Inject(method = "side", at = @At("HEAD"), cancellable = true, remap = false)
    private static void hijack(CallbackInfoReturnable<String> cir) {
        cir.setReturnValue("NEOFORGE_MIXIN_RAN_ON_FABRIC");
    }
}
"#,
    ),
    (
        "dual/FabricMain",
        r#"package dual;
import net.fabricmc.api.ModInitializer;
public class FabricMain implements ModInitializer {
    @Override public void onInitialize() {
        System.out.println("DUAL_SIDE=" + Target.side());
    }
}
"#,
    ),
];

/// The probe's jar (`ri4/probe_dual_loader_neoforge_mixin.sh`), byte for byte in its entries.
fn dual_jar(work: &Path, inputs: &Inputs) -> PathBuf {
    let classes = work.join("classes");
    // Sponge Mixin's annotations are on the inputs' class path.
    javac(&inputs.cp, &sources(&work.join("src"), SOURCES), &classes);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put(
        "fabric.mod.json",
        json!({"schemaVersion": 1, "id": "dual_mod", "version": "1.0.0",
               "entrypoints": {"main": ["dual.FabricMain"]}})
        .to_string()
        .as_bytes(),
    );
    put(
        "META-INF/neoforge.mods.toml",
        b"modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\n\
          modId=\"dual_mod\"\n[[mixins]]\nconfig=\"dual.neoforge.mixins.json\"\n",
    );
    put(
        "dual.neoforge.mixins.json",
        json!({"required": true, "package": "dual.nfmixin", "compatibilityLevel": "JAVA_21",
               "mixins": ["NeoForgeOnlyMixin"]})
        .to_string()
        .as_bytes(),
    );
    for class in [
        "dual/Target",
        "dual/FabricMain",
        "dual/nfmixin/NeoForgeOnlyMixin",
    ] {
        put(
            &format!("{class}.class"),
            &fs::read(classes.join(format!("{class}.class"))).unwrap(),
        );
    }
    let jar = work.join("dual-mod.jar");
    fs::write(&jar, zip.finish().unwrap().into_inner()).unwrap();
    jar
}

/// See the module docs.
#[test]
fn a_neoforge_only_mixin_config_is_nobodys_on_a_fabric_launch() {
    let Some(inputs) = inputs() else { return };
    let work =
        Work(std::env::temp_dir().join(format!("decaf-embed-dual-ri4-{}", std::process::id())));
    let _ = fs::remove_dir_all(&work.0);
    fs::create_dir_all(&work.0).unwrap();
    let jar = dual_jar(&work.0, &inputs);

    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let jars = vec![jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &inputs.resolver,
        game_version: Some("26.3"),
    };
    let mut attachment = vm.attach().unwrap();
    // SAFETY: the environment is this attached thread's, used only while it stays attached.
    let mut env = unsafe { attachment.raw_env() };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    attachment.detach().unwrap();
    let prepared = embed::prepare_fabric(&launch, selection).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: as above.
    let mut env = unsafe { attachment.raw_env() };
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    let (console, counted) = session
        .with_host(|host| {
            (
                host.take_stdout()
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
                host.unknown_host_calls(),
            )
        })
        .unwrap();
    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: nothing of this JVM is used after it is destroyed.
    let _ = unsafe { vm.destroy() };

    assert_eq!(start.ran, 1, "{:?}", start.failures);
    assert!(start.failures.is_empty(), "{:?}", start.failures);
    assert_eq!(console, ["DUAL_SIDE=fabric"]);
    // Before the fix: `[("dual/Target#<load>()V", 1)]`.
    assert_eq!(counted, [], "a clean jar is counted nothing");
}
