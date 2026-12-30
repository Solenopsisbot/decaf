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
//! `embed_dual_reads` checks, on its own jar, that mods still read the jar's files as they are.
//!
//! Inputs as `embed_ticks` (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`).
mod dual;

use dual::{Inputs, Started, inputs, javac, sources, start, work};
use serde_json::json;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::{ZipWriter, write::SimpleFileOptions};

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
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_neoforge_only_mixin_config_is_nobodys_on_a_fabric_launch() {
    let Some(inputs) = inputs() else { return };
    let work = work("embed-dual-ri4");
    let jar = dual_jar(&work.0, &inputs);
    let Started {
        ran,
        failures,
        console,
        counted,
    } = start(&inputs, &jar);

    assert_eq!(ran, 1, "{failures:?}");
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(console, ["DUAL_SIDE=fabric"]);
    // Before the fix: `[("dual/Target#<load>()V", 1)]`.
    assert_eq!(counted, [], "a clean jar is counted nothing");
}
