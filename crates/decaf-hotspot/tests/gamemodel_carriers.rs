//! Dual-runtime regression tests for the `hotspot-gamemodels` review fixes:
//! - Root cause 1: `Carriers` routes `toString`, `equals`, `hashCode` (and `compareTo`) to the
//!   host model on every synthetic carrier, never inheriting `Object`'s implementations.
//! - Root cause 2: `UnknownClassCarrier` routes `instanceof`, `checkcast`, `getClass()`,
//!   `Class#isInstance`, and `Class#cast` through Rust's `HostRef::instance_of` / `ClassHierarchy`,
//!   answering only when the model proves it and counting everything else.
//! - Pre-existing surfaces: `BuiltInRegistries.ITEM` and `Identifier.CODEC` obey the same rules.
//! - B1: `Registry#wrapAsHolder` on an unknown value counts instead of returning `Holder$Direct`.
//! - B2: `FabricVersion` is canonical per mod (`getVersion() == getVersion()`), implements
//!   `SemanticVersion`, answers `toString()` verbatim, and counts `equals`/`hashCode`/`compareTo`.
//! - B3: All 14 static `Codec` constants (plus `Identifier.CODEC`) route `opaque_equals`,
//!   `toString`, `hashCode`, `instanceof`, `checkcast`, and `getClass()` identically on both
//!   runtimes.
//! - B4: `NeoForgeRegistries.*` are `MappedRegistry` with oracle-verified `toString()` and clean
//!   counted `iterator()` (via both `Registry` and `Iterable`), never crashing with metadata error.

use horizon_native_java::{NativeError, NativeJar, StdHost};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

struct Surface {
    dir: PathBuf,
    facts: PathBuf,
}

fn surface() -> &'static Surface {
    static SURFACE: OnceLock<Surface> = OnceLock::new();
    SURFACE.get_or_init(|| {
        let dir =
            std::env::temp_dir().join(format!("decaf-gamemodel-carriers-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let facts = build_surface(&dir);
        Surface { dir, facts }
    })
}

fn write_file(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_path_buf()
}

fn build_surface(work: &Path) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut rt_sources: Vec<PathBuf> = walk(&root.join("java"))
        .into_iter()
        .filter(|p| {
            let text = p.to_string_lossy();
            text.ends_with(".java")
                && !text.contains("/fixtures/")
                && !text.contains("/mixin/impl/")
        })
        .collect();
    rt_sources.extend(
        fs::read_dir(root.join("tools/shimgen"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "java")),
    );
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("runtime"))
        .args(&rt_sources));

    // Real library classes (DFU-like, NOT shims — just like real DataFixerUpper on the classpath).
    let lib_src = work.join("lib-src");
    let lib_files = vec![
        write_file(
            &lib_src.join("com/mojang/serialization/Encoder.java"),
            "package com.mojang.serialization; public interface Encoder<A> { Object encode(A input); }",
        ),
        write_file(
            &lib_src.join("com/mojang/serialization/Decoder.java"),
            "package com.mojang.serialization; public interface Decoder<A> { Object decode(Object input); }",
        ),
        write_file(
            &lib_src.join("com/mojang/serialization/Codec.java"),
            r#"package com.mojang.serialization;
public interface Codec<A> extends Encoder<A>, Decoder<A> {
    default MapCodec<A> fieldOf(String name) { throw new AssertionError("unmodelled"); }
    final class RecursiveCodec<T> implements Codec<T> {
        public Object encode(T input) { return null; }
        public Object decode(Object input) { return null; }
    }
}"#,
        ),
        write_file(
            &lib_src.join("com/mojang/serialization/MapCodec.java"),
            r#"package com.mojang.serialization;
public abstract class MapCodec<A> {
    public abstract Codec<A> codec();
    public record MapCodecCodec<A>(MapCodec<A> codec) implements Codec<A> {
        public Object encode(A input) { return null; }
        public Object decode(Object input) { return null; }
    }
}"#,
        ),
    ];
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(work.join("libs"))
        .args(&lib_files));

    // Game & Fabric API facts (shimmed via SpikeShimGen).
    let facts_text = r#"C 0x0601 net/fabricmc/loader/api/FabricLoader java/lang/Object - known
