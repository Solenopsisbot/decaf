//! H10 in-game r5 re-review B1: the reviewer's `ri5` probe
//! (`probe_b5_fabric_view_resource_corruption.sh`) as a test. A dual-loader jar's Fabric Mixin
//! config plugin gates a real Fabric Mixin on reading the jar's own `META-INF/neoforge.mods.toml`;
//! the entrypoint reads the same file three ways, the third (`ModContainer.findPath` +
//! `Files.readString`) off the jar on disk.
//!
//! On r5 (79fd8eef0) the plugin (both its runs: the interpreter's check, then the JVM's real
//! Mixin) and the entrypoint's two `getResourceAsStream` reads got the Fabric view's stripped
//! bytes, so the plugin turned its Mixin off (`TARGET_PING=orig`) and the stream reads disagreed
//! with `findPath` in the same JVM, all with nothing counted. `loader::fabric::real_metadata`
//! puts the jar's bytes back in front of every read; only hnj's Mixin config scan sees the view.
//! So: both plugin runs see `[[mixins]]` and `MixinConfigs`, every entrypoint read agrees with
//! the disk, the Fabric Mixin weaves (`FABRIC_WOVEN`), the NeoForge one does not, nothing counted.
//!
//! `embed_dual_reads` checks the same reads byte for byte; this one is the reviewer's own jar,
//! with the weave that depends on them. Its own binary for its own JVM. Inputs as `embed_ticks`
//! (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`).
mod dual;

use dual::{Started, inputs, javac, sources, start, work};
use serde_json::json;
use std::fs;
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

/// The probe's classes, verbatim. `ModInitializer` is a compile-only stand-in: the shims answer
/// it.
const SOURCES: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "dualb5/Target",
        r#"package dualb5;
