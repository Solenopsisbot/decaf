//! H10 in-game r5 re-review (B5 follow-up): a dual-loader jar's files read exactly as the jar
//! holds them, on a Fabric launch, from every side.
//!
//! The Fabric view (`loader/fabric_view.rs`) takes the NeoForge and legacy Forge Mixin
//! declarations out of the model's copy of `META-INF/neoforge.mods.toml` and
//! `META-INF/MANIFEST.MF`, so hnj's Mixin scan applies only what Fabric reads. But hnj answers
//! resource reads from the same model: the interpreter's directly, and the JVM's because the
//! sandbox models `Class.getResource*` and `ClassLoader.getResource*` on the host
//! (`sandbox/Policy.java`, `Models.resource`). Before the fix every mod, its entrypoint included,
//! read those two files without the lines (r5, 79fd8eef0). `loader::fabric::real_metadata` puts
//! the real bytes in the host's own table, which answers first.
//!
//! The jar is `embed_dual`'s with its manifest naming the NeoForge config again (`MixinConfigs`,
//! as Serilum's jars do), plus a Fabric Mixin config with no Mixin and a plugin. The entrypoint
//! (on the JVM) and the plugin's `onLoad` (the interpreter's run, then the JVM's real Mixin's)
//! read both files through `Class.getResourceAsStream` and `ClassLoader.getResourceAsStream`;
//! every read must be the jar's bytes, `[[mixins]]` and `MixinConfigs` included, and the
//! NeoForge config must still not apply (`DUAL_SIDE=fabric`, nothing counted).
//!
//! Not `embed_dual`'s jar itself: with a Fabric Mixin config declared, a start without the view
//! no longer counts the `<load>`, so `embed_dual` keeps the probe's jar to keep its revert check.
//! Its own binary for its own JVM.
//!
//! Inputs as `embed_ticks` (skipped without them, failed with `DECAF_REQUIRE_MODMETA=1`).
mod dual;

use dual::{Inputs, Started, inputs, javac, sources, start, work};
use serde_json::json;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::{ZipWriter, write::SimpleFileOptions};

/// The jar's classes: the probe's, a reader and a plugin. `ModInitializer` is a compile-only stand-in: the shims answer it.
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
        for (String name : Reads.NAMES) System.out.println("ENTRY " + Reads.of(FabricMain.class, name));
    }
}
"#,
    ),
    (
        "dual/Reads",
        r#"package dual;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
/** What a mod reads of its own loader metadata, both ways a mod reads a resource. */
public final class Reads {
    public static final String[] NAMES = {"META-INF/neoforge.mods.toml", "META-INF/MANIFEST.MF"};
    public static String of(Class<?> from, String name) {
        try {
            String stream;
            try (InputStream in = from.getResourceAsStream("/" + name)) {
                stream = in == null ? "null" : text(in.readAllBytes());
            }
            // Not `getResource(name).openStream()`: the interpreter counts `URL#openStream`.
            String loader;
            try (InputStream in = from.getClassLoader().getResourceAsStream(name)) {
                loader = in == null ? "null" : text(in.readAllBytes());
            }
            return name + " stream=" + stream + " loader=" + loader;
        } catch (Exception e) {
            return name + " threw " + e;
        }
    }
    private static String text(byte[] bytes) {
        return new String(bytes, StandardCharsets.UTF_8).replace("\r", "\\r").replace("\n", "\\n");
    }
}
"#,
    ),
    (
        "dual/DualPlugin",
        r#"package dual;
import java.util.List;
import java.util.Set;
import org.objectweb.asm.tree.ClassNode;
import org.spongepowered.asm.mixin.extensibility.IMixinConfigPlugin;
import org.spongepowered.asm.mixin.extensibility.IMixinInfo;
/** The Fabric Mixin config's plugin: reads the jar's metadata when Mixin loads it. */
public class DualPlugin implements IMixinConfigPlugin {
    public void onLoad(String mixinPackage) {
        for (String name : Reads.NAMES) System.out.println("PLUGIN " + Reads.of(DualPlugin.class, name));
    }
    public String getRefMapperConfig() { return null; }
    public boolean shouldApplyMixin(String target, String mixin) { return true; }
    public void acceptTargets(Set<String> mine, Set<String> others) {}
    public List<String> getMixins() { return null; }
    public void preApply(String t, ClassNode n, String m, IMixinInfo i) {}
    public void postApply(String t, ClassNode n, String m, IMixinInfo i) {}
}
"#,
    ),
];