M 0x0009 net/fabricmc/loader/api/FabricLoader getInstance ()Lnet/fabricmc/loader/api/FabricLoader; known
M 0x0401 net/fabricmc/loader/api/FabricLoader getModContainer (Ljava/lang/String;)Ljava/util/Optional; known
C 0x0601 net/fabricmc/loader/api/ModContainer java/lang/Object - known
M 0x0401 net/fabricmc/loader/api/ModContainer getMetadata ()Lnet/fabricmc/loader/api/metadata/ModMetadata; known
C 0x0601 net/fabricmc/loader/api/metadata/ModMetadata java/lang/Object - known
M 0x0401 net/fabricmc/loader/api/metadata/ModMetadata getVersion ()Lnet/fabricmc/loader/api/Version; known
C 0x0601 net/fabricmc/loader/api/Version java/lang/Object java/lang/Comparable known
M 0x0401 net/fabricmc/loader/api/Version getFriendlyString ()Ljava/lang/String; known
M 0x0401 net/fabricmc/loader/api/Version compareTo (Lnet/fabricmc/loader/api/Version;)I known
C 0x0601 net/fabricmc/loader/api/SemanticVersion java/lang/Object net/fabricmc/loader/api/Version known
M 0x0401 net/fabricmc/loader/api/SemanticVersion getVersionComponentCount ()I known
M 0x0401 net/fabricmc/loader/api/SemanticVersion getVersionComponent (I)I known
C 0x0001 net/minecraft/resources/Identifier java/lang/Object - known
F 0x0019 net/minecraft/resources/Identifier CODEC Lcom/mojang/serialization/Codec; known
M 0x0009 net/minecraft/resources/Identifier fromNamespaceAndPath (Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier; known
C 0x0001 net/minecraft/resources/ResourceKey java/lang/Object - known
C 0x0601 net/minecraft/core/Holder java/lang/Object - known
M 0x0401 net/minecraft/core/Holder value ()Ljava/lang/Object; known
M 0x0401 net/minecraft/core/Holder isBound ()Z known
M 0x0401 net/minecraft/core/Holder unwrapKey ()Ljava/util/Optional; known
C 0x0001 net/minecraft/core/Holder$Reference java/lang/Object net/minecraft/core/Holder known
M 0x0001 net/minecraft/core/Holder$Reference value ()Ljava/lang/Object; known
M 0x0001 net/minecraft/core/Holder$Reference isBound ()Z known
M 0x0001 net/minecraft/core/Holder$Reference unwrapKey ()Ljava/util/Optional; known
C 0x0001 net/minecraft/core/Holder$Direct java/lang/Object net/minecraft/core/Holder known
M 0x0001 net/minecraft/core/Holder$Direct value ()Ljava/lang/Object; known
M 0x0001 net/minecraft/core/Holder$Direct isBound ()Z known
M 0x0001 net/minecraft/core/Holder$Direct unwrapKey ()Ljava/util/Optional; known
C 0x0601 net/minecraft/core/IdMap java/lang/Object java/lang/Iterable known
C 0x0601 net/minecraft/core/Registry java/lang/Object net/minecraft/core/IdMap known
M 0x0401 net/minecraft/core/Registry key ()Lnet/minecraft/resources/ResourceKey; known
M 0x0401 net/minecraft/core/Registry wrapAsHolder (Ljava/lang/Object;)Lnet/minecraft/core/Holder; known
M 0x0009 net/minecraft/core/Registry register (Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object; known
C 0x0601 net/minecraft/core/WritableRegistry java/lang/Object net/minecraft/core/Registry known
C 0x0601 net/minecraft/core/DefaultedRegistry java/lang/Object net/minecraft/core/Registry known
C 0x0001 net/minecraft/core/MappedRegistry java/lang/Object net/minecraft/core/WritableRegistry known
M 0x0001 net/minecraft/core/MappedRegistry key ()Lnet/minecraft/resources/ResourceKey; known
M 0x0001 net/minecraft/core/MappedRegistry wrapAsHolder (Ljava/lang/Object;)Lnet/minecraft/core/Holder; known
M 0x0001 net/minecraft/core/MappedRegistry iterator ()Ljava/util/Iterator; known
M 0x0001 net/minecraft/core/MappedRegistry toString ()Ljava/lang/String; known
C 0x0001 net/minecraft/core/DefaultedMappedRegistry net/minecraft/core/MappedRegistry net/minecraft/core/DefaultedRegistry known
C 0x0001 net/minecraft/core/registries/BuiltInRegistries java/lang/Object - known
F 0x0019 net/minecraft/core/registries/BuiltInRegistries ITEM Lnet/minecraft/core/DefaultedRegistry; known
C 0x0001 net/neoforged/neoforge/registries/NeoForgeRegistries java/lang/Object - known
F 0x0019 net/neoforged/neoforge/registries/NeoForgeRegistries FLUID_TYPES Lnet/minecraft/core/Registry; known
F 0x0019 net/neoforged/neoforge/registries/NeoForgeRegistries ATTACHMENT_TYPES Lnet/minecraft/core/Registry; known
C 0x0001 net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate java/lang/Object - known
F 0x0019 net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate CODEC Lcom/mojang/serialization/Codec; known
C 0x0001 net/minecraft/world/level/block/state/BlockState java/lang/Object - known
F 0x0019 net/minecraft/world/level/block/state/BlockState CODEC Lcom/mojang/serialization/Codec; known
C 0x0001 net/minecraft/network/chat/ComponentSerialization java/lang/Object - known
F 0x0019 net/minecraft/network/chat/ComponentSerialization CODEC Lcom/mojang/serialization/Codec; known
C 0x0001 net/minecraft/world/item/component/ItemLore java/lang/Object - known
F 0x0019 net/minecraft/world/item/component/ItemLore CODEC Lcom/mojang/serialization/Codec; known
C 0x0601 net/minecraft/util/StringRepresentable java/lang/Object - known
C 0x0001 net/minecraft/util/StringRepresentable$EnumCodec java/lang/Object com/mojang/serialization/Codec known
C 0x0001 net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation java/lang/Object - known
F 0x0019 net/minecraft/world/entity/ai/attributes/AttributeModifier$Operation CODEC Lcom/mojang/serialization/Codec; known
"#;
    let facts = write_file(&work.join("facts.txt"), facts_text);

    let gen_cp = format!(
        "{}:{}",
        work.join("runtime").display(),
        work.join("libs").display()
    );
    run(Command::new("java")
        .args(["-cp", &gen_cp, "decaf.rt.ShimGen"])
        .arg(&facts)
        .arg(work.join("shims")));

    // Compile-time API stubs for mod jars (matching the facts above).
    let api_src = work.join("api-src");
    let api_files = vec![
        write_file(
            &api_src.join("net/fabricmc/loader/api/FabricLoader.java"),
            r#"package net.fabricmc.loader.api;
import java.util.Optional;
public interface FabricLoader {
    static FabricLoader getInstance() { throw new AssertionError(); }
    Optional<ModContainer> getModContainer(String id);
}"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/loader/api/ModContainer.java"),
            r#"package net.fabricmc.loader.api;
import net.fabricmc.loader.api.metadata.ModMetadata;
public interface ModContainer { ModMetadata getMetadata(); }"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/loader/api/metadata/ModMetadata.java"),
            r#"package net.fabricmc.loader.api.metadata;
import net.fabricmc.loader.api.Version;
public interface ModMetadata { Version getVersion(); }"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/loader/api/Version.java"),
            r#"package net.fabricmc.loader.api;
public interface Version extends Comparable<Version> {
    String getFriendlyString();
    @Override int compareTo(Version other);
}"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/loader/api/SemanticVersion.java"),
            r#"package net.fabricmc.loader.api;