public class Target {
    public static String ping() { return "orig"; }
}
"#,
    ),
    (
        "dualb5/fmixin/FabricPlugin",
        r#"package dualb5.fmixin;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;

public class FabricPlugin implements IMixinConfigPlugin {
    public static boolean sawNeoForgeMixins = false;
    public static boolean sawManifestMixinConfigs = false;
    private static String readRes(String path) {
        try (InputStream in = FabricPlugin.class.getClassLoader().getResourceAsStream(path)) {
            if (in == null) return "<NULL>";
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        } catch (Exception e) {
            return "<ERR:" + e + ">";
        }
    }
    @Override public void onLoad(String mixinPackage) {
        String nf = readRes("META-INF/neoforge.mods.toml");
        String mf = readRes("META-INF/MANIFEST.MF");
        sawNeoForgeMixins = nf.contains("[[mixins]]");
        sawManifestMixinConfigs = mf.contains("MixinConfigs");
        System.out.println("PLUGIN_NF_HAS_MIXINS=" + sawNeoForgeMixins
            + " PLUGIN_MF_HAS_MIXINCONFIGS=" + sawManifestMixinConfigs
            + " PLUGIN_NF_LEN=" + nf.length()
            + " PLUGIN_MF_LEN=" + mf.length());
    }
    @Override public String getRefMapperConfig() { return null; }
    @Override public boolean shouldApplyMixin(String targetClassName, String mixinClassName) {
        // Gate a real Fabric mixin on reading META-INF/neoforge.mods.toml!
        return sawNeoForgeMixins;
    }
    @Override public void acceptTargets(Set<String> myTargets, Set<String> otherTargets) {}
    @Override public List<String> getMixins() { return null; }
    @Override public void preApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo) {}
    @Override public void postApply(String targetClassName, ClassNode targetClass, String mixinClassName, IMixinInfo mixinInfo) {}
}
"#,
    ),
    (
        "dualb5/fmixin/FabricMixin",
        r#"package dualb5.fmixin;
import dualb5.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = Target.class, remap = false)
public class FabricMixin {
    @Inject(method = "ping", at = @At("HEAD"), cancellable = true, remap = false)
    private static void woven(CallbackInfoReturnable<String> cir) {
        cir.setReturnValue("FABRIC_WOVEN");
    }
}
"#,
    ),
    (
        "dualb5/nfmixin/NeoForgeOnlyMixin",
        r#"package dualb5.nfmixin;
import dualb5.Target;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin(value = Target.class, remap = false)
public class NeoForgeOnlyMixin {
    @Inject(method = "ping", at = @At("HEAD"), cancellable = true, remap = false)
    private static void hijack(CallbackInfoReturnable<String> cir) {
        cir.setReturnValue("NEOFORGE_WOVEN");
    }
}
"#,
    ),
    (
        "dualb5/FabricMain",
        r#"package dualb5;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;
public class FabricMain implements ModInitializer {
    private static String readClassRes(String path) throws Exception {
        try (InputStream in = FabricMain.class.getResourceAsStream(path)) {
            if (in == null) return "<NULL>";
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }
    private static String readLoaderRes(String path) throws Exception {
        try (InputStream in = FabricMain.class.getClassLoader().getResourceAsStream(path)) {
            if (in == null) return "<NULL>";
            return new String(in.readAllBytes(), StandardCharsets.UTF_8);
        }
    }
    @Override public void onInitialize() {
        try {
            String nfClass = readClassRes("/META-INF/neoforge.mods.toml");
            String nfLoader = readLoaderRes("META-INF/neoforge.mods.toml");
            String mfLoader = readLoaderRes("META-INF/MANIFEST.MF");
            String nfDisk = "<NO_PATH>";
            var mc = FabricLoader.getInstance().getModContainer("dualb5_mod");
            if (mc.isPresent()) {
                var p = mc.get().findPath("META-INF/neoforge.mods.toml");
                if (p.isPresent()) nfDisk = Files.readString(p.get());
            }
            System.out.println("ENTRY_CLASS_NF_HAS_MIXINS=" + nfClass.contains("[[mixins]]")
                + " ENTRY_LOADER_NF_HAS_MIXINS=" + nfLoader.contains("[[mixins]]")
                + " ENTRY_LOADER_MF_HAS_MIXINCONFIGS=" + mfLoader.contains("MixinConfigs")
                + " ENTRY_FINDPATH_NF_HAS_MIXINS=" + nfDisk.contains("[[mixins]]")
                + " TARGET_PING=" + Target.ping());
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }
}
"#,
    ),
];

/// The probe's manifest: the legacy Forge config named the way Serilum's jars name it.
const MANIFEST: &[u8] =
    b"Manifest-Version: 1.0\r\nMixinConfigs: dualb5.forge.mixins.json\r\nImplementation-Version: 1.0\r\n\r\n";

/// The probe's NeoForge metadata, `[[mixins]]` included.
const NEOFORGE_TOML: &[u8] =
    b"modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\n\
          modId=\"dualb5_mod\"\n[[mixins]]\nconfig=\"dualb5.neoforge.mixins.json\"\n";

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_plugin_reading_the_real_metadata_weaves_its_fabric_mixin() {
    let Some(inputs) = inputs() else { return };
    let work = work("dual-weave");
    let classes = work.0.join("classes");
    javac(&inputs.cp, &sources(&work.0.join("src"), SOURCES), &classes);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put("META-INF/MANIFEST.MF", MANIFEST);
    put(
        "fabric.mod.json",
        json!({
            "schemaVersion": 1,
            "id": "dualb5_mod",
            "version": "1.0.0",
            "entrypoints": {"main": ["dualb5.FabricMain"]},
            "mixins": ["dualb5.fabric.mixins.json"]
        })
        .to_string()
        .as_bytes(),
    );
    put("META-INF/neoforge.mods.toml", NEOFORGE_TOML);
    put(
        "dualb5.fabric.mixins.json",
        json!({
            "required": true,
            "package": "dualb5.fmixin",
            "compatibilityLevel": "JAVA_21",
            "plugin": "dualb5.fmixin.FabricPlugin",
            "mixins": ["FabricMixin"]
        })
        .to_string()
        .as_bytes(),
    );
    put(
        "dualb5.neoforge.mixins.json",
        json!({
            "required": true,
            "package": "dualb5.nfmixin",
            "compatibilityLevel": "JAVA_21",
            "mixins": ["NeoForgeOnlyMixin"]
        })
        .to_string()
        .as_bytes(),
    );
    put(
        "dualb5.forge.mixins.json",
        json!({
            "required": true,
            "package": "dualb5.nfmixin",
            "compatibilityLevel": "JAVA_21",
            "mixins": []
        })
        .to_string()
        .as_bytes(),
    );
    for class in [
        "dualb5/Target",
        "dualb5/FabricMain",
        "dualb5/fmixin/FabricPlugin",
        "dualb5/fmixin/FabricMixin",
        "dualb5/nfmixin/NeoForgeOnlyMixin",
    ] {
        put(
            &format!("{class}.class"),
            &fs::read(classes.join(format!("{class}.class"))).unwrap(),
        );
    }
    let jar = work.0.join("dualb5-mod.jar");
    fs::write(&jar, zip.finish().unwrap().into_inner()).unwrap();

    let Started {
        ran,
        failures,
        console,
        counted,
    } = start(&inputs, &jar);
    for line in &console {
        eprintln!("console: {line}");
    }
    assert_eq!(ran, 1, "{failures:?}");
    assert!(failures.is_empty(), "{failures:?}");
    // The plugin prints `String#length`: these files are ASCII, so that is their byte count.
    let plugin = format!(
        "PLUGIN_NF_HAS_MIXINS=true PLUGIN_MF_HAS_MIXINCONFIGS=true PLUGIN_NF_LEN={} \
         PLUGIN_MF_LEN={}",
        NEOFORGE_TOML.len(),
        MANIFEST.len()
    );
    let lines = |prefix: &str| {
        console
            .iter()
            .filter(|line| line.starts_with(prefix))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        lines("PLUGIN_"),
        [plugin.clone(), plugin],
        "both plugin runs (the interpreter's check, the JVM's Mixin) read the real files"
    );
    assert_eq!(
        lines("ENTRY_"),
        [
            "ENTRY_CLASS_NF_HAS_MIXINS=true ENTRY_LOADER_NF_HAS_MIXINS=true \
          ENTRY_LOADER_MF_HAS_MIXINCONFIGS=true ENTRY_FINDPATH_NF_HAS_MIXINS=true \
          TARGET_PING=FABRIC_WOVEN"
        ],
        "the entrypoint's stream reads agree with the disk, and the plugin's Mixin is woven"
    );
    assert_eq!(counted, [], "a clean jar is counted nothing");
}