/// The jar's `META-INF/neoforge.mods.toml`: a NeoForge mod with a `[[mixins]]` config.
const TOML: &[u8] = b"modLoader=\"javafml\"\nloaderVersion=\"[1,)\"\nlicense=\"MIT\"\n[[mods]]\n\
      modId=\"dual_mod\"\n[[mixins]]\nconfig=\"dual.neoforge.mixins.json\"\n";

/// The jar's manifest: the same NeoForge config, named the legacy way.
const MANIFEST: &[u8] = b"Manifest-Version: 1.0\r\nMixinConfigs: dual.neoforge.mixins.json\r\n\r\n";

/// The probe's jar (`ri4/probe_dual_loader_neoforge_mixin.sh`), with the manifest, the Fabric
/// config and its plugin, and the reader.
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
               "entrypoints": {"main": ["dual.FabricMain"]},
               "mixins": ["dual.fabric.mixins.json"]})
        .to_string()
        .as_bytes(),
    );
    put("META-INF/MANIFEST.MF", MANIFEST);
    put("META-INF/neoforge.mods.toml", TOML);
    // Fabric's own config: no Mixin, only the plugin, which Mixin loads with the config.
    put(
        "dual.fabric.mixins.json",
        json!({"required": true, "package": "dual.fmixin", "plugin": "dual.DualPlugin",
               "compatibilityLevel": "JAVA_21", "mixins": []})
        .to_string()
        .as_bytes(),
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
        "dual/Reads",
        "dual/DualPlugin",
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
fn a_dual_loader_jar_reads_as_it_is_on_both_sides() {
    let Some(inputs) = inputs() else { return };
    let work = work("embed-dual-reads");
    let jar = dual_jar(&work.0, &inputs);
    let Started {
        ran,
        failures,
        console,
        counted,
    } = start(&inputs, &jar);

    assert_eq!(ran, 1, "{failures:?}");
    assert!(failures.is_empty(), "{failures:?}");
    eprintln!("console: {console:#?}");
    // The jar's files as a mod reads them, on whichever side.
    let real = |name: &str, bytes: &[u8]| {
        let text = std::str::from_utf8(bytes)
            .unwrap()
            .replace('\r', "\\r")
            .replace('\n', "\\n");
        format!("{name} stream={text} loader={text}")
    };
    let reads = [
        real("META-INF/neoforge.mods.toml", TOML),
        real("META-INF/MANIFEST.MF", MANIFEST),
    ];
    let side = |prefix: &str| {
        console
            .iter()
            .filter_map(|line| line.strip_prefix(prefix))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        console
            .iter()
            .filter(|line| line.starts_with("DUAL_SIDE="))
            .collect::<Vec<_>>(),
        ["DUAL_SIDE=fabric"]
    );
    assert_eq!(
        side("ENTRY "),
        reads,
        "the entrypoint reads the jar as it is"
    );
    // The plugin is loaded twice, the interpreter's first run and the JVM's real Mixin's, and
    // reads the jar as it is each time.
    assert_eq!(
        side("PLUGIN "),
        [reads.clone(), reads].concat(),
        "the plugin reads the jar as it is"
    );
    // Before the fix: `[("dual/Target#<load>()V", 1)]`.
    assert_eq!(counted, [], "a clean jar is counted nothing");
}