public interface SemanticVersion extends Version {
    int getVersionComponentCount();
    int getVersionComponent(int index);
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/resources/Identifier.java"),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public class Identifier {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/resources/ResourceKey.java"),
            "package net.minecraft.resources; public class ResourceKey<T> {}",
        ),
        write_file(
            &api_src.join("net/minecraft/core/Holder.java"),
            r#"package net.minecraft.core;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public interface Holder<T> {
    T value();
    boolean isBound();
    Optional<ResourceKey<T>> unwrapKey();
    class Reference<T> implements Holder<T> {
        public T value() { throw new AssertionError(); }
        public boolean isBound() { throw new AssertionError(); }
        public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
    }
    class Direct<T> implements Holder<T> {
        public T value() { throw new AssertionError(); }
        public boolean isBound() { throw new AssertionError(); }
        public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
    }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/core/IdMap.java"),
            "package net.minecraft.core; public interface IdMap<T> extends Iterable<T> {}",
        ),
        write_file(
            &api_src.join("net/minecraft/core/Registry.java"),
            r#"package net.minecraft.core;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
public interface Registry<T> extends IdMap<T> {
    ResourceKey<? extends Registry<T>> key();
    Holder<T> wrapAsHolder(T value);
    static <V, T extends V> T register(Registry<V> registry, Identifier id, T value) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/core/WritableRegistry.java"),
            "package net.minecraft.core; public interface WritableRegistry<T> extends Registry<T> {}",
        ),
        write_file(
            &api_src.join("net/minecraft/core/DefaultedRegistry.java"),
            "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
        ),
        write_file(
            &api_src.join("net/minecraft/core/MappedRegistry.java"),
            r#"package net.minecraft.core;
import java.util.Iterator;
import net.minecraft.resources.ResourceKey;
public class MappedRegistry<T> implements WritableRegistry<T> {
    public ResourceKey<? extends Registry<T>> key() { throw new AssertionError(); }
    public Holder<T> wrapAsHolder(T value) { throw new AssertionError(); }
    public Iterator<T> iterator() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/core/DefaultedMappedRegistry.java"),
            "package net.minecraft.core; public class DefaultedMappedRegistry<T> extends MappedRegistry<T> implements DefaultedRegistry<T> {}",
        ),
        write_file(
            &api_src.join("net/minecraft/core/registries/BuiltInRegistries.java"),
            r#"package net.minecraft.core.registries;
import net.minecraft.core.DefaultedRegistry;
public class BuiltInRegistries {
    public static final DefaultedRegistry<Object> ITEM = null;
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/registries/NeoForgeRegistries.java"),
            r#"package net.neoforged.neoforge.registries;
import net.minecraft.core.Registry;
public class NeoForgeRegistries {
    public static final Registry<Object> FLUID_TYPES = null;
    public static final Registry<Object> ATTACHMENT_TYPES = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate.java"),
            r#"package net.minecraft.world.level.levelgen.blockpredicates;
import com.mojang.serialization.Codec;
public class BlockPredicate { public static final Codec<BlockPredicate> CODEC = null; }"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/level/block/state/BlockState.java"),
            r#"package net.minecraft.world.level.block.state;
import com.mojang.serialization.Codec;
public class BlockState { public static final Codec<BlockState> CODEC = null; }"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/chat/ComponentSerialization.java"),
            r#"package net.minecraft.network.chat;
import com.mojang.serialization.Codec;
public class ComponentSerialization { public static final Codec<Object> CODEC = null; }"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/item/component/ItemLore.java"),
            r#"package net.minecraft.world.item.component;
import com.mojang.serialization.Codec;
public class ItemLore { public static final Codec<ItemLore> CODEC = null; }"#,
        ),
        write_file(
            &api_src.join("net/minecraft/util/StringRepresentable.java"),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
public interface StringRepresentable {
    class EnumCodec<E> implements Codec<E> {
        public Object encode(E input) { return null; }
        public Object decode(Object input) { return null; }
    }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/entity/ai/attributes/AttributeModifier.java"),
            r#"package net.minecraft.world.entity.ai.attributes;
import com.mojang.serialization.Codec;
public class AttributeModifier {
    public static class Operation { public static final Codec<Operation> CODEC = null; }
}"#,
        ),
    ];
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(work.join("libs"))
        .arg("-d")
        .arg(work.join("api"))
        .args(&api_files));

    facts
}

fn mod_jar(s: &Surface, name: &str, version: &str, body: &str) -> PathBuf {
    let dir = s.dir.join(name);
    let classes = dir.join("classes");
    fs::create_dir_all(classes.join("probe")).unwrap();
    let mod_id = name.replace('_', "-");
    fs::write(
        classes.join("fabric.mod.json"),
        format!(
            r#"{{"schemaVersion":1,"id":"{mod_id}","version":"{version}","entrypoints":{{"main":["probe.Mod"]}}}}"#
        ),
    )
    .unwrap();
    let source = dir.join("Mod.java");
    fs::write(
        &source,
        format!(
            r#"package probe;
import com.mojang.serialization.*;
import java.util.*;
import net.fabricmc.loader.api.*;
import net.fabricmc.loader.api.metadata.*;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;
import net.minecraft.core.*;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.ComponentSerialization;
import net.minecraft.resources.Identifier;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.item.component.ItemLore;
import net.minecraft.world.level.block.state.BlockState;
import net.neoforged.neoforge.registries.NeoForgeRegistries;
public class Mod {{
    static Object SINK;
    static boolean BOOL;
    static int INT;
    static void check(boolean cond, String msg) {{
        if (!cond) throw new IllegalStateException("assertion failed: " + msg);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
        ),
    )
    .unwrap();
    let cp = format!(
        "{}:{}",
        s.dir.join("api").display(),
        s.dir.join("libs").display()
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp", &cp, "-d"])
        .arg(&classes)
        .arg(&source));
    let jar = dir.join(format!("{name}.jar"));
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));
    jar
}

fn interpreter(jar: &Path) -> (Result<(), NativeError>, Vec<(String, usize)>) {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let jar = NativeJar::from_path(jar).unwrap();
                let mut host = jar
                    .try_seed_host(StdHost::with_counted_history().with_environment_type("SERVER"))
                    .unwrap();
                let entries = jar.discover_entrypoints_on("main", "SERVER");
                assert_eq!(entries.len(), 1);
                let entry = &entries[0];
                let result = jar
                    .execute(&entry.class, entry.method.as_deref(), "main", &mut host)
                    .map(|_| ());
                let mut counted = host.unknown_host_calls();
                counted.sort();
                (result, counted)
            })
            .unwrap()
            .join()
            .unwrap()
    })
}

fn hotspot(s: &Surface, jar: &Path) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg(&s.facts)
        .args(["--cp", "runtime:shims:libs"])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off");
    let output = command.arg(jar).output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| {
            panic!(
                "{command:?}: {stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    assert!(output.status.success(), "{command:?}: {report}");
    report
}

fn hotspot_counts(report: &Value) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = report["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row[0].as_str().unwrap().to_owned(),
                row[1].as_u64().unwrap() as usize,
            )
        })
        .collect();
    out.sort();
    out
}

fn assert_clean_both(s: &Surface, name: &str, version: &str, body: &str) {
    let jar = mod_jar(s, name, version, body);
    let (dc_res, dc_counts) = interpreter(&jar);
    assert!(dc_res.is_ok(), "{name} interpreter failed: {dc_res:?}");
    assert!(
        dc_counts.is_empty(),
        "{name} interpreter counted: {dc_counts:?}"
    );
    let hs = hotspot(s, &jar);
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "{name} hotspot failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "{name} hotspot counted: {:?}",
        hotspot_counts(&hs)
    );
}

fn assert_counted_both(
    s: &Surface,
    name: &str,
    version: &str,
    body: &str,
    expected_call_fragment: &str,
    allow_refusal: bool,
) {
    let jar = mod_jar(s, name, version, body);
    let (dc_res, dc_counts) = interpreter(&jar);
    if !allow_refusal {
        assert!(
            dc_res.is_ok(),
            "{name} interpreter failed unexpectedly: {dc_res:?}"
        );
    }
    assert!(
        dc_counts
            .iter()
            .any(|(call, _)| call.contains(expected_call_fragment)),
        "{name} interpreter did not count {expected_call_fragment:?}; got {dc_counts:?} (res={dc_res:?})"
    );
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    if !allow_refusal {
        assert_eq!(
            hs["failed"],
            serde_json::json!([]),
            "{name} hotspot failed unexpectedly: {hs}"
        );
    }
    assert!(
        hs_counts
            .iter()
            .any(|(call, _)| call.contains(expected_call_fragment)),
        "{name} hotspot did not count {expected_call_fragment:?}; got {hs_counts:?} (hs={hs})"
    );
}

#[test]
fn b1_wrap_as_holder_counts_unknown_and_answers_registered_on_both_runtimes() {
    let s = surface();
    // Unknown value on NeoForgeRegistries.FLUID_TYPES must count, never return Holder$Direct uncounted.
    assert_counted_both(
        s,
        "b1_unknown_neoforge",
        "1.0.0",
        r#"Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder("dummy"); SINK = h;"#,
        "wrapAsHolder",
        false,
    );
    // Using the returned placeholder from wrapAsHolder refuses on both runtimes.
    assert_counted_both(
        s,
        "b1_unknown_neoforge_used",
        "1.0.0",
        r#"Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder("dummy"); SINK = h.unwrapKey();"#,
        "wrapAsHolder",
        true,
    );
    // Unknown value on BuiltInRegistries.ITEM must count too.
    assert_counted_both(
        s,
        "b1_unknown_builtin",
        "1.0.0",
        r#"Holder<Object> h = BuiltInRegistries.ITEM.wrapAsHolder("dummy"); SINK = h;"#,
        "wrapAsHolder",
        false,
    );
    // Registered value answers Holder$Reference cleanly with 0 counts.
    assert_clean_both(
        s,
        "b1_registered_neoforge",
        "1.0.0",
        r#"
        Object val = new Object();
        Registry.register(NeoForgeRegistries.FLUID_TYPES, Identifier.fromNamespaceAndPath("demo", "oil"), val);
        Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder(val);
        check(h instanceof Holder.Reference, "expected Holder.Reference");
        check(h.isBound(), "expected bound");
        check(h.unwrapKey().isPresent(), "expected key");
        "#,
    );
}

#[test]
fn b2_fabric_version_canonical_semantic_and_object_methods_on_both_runtimes() {
    let s = surface();
    // Canonical identity, instanceof SemanticVersion/Version/Comparable, toString (through Version & Object).
    assert_clean_both(
        s,
        "b2_exact",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-exact").orElseThrow().getMetadata();
        Version v1 = meta.getVersion();
        Version v2 = meta.getVersion();
        check(v1 == v2, "getVersion() must return canonical object");
        check(v1 instanceof SemanticVersion, "must be SemanticVersion");
        check(v1 instanceof Version, "must be Version");
        check(v1 instanceof Comparable, "must be Comparable");
        check("0.12.3".equals(v1.toString()), "Version.toString must be original text");
        check("0.12.3".equals(((Object) v1).toString()), "Object.toString must be original text");
        check("0.12.3".equals(String.valueOf(v1)), "String.valueOf must be original text");
        SemanticVersion sv = (SemanticVersion) v1;
        check(sv.getVersionComponentCount() == 3, "count");
        check(sv.getVersionComponent(1) == 12, "minor");
        "#,
    );
    // equals, hashCode, compareTo, getClass, and unknown instanceof must all count on both runtimes.
    assert_counted_both(
        s,
        "b2_equals",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-equals").orElseThrow().getMetadata();
        BOOL = meta.getVersion().equals(meta.getVersion());
        "#,
        "#equals(Ljava/lang/Object;)Z",
        false,
    );
    assert_counted_both(
        s,
        "b2_hashcode",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-hashcode").orElseThrow().getMetadata();
        INT = meta.getVersion().hashCode();
        "#,
        "#hashCode()I",
        false,
    );
    assert_counted_both(
        s,
        "b2_compareto",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-compareto").orElseThrow().getMetadata();
        Version v = meta.getVersion();
        INT = v.compareTo(v);
        "#,
        "#compareTo(",
        false,
    );
    assert_counted_both(
        s,
        "b2_getclass",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-getclass").orElseThrow().getMetadata();
        SINK = meta.getVersion().getClass();
        "#,
        "getClass()Ljava/lang/Class;",
        true,
    );
    assert_counted_both(
        s,
        "b2_instanceof_unknown",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-instanceof-unknown").orElseThrow().getMetadata();
        Object v = meta.getVersion();
        BOOL = v instanceof Record;
        "#,
        "java/lang/Record#<instanceof>",
        false,
    );
}

#[test]
fn b3_static_codecs_and_identifier_codec_object_methods_and_type_checks_on_both_runtimes() {
    let s = surface();
    // Exact answers (0 counts): reflexive/null equals on value-equals codecs, identity equals on
    // identity-equals codecs (including pre-existing Identifier.CODEC), and instanceof Codec.
    assert_clean_both(
        s,
        "b3_exact",
        "1.0.0",
        r#"
        check(BlockPredicate.CODEC.equals(BlockPredicate.CODEC), "reflexive value-equals");
        check(!BlockPredicate.CODEC.equals(null), "null value-equals");
        check(!BlockState.CODEC.equals(ItemLore.CODEC), "identity-equals distinct");
        check(Identifier.CODEC.equals(Identifier.CODEC), "Identifier.CODEC reflexive");
        check(!Identifier.CODEC.equals(BlockState.CODEC), "Identifier.CODEC distinct");
        check(BlockPredicate.CODEC instanceof Codec, "BlockPredicate instanceof Codec");
        check(Identifier.CODEC instanceof Codec, "Identifier instanceof Codec");
        check(Codec.class.isInstance(BlockPredicate.CODEC), "Class.isInstance Codec");
        "#,
    );
    // Value-equals cross comparison must count on both runtimes.
    assert_counted_both(
        s,
        "b3_bp_equals_bs",
        "1.0.0",
        "BOOL = BlockPredicate.CODEC.equals(BlockState.CODEC);",
        "#equals(Ljava/lang/Object;)Z",
        false,
    );
    // toString and hashCode on BlockPredicate.CODEC and pre-existing Identifier.CODEC must count.
    assert_counted_both(
        s,
        "b3_bp_tostring",
        "1.0.0",
        "SINK = BlockPredicate.CODEC.toString();",
        "#toString()Ljava/lang/String;",
        true,
    );
    assert_counted_both(
        s,
        "b3_id_tostring",
        "1.0.0",
        "SINK = Identifier.CODEC.toString();",
        "#toString()Ljava/lang/String;",
        true,
    );
    assert_counted_both(
        s,
        "b3_bp_hashcode",
        "1.0.0",
        "INT = BlockPredicate.CODEC.hashCode();",
        "#hashCode()I",
        false,
    );
    assert_counted_both(
        s,
        "b3_id_hashcode",
        "1.0.0",
        "INT = Identifier.CODEC.hashCode();",
        "#hashCode()I",
        false,
    );
    // Every reviewer instanceof probe + Class#isInstance + checkcast + getClass must count.
    assert_counted_both(
        s,
        "b3_inst_record",
        "1.0.0",
        "Object c = BlockPredicate.CODEC; BOOL = c instanceof Record;",
        "java/lang/Record#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_inst_mapcodeccodec",
        "1.0.0",
        "Object c = BlockPredicate.CODEC; BOOL = c instanceof MapCodec.MapCodecCodec;",
        "com/mojang/serialization/MapCodec$MapCodecCodec#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_inst_recursive",
        "1.0.0",
        "Object c = ComponentSerialization.CODEC; BOOL = c instanceof Codec.RecursiveCodec;",
        "com/mojang/serialization/Codec$RecursiveCodec#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_inst_enumcodec",
        "1.0.0",
        "Object c = AttributeModifier.Operation.CODEC; BOOL = c instanceof StringRepresentable.EnumCodec;",
        "net/minecraft/util/StringRepresentable$EnumCodec#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_id_inst_record",
        "1.0.0",
        "Object c = Identifier.CODEC; BOOL = c instanceof Record;",
        "java/lang/Record#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_class_is_instance",
        "1.0.0",
        "BOOL = Record.class.isInstance(BlockPredicate.CODEC);",
        "java/lang/Record#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b3_checkcast",
        "1.0.0",
        "Object c = BlockPredicate.CODEC; SINK = (MapCodec.MapCodecCodec<?>) c;",
        "com/mojang/serialization/MapCodec$MapCodecCodec#<checkcast>",
        true,
    );
    assert_counted_both(
        s,
        "b3_getclass",
        "1.0.0",
        "SINK = BlockPredicate.CODEC.getClass();",
        "getClass()Ljava/lang/Class;",
        true,
    );
    assert_counted_both(
        s,
        "b3_id_getclass",
        "1.0.0",
        "SINK = Identifier.CODEC.getClass();",
        "getClass()Ljava/lang/Class;",
        true,
    );
}

#[test]
fn b4_neoforge_and_builtin_registries_mapped_tostring_iterator_and_checks_on_both_runtimes() {
    let s = surface();
    // Exact answers (0 counts): MappedRegistry/WritableRegistry, DefaultedMappedRegistry, toString, equals.
    assert_clean_both(
        s,
        "b4_exact",
        "1.0.0",
        r#"
        Object nf = NeoForgeRegistries.FLUID_TYPES;
        check(nf instanceof MappedRegistry, "FLUID_TYPES must be MappedRegistry");
        check(nf instanceof WritableRegistry, "FLUID_TYPES must be WritableRegistry");
        check(nf instanceof Registry, "FLUID_TYPES must be Registry");
        check("Registry[ResourceKey[minecraft:root / neoforge:fluid_type] (Stable)]".equals(nf.toString()),
            "FLUID_TYPES toString: " + nf.toString());
        check(nf.equals(NeoForgeRegistries.FLUID_TYPES), "FLUID_TYPES reflexive equals");
        check(!nf.equals(NeoForgeRegistries.ATTACHMENT_TYPES), "FLUID_TYPES distinct equals");
        MappedRegistry<?> mapped = (MappedRegistry<?>) nf;
        SINK = mapped;

        Object item = BuiltInRegistries.ITEM;
        check(item instanceof DefaultedMappedRegistry, "ITEM must be DefaultedMappedRegistry");
        check(item instanceof DefaultedRegistry, "ITEM must be DefaultedRegistry");
        check(item instanceof MappedRegistry, "ITEM must be MappedRegistry");
        check(item instanceof WritableRegistry, "ITEM must be WritableRegistry");
        check("Registry[ResourceKey[minecraft:root / minecraft:item] (Stable)]".equals(item.toString()),
            "ITEM toString: " + item.toString());
        "#,
    );
    // iterator() through both Registry and Iterable must count cleanly (NO metadata crash).
    assert_counted_both(
        s,
        "b4_nf_iterator",
        "1.0.0",
        "SINK = NeoForgeRegistries.FLUID_TYPES.iterator();",
        "#iterator()Ljava/util/Iterator;",
        false,
    );
    assert_counted_both(
        s,
        "b4_nf_iterable_iterator",
        "1.0.0",
        "Iterable<?> it = NeoForgeRegistries.FLUID_TYPES; SINK = it.iterator();",
        "#iterator()Ljava/util/Iterator;",
        false,
    );
    assert_counted_both(
        s,
        "b4_item_iterator",
        "1.0.0",
        "SINK = BuiltInRegistries.ITEM.iterator();",
        "#iterator()Ljava/util/Iterator;",
        false,
    );
    // hashCode, getClass, and unknown instanceof on both NeoForgeRegistries and BuiltInRegistries must count.
    assert_counted_both(
        s,
        "b4_nf_hashcode",
        "1.0.0",
        "INT = NeoForgeRegistries.FLUID_TYPES.hashCode();",
        "#hashCode()I",
        false,
    );
    assert_counted_both(
        s,
        "b4_item_hashcode",
        "1.0.0",
        "INT = BuiltInRegistries.ITEM.hashCode();",
        "#hashCode()I",
        false,
    );
    assert_counted_both(
        s,
        "b4_nf_getclass",
        "1.0.0",
        "SINK = NeoForgeRegistries.FLUID_TYPES.getClass();",
        "getClass()Ljava/lang/Class;",
        true,
    );
    assert_counted_both(
        s,
        "b4_item_getclass",
        "1.0.0",
        "SINK = BuiltInRegistries.ITEM.getClass();",
        "getClass()Ljava/lang/Class;",
        true,
    );
    assert_counted_both(
        s,
        "b4_nf_inst_defaulted",
        "1.0.0",
        "Object r = NeoForgeRegistries.FLUID_TYPES; BOOL = r instanceof DefaultedRegistry;",
        "net/minecraft/core/DefaultedRegistry#<instanceof>",
        false,
    );
    assert_counted_both(
        s,
        "b4_item_inst_record",
        "1.0.0",
        "Object r = BuiltInRegistries.ITEM; BOOL = r instanceof Record;",
        "java/lang/Record#<instanceof>",
        false,
    );
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
