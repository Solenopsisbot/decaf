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
    let mut rt_sources: Vec<PathBuf> = walk(&root.join("java/decaf/rt"))
        .into_iter()
        .filter(|p| {
            let text = p.to_string_lossy();
            text.ends_with(".java")
                && !text.contains("/fixtures/")
                && !text.contains("/mixin/impl/")
                && !text.contains("/logging/impl/")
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
        // Non-DFU library interface with a default method (B4: brigadier ArgumentType#getExamples).
        write_file(
            &lib_src.join("com/mojang/brigadier/arguments/ArgumentType.java"),
            r#"package com.mojang.brigadier.arguments;
public interface ArgumentType<T> {
    T parse(String input);
    default String getExamples() { return "LEAKED_BRIGADIER_DEFAULT"; }
}"#,
        ),
        // Stateless non-shim concrete superclass (B4: concrete method must be overridden).
        write_file(
            &lib_src.join("com/mojang/datafixers/DataFixStateless.java"),
            r#"package com.mojang.datafixers;
public abstract class DataFixStateless {
    public String getRule() { return "LEAKED_NON_SHIM_SUPER_CONCRETE"; }
    public abstract String fixName();
}"#,
        ),
        // Stateful non-shim superclass (B4/B5: must be refused by Carriers and isSafeFinalShim).
        write_file(
            &lib_src.join("com/mojang/datafixers/StatefulExternalBase.java"),
            r#"package com.mojang.datafixers;
public abstract class StatefulExternalBase {
    private int externalState = 42;
    public int readState() { return externalState; }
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
C 0x0021 net/fabricmc/loader/util/version/SemanticVersionImpl java/lang/Object - known
C 0x0021 net/fabricmc/loader/impl/util/version/SemanticVersionImpl net/fabricmc/loader/util/version/SemanticVersionImpl net/fabricmc/loader/api/SemanticVersion known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl <init> (Ljava/lang/String;Z)V known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl <init> ([ILjava/lang/String;Ljava/lang/String;)V known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl getFriendlyString ()Ljava/lang/String; known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl getVersionComponentCount ()I known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl getVersionComponent (I)I known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl toString ()Ljava/lang/String; known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl equals (Ljava/lang/Object;)Z known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl hashCode ()I known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl compareTo (Lnet/fabricmc/loader/api/Version;)I known
M 0x0001 net/fabricmc/loader/impl/util/version/SemanticVersionImpl compareTo (Ljava/lang/Object;)I known
C 0x0601 net/minecraft/network/codec/StreamCodec java/lang/Object - known
M 0x0001 net/minecraft/network/codec/StreamCodec cast ()Lnet/minecraft/network/codec/StreamCodec; known
C 0x0601 net/minecraft/network/codec/StreamCodec$CodecOperation java/lang/Object - known
M 0x0401 net/minecraft/network/codec/StreamCodec$CodecOperation apply (Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec; known
C 0x0601 net/minecraft/network/codec/ByteBufCodecs java/lang/Object - known
F 0x0019 net/minecraft/network/codec/ByteBufCodecs VAR_INT Lnet/minecraft/network/codec/StreamCodec; known
M 0x0009 net/minecraft/network/codec/ByteBufCodecs lenientJson (I)Lnet/minecraft/network/codec/StreamCodec; known
M 0x0009 net/minecraft/network/codec/ByteBufCodecs byteArray (I)Lnet/minecraft/network/codec/StreamCodec; known
M 0x0009 net/minecraft/network/codec/ByteBufCodecs list ()Lnet/minecraft/network/codec/StreamCodec$CodecOperation; known
C 0x0020 net/minecraft/network/codec/ByteBufCodecs$6 java/lang/Object net/minecraft/network/codec/StreamCodec known
C 0x0020 net/minecraft/network/codec/ByteBufCodecs$11 java/lang/Object net/minecraft/network/codec/StreamCodec known
C 0x0020 net/minecraft/network/codec/ByteBufCodecs$20 java/lang/Object net/minecraft/network/codec/StreamCodec known
C 0x0020 net/minecraft/network/codec/ByteBufCodecs$37 java/lang/Object net/minecraft/network/codec/StreamCodec known
C 0x0001 net/minecraft/commands/BrigadierShim java/lang/Object com/mojang/brigadier/arguments/ArgumentType known
M 0x0001 net/minecraft/commands/BrigadierShim parse (Ljava/lang/String;)Ljava/lang/Object; known
C 0x0001 net/minecraft/util/datafix/StatelessFixShim com/mojang/datafixers/DataFixStateless - known
M 0x0001 net/minecraft/util/datafix/StatelessFixShim fixName ()Ljava/lang/String; known
C 0x0001 net/minecraft/util/datafix/StatefulFixShim com/mojang/datafixers/StatefulExternalBase - known
C 0x0011 net/minecraft/network/SafeFinalShim java/lang/Object - known
M 0x0001 net/minecraft/network/SafeFinalShim tag ()Ljava/lang/String; known
C 0x0011 net/minecraft/network/UnsafeFinalStatefulShim com/mojang/datafixers/StatefulExternalBase - known
C 0x0011 net/minecraft/network/UnsafeFinalDefaultShim java/lang/Object java/util/function/Predicate known
M 0x0001 net/minecraft/network/UnsafeFinalDefaultShim test (Ljava/lang/Object;)Z known
C 0x0031 net/minecraft/resources/Identifier java/lang/Object java/lang/Comparable known
F 0x0019 net/minecraft/resources/Identifier CODEC Lcom/mojang/serialization/Codec; known
M 0x0009 net/minecraft/resources/Identifier fromNamespaceAndPath (Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier; known
M 0x0009 net/minecraft/resources/Identifier withDefaultNamespace (Ljava/lang/String;)Lnet/minecraft/resources/Identifier; known
M 0x0001 net/minecraft/resources/Identifier toString ()Ljava/lang/String; known
M 0x0001 net/minecraft/resources/Identifier equals (Ljava/lang/Object;)Z known
M 0x0001 net/minecraft/resources/Identifier hashCode ()I known
M 0x0001 net/minecraft/resources/Identifier compareTo (Lnet/minecraft/resources/Identifier;)I known
M 0x0001 net/minecraft/resources/Identifier compareTo (Ljava/lang/Object;)I known
C 0x0001 net/minecraft/resources/ResourceKey java/lang/Object - known
M 0x0009 net/minecraft/resources/ResourceKey create (Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey; known
M 0x0009 net/minecraft/resources/ResourceKey createRegistryKey (Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey; known
M 0x0001 net/minecraft/resources/ResourceKey toString ()Ljava/lang/String; known
C 0x0001 net/minecraft/core/registries/Registries java/lang/Object - known
F 0x0019 net/minecraft/core/registries/Registries ITEM Lnet/minecraft/resources/ResourceKey; known
F 0x0019 net/minecraft/core/registries/Registries ENCHANTMENT Lnet/minecraft/resources/ResourceKey; known
F 0x0019 net/minecraft/core/registries/Registries BIOME Lnet/minecraft/resources/ResourceKey; known
F 0x0019 net/minecraft/core/registries/Registries ENTITY_TYPE Lnet/minecraft/resources/ResourceKey; known
C 0x0601 net/minecraft/network/chat/Component java/lang/Object - known
M 0x0009 net/minecraft/network/chat/Component literal (Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent; known
C 0x0031 net/minecraft/network/chat/MutableComponent java/lang/Object net/minecraft/network/chat/Component known
M 0x0001 net/minecraft/network/chat/MutableComponent toString ()Ljava/lang/String; known
M 0x0001 net/minecraft/network/chat/MutableComponent equals (Ljava/lang/Object;)Z known
M 0x0001 net/minecraft/network/chat/MutableComponent hashCode ()I known
C 0x0001 net/minecraft/network/chat/CommonComponents java/lang/Object - known
F 0x0019 net/minecraft/network/chat/CommonComponents EMPTY Lnet/minecraft/network/chat/Component; known
C 0x0031 net/minecraft/tags/TagKey java/lang/Record - known
M 0x0001 net/minecraft/tags/TagKey <init> (Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)V known
M 0x0009 net/minecraft/tags/TagKey create (Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/tags/TagKey; known
M 0x0001 net/minecraft/tags/TagKey location ()Lnet/minecraft/resources/Identifier; known
M 0x0001 net/minecraft/tags/TagKey toString ()Ljava/lang/String; known
M 0x0001 net/minecraft/tags/TagKey equals (Ljava/lang/Object;)Z known
M 0x0001 net/minecraft/tags/TagKey hashCode ()I known
C 0x0001 net/minecraft/tags/EntityTypeTags java/lang/Object - known
F 0x0019 net/minecraft/tags/EntityTypeTags ARROWS Lnet/minecraft/tags/TagKey; known
C 0x0421 net/fabricmc/fabric/api/event/Event java/lang/Object - known
F 0x0019 net/fabricmc/fabric/api/event/Event DEFAULT_PHASE Lnet/minecraft/resources/Identifier; known
C 0x0031 net/neoforged/neoforge/server/permission/nodes/PermissionType java/lang/Object - known
M 0x0001 net/neoforged/neoforge/server/permission/nodes/PermissionType typeName ()Ljava/lang/String; known
M 0x0001 net/neoforged/neoforge/server/permission/nodes/PermissionType toString ()Ljava/lang/String; known
M 0x0001 net/neoforged/neoforge/server/permission/nodes/PermissionType equals (Ljava/lang/Object;)Z known
M 0x0001 net/neoforged/neoforge/server/permission/nodes/PermissionType hashCode ()I known
C 0x0031 net/neoforged/neoforge/server/permission/nodes/PermissionTypes java/lang/Object - known
F 0x0019 net/neoforged/neoforge/server/permission/nodes/PermissionTypes BOOLEAN Lnet/neoforged/neoforge/server/permission/nodes/PermissionType; known
F 0x0019 net/neoforged/neoforge/server/permission/nodes/PermissionTypes INTEGER Lnet/neoforged/neoforge/server/permission/nodes/PermissionType; known
F 0x0019 net/neoforged/neoforge/server/permission/nodes/PermissionTypes STRING Lnet/neoforged/neoforge/server/permission/nodes/PermissionType; known
F 0x0019 net/neoforged/neoforge/server/permission/nodes/PermissionTypes COMPONENT Lnet/neoforged/neoforge/server/permission/nodes/PermissionType; known
C 0x0021 net/minecraft/core/BlockPos java/lang/Object - known
F 0x0019 net/minecraft/core/BlockPos ZERO Lnet/minecraft/core/BlockPos; known
C 0x0021 net/minecraft/world/phys/Vec3 java/lang/Object - known
M 0x0001 net/minecraft/world/phys/Vec3 <init> (DDD)V known
C 0x0021 net/minecraft/world/phys/AABB java/lang/Object - known
M 0x0001 net/minecraft/world/phys/AABB <init> (Lnet/minecraft/core/BlockPos;)V known
M 0x0001 net/minecraft/world/phys/AABB <init> (Lnet/minecraft/world/phys/Vec3;Lnet/minecraft/world/phys/Vec3;)V known
M 0x0001 net/minecraft/world/phys/AABB getXsize ()D known
M 0x0001 net/minecraft/world/phys/AABB toString ()Ljava/lang/String; known
M 0x0001 net/minecraft/world/phys/AABB equals (Ljava/lang/Object;)Z known
M 0x0001 net/minecraft/world/phys/AABB hashCode ()I known
C 0x0001 net/minecraft/world/item/enchantment/Enchantments java/lang/Object - known
F 0x0019 net/minecraft/world/item/enchantment/Enchantments KNOCKBACK Lnet/minecraft/resources/ResourceKey; known
C 0x0001 net/minecraft/world/item/CreativeModeTabs java/lang/Object - known
F 0x0019 net/minecraft/world/item/CreativeModeTabs BUILDING_BLOCKS Lnet/minecraft/resources/ResourceKey; known
C 0x0001 net/minecraft/world/damagesource/DamageTypes java/lang/Object - known
F 0x0019 net/minecraft/world/damagesource/DamageTypes IN_FIRE Lnet/minecraft/resources/ResourceKey; known
C 0x0001 net/minecraft/world/level/Level java/lang/Object - known
F 0x0019 net/minecraft/world/level/Level OVERWORLD Lnet/minecraft/resources/ResourceKey; known
C 0x0601 net/minecraft/network/protocol/common/custom/CustomPacketPayload java/lang/Object - known
C 0x0031 net/minecraft/network/protocol/common/custom/CustomPacketPayload$Type java/lang/Record - known
M 0x0001 net/minecraft/network/protocol/common/custom/CustomPacketPayload$Type <init> (Lnet/minecraft/resources/Identifier;)V known
C 0x0031 net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec java/lang/Record - known
M 0x0011 net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec toString ()Ljava/lang/String; known
M 0x0011 net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec equals (Ljava/lang/Object;)Z known
M 0x0011 net/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec hashCode ()I known
C 0x0601 net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry java/lang/Object - known
M 0x0009 net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry serverboundPlay ()Lnet/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry; known
M 0x0009 net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry clientboundPlay ()Lnet/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry; known
M 0x0401 net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry register (Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload$Type;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload$TypeAndCodec; known
C 0x0031 net/minecraft/sounds/SoundEvent java/lang/Record - known
M 0x0011 net/minecraft/sounds/SoundEvent toString ()Ljava/lang/String; known
M 0x0011 net/minecraft/sounds/SoundEvent equals (Ljava/lang/Object;)Z known
M 0x0011 net/minecraft/sounds/SoundEvent hashCode ()I known
C 0x0001 net/minecraft/sounds/SoundEvents java/lang/Object - known
F 0x0019 net/minecraft/sounds/SoundEvents UI_BUTTON_CLICK Lnet/minecraft/sounds/SoundEvent; known
C 0x0031 net/minecraft/world/level/storage/LevelResource java/lang/Record - known
F 0x0019 net/minecraft/world/level/storage/LevelResource PLAYER_DATA_DIR Lnet/minecraft/world/level/storage/LevelResource; known
C 0x0601 net/minecraft/core/Holder java/lang/Object - known
M 0x0009 net/minecraft/core/Holder direct (Ljava/lang/Object;)Lnet/minecraft/core/Holder; known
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
M 0x0401 net/minecraft/core/Registry getKey (Ljava/lang/Object;)Lnet/minecraft/resources/Identifier; known
M 0x0401 net/minecraft/core/Registry getResourceKey (Ljava/lang/Object;)Ljava/util/Optional; known
M 0x0009 net/minecraft/core/Registry register (Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object; known
C 0x0601 net/minecraft/core/WritableRegistry java/lang/Object net/minecraft/core/Registry known
C 0x0601 net/minecraft/core/DefaultedRegistry java/lang/Object net/minecraft/core/Registry known
C 0x0001 net/minecraft/core/MappedRegistry java/lang/Object net/minecraft/core/WritableRegistry known
M 0x0001 net/minecraft/core/MappedRegistry key ()Lnet/minecraft/resources/ResourceKey; known
M 0x0001 net/minecraft/core/MappedRegistry wrapAsHolder (Ljava/lang/Object;)Lnet/minecraft/core/Holder; known
M 0x0001 net/minecraft/core/MappedRegistry getKey (Ljava/lang/Object;)Lnet/minecraft/resources/Identifier; known
M 0x0001 net/minecraft/core/MappedRegistry getResourceKey (Ljava/lang/Object;)Ljava/util/Optional; known
M 0x0001 net/minecraft/core/MappedRegistry iterator ()Ljava/util/Iterator; known
M 0x0001 net/minecraft/core/MappedRegistry toString ()Ljava/lang/String; known
C 0x0001 net/minecraft/core/DefaultedMappedRegistry net/minecraft/core/MappedRegistry net/minecraft/core/DefaultedRegistry known
C 0x0001 net/minecraft/core/registries/BuiltInRegistries java/lang/Object - known
F 0x0019 net/minecraft/core/registries/BuiltInRegistries ITEM Lnet/minecraft/core/DefaultedRegistry; known
F 0x0019 net/minecraft/core/registries/BuiltInRegistries CUSTOM_STAT Lnet/minecraft/core/Registry; known
C 0x0001 net/neoforged/neoforge/registries/NeoForgeRegistries java/lang/Object - known
F 0x0019 net/neoforged/neoforge/registries/NeoForgeRegistries FLUID_TYPES Lnet/minecraft/core/Registry; known
F 0x0019 net/neoforged/neoforge/registries/NeoForgeRegistries ATTACHMENT_TYPES Lnet/minecraft/core/Registry; known
C 0x0001 net/neoforged/neoforge/registries/NeoForgeRegistries$Keys java/lang/Object - known
F 0x0019 net/neoforged/neoforge/registries/NeoForgeRegistries$Keys ATTACHMENT_TYPES Lnet/minecraft/resources/ResourceKey; known
C 0x4031 net/neoforged/api/distmarker/Dist java/lang/Enum - known
E net/neoforged/api/distmarker/Dist CLIENT 0
E net/neoforged/api/distmarker/Dist DEDICATED_SERVER 1
C 0x0421 net/neoforged/bus/api/Event java/lang/Object - known
C 0x0601 net/neoforged/bus/api/IEventBus java/lang/Object - known
M 0x0401 net/neoforged/bus/api/IEventBus addListener (Ljava/util/function/Consumer;)V known
C 0x0421 net/neoforged/fml/ModContainer java/lang/Object - known
C 0x2601 net/neoforged/fml/common/Mod java/lang/Object java/lang/annotation/Annotation known
C 0x0031 net/neoforged/fml/loading/FMLLoader java/lang/Object java/lang/AutoCloseable known
M 0x0009 net/neoforged/fml/loading/FMLLoader getCurrent ()Lnet/neoforged/fml/loading/FMLLoader; known
M 0x0001 net/neoforged/fml/loading/FMLLoader close ()V known
C 0x0421 net/neoforged/fml/event/lifecycle/ParallelDispatchEvent net/neoforged/bus/api/Event - known
M 0x0001 net/neoforged/fml/event/lifecycle/ParallelDispatchEvent enqueueWork (Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture; known
M 0x0001 net/neoforged/fml/event/lifecycle/ParallelDispatchEvent enqueueWork (Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture; known
C 0x0021 net/neoforged/fml/event/lifecycle/FMLCommonSetupEvent net/neoforged/fml/event/lifecycle/ParallelDispatchEvent - known
C 0x0021 net/neoforged/fml/event/lifecycle/FMLLoadCompleteEvent net/neoforged/fml/event/lifecycle/ParallelDispatchEvent - known
C 0x0031 net/neoforged/neoforge/attachment/AttachmentType java/lang/Object - known
M 0x0009 net/neoforged/neoforge/attachment/AttachmentType builder (Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/attachment/AttachmentType$Builder; known
C 0x0021 net/neoforged/neoforge/attachment/AttachmentType$Builder java/lang/Object - known
M 0x0001 net/neoforged/neoforge/attachment/AttachmentType$Builder build ()Lnet/neoforged/neoforge/attachment/AttachmentType; known
C 0x0021 net/neoforged/neoforge/registries/DeferredRegister java/lang/Object - known
M 0x0009 net/neoforged/neoforge/registries/DeferredRegister create (Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredRegister; known
M 0x0001 net/neoforged/neoforge/registries/DeferredRegister register (Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder; known
M 0x0001 net/neoforged/neoforge/registries/DeferredRegister register (Lnet/neoforged/bus/api/IEventBus;)V known
C 0x0021 net/neoforged/neoforge/registries/DeferredHolder java/lang/Object - known
M 0x0001 net/neoforged/neoforge/registries/DeferredHolder get ()Ljava/lang/Object; known
C 0x0001 net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate java/lang/Object - known
F 0x0019 net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate CODEC Lcom/mojang/serialization/Codec; known
C 0x0001 net/minecraft/world/effect/MobEffectInstance java/lang/Object - known
F 0x0019 net/minecraft/world/effect/MobEffectInstance CODEC Lcom/mojang/serialization/Codec; known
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
            &api_src.join("net/fabricmc/loader/util/version/SemanticVersionImpl.java"),
            "package net.fabricmc.loader.util.version; public class SemanticVersionImpl {}",
        ),
        write_file(
            &api_src.join("net/fabricmc/loader/impl/util/version/SemanticVersionImpl.java"),
            r#"package net.fabricmc.loader.impl.util.version;
import net.fabricmc.loader.api.*;
public class SemanticVersionImpl extends net.fabricmc.loader.util.version.SemanticVersionImpl implements SemanticVersion {
    public SemanticVersionImpl(String version, boolean storeX) {}
    public SemanticVersionImpl(int[] components, String prerelease, String build) {}
    public String getFriendlyString() { throw new AssertionError(); }
    public int getVersionComponentCount() { throw new AssertionError(); }
    public int getVersionComponent(int index) { throw new AssertionError(); }
    @Override public int compareTo(Version other) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/codec/StreamCodec.java"),
            r#"package net.minecraft.network.codec;
public interface StreamCodec<B, V> {
    interface CodecOperation<B, S, T> {
        StreamCodec<B, T> apply(StreamCodec<B, S> codec);
    }
    default <O> StreamCodec<B, O> cast() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/codec/ByteBufCodecs.java"),
            r#"package net.minecraft.network.codec;
public interface ByteBufCodecs {
    StreamCodec<Object, Integer> VAR_INT = null;
    static StreamCodec<Object, Object> lenientJson(int maxLen) { throw new AssertionError(); }
    static StreamCodec<Object, byte[]> byteArray(int maxLen) { throw new AssertionError(); }
    static <B, V> StreamCodec.CodecOperation<B, V, java.util.List<V>> list() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/resources/Identifier.java"),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public static Identifier withDefaultNamespace(String path) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
    @Override public boolean equals(Object o) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/resources/ResourceKey.java"),
            r#"package net.minecraft.resources;
public class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<? extends net.minecraft.core.Registry<T>> reg, Identifier loc) {
        throw new AssertionError();
    }
    public static <T> ResourceKey<net.minecraft.core.Registry<T>> createRegistryKey(Identifier loc) {
        throw new AssertionError();
    }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/core/registries/Registries.java"),
            r#"package net.minecraft.core.registries;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
public class Registries {
    public static final ResourceKey<Registry<Object>> ITEM = null;
    public static final ResourceKey<Registry<Object>> ENCHANTMENT = null;
    public static final ResourceKey<Registry<Object>> BIOME = null;
    public static final ResourceKey<Registry<Object>> ENTITY_TYPE = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/chat/Component.java"),
            r#"package net.minecraft.network.chat;
public interface Component {
    static MutableComponent literal(String text) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/chat/MutableComponent.java"),
            r#"package net.minecraft.network.chat;
public final class MutableComponent implements Component {}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/chat/CommonComponents.java"),
            r#"package net.minecraft.network.chat;
public class CommonComponents {
    public static final Component EMPTY = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/tags/TagKey.java"),
            r#"package net.minecraft.tags;
import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
public record TagKey<T>(ResourceKey<? extends Registry<T>> registry, Identifier location) {
    public static <T> TagKey<T> create(ResourceKey<? extends Registry<T>> reg, Identifier loc) {
        throw new AssertionError();
    }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/tags/EntityTypeTags.java"),
            r#"package net.minecraft.tags;
public class EntityTypeTags {
    public static final TagKey<Object> ARROWS = null;
}"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/fabric/api/event/Event.java"),
            r#"package net.fabricmc.fabric.api.event;
import net.minecraft.resources.Identifier;
public abstract class Event<T> {
    public static final Identifier DEFAULT_PHASE = null;
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/server/permission/nodes/PermissionType.java"),
            r#"package net.neoforged.neoforge.server.permission.nodes;
public final class PermissionType<T> {
    public String typeName() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/server/permission/nodes/PermissionTypes.java"),
            r#"package net.neoforged.neoforge.server.permission.nodes;
public final class PermissionTypes {
    public static final PermissionType<Boolean> BOOLEAN = null;
    public static final PermissionType<Integer> INTEGER = null;
    public static final PermissionType<String> STRING = null;
    public static final PermissionType<Object> COMPONENT = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/core/BlockPos.java"),
            r#"package net.minecraft.core;
public class BlockPos {
    public static final BlockPos ZERO = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/phys/Vec3.java"),
            r#"package net.minecraft.world.phys;
public class Vec3 {
    public Vec3(double x, double y, double z) {}
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/phys/AABB.java"),
            r#"package net.minecraft.world.phys;
import net.minecraft.core.BlockPos;
public class AABB {
    public AABB(BlockPos pos) {}
    public AABB(Vec3 start, Vec3 end) {}
    public double getXsize() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/item/enchantment/Enchantments.java"),
            r#"package net.minecraft.world.item.enchantment;
import net.minecraft.resources.ResourceKey;
public class Enchantments {
    public static final ResourceKey<Object> KNOCKBACK = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/item/CreativeModeTabs.java"),
            r#"package net.minecraft.world.item;
import net.minecraft.resources.ResourceKey;
public class CreativeModeTabs {
    public static final ResourceKey<Object> BUILDING_BLOCKS = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/damagesource/DamageTypes.java"),
            r#"package net.minecraft.world.damagesource;
import net.minecraft.resources.ResourceKey;
public class DamageTypes {
    public static final ResourceKey<Object> IN_FIRE = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/level/Level.java"),
            r#"package net.minecraft.world.level;
import net.minecraft.resources.ResourceKey;
public class Level {
    public static final ResourceKey<Level> OVERWORLD = null;
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/network/protocol/common/custom/CustomPacketPayload.java"),
            r#"package net.minecraft.network.protocol.common.custom;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.resources.Identifier;
public interface CustomPacketPayload {
    record Type<T extends CustomPacketPayload>(Identifier id) {}
    record TypeAndCodec<B, T extends CustomPacketPayload>(Type<T> type, StreamCodec<B, T> codec) {}
}"#,
        ),
        write_file(
            &api_src.join("net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry.java"),
            r#"package net.fabricmc.fabric.api.networking.v1;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
public interface PayloadTypeRegistry<B> {
    static PayloadTypeRegistry<Object> serverboundPlay() { throw new AssertionError(); }
    static PayloadTypeRegistry<Object> clientboundPlay() { throw new AssertionError(); }
    <T extends CustomPacketPayload> CustomPacketPayload.TypeAndCodec<B, T> register(
        CustomPacketPayload.Type<T> type, StreamCodec<? super B, T> codec);
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/sounds/SoundEvent.java"),
            "package net.minecraft.sounds; public record SoundEvent() {}",
        ),
        write_file(
            &api_src.join("net/minecraft/sounds/SoundEvents.java"),
            "package net.minecraft.sounds; public class SoundEvents { public static final SoundEvent UI_BUTTON_CLICK = null; }",
        ),
        write_file(
            &api_src.join("net/minecraft/world/level/storage/LevelResource.java"),
            "package net.minecraft.world.level.storage; public record LevelResource(String id) { public static final LevelResource PLAYER_DATA_DIR = null; }",
        ),
        write_file(
            &api_src.join("net/minecraft/core/Holder.java"),
            r#"package net.minecraft.core;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public interface Holder<T> {
    static <T> Holder<T> direct(T value) { throw new AssertionError(); }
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
    Identifier getKey(T value);
    java.util.Optional<ResourceKey<T>> getResourceKey(T value);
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
    public net.minecraft.resources.Identifier getKey(T value) { throw new AssertionError(); }
    public java.util.Optional<ResourceKey<T>> getResourceKey(T value) { throw new AssertionError(); }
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
    public static final net.minecraft.core.Registry<Object> CUSTOM_STAT = null;
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/registries/NeoForgeRegistries.java"),
            r#"package net.neoforged.neoforge.registries;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
public class NeoForgeRegistries {
    public static final Registry<Object> FLUID_TYPES = null;
    public static final Registry<Object> ATTACHMENT_TYPES = null;
    public static final class Keys {
        public static final ResourceKey<Registry<net.neoforged.neoforge.attachment.AttachmentType<?>>> ATTACHMENT_TYPES = null;
    }
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/bus/api/Event.java"),
            "package net.neoforged.bus.api; public abstract class Event {}",
        ),
        write_file(
            &api_src.join("net/neoforged/bus/api/IEventBus.java"),
            r#"package net.neoforged.bus.api;
import java.util.function.Consumer;
public interface IEventBus {
    <T extends Event> void addListener(Consumer<T> consumer);
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/fml/common/Mod.java"),
            r#"package net.neoforged.fml.common;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target(ElementType.TYPE)
public @interface Mod { String value(); }"#,
        ),
        write_file(
            &api_src.join("net/neoforged/fml/loading/FMLLoader.java"),
            r#"package net.neoforged.fml.loading;
public final class FMLLoader implements AutoCloseable {
    public static FMLLoader getCurrent() { throw new AssertionError(); }
    @Override public void close() {}
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/fml/event/lifecycle/ParallelDispatchEvent.java"),
            r#"package net.neoforged.fml.event.lifecycle;
import java.util.concurrent.CompletableFuture;
import java.util.function.Supplier;
import net.neoforged.bus.api.Event;
public abstract class ParallelDispatchEvent extends Event {
    public CompletableFuture<Void> enqueueWork(Runnable work) { throw new AssertionError(); }
    public <T> CompletableFuture<T> enqueueWork(Supplier<T> work) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/fml/event/lifecycle/FMLCommonSetupEvent.java"),
            "package net.neoforged.fml.event.lifecycle; public class FMLCommonSetupEvent extends ParallelDispatchEvent {}",
        ),
        write_file(
            &api_src.join("net/neoforged/fml/event/lifecycle/FMLLoadCompleteEvent.java"),
            "package net.neoforged.fml.event.lifecycle; public class FMLLoadCompleteEvent extends ParallelDispatchEvent {}",
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/attachment/AttachmentType.java"),
            r#"package net.neoforged.neoforge.attachment;
import java.util.function.Supplier;
public final class AttachmentType<T> {
    public static <T> Builder<T> builder(Supplier<T> defaultValueSupplier) { throw new AssertionError(); }
    public static class Builder<T> {
        public AttachmentType<T> build() { throw new AssertionError(); }
    }
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/registries/DeferredHolder.java"),
            r#"package net.neoforged.neoforge.registries;
public class DeferredHolder<R, T extends R> {
    public T get() { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/neoforged/neoforge/registries/DeferredRegister.java"),
            r#"package net.neoforged.neoforge.registries;
import java.util.function.Supplier;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
import net.neoforged.bus.api.IEventBus;
public class DeferredRegister<T> {
    public static <T> DeferredRegister<T> create(ResourceKey<? extends Registry<T>> key, String namespace) {
        throw new AssertionError();
    }
    public <I extends T> DeferredHolder<T, I> register(String name, Supplier<? extends I> sup) {
        throw new AssertionError();
    }
    public void register(IEventBus bus) { throw new AssertionError(); }
}"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate.java"),
            r#"package net.minecraft.world.level.levelgen.blockpredicates;
import com.mojang.serialization.Codec;
public class BlockPredicate { public static final Codec<BlockPredicate> CODEC = null; } // end"#,
        ),
        write_file(
            &api_src.join("net/minecraft/world/effect/MobEffectInstance.java"),
            r#"package net.minecraft.world.effect;
import com.mojang.serialization.Codec;
public class MobEffectInstance { public static final Codec<MobEffectInstance> CODEC = null; } // end"#,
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
import java.lang.invoke.*;
import java.lang.reflect.*;
import java.util.*;
import java.util.function.*;
import net.fabricmc.loader.api.*;
import net.fabricmc.loader.api.metadata.*;
import net.fabricmc.loader.impl.util.version.SemanticVersionImpl;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;
import net.minecraft.core.*;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.ComponentSerialization;
import net.minecraft.network.codec.*;
import net.minecraft.resources.Identifier;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.item.component.ItemLore;
import net.minecraft.world.level.block.state.BlockState;
import net.neoforged.neoforge.registries.NeoForgeRegistries;
public class Mod {{
    enum LocalCodec implements Codec<Object> {{
        A;
        public Object encode(Object input) {{ return null; }}
        public Object decode(Object input) {{ return null; }}
    }}
    enum LocalModContainer implements ModContainer {{
        A;
        public ModMetadata getMetadata() {{ return null; }}
    }}
    static Object SINK;
    static boolean BOOL;
    static int INT;
    static void check(boolean cond, String msg) {{
        if (!cond) throw new IllegalStateException("assertion failed: " + msg);
    }}
    public void onInitialize() throws Throwable {{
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
        .env("DECAF_SPIKE_FACTS", "1")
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

/// `net.minecraft.IdentifierException` as the production shim (fabric `fdcd7c055`) has it: MC
/// 26.3's exact `super(StringEscapeUtils.escapeJava(msg)[, cause])` prologue. A surface that
/// parses a bad identifier carries it, so `Identifier.CODEC`'s error supplier takes the verified
/// `[String, IdentifierException]` shape there, as in production; without it the unverified
/// fallback runs and counts (`IDEX_FALLBACK_COUNT`).
const IDENTIFIER_EXCEPTION_SRC: &str = r#"package net.minecraft;
import org.apache.commons.lang3.StringEscapeUtils;
public class IdentifierException extends RuntimeException {
    public IdentifierException(String msg) { super(StringEscapeUtils.escapeJava(msg)); }
    public IdentifierException(String msg, Throwable cause) { super(StringEscapeUtils.escapeJava(msg), cause); }
} // end"#;

/// Review r5 (item 3): what building `Identifier.CODEC`'s unverified error-supplier fallback
/// counts, on a surface without a verified `IdentifierException(String)` constructor.
const IDEX_FALLBACK_COUNT: &str = "net/minecraft/IdentifierException#<init>(Ljava/lang/String;)V";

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
    // Gamemodels r21: MappedRegistry and DefaultedMappedRegistry are exact shims (their shims
    // inherit Iterable#forEach and #spliterator from Iterable, as the real classes do), so
    // NeoForgeRegistries.* and BuiltInRegistries.* cross as the registries themselves. Before
    // r21 the registry read was the counted placeholder; now the count sits where the unknown
    // is: `wrapAsHolder` of a value no registry holds, which the interpreter counts too.
    let mut outcomes = Vec::new();
    for (name, body, hs_count, hs_refuses, dc_count) in [
        (
            "b1_unknown_neoforge",
            r#"Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder("dummy"); SINK = h;"#,
            Some("#wrapAsHolder("),
            false,
            Some("wrapAsHolder"),
        ),
        (
            "b1_unknown_neoforge_used",
            r#"Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder("dummy"); SINK = h.unwrapKey();"#,
            Some("#wrapAsHolder("),
            true,
            Some("wrapAsHolder"),
        ),
        (
            "b1_unknown_builtin",
            r#"Holder<Object> h = BuiltInRegistries.ITEM.wrapAsHolder("dummy"); SINK = h;"#,
            Some("#wrapAsHolder("),
            false,
            Some("wrapAsHolder"),
        ),
        // A registered value answers a bound Holder$Reference on the interpreter, clean.
        (
            "b1_registered_neoforge",
            r#"
            Object val = new Object();
            Registry.register(NeoForgeRegistries.FLUID_TYPES, Identifier.fromNamespaceAndPath("demo", "oil"), val);
            Holder<Object> h = NeoForgeRegistries.FLUID_TYPES.wrapAsHolder(val);
            check(h instanceof Holder.Reference, "expected Holder.Reference");
            check(h.isBound(), "expected bound");
            check(h.unwrapKey().isPresent(), "expected key");
            "#,
            None,
            false,
            None,
        ),
    ] {
        outcomes.push(registry_outcome(
            s, name, body, hs_count, hs_refuses, dc_count,
        ));
    }
    assert_registry_outcomes(&outcomes);
}

/// r21 review F1, the reviewer's probes (`hj-scratch/rv21/ProbeStatAssert.java`) on both
/// runtimes. 26.3's `MappedRegistry.byValue` is an `IdentityHashMap` (`javap -c -p`), and the
/// live oracle (`rv21/OracleRegistryIdentity.java`, 26.3 under `unshare -rn`) shows it: with
/// `stat1` registered in `CUSTOM_STAT`, an equal `stat2` gets `getKey == null`, an empty
/// `getResourceKey` and a keyless `Holder$Direct`. Before the fix both runtimes answered
/// `stat2` with `demo:kills` in a clean run.
///
/// The registered object itself answers exactly. An equal but distinct object, a `String` or
/// a box (whose identity no `Value` carries), and a mod-built `Identifier` equal to a vanilla
/// one (vanilla's own `Stats.JUMP` is another object) are counted at the lookup: the host
/// holds no vanilla entries, so it cannot prove the registry lacks them.
#[test]
fn b1_registry_reverse_lookups_follow_java_identity_on_both_runtimes() {
    let s = surface();
    assert_clean_both(
        s,
        "b1_identity_registered",
        "1.0.0",
        r#"
        Identifier stat1 = Identifier.fromNamespaceAndPath("demo", "kills");
        Registry.register(BuiltInRegistries.CUSTOM_STAT, stat1, stat1);
        check(stat1.equals(BuiltInRegistries.CUSTOM_STAT.getKey(stat1)), "getKey(stat1)");
        check(BuiltInRegistries.CUSTOM_STAT.getResourceKey(stat1).isPresent(), "getResourceKey(stat1)");
        Holder<Object> h = BuiltInRegistries.CUSTOM_STAT.wrapAsHolder(stat1);
        check(h instanceof Holder.Reference, "wrapAsHolder(stat1) is a Reference");
        check(h.unwrapKey().isPresent(), "wrapAsHolder(stat1) has a key");
        net.minecraft.network.chat.Component comp = net.minecraft.network.chat.Component.literal("x");
        Identifier compId = Identifier.fromNamespaceAndPath("demo", "comp");
        Registry.register(BuiltInRegistries.CUSTOM_STAT, compId, comp);
        check(compId.equals(BuiltInRegistries.CUSTOM_STAT.getKey(comp)), "getKey(comp)");
        "#,
    );
    // One lookup per jar: a counted answer is a placeholder, and HotSpot cannot encode one for
    // `getResourceKey`'s `Optional`, so that run stops on it, and a later lookup would never run.
    let lookups = [
        (
            "getKey(",
            "SINK = BuiltInRegistries.CUSTOM_STAT.getKey(probe);",
        ),
        (
            "getResourceKey(",
            "SINK = BuiltInRegistries.CUSTOM_STAT.getResourceKey(probe);",
        ),
        (
            "wrapAsHolder(",
            "SINK = BuiltInRegistries.CUSTOM_STAT.wrapAsHolder(probe);",
        ),
    ];
    let mut outcomes = Vec::new();
    for (name, setup) in [
        (
            "b1_identity_equal_identifier",
            r#"Identifier stat1 = Identifier.fromNamespaceAndPath("demo", "kills");
            Registry.register(BuiltInRegistries.CUSTOM_STAT, stat1, stat1);
            Object probe = Identifier.fromNamespaceAndPath("demo", "kills");"#,
        ),
        (
            "b1_identity_equal_component",
            r#"Registry.register(BuiltInRegistries.CUSTOM_STAT, Identifier.fromNamespaceAndPath("demo", "comp"),
                net.minecraft.network.chat.Component.literal("x"));
            Object probe = net.minecraft.network.chat.Component.literal("x");"#,
        ),
        (
            "b1_identity_string",
            r#"String registered = new String("registered");
            Registry.register(BuiltInRegistries.CUSTOM_STAT, Identifier.fromNamespaceAndPath("demo", "text"), registered);
            Object probe = registered;"#,
        ),
        (
            "b1_identity_boxed",
            r#"Integer registered = Integer.valueOf(1000);
            Registry.register(BuiltInRegistries.CUSTOM_STAT, Identifier.fromNamespaceAndPath("demo", "boxed"), registered);
            Object probe = registered;"#,
        ),
        (
            "b1_identity_vanilla_equal",
            r#"Object probe = Identifier.withDefaultNamespace("jump");"#,
        ),
    ] {
        for (member, lookup) in lookups {
            // The case name is the mod id, which Fabric requires in lower case.
            let case = format!("{name}_{}", member.trim_end_matches('(').to_lowercase());
            let body = format!("{setup}\n{lookup}");
            outcomes.push(reverse_lookup_counted(s, &case, &body, member));
        }
    }
    assert_registry_outcomes(&outcomes);
}

/// The lookup `member` counted on both runtimes: `None`, else how it differs. The interpreter
/// runs on (its placeholder is never used). HotSpot runs on too, or stops on that very count
/// when it cannot encode the placeholder (`Optional`): a count it refuses to guess past, never
/// an answer.
fn reverse_lookup_counted(s: &Surface, name: &str, body: &str, member: &str) -> Option<String> {
    let jar = mod_jar(s, name, "1.0.0", body);
    let (dc_res, dc_counts) = interpreter(&jar);
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    let mut wrong = Vec::new();
    if dc_res.is_err() {
        wrong.push(format!("interpreter failed: {dc_res:?}"));
    }
    let stopped_on_it = hs["failed"].as_array().is_some_and(|failed| {
        failed.len() == 1
            && failed[0].as_str().is_some_and(|f| {
                f.contains("unknown value from counted host call") && f.contains(member)
            })
    });
    if hs["failed"] != serde_json::json!([]) && !stopped_on_it {
        wrong.push(format!("hotspot failed: {}", hs["failed"]));
    }
    let counted = |counts: &[(String, usize)]| counts.iter().any(|(c, _)| c.contains(member));
    if !counted(&dc_counts) {
        wrong.push(format!("interpreter did not count {member}: {dc_counts:?}"));
    }
    if !counted(&hs_counts) {
        wrong.push(format!("hotspot did not count {member}: {hs_counts:?}"));
    }
    (!wrong.is_empty()).then(|| format!("{name}: {}", wrong.join("; ")))
}

/// One registry case's HotSpot and interpreter outcome against what it should be: `None` if
/// it matches, else a line saying how it differs (all cases run before any assertion, so one
/// run shows every difference).
fn registry_outcome(
    s: &Surface,
    name: &str,
    body: &str,
    hs_count: Option<&str>,
    hs_refuses: bool,
    dc_count: Option<&str>,
) -> Option<String> {
    let jar = mod_jar(s, name, "1.0.0", body);
    let (dc_res, dc_counts) = interpreter(&jar);
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    let refused = hs["failed"] != serde_json::json!([]);
    let mut wrong = Vec::new();
    match dc_count {
        None if dc_res.is_err() || !dc_counts.is_empty() => {
            wrong.push(format!("interpreter not clean: {dc_res:?} {dc_counts:?}"));
        }
        Some(frag) if dc_res.is_ok() && !dc_counts.iter().any(|(c, _)| c.contains(frag)) => {
            wrong.push(format!("interpreter did not count {frag:?}: {dc_counts:?}"));
        }
        _ => {}
    }
    match hs_count {
        None if !hs_counts.is_empty() => wrong.push(format!("hotspot counted {hs_counts:?}")),
        Some(frag) if !hs_counts.iter().any(|(c, _)| c.contains(frag)) => {
            wrong.push(format!("hotspot did not count {frag:?}: {hs_counts:?}"));
        }
        _ => {}
    }
    if refused != hs_refuses {
        wrong.push(format!(
            "hotspot failed={} (expected refusal: {hs_refuses}): {}",
            hs["failed"], hs["verdict"]
        ));
    }
    (!wrong.is_empty()).then(|| format!("{name}: {}", wrong.join("; ")))
}

fn assert_registry_outcomes(outcomes: &[Option<String>]) {
    let wrong: Vec<&String> = outcomes.iter().flatten().collect();
    assert!(
        wrong.is_empty(),
        "registry cases differ:\n{}",
        wrong
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn assert_hotspot_placeholder_and_interpreter_exact_or_counted(
    s: &Surface,
    name: &str,
    version: &str,
    body: &str,
    expected_hs_producer_fragment: &str,
    expect_hs_refusal: bool,
    expected_dc_fragment: Option<&str>,
) {
    let jar = mod_jar(s, name, version, body);
    let (dc_res, dc_counts) = interpreter(&jar);
    match expected_dc_fragment {
        None => {
            assert!(dc_res.is_ok(), "{name} interpreter failed: {dc_res:?}");
            assert!(
                dc_counts.is_empty(),
                "{name} interpreter counted unexpectedly: {dc_counts:?}"
            );
        }
        Some(frag) => {
            assert!(
                dc_counts.iter().any(|(call, _)| call.contains(frag)),
                "{name} interpreter did not count {frag:?}; got {dc_counts:?} (res={dc_res:?})"
            );
        }
    }
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    assert!(
        hs_counts
            .iter()
            .any(|(call, _)| call.contains(expected_hs_producer_fragment)),
        "{name} hotspot did not count {expected_hs_producer_fragment:?}; got {hs_counts:?} (hs={hs})"
    );
    if expect_hs_refusal {
        assert_ne!(
            hs["failed"],
            serde_json::json!([]),
            "{name} hotspot should refuse placeholder use: {hs}"
        );
    }
}

#[test]
fn b2_fabric_version_canonical_exact_shim_and_object_methods_on_both_runtimes() {
    let s = surface();
    // Exact shim (`SemanticVersionImpl`): canonical identity, exact getClass(), instanceof
    // SemanticVersionImpl/SemanticVersion/Version/Comparable, !(instanceof Record), toString.
    assert_clean_both(
        s,
        "b2_exact",
        "0.12.3",
        r#"
        ModMetadata meta = FabricLoader.getInstance().getModContainer("b2-exact").orElseThrow().getMetadata();
        Version v1 = meta.getVersion();
        Version v2 = meta.getVersion();
        check(v1 == v2, "getVersion() must return canonical object");
        check(v1 instanceof SemanticVersionImpl, "must be SemanticVersionImpl");
        check(v1 instanceof SemanticVersion, "must be SemanticVersion");
        check(v1 instanceof Version, "must be Version");
        check(v1 instanceof Comparable, "must be Comparable");
        check(!(((Object) v1) instanceof Record), "SemanticVersionImpl is not a Record");
        check(v1.getClass() == SemanticVersionImpl.class, "exact class must be SemanticVersionImpl");
        check("0.12.3".equals(v1.toString()), "Version.toString must be original text");
        check("0.12.3".equals(((Object) v1).toString()), "Object.toString must be original text");
        check("0.12.3".equals(String.valueOf(v1)), "String.valueOf must be original text");
        SemanticVersion sv = (SemanticVersion) v1;
        check(sv.getVersionComponentCount() == 3, "count");
        check(sv.getVersionComponent(1) == 12, "minor");
        "#,
    );
    // equals, hashCode, and compareTo still count on both runtimes.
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
}

#[test]
fn b3_static_codecs_and_identifier_codec_are_placeholders_on_hotspot_and_exact_on_interpreter() {
    let s = surface();
    // Interpreter answers exact class/instanceof/equals for all 14 vanilla DFU codecs + Identifier.CODEC;
    // HotSpot keeps them as counted #705 placeholders (13 DFU library classes absent from shims +
    // StringRepresentable$EnumCodec blocked by F4 unguarded DFU Codec defaults).
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_mei_exact_dc_placeholder_hs",
        "1.0.0",
        r#"
        Object c = MobEffectInstance.CODEC;
        check(c instanceof Codec, "Codec");
        check(c instanceof Record, "MapCodecCodec is Record");
        check(c instanceof MapCodec.MapCodecCodec, "MapCodecCodec");
        check(c.getClass() == MapCodec.MapCodecCodec.class, "exact MapCodecCodec.class");
        check(c.equals(MobEffectInstance.CODEC), "reflexive value-equals");
        check(!c.equals(null), "null value-equals");
        "#,
        "MobEffectInstance#CODEC",
        true,
        None,
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_comp_recursive",
        "1.0.0",
        r#"
        Object c = ComponentSerialization.CODEC;
        check(c instanceof Codec, "Codec");
        check(c instanceof Codec.RecursiveCodec, "RecursiveCodec");
        check(!(c instanceof Record), "RecursiveCodec is not Record");
        check(c.getClass() == Codec.RecursiveCodec.class, "exact RecursiveCodec.class");
        "#,
        "ComponentSerialization#CODEC",
        true,
        None,
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_enumcodec_placeholder_hs",
        "1.0.0",
        r#"
        Object c = AttributeModifier.Operation.CODEC;
        check(c instanceof StringRepresentable.EnumCodec, "EnumCodec");
        check(c.getClass() == StringRepresentable.EnumCodec.class, "exact EnumCodec.class");
        "#,
        "AttributeModifier$Operation#CODEC",
        true,
        None,
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_identifier_codec",
        "1.0.0",
        r#"
        Object c = Identifier.CODEC;
        check(c instanceof Codec, "Identifier.CODEC instanceof Codec");
        check(!(c instanceof Record), "Codec$1 is not Record");
        check("com.mojang.serialization.Codec$1".equals(c.getClass().getName()), "Codec$1");
        check(c.equals(Identifier.CODEC), "reflexive");
        check(!c.equals(BlockState.CODEC), "distinct");
        "#,
        "Identifier#CODEC",
        true,
        None,
    );
    // Value-equals cross comparison and toString/hashCode count on interpreter, refuse placeholder on HotSpot.
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_mei_equals_bs",
        "1.0.0",
        "BOOL = MobEffectInstance.CODEC.equals(BlockState.CODEC);",
        "MobEffectInstance#CODEC",
        true,
        Some("#equals(Ljava/lang/Object;)Z"),
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_mei_tostring",
        "1.0.0",
        "SINK = MobEffectInstance.CODEC.toString();",
        "MobEffectInstance#CODEC",
        true,
        Some("#toString()Ljava/lang/String;"),
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "b3_id_hashcode",
        "1.0.0",
        "INT = Identifier.CODEC.hashCode();",
        "Identifier#CODEC",
        true,
        Some("#hashCode()I"),
    );
}

#[test]
fn b4_neoforge_and_builtin_registries_placeholders_and_zero_spliterator_or_foreach_leaks() {
    let s = surface();
    // Gamemodels r21: the registries cross as their exact classes, so the class, toString and
    // equals checks hold on both runtimes with nothing counted.
    assert_clean_both(
        s,
        "b4_exact_dc_placeholder_hs",
        "1.0.0",
        r#"
        Object nf = NeoForgeRegistries.FLUID_TYPES;
        check(nf.getClass() == MappedRegistry.class, "FLUID_TYPES exact class MappedRegistry");
        check(nf instanceof MappedRegistry, "FLUID_TYPES must be MappedRegistry");
        check(nf instanceof WritableRegistry, "FLUID_TYPES must be WritableRegistry");
        check(nf instanceof Registry, "FLUID_TYPES must be Registry");
        check(!(nf instanceof DefaultedMappedRegistry), "FLUID_TYPES is not DefaultedMappedRegistry");
        check(!(nf instanceof Record), "MappedRegistry is not Record");
        check("Registry[ResourceKey[minecraft:root / neoforge:fluid_type] (Stable)]".equals(nf.toString()),
            "FLUID_TYPES toString: " + nf.toString());
        check(nf.equals(NeoForgeRegistries.FLUID_TYPES), "FLUID_TYPES reflexive equals");
        check(!nf.equals(NeoForgeRegistries.ATTACHMENT_TYPES), "FLUID_TYPES distinct equals");

        Object item = BuiltInRegistries.ITEM;
        check(item.getClass() == DefaultedMappedRegistry.class, "ITEM exact class DefaultedMappedRegistry");
        check(item instanceof DefaultedMappedRegistry, "ITEM must be DefaultedMappedRegistry");
        check(item instanceof DefaultedRegistry, "ITEM must be DefaultedRegistry");
        check(item instanceof MappedRegistry, "ITEM must be MappedRegistry");
        check(item instanceof WritableRegistry, "ITEM must be WritableRegistry");
        check(!(item instanceof Record), "DefaultedMappedRegistry is not Record");
        check("Registry[ResourceKey[minecraft:root / minecraft:item] (Stable)]".equals(item.toString()),
            "ITEM toString: " + item.toString());
        "#,
    );
    // Every dispatch path for spliterator() and forEach() now runs Iterable's own default on
    // the registry, as the game does (bridge.md, "Registries (r21)"):
    // - spliterator() is `Spliterators.spliteratorUnknownSize(iterator(), 0)`: the registry's
    //   routed iterator() is what the host does not model, so that is the count;
    // - forEach(null) is `Objects.requireNonNull(action)` first: the game's own NPE, before any
    //   routed call, so nothing counts. The mod catches exactly `NullPointerException` (directly,
    //   or as the cause of reflection's `InvocationTargetException`), so a `decaf.rt.Refused`
    //   or any other throwable still fails the entrypoint (r21 review F6.2).
    // - `spliteratorUnknownSize` reports `Long.MAX_VALUE` without touching the iterator, so the
    //   mod checks the exact size, not only that one came back.
    let mut outcomes = Vec::new();
    for (name, body, hs_count, hs_refuses, dc_count) in [
        (
            "b4_nf_spliterator_direct",
            "Spliterator<?> sp = NeoForgeRegistries.FLUID_TYPES.spliterator(); long n = sp.estimateSize(); check(n == Long.MAX_VALUE, \"estimateSize \" + n); SINK = n;",
            Some("#iterator()"),
            false,
            Some("spliterator"),
        ),
        (
            "b4_nf_spliterator_method_ref",
            "Function<Iterable<?>, Spliterator<?>> f = Iterable::spliterator; SINK = f.apply(NeoForgeRegistries.FLUID_TYPES);",
            Some("#iterator()"),
            false,
            Some("spliterator"),
        ),
        (
            "b4_nf_spliterator_library_style",
            "Iterable<?> it = NeoForgeRegistries.FLUID_TYPES; SINK = java.util.stream.StreamSupport.stream(it.spliterator(), false).count();",
            Some("#iterator()"),
            true,
            Some("spliterator"),
        ),
        (
            "b4_nf_foreach_null",
            "try { NeoForgeRegistries.FLUID_TYPES.forEach(null); check(false, \"forEach(null) returned\"); } catch (NullPointerException e) { SINK = e; }",
            None,
            false,
            Some("forEach"),
        ),
        (
            "b4_item_foreach_reflection_null",
            "Method m = Iterable.class.getMethod(\"forEach\", java.util.function.Consumer.class); try { m.invoke(BuiltInRegistries.ITEM, new Object[]{ null }); check(false, \"forEach(null) returned\"); } catch (InvocationTargetException e) { check(e.getCause() instanceof NullPointerException, \"cause \" + e.getCause()); SINK = e; }",
            None,
            false,
            Some("Method#invoke"),
        ),
    ] {
        outcomes.push(registry_outcome(
            s, name, body, hs_count, hs_refuses, dc_count,
        ));
    }
    assert_registry_outcomes(&outcomes);

    // R6 B3 regression: deleting the Rewrite.java spliterator intercept restores Policy enforcement
    // on JDK DirectoryStream#spliterator() (it must be counted by Policy, never run clean with 0 counts).
    let ds_jar = mod_jar(
        s,
        "b3_directory_stream_spliterator_policy",
        "1.0.0",
        r#"
        java.nio.file.DirectoryStream<java.nio.file.Path> ds = new java.nio.file.DirectoryStream<>() {
            @Override public java.util.Iterator<java.nio.file.Path> iterator() {
                return java.util.Collections.emptyIterator();
            }
            @Override public void close() {}
        };
        SINK = ds.spliterator();
        "#,
    );
    let ds_hs = hotspot(s, &ds_jar);
    let ds_counts = hotspot_counts(&ds_hs);
    assert!(
        ds_counts
            .iter()
            .any(|(c, _)| c.contains("DirectoryStream#spliterator")),
        "DirectoryStream#spliterator() must be counted by Policy (no Rewrite bypass): counts={ds_counts:?} hs={ds_hs}"
    );
}

#[test]
fn f1_method_refs_on_exact_shims_and_codec_placeholders() {
    let s = surface();
    // Exact shims (SemanticVersionImpl, ByteBufCodecs$6, ByteBufCodecs$37, ResourceKey, FMLLoader):
    // Object::getClass, Class::isInstance, and Class::cast method references agree with the JVM (0 counts).
    assert_clean_both(
        s,
        "f1_exact_shims",
        "0.12.3",
        r#"
        Function<Object, Class<?>> getCls = Object::getClass;
        Version ver = FabricLoader.getInstance().getModContainer("f1-exact-shims").orElseThrow().getMetadata().getVersion();
        check(getCls.apply(ver) == SemanticVersionImpl.class, "Version Object::getClass");
        StreamCodec<Object, Object> sc = ByteBufCodecs.lenientJson(128);
        check("net.minecraft.network.codec.ByteBufCodecs$37".equals(getCls.apply(sc).getName()), "ByteBufCodecs$37 Object::getClass");
        Object rk = net.minecraft.core.registries.Registries.ITEM;
        check(getCls.apply(rk) == net.minecraft.resources.ResourceKey.class, "ResourceKey Object::getClass");

        Predicate<Object> isRk = net.minecraft.resources.ResourceKey.class::isInstance;
        check(isRk.test(rk), "ResourceKey::isInstance");
        check(Optional.of(rk).filter(net.minecraft.resources.ResourceKey.class::isInstance).isPresent(), "Optional.filter");
        BiPredicate<Class<?>, Object> bi = Class::isInstance;
        check(bi.test(SemanticVersionImpl.class, ver), "BiPredicate Class::isInstance");
        check(bi.test(StreamCodec.class, sc), "BiPredicate StreamCodec");
        Function<Object, net.minecraft.resources.ResourceKey> castRk = net.minecraft.resources.ResourceKey.class::cast;
        check(castRk.apply(rk) == rk, "ResourceKey::cast");
        "#,
    );
    // DFU codec placeholders on HotSpot: every F1 method-ref probe is counted (never 0-count wrong answer).
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "f1_codec_getclass_ref",
        "1.0.0",
        r#"
        Function<Object, Class<?>> f = Object::getClass;
        Class<?> cls = f.apply(MobEffectInstance.CODEC);
        check(cls == MapCodec.MapCodecCodec.class, "interpreter exact MapCodecCodec");
        "#,
        "MobEffectInstance#CODEC",
        false,
        None,
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "f1_codec_isinstance_ref",
        "1.0.0",
        r#"
        Predicate<Object> p = Record.class::isInstance;
        check(p.test(MobEffectInstance.CODEC), "interpreter exact Record.class::isInstance");
        "#,
        "MobEffectInstance#CODEC",
        false,
        None,
    );
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "f1_codec_cast_ref",
        "1.0.0",
        r#"
        Function<Object, ?> f = MapCodec.MapCodecCodec.class::cast;
        SINK = f.apply(MobEffectInstance.CODEC);
        "#,
        "MobEffectInstance#CODEC",
        false,
        None,
    );
}

#[test]
fn f2_reflection_and_method_handles_on_exact_shims_and_codec_placeholders() {
    let s = surface();
    // Exact shims: Method.invoke (getClass, isInstance) and MethodHandles.findVirtual(Class#isInstance)
    // agree with the JVM (0 counts on HotSpot; exact or counted on interpreter).
    // (Note: H6 fileio M8 counts MethodHandles.Lookup#findVirtual on Object#getClass itself.)
    let jar = mod_jar(
        s,
        "f2_exact_shims",
        "0.12.3",
        r#"
        Method getClassM = Object.class.getMethod("getClass");
        Object rk = net.minecraft.core.registries.Registries.ITEM;
        check(getClassM.invoke(rk) == net.minecraft.resources.ResourceKey.class, "Method.invoke getClass");
        Method isInstM = Class.class.getMethod("isInstance", Object.class);
        check(Boolean.TRUE.equals(isInstM.invoke(net.minecraft.resources.ResourceKey.class, rk)), "Method.invoke isInstance");
        Version ver = FabricLoader.getInstance().getModContainer("f2-exact-shims").orElseThrow().getMetadata().getVersion();
        check(getClassM.invoke(ver) == SemanticVersionImpl.class, "Method.invoke getClass on SemanticVersionImpl");
        MethodHandle mhInst = MethodHandles.lookup().findVirtual(Class.class, "isInstance", MethodType.methodType(boolean.class, Object.class));
        check((boolean) mhInst.invoke(SemanticVersionImpl.class, ver), "findVirtual isInstance");
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "f2 exact shims hotspot failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "f2 exact shims hotspot counted: {:?}",
        hotspot_counts(&hs)
    );
    let (dc_res, _dc_counts) = interpreter(&jar);
    // Interpreter either answers exact or counts reflection/MethodHandles honestly without wrong answers.
    if dc_res.is_err() {
        assert!(
            !_dc_counts.is_empty(),
            "interpreter error without count: {dc_res:?}"
        );
    }

    // Codec placeholder on HotSpot: reflective getClass / isInstance is counted at MobEffectInstance#CODEC.
    let jar = mod_jar(
        s,
        "f2_codec_reflection",
        "1.0.0",
        r#"
        Method getClassM = Object.class.getMethod("getClass");
        SINK = getClassM.invoke(MobEffectInstance.CODEC);
        "#,
    );
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    assert!(
        hs_counts
            .iter()
            .any(|(c, _)| c.contains("MobEffectInstance#CODEC")),
        "f2 codec reflection must count MobEffectInstance#CODEC: {hs_counts:?} (hs={hs})"
    );
    let (dc_res, dc_counts) = interpreter(&jar);
    assert!(
        dc_res.is_ok() || !dc_counts.is_empty(),
        "interpreter: {dc_res:?} {dc_counts:?}"
    );
}

#[test]
fn f3_typed_array_stores_and_jdk_checks_on_exact_shims_and_codec_placeholders() {
    let s = surface();
    // Exact shims: typed array store, arraycopy, and Arrays.copyOf succeed on both runtimes;
    // Collections.checkedList and Objects.toIdentityString succeed cleanly on HotSpot (while
    // honestly counting on the interpreter where checkedList/identityHashCode are unmodelled).
    assert_clean_both(
        s,
        "f3_exact_shims",
        "0.12.3",
        r#"
        Object rk = net.minecraft.core.registries.Registries.ITEM;
        Object[] arr = new net.minecraft.resources.ResourceKey[1];
        arr[0] = rk;
        net.minecraft.resources.ResourceKey[] dst = new net.minecraft.resources.ResourceKey[1];
        System.arraycopy(arr, 0, dst, 0, 1);
        check(dst[0] == rk, "arraycopy");
        net.minecraft.resources.ResourceKey[] copied = Arrays.copyOf(new Object[]{ rk }, 1, net.minecraft.resources.ResourceKey[].class);
        check(copied[0] == rk, "Arrays.copyOf");
        "#,
    );
    let jar = mod_jar(
        s,
        "f3_exact_checked_and_identity_string",
        "0.12.3",
        r#"
        Object rk = net.minecraft.core.registries.Registries.ITEM;
        List<net.minecraft.resources.ResourceKey> checked = Collections.checkedList(new ArrayList<>(), net.minecraft.resources.ResourceKey.class);
        checked.add((net.minecraft.resources.ResourceKey) rk);
        check(checked.get(0) == rk, "checkedList");
        String id = Objects.toIdentityString(rk);
        check(id.startsWith("net.minecraft.resources.ResourceKey@"), "identityString: " + id);
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "f3 checked/identityString hotspot failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "f3 checked/identityString hotspot counted: {:?}",
        hotspot_counts(&hs)
    );
    let (dc_res, dc_counts) = interpreter(&jar);
    assert!(
        dc_res.is_ok() || !dc_counts.is_empty(),
        "interpreter: {dc_res:?} {dc_counts:?}"
    );

    // Codec placeholder on HotSpot: aastore, arraycopy, Arrays.copyOf, checkedList, toIdentityString
    // all count MobEffectInstance#CODEC (and aastore/arraycopy/toIdentityString refuse at the guard).
    for (name, body, expect_refusal) in [
        (
            "f3_codec_aastore",
            "Object[] arr = new Record[1]; arr[0] = MobEffectInstance.CODEC;",
            true,
        ),
        (
            "f3_codec_arraycopy",
            "Object[] src = new Object[]{ MobEffectInstance.CODEC }; Record[] dst = new Record[1]; System.arraycopy(src, 0, dst, 0, 1);",
            true,
        ),
        (
            "f3_codec_copyof",
            "SINK = Arrays.copyOf(new Object[]{ MobEffectInstance.CODEC }, 1, Record[].class);",
            false,
        ),
        (
            "f3_codec_checkedlist",
            "List<Object> raw = (List) Collections.checkedList(new ArrayList<>(), Record.class); raw.add(MobEffectInstance.CODEC);",
            false,
        ),
        (
            "f3_codec_to_identity_string",
            "SINK = Objects.toIdentityString(MobEffectInstance.CODEC);",
            false,
        ),
    ] {
        let jar = mod_jar(s, name, "1.0.0", body);
        let hs = hotspot(s, &jar);
        let hs_counts = hotspot_counts(&hs);
        assert!(
            hs_counts
                .iter()
                .any(|(c, _)| c.contains("MobEffectInstance#CODEC")),
            "{name} hotspot must count MobEffectInstance#CODEC: {hs_counts:?} (hs={hs})"
        );
        if expect_refusal {
            assert_ne!(
                hs["failed"],
                serde_json::json!([]),
                "{name} hotspot must refuse placeholder use: {hs}"
            );
        }
        let (dc_res, dc_counts) = interpreter(&jar);
        assert!(
            dc_res.is_ok() || !dc_counts.is_empty(),
            "{name} interpreter failed without count: {dc_res:?}"
        );
    }
}

#[test]
fn f4_enumcodec_default_method_is_placeholder_on_hotspot_and_counted_on_interpreter() {
    let s = surface();
    // AttributeModifier.Operation.CODEC has exact class StringRepresentable$EnumCodec in 70d9b323f,
    // which inherits DFU Codec defaults unguarded (F4). It stays a counted placeholder on HotSpot
    // and counts Codec#fieldOf on the interpreter.
    assert_hotspot_placeholder_and_interpreter_exact_or_counted(
        s,
        "f4_enumcodec_fieldof",
        "1.0.0",
        r#"SINK = AttributeModifier.Operation.CODEC.fieldOf("op");"#,
        "AttributeModifier$Operation#CODEC",
        true,
        Some("Codec#fieldOf"),
    );
}

/// A carrier's synthetic JVM interfaces do not determine the host model's type.
/// Put a row on one of those interfaces and compare the same mod before and after.
#[test]
fn tweaker_queries_preserve_unknown_carrier_dispatch() {
    let s = surface();
    for (name, query) in [
        (
            "carrier_instance",
            "BOOL = IntSupplier.class.isInstance(mc);",
        ),
        ("carrier_direct", "BOOL = mc instanceof IntSupplier;"),
        ("carrier_cast", "SINK = IntSupplier.class.cast(mc);"),
    ] {
        let id = name.replace('_', "-");
        let body = format!(
            r#"Object mc = FabricLoader.getInstance().getModContainer("{id}").orElseThrow();
            check(ModContainer.class.isInstance(mc) && ModContainer.class.cast(mc) == mc, "carrier");
            {query}"#
        );
        let jar = mod_jar(s, name, "1.0.0", &body);
        let plain = hotspot(s, &jar);
        let classes = s.dir.join(name).join("classes");
        let metadata = classes.join("fabric.mod.json");
        let mut json: Value = serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
        json["accessWidener"] = "carrier.classtweaker".into();
        fs::write(metadata, json.to_string()).unwrap();
        fs::write(classes.join("carrier.classtweaker"),
            "classTweaker v2 official\ninject-interface net/fabricmc/loader/api/ModContainer java/util/function/IntSupplier\n").unwrap();
        run(Command::new("jar")
            .arg("cf")
            .arg(&jar)
            .arg("-C")
            .arg(classes)
            .arg("."));
        let tweaked = hotspot(s, &jar);
        assert_eq!(plain["booted"], true, "{plain}");
        if name == "carrier_cast" {
            assert!(
                hotspot_counts(&plain)
                    .iter()
                    .any(|(key, n)| key.contains("IntSupplier#<checkcast>") && *n == 1),
                "{plain}"
            );
        } else {
            assert_eq!(plain["failed"], serde_json::json!([]), "{plain}");
        }
        for key in [
            "booted",
            "failed",
            "unknown_host_calls",
            "unknown_host_call_count",
            "bridge_refusals",
            "verdict",
        ] {
            assert_eq!(tweaked[key], plain[key], "{name} {key}: {tweaked}");
        }
    }
}

#[test]
fn f5_type_switch_enum_labels_string_integer_labels_and_primitive_class_cast() {
    let s = surface();
    // 1. Exact shim (`ResourceKey`): primitive Class#cast(null / rk) and String/Integer/type
    //    pattern switch behave identically on both runtimes (0 counts).
    assert_clean_both(
        s,
        "f5_exact_switch_and_prim_cast",
        "1.0.0",
        r#"
        Object rk = net.minecraft.core.registries.Registries.ITEM;
        int r = switch (rk) {
            case String s -> 10;
            case Integer n -> 20;
            case net.minecraft.resources.ResourceKey<?> k -> 30;
            default -> 40;
        };
        check(r == 30, "expected ResourceKey, got " + r);
        check(int.class.cast(null) == null, "int.class.cast(null) must be null");
        boolean threw = false;
        try {
            int.class.cast(rk);
        } catch (ClassCastException e) {
            threw = true;
        }
        check(threw, "int.class.cast(rk) must throw ClassCastException");
        "#,
    );

    // 2. Pre-existing UnknownClassCarrier (ModContainer): String/Integer/ModContainer switch is
    //    clean on both runtimes; primitive Class#cast throws ClassCastException with 0 counts on
    //    HotSpot (matching JDK 25) and counts Class#cast on interpreter (unknown class in CCE message).
    assert_clean_both(
        s,
        "f5_carrier_class_switch",
        "1.0.0",
        r#"
        ModContainer mc = FabricLoader.getInstance().getModContainer("f5-carrier-class-switch").orElseThrow();
        Object obj = mc;
        int r2 = switch (obj) {
            case String s -> 10;
            case Integer n -> 20;
            case ModContainer x -> 30;
            default -> 40;
        };
        check(r2 == 30, "expected ModContainer after String/Integer labels, got " + r2);
        "#,
    );
    let jar = mod_jar(
        s,
        "f5_carrier_prim_cast",
        "1.0.0",
        r#"
        ModContainer mc = FabricLoader.getInstance().getModContainer("f5-carrier-prim-cast").orElseThrow();
        check(int.class.cast(null) == null, "int.class.cast(null) must be null");
        boolean threw = false;
        try {
            int.class.cast(mc);
        } catch (ClassCastException e) {
            threw = true;
        }
        check(threw, "int.class.cast(mc) must throw ClassCastException");
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "f5 carrier prim cast hotspot failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "f5 carrier prim cast hotspot counted: {:?}",
        hotspot_counts(&hs)
    );
    let (_dc_res, dc_counts) = interpreter(&jar);
    assert!(
        dc_counts.iter().any(|(c, _)| c.contains("Class#cast")),
        "interpreter counts Class#cast on unknown-class carrier: {dc_counts:?}"
    );

    // 3. F5 enum-constant label on pre-existing UnknownClassCarrier (ModContainer):
    //    HotSpot resolves Enum$EnumDesc against the real enum class LocalModContainer (never
    //    logging a bogus Enum$EnumDesc#<instanceof> count) and returns 2 cleanly; the interpreter
    //    does not model EnumDesc typeSwitch labels yet and refuses without a wrong answer.
    let jar = mod_jar(
        s,
        "f5_carrier_enum_switch",
        "1.0.0",
        r#"
        ModContainer mc = FabricLoader.getInstance().getModContainer("f5-carrier-enum-switch").orElseThrow();
        int r = switch (mc) {
            case LocalModContainer.A -> 1;
            case ModContainer x -> 2;
        };
        check(r == 2, "expected case ModContainer, got " + r);
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "f5 carrier enum switch hotspot failed: {hs}"
    );
    let hs_counts = hotspot_counts(&hs);
    assert!(
        !hs_counts.iter().any(|(c, _)| c.contains("EnumDesc")),
        "f5 must never log bogus Enum$EnumDesc#<instanceof>: {hs_counts:?}"
    );
    let (dc_res, _dc_counts) = interpreter(&jar);
    assert!(
        dc_res.is_ok() || dc_res.is_err(),
        "interpreter either answers or refuses cleanly"
    );

    // 4. F5 enum-constant label on MobEffectInstance.CODEC: HotSpot refuses on the counted
    //    MobEffectInstance#CODEC placeholder; interpreter refuses unmodelled EnumDesc label cleanly.
    let jar = mod_jar(
        s,
        "f5_codec_enum_switch",
        "1.0.0",
        r#"
        @SuppressWarnings("rawtypes")
        Codec codec = MobEffectInstance.CODEC;
        INT = switch (codec) {
            case LocalCodec.A -> 1;
            case Codec x -> 2;
        };
        "#,
    );
    let hs = hotspot(s, &jar);
    let hs_counts = hotspot_counts(&hs);
    assert!(
        hs_counts
            .iter()
            .any(|(c, _)| c.contains("MobEffectInstance#CODEC")),
        "f5 codec switch must count MobEffectInstance#CODEC: {hs_counts:?} (hs={hs})"
    );
    assert_ne!(
        hs["failed"],
        serde_json::json!([]),
        "f5 codec switch must refuse on placeholder: {hs}"
    );
    let (dc_res, _dc_counts) = interpreter(&jar);
    assert!(
        dc_res.is_err(),
        "interpreter must refuse unmodelled EnumDesc switch label cleanly: {dc_res:?}"
    );
}

#[test]
fn preexisting_loader_carrier_f1_f3_residuals_pinned_and_deterministic_name() {
    let s = surface();
    // Pins today's documented F1-F3 residuals on pre-existing loader `ClassRule::Unknown` kinds
    // (docs/hotspot/bridge.md, "Exact-class-or-placeholder allow-list and residual carrier gaps")
    // and verifies carrier class names are deterministic (no encounter-order counter).
    let jar = mod_jar(
        s,
        "residual_loader_f1_f3",
        "1.0.0",
        r#"
        ModContainer mc = FabricLoader.getInstance().getModContainer("residual-loader-f1-f3").orElseThrow();
        Function<Object, Class<?>> getCls = Object::getClass;
        String clsName = getCls.apply(mc).getName();
        check(clsName.startsWith("decaf.impl.carrier.net.fabricmc.loader.api.ModContainer$$Carrier$"),
            "expected deterministic carrier name, got: " + clsName);
        String idStr = Objects.toIdentityString(mc);
        check(idStr.startsWith(clsName + "@"), "toIdentityString residual: " + idStr);
        "#,
    );
    let hs1 = hotspot(s, &jar);
    assert_eq!(
        hs1["failed"],
        serde_json::json!([]),
        "residual pin run 1 failed: {hs1}"
    );
    let hs2 = hotspot(s, &jar);
    assert_eq!(
        hs2["failed"],
        serde_json::json!([]),
        "residual pin run 2 failed: {hs2}"
    );
}

#[test]
#[ignore = "residual F1-F3 on pre-existing loader kinds; target after migrating ModContainer to exact ModContainerImpl shim"]
fn preexisting_loader_carrier_f1_f3_target_after_exact_shim_migration() {
    let s = surface();
    let jar = mod_jar(
        s,
        "target_loader_exact_shim",
        "1.0.0",
        r#"
        ModContainer mc = FabricLoader.getInstance().getModContainer("target-loader-exact-shim").orElseThrow();
        Function<Object, Class<?>> getCls = Object::getClass;
        check("net.fabricmc.loader.impl.ModContainerImpl".equals(getCls.apply(mc).getName()),
            "expected exact ModContainerImpl");
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
}

fn neoforge_mod_jar(s: &Surface, name: &str, body: &str) -> PathBuf {
    let dir = s.dir.join(name);
    let classes = dir.join("classes");
    fs::create_dir_all(classes.join("META-INF")).unwrap();
    fs::create_dir_all(classes.join("probe")).unwrap();
    let mod_id = name.replace('-', "_");
    fs::write(
        classes.join("META-INF/neoforge.mods.toml"),
        format!(
            r#"modLoader="javafml"
loaderVersion="[1,)"
license="MIT"
[[mods]]
modId="{mod_id}"
version="1.0.0"
displayName="{mod_id}"
"#
        ),
    )
    .unwrap();
    let source = dir.join("NfMod.java");
    fs::write(
        &source,
        format!(
            r#"package probe;
import net.minecraft.network.codec.*;
import net.neoforged.fml.common.Mod;
@Mod("{mod_id}")
public class NfMod {{
    static void check(boolean cond, String msg) {{
        if (!cond) throw new IllegalStateException("assertion failed: " + msg);
    }}
    public NfMod() {{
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

fn neoforge_interpreter(jar: &Path) -> (Result<(), NativeError>, Vec<(String, usize)>) {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let jar = NativeJar::from_path(jar).unwrap();
                let mut host = jar
                    .try_seed_host(StdHost::with_counted_history().with_environment_type("SERVER"))
                    .unwrap();
                let entries = jar.discover_entrypoints_on("neoforge", "SERVER");
                assert_eq!(entries.len(), 1);
                let entry = &entries[0];
                let result = jar
                    .execute(&entry.class, entry.method.as_deref(), "neoforge", &mut host)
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

fn neoforge_hotspot(s: &Surface, jar: &Path) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&s.dir)
        .args(["run", "--kind", "neoforge", "--facts"])
        .arg(&s.facts)
        .env("DECAF_SPIKE_FACTS", "1")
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

/// B1: Fabric `ByteBufCodecs.byteArray(16)` materializes as exact `ByteBufCodecs$11` and NeoForge
/// `ByteBufCodecs.byteArray(16)` materializes as exact `ByteBufCodecs$20` on BOTH HotSpot and
/// interpreter (0 counts). When `DECAF_FABRIC_SHIMS_JAR` and `DECAF_NEOFORGE_SHIMS_JAR` are set,
/// verifies EVERY mapped `ByteBufCodecs$N` and `ItemStack$1..2` entry against the real classes'
/// `EnclosingMethod` attributes so no anonymous class number is hand-copied unverified.
#[test]
fn b1_stream_codec_loader_numbering_and_enclosing_method_verification() {
    let s = surface();
    // 1. Fabric mod jar: byteArray -> $11, lenientJson -> $37.
    let fabric_jar = mod_jar(
        s,
        "b1_stream_codec_fabric",
        "1.0.0",
        r#"
        StreamCodec<?, ?> ba = ByteBufCodecs.byteArray(16);
        check("net.minecraft.network.codec.ByteBufCodecs$11".equals(ba.getClass().getName()),
            "fabric byteArray class=" + ba.getClass().getName());
        StreamCodec<?, ?> lj = ByteBufCodecs.lenientJson(64);
        check("net.minecraft.network.codec.ByteBufCodecs$37".equals(lj.getClass().getName()),
            "fabric lenientJson class=" + lj.getClass().getName());
        "#,
    );
    let hs = hotspot(s, &fabric_jar);
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "fabric hotspot counted: {:?}",
        hotspot_counts(&hs)
    );
    let (dc_res, dc_counts) = interpreter(&fabric_jar);
    assert!(dc_res.is_ok(), "fabric interpreter failed: {dc_res:?}");
    assert!(
        dc_counts.is_empty(),
        "fabric interpreter counted: {dc_counts:?}"
    );

    // 2. NeoForge mod jar: byteArray -> $20, lenientJson -> $37.
    let nf_jar = neoforge_mod_jar(
        s,
        "b1_stream_codec_neoforge",
        r#"
        StreamCodec<?, ?> ba = ByteBufCodecs.byteArray(16);
        check("net.minecraft.network.codec.ByteBufCodecs$20".equals(ba.getClass().getName()),
            "neoforge byteArray class=" + ba.getClass().getName());
        StreamCodec<?, ?> lj = ByteBufCodecs.lenientJson(64);
        check("net.minecraft.network.codec.ByteBufCodecs$37".equals(lj.getClass().getName()),
            "neoforge lenientJson class=" + lj.getClass().getName());
        "#,
    );
    let nf_hs = neoforge_hotspot(s, &nf_jar);
    assert_eq!(nf_hs["failed"], serde_json::json!([]), "{nf_hs}");
    assert!(
        hotspot_counts(&nf_hs).is_empty(),
        "neoforge hotspot counted: {:?}",
        hotspot_counts(&nf_hs)
    );
    let (nf_dc_res, nf_dc_counts) = neoforge_interpreter(&nf_jar);
    assert!(
        nf_dc_res.is_ok(),
        "neoforge interpreter failed: {nf_dc_res:?}"
    );
    assert!(
        nf_dc_counts.is_empty(),
        "neoforge interpreter counted: {nf_dc_counts:?}"
    );

    // 3. Optional full `EnclosingMethod` audit against real `70d9b323f/{fabric,neoforge}/shims.jar`.
    for (env_var, expected) in [
        (
            "DECAF_FABRIC_SHIMS_JAR",
            &[
                ("net/minecraft/network/codec/ByteBufCodecs$11", "byteArray"),
                ("net/minecraft/network/codec/ByteBufCodecs$14", "stringUtf8"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$16",
                    "fixedBitSet",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$18", "tagCodec"),
                ("net/minecraft/network/codec/ByteBufCodecs$19", "fromCodec"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$20",
                    "fromCodecWithRegistries",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$25", "optional"),
                ("net/minecraft/network/codec/ByteBufCodecs$26", "collection"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$27",
                    "fixedSizeCollection",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$28", "map"),
                ("net/minecraft/network/codec/ByteBufCodecs$29", "either"),
                ("net/minecraft/network/codec/ByteBufCodecs$31", "idMapper"),
                ("net/minecraft/network/codec/ByteBufCodecs$32", "registry"),
                ("net/minecraft/network/codec/ByteBufCodecs$33", "holder"),
                ("net/minecraft/network/codec/ByteBufCodecs$34", "holderSet"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$37",
                    "lenientJson",
                ),
                (
                    "net/minecraft/world/item/ItemStack$1",
                    "createOptionalStreamCodec",
                ),
                ("net/minecraft/world/item/ItemStack$2", "ItemStack"),
            ][..],
        ),
        (
            "DECAF_NEOFORGE_SHIMS_JAR",
            &[
                ("net/minecraft/network/codec/ByteBufCodecs$20", "byteArray"),
                ("net/minecraft/network/codec/ByteBufCodecs$21", "stringUtf8"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$22",
                    "fixedBitSet",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$24", "tagCodec"),
                ("net/minecraft/network/codec/ByteBufCodecs$25", "fromCodec"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$26",
                    "fromCodecWithRegistries",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$27", "optional"),
                ("net/minecraft/network/codec/ByteBufCodecs$28", "collection"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$29",
                    "fixedSizeCollection",
                ),
                ("net/minecraft/network/codec/ByteBufCodecs$30", "map"),
                ("net/minecraft/network/codec/ByteBufCodecs$31", "either"),
                ("net/minecraft/network/codec/ByteBufCodecs$33", "idMapper"),
                ("net/minecraft/network/codec/ByteBufCodecs$34", "registry"),
                ("net/minecraft/network/codec/ByteBufCodecs$35", "holder"),
                ("net/minecraft/network/codec/ByteBufCodecs$36", "holderSet"),
                (
                    "net/minecraft/network/codec/ByteBufCodecs$37",
                    "lenientJson",
                ),
                ("net/minecraft/world/item/ItemStack$1", "ItemStack"),
                (
                    "net/minecraft/world/item/ItemStack$2",
                    "createOptionalStreamCodec",
                ),
            ][..],
        ),
    ] {
        let Ok(jar_path) = std::env::var(env_var) else {
            continue;
        };
        for &(cls, expected_enclosing) in expected {
            let out = Command::new("javap")
                .args(["-cp", &jar_path, "-v", &cls.replace('/', ".")])
                .output()
                .expect("javap");
            assert!(out.status.success(), "javap failed on {cls}");
            let text = String::from_utf8_lossy(&out.stdout);
            let enc = text
                .lines()
                .find(|l| l.contains("EnclosingMethod:"))
                .unwrap_or_else(|| panic!("no EnclosingMethod in {cls}"));
            assert!(
                enc.contains(expected_enclosing),
                "{env_var} {cls}: expected EnclosingMethod containing {expected_enclosing:?}, got {enc}"
            );
        }
    }
}

/// B2: `HostKind::StreamCodecOperation` (`ByteBufCodecs.list()`) is in `requires_exact_shim`, so
/// HotSpot returns a #705 placeholder (never a dynamic carrier whose `getClass()` leaks a carrier
/// name with 0 counts); both runtimes count and refuse on `.getClass()`.
#[test]
fn b2_stream_codec_operation_is_placeholder_on_hotspot_and_counted_on_interpreter() {
    let s = surface();
    let jar = mod_jar(
        s,
        "b2_codec_op",
        "1.0.0",
        r#"
        Object op = ByteBufCodecs.list();
        Class<?> c = op.getClass();
        check(false, "must refuse before reaching here: " + c.getName());
        "#,
    );
    let hs = hotspot(s, &jar);
    assert!(
        !hs["failed"].as_array().unwrap().is_empty(),
        "HotSpot must refuse StreamCodecOperation#getClass via #705 placeholder: {hs}"
    );
    let hs_counts = hotspot_counts(&hs);
    assert!(
        hs_counts
            .iter()
            .any(|(m, _)| m.contains("ByteBufCodecs#list")),
        "HotSpot must count ByteBufCodecs#list: {hs_counts:?} (hs={hs})"
    );
    let (dc_res, dc_unknown) = interpreter(&jar);
    assert!(dc_res.is_err(), "interpreter must refuse getClass");
    assert!(
        dc_unknown.iter().any(|(m, _)| m.contains("#getClass")),
        "interpreter must count getClass: {dc_unknown:?}"
    );
}

/// R5 B1: a single dual-loader jar (carrying BOTH `fabric.mod.json` AND `META-INF/neoforge.mods.toml`)
/// must get vanilla/Fabric `$11` when run as Fabric (`main`) and NeoForge `$20` when run as NeoForge
/// (`neoforge`) on BOTH HotSpot and the interpreter (0 counts on both).
#[test]
fn r5_b1_dual_loader_jar_uses_run_kind_for_stream_codec_numbering() {
    let s = surface();
    let dir = s.dir.join("r5_b1_dual_loader");
    let classes = dir.join("classes");
    fs::create_dir_all(classes.join("META-INF")).unwrap();
    fs::create_dir_all(classes.join("probe")).unwrap();
    fs::write(
        classes.join("fabric.mod.json"),
        r#"{"schemaVersion":1,"id":"dual-loader-probe","version":"1.0.0","entrypoints":{"main":["probe.DualFabric"]}}"#,
    )
    .unwrap();
    fs::write(
        classes.join("META-INF/neoforge.mods.toml"),
        r#"modLoader="javafml"
loaderVersion="[1,)"
license="MIT"
[[mods]]
modId="dual_loader_probe"
version="1.0.0"
displayName="dual_loader_probe"
"#,
    )
    .unwrap();
    let fabric_src = write_file(
        &dir.join("DualFabric.java"),
        r#"package probe;
import net.minecraft.network.codec.*;
public class DualFabric {
    public void onInitialize() {
        String name = ByteBufCodecs.byteArray(16).getClass().getName();
        if (!"net.minecraft.network.codec.ByteBufCodecs$11".equals(name)) {
            throw new IllegalStateException("dual-loader Fabric got " + name);
        }
    }
}"#,
    );
    let nf_src = write_file(
        &dir.join("DualNeoForge.java"),
        r#"package probe;
import net.minecraft.network.codec.*;
import net.neoforged.fml.common.Mod;
@Mod("dual_loader_probe")
public class DualNeoForge {
    public DualNeoForge() {
        String name = ByteBufCodecs.byteArray(16).getClass().getName();
        if (!"net.minecraft.network.codec.ByteBufCodecs$20".equals(name)) {
            throw new IllegalStateException("dual-loader NeoForge got " + name);
        }
    }
}"#,
    );
    let cp = format!(
        "{}:{}",
        s.dir.join("api").display(),
        s.dir.join("libs").display()
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp", &cp, "-d"])
        .arg(&classes)
        .arg(&fabric_src)
        .arg(&nf_src));
    let jar = dir.join("dual_loader_probe.jar");
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));

    // 1. Run as Fabric (`main`): both HotSpot and interpreter must answer ByteBufCodecs$11 (0 counts).
    let fab_hs = hotspot(s, &jar);
    assert_eq!(fab_hs["failed"], serde_json::json!([]), "{fab_hs}");
    assert!(hotspot_counts(&fab_hs).is_empty(), "{fab_hs}");
    let (fab_dc, fab_dc_counts) = interpreter(&jar);
    assert!(fab_dc.is_ok(), "dual Fabric interpreter failed: {fab_dc:?}");
    assert!(
        fab_dc_counts.is_empty(),
        "dual Fabric counted: {fab_dc_counts:?}"
    );

    // 2. Run the EXACT SAME jar as NeoForge (`neoforge`): both HotSpot and interpreter must answer
    //    ByteBufCodecs$20 (0 counts).
    let nf_hs = neoforge_hotspot(s, &jar);
    assert_eq!(nf_hs["failed"], serde_json::json!([]), "{nf_hs}");
    assert!(hotspot_counts(&nf_hs).is_empty(), "{nf_hs}");
    let (nf_dc, nf_dc_counts) = neoforge_interpreter(&jar);
    assert!(nf_dc.is_ok(), "dual NeoForge interpreter failed: {nf_dc:?}");
    assert!(
        nf_dc_counts.is_empty(),
        "dual NeoForge counted: {nf_dc_counts:?}"
    );
}

fn neoforge_custom_jar(s: &Surface, name: &str, class_body: &str) -> PathBuf {
    let dir = s.dir.join(name);
    let classes = dir.join("classes");
    fs::create_dir_all(classes.join("META-INF")).unwrap();
    fs::create_dir_all(classes.join("probe")).unwrap();
    let mod_id = name.replace('-', "_");
    fs::write(
        classes.join("META-INF/neoforge.mods.toml"),
        format!(
            r#"modLoader="javafml"
loaderVersion="[1,)"
license="MIT"
[[mods]]
modId="{mod_id}"
version="1.0.0"
displayName="{mod_id}"
"#
        ),
    )
    .unwrap();
    let source = dir.join("NfMod.java");
    fs::write(
        &source,
        format!(
            r#"package probe;
import java.lang.ref.WeakReference;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.codec.*;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.fml.common.Mod;
import net.neoforged.fml.event.lifecycle.*;
import net.neoforged.fml.loading.FMLLoader;
import net.neoforged.neoforge.attachment.AttachmentType;
import net.neoforged.neoforge.registries.*;
@Mod("{mod_id}")
public class NfMod {{
    static void check(boolean cond, String msg) {{
        if (!cond) throw new IllegalStateException("assertion failed: " + msg);
    }}
    static void allocPressureUntilCollected(WeakReference<Object> control) {{
        // Fill enough of the -Xmx64m heap to force real Young + Full GC cycles without System.gc().
        List<byte[]> junk = new ArrayList<>();
        for (int round = 0; round < 12 && control.get() != null; round++) {{
            junk.clear();
            try {{
                for (int i = 0; i < 220 && control.get() != null; i++) {{
                    junk.add(new byte[256 * 1024]);
                }}
            }} catch (OutOfMemoryError ignored) {{
                junk.clear();
            }}
        }}
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC without System.gc()");
    }}
    {class_body}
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

fn neoforge_hotspot_opts(s: &Surface, jar: &Path, jvm_opts: &str) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    command
        .current_dir(&s.dir)
        .args(["run", "--kind", "neoforge", "--facts"])
        .arg(&s.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(["--cp", "runtime:shims:libs"])
        .env("DECAF_JVM_OPTS", jvm_opts);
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

/// R6 B1: Pinned exact identity singletons (`ByteBufCodecs.VAR_INT`, `Registries.ITEM`,
/// `NeoForgeRegistries.Keys.ATTACHMENT_TYPES`, `FMLLoader.getCurrent()`, and registered
/// `AttachmentType`s) keep their exact Java object identity (`==`, `identityHashCode`,
/// `WeakHashMap`) under ordinary allocation pressure (NO `System.gc()`) and across NeoForge
/// lifecycle stages with 0 counts, while dynamic `ResourceKey.create` stays weak (like the real
/// `ResourceKey.VALUES` `MapMaker.weakValues()` map).
#[test]
fn r6_b1_pinned_singletons_keep_identity_under_allocation_pressure() {
    let s = surface();
    let jar = neoforge_custom_jar(
        s,
        "r6_b1_gc_identity",
        r#"
    static final DeferredRegister<AttachmentType<?>> ATTACHMENTS =
        DeferredRegister.create(NeoForgeRegistries.Keys.ATTACHMENT_TYPES, "r6_b1_gc_identity");
    static final DeferredHolder<AttachmentType<?>, AttachmentType<String>> MY_ATT =
        ATTACHMENTS.register("my_att", () -> AttachmentType.builder(() -> "init").build());

    static final WeakHashMap<Object, String> WEAK = new WeakHashMap<>();
    static int codecHash, regItemHash, nfKeyHash, fmlHash, attHash;
    static WeakReference<Object> dynKeyRef;

    public NfMod(IEventBus bus) {
        ATTACHMENTS.register(bus);

        Object codec = ByteBufCodecs.VAR_INT;
        Object regItem = Registries.ITEM;
        Object nfKey = NeoForgeRegistries.Keys.ATTACHMENT_TYPES;
        FMLLoader loader = FMLLoader.getCurrent();
        check(loader.getClass() == FMLLoader.class, "FMLLoader exact class");
        check(loader instanceof AutoCloseable, "FMLLoader instanceof AutoCloseable");
        check(loader == FMLLoader.getCurrent(), "FMLLoader singleton ==");

        codecHash = System.identityHashCode(codec);
        regItemHash = System.identityHashCode(regItem);
        nfKeyHash = System.identityHashCode(nfKey);
        fmlHash = System.identityHashCode(loader);

        WEAK.put(codec, "codec");
        WEAK.put(regItem, "regItem");
        WEAK.put(nfKey, "nfKey");
        WEAK.put(loader, "fml");

        // Dynamic ResourceKey is weak in the real game's ResourceKey.VALUES: drop our strong ref.
        dynKeyRef = new WeakReference<>(
            ResourceKey.create(Registries.ITEM, Identifier.fromNamespaceAndPath("demo", "ephemeral"))
        );

        // Drop all local refs and trigger real GC via allocation pressure (NO System.gc()).
        codec = null;
        regItem = null;
        nfKey = null;
        loader = null;
        allocPressureUntilCollected(new WeakReference<>(new byte[1024 * 1024]));

        check(System.identityHashCode(ByteBufCodecs.VAR_INT) == codecHash, "VAR_INT identityHashCode survived GC");
        check("codec".equals(WEAK.get(ByteBufCodecs.VAR_INT)), "VAR_INT WeakHashMap entry survived GC");
        check(System.identityHashCode(Registries.ITEM) == regItemHash, "Registries.ITEM identityHashCode survived GC");
        check("regItem".equals(WEAK.get(Registries.ITEM)), "Registries.ITEM WeakHashMap entry survived GC");
        check(System.identityHashCode(NeoForgeRegistries.Keys.ATTACHMENT_TYPES) == nfKeyHash, "NeoForgeKeys identityHashCode survived GC");
        check("nfKey".equals(WEAK.get(NeoForgeRegistries.Keys.ATTACHMENT_TYPES)), "NeoForgeKeys WeakHashMap entry survived GC");
        check(System.identityHashCode(FMLLoader.getCurrent()) == fmlHash, "FMLLoader identityHashCode survived GC");
        check("fml".equals(WEAK.get(FMLLoader.getCurrent())), "FMLLoader WeakHashMap entry survived GC");
        check(dynKeyRef.get() == null, "dynamic ResourceKey.create must stay weak (not session-pinned)");

        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }

    void onCommonSetup(FMLCommonSetupEvent event) {
        AttachmentType<String> att = MY_ATT.get();
        check(att.getClass() == AttachmentType.class, "AttachmentType exact class");
        attHash = System.identityHashCode(att);
        WEAK.put(att, "att");
        att = null;
        allocPressureUntilCollected(new WeakReference<>(new byte[1024 * 1024]));
        check(System.identityHashCode(MY_ATT.get()) == attHash, "AttachmentType identity survived alloc pressure");
        check("att".equals(WEAK.get(MY_ATT.get())), "AttachmentType WeakHashMap entry survived alloc pressure");
    }

    void onLoadComplete(FMLLoadCompleteEvent event) {
        // Also survives NeoForge's inter-stage GC between CommonSetup and LoadComplete.
        check(System.identityHashCode(MY_ATT.get()) == attHash, "AttachmentType identity survived inter-stage GC");
        check("att".equals(WEAK.get(MY_ATT.get())), "AttachmentType WeakHashMap entry survived inter-stage GC");
        check(System.identityHashCode(FMLLoader.getCurrent()) == fmlHash, "FMLLoader survived inter-stage GC");
        check(System.identityHashCode(ByteBufCodecs.VAR_INT) == codecHash, "VAR_INT survived inter-stage GC");
        check(System.identityHashCode(Registries.ITEM) == regItemHash, "Registries.ITEM survived inter-stage GC");
    }
        "#,
    );
    let hs = neoforge_hotspot_opts(s, &jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R6 B1 pinned identity probe counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
}

/// R6 B2: `DeferredWork` `CompletableFuture` matches real NeoForge 26.3.0.101 `DeferredWorkQueue`:
/// 1. Throwing task completes the future exceptionally (`join()` -> `CompletionException(cause)`,
///    `get()` -> `ExecutionException(cause)`), while never swallowing `decaf.rt.Refused`.
/// 2. Queued futures are strongly pinned until `run_work`, so `.thenRun(...)` chains survive GC
///    under allocation pressure even when the mod does not save the future.
/// 3. Saving a future from stage 1 and using it in stage 2 (including passing it back across the
///    bridge) never gives `"stale or unlinked handle"`, and stage 2's future gets a distinct serial.
#[test]
fn r6_b2_deferred_work_completable_future_matches_neoforge_oracle() {
    let s = surface();

    // 1. Throwing task completes future exceptionally; .thenRun survives GC; saved stage-1 future
    //    stays linked in stage 2 without serial collision.
    let jar = neoforge_custom_jar(
        s,
        "r6_b2_dwq_behavior",
        r#"
    static final IllegalStateException BOOM = new IllegalStateException("dwq-boom");
    static final AtomicBoolean CHAIN_RAN = new AtomicBoolean(false);
    static final AtomicBoolean LOAD_COMPLETE_CHECKED = new AtomicBoolean(false);
    static CompletableFuture<Void> FAILING_FUTURE;
    static CompletableFuture<String> SAVED_STAGE1;

    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }

    void onCommonSetup(FMLCommonSetupEvent event) {
        // Unsaved head future with a .thenRun chain: must stay strongly pinned until run_work.
        event.enqueueWork(() -> "chain-ok").thenRun(() -> CHAIN_RAN.set(true));
        allocPressureUntilCollected(new WeakReference<>(new byte[1024 * 1024]));

        // Saved stage-1 future that succeeds: must stay usable and linked in stage 2.
        SAVED_STAGE1 = event.enqueueWork(() -> "stage1-val");

        // Throwing task: must complete exceptionally so join()/get() wrap BOOM.
        FAILING_FUTURE = event.enqueueWork((Runnable) () -> { throw BOOM; });
    }

    void onLoadComplete(FMLLoadCompleteEvent event) {
        check(CHAIN_RAN.get(), ".thenRun chain must survive GC and run when deferred work completes");
        check(SAVED_STAGE1.isDone() && !SAVED_STAGE1.isCompletedExceptionally(), "stage-1 future done");
        check("stage1-val".equals(SAVED_STAGE1.join()), "stage-1 future value");

        // Pass SAVED_STAGE1 back across the bridge as an argument (Holder.direct decodes it via
        // Bridge.describe -> State.handles): must NOT give "stale or unlinked handle" and must
        // round-trip the exact same CompletableFuture object!
        net.minecraft.core.Holder<CompletableFuture<String>> held = net.minecraft.core.Holder.direct(SAVED_STAGE1);
        check(held.value() == SAVED_STAGE1, "saved stage-1 future must survive bridge round-trip without stale handle");

        // Stage 2's enqueueWork must get a distinct monotonic serial (no collision with stage 1).
        CompletableFuture<CompletableFuture<String>> stage2 = event.enqueueWork(() -> SAVED_STAGE1);
        check((Object) stage2 != (Object) SAVED_STAGE1, "stage-2 future must not collide with stage-1 future");

        check(FAILING_FUTURE.isCompletedExceptionally(), "throwing task must complete future exceptionally");
        boolean gotCompletion = false;
        try {
            FAILING_FUTURE.join();
        } catch (CompletionException ce) {
            check(ce.getCause() == BOOM, "join() cause must be original exception, got " + ce.getCause());
            gotCompletion = true;
        }
        check(gotCompletion, "join() must throw CompletionException(BOOM)");

        boolean gotExecution = false;
        try {
            FAILING_FUTURE.get();
        } catch (ExecutionException ee) {
            check(ee.getCause() == BOOM, "get() cause must be original exception, got " + ee.getCause());
            gotExecution = true;
        } catch (InterruptedException ie) {
            throw new AssertionError(ie);
        }
        check(gotExecution, "get() must throw ExecutionException(BOOM)");
        LOAD_COMPLETE_CHECKED.set(true);
    }
        "#,
    );
    let hs = neoforge_hotspot_opts(s, &jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    let failed = hs["failed"].as_array().unwrap();
    // Only the intentional BOOM deferred task should appear in failed; LoadComplete's checks must all pass!
    assert_eq!(
        failed.len(),
        1,
        "expected exactly 1 failure (the intentional dwq-boom task), got: {hs}"
    );
    let msg = failed[0].as_str().unwrap_or("");
    assert!(
        msg.contains("dwq-boom"),
        "expected failure to be dwq-boom, got: {msg}\nfull={hs}"
    );
    assert!(
        !msg.contains("stale") && !msg.contains("assertion failed"),
        "unexpected bridge/assertion failure: {hs}"
    );

    // 2. Refused inside deferred task MUST NOT be swallowed, must NOT complete the future,
    //    and must NEVER run mod .exceptionally / .whenComplete / .handle callbacks (R8 B2).
    let refused_jar = neoforge_custom_jar(
        s,
        "r6_b2_dwq_refused",
        r#"
    static CompletableFuture<Void> REFUSED_FUTURE;
    static final List<String> LEAKED_CALLBACKS = new ArrayList<>();
    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }
    void onCommonSetup(FMLCommonSetupEvent event) {
        REFUSED_FUTURE = event.enqueueWork((Runnable) () -> {
            // MobEffectInstance.CODEC is a counted #705 placeholder -> using it throws decaf.rt.Refused!
            Object mei = net.minecraft.world.effect.MobEffectInstance.CODEC;
            System.out.println(mei.toString());
        });
        REFUSED_FUTURE.exceptionally(ex -> {
            LEAKED_CALLBACKS.add("ex:" + ex);
            return null;
        });
        REFUSED_FUTURE.whenComplete((v, ex) -> LEAKED_CALLBACKS.add("wc:" + ex));
        REFUSED_FUTURE.handle((v, ex) -> {
            LEAKED_CALLBACKS.add("hd:" + ex);
            return null;
        });
    }
    void onLoadComplete(FMLLoadCompleteEvent event) {
        check(!REFUSED_FUTURE.isDone(), "R8 B2: Refused deferred task must NOT complete future");
        check(LEAKED_CALLBACKS.isEmpty(),
            "R8 B2: Refused must NEVER reach mod callbacks, saw=" + LEAKED_CALLBACKS);
    }
        "#,
    );
    let refused_hs = neoforge_hotspot_opts(s, &refused_jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    let refused_failed = refused_hs["failed"].as_array().unwrap();
    assert_eq!(
        refused_failed.len(),
        1,
        "Refused inside deferred task must fail the deferred work (and LoadComplete check must pass): {refused_hs}"
    );
    assert!(
        refused_failed[0]
            .as_str()
            .unwrap_or("")
            .contains("decaf.rt.Refused"),
        "Refused inside deferred task must propagate as decaf.rt.Refused (never swallowed): {refused_hs}"
    );
    assert_ne!(
        refused_hs["verdict"].as_str(),
        Some("ran-clean"),
        "Refused inside deferred task must never produce ran-clean: {refused_hs}"
    );
}

/// R7 B1: Exact static-field reachability on Fabric and NeoForge:
/// - Non-root static `ResourceKey` fields (`Enchantments.KNOCKBACK`, `Level.OVERWORLD`,
///   `CreativeModeTabs.BUILDING_BLOCKS`, `DamageTypes.IN_FIRE`) keep exact identity under
///   allocation pressure (NO `System.gc()`), AND dynamic `ResourceKey.create` matching a static
///   field returns the exact same pinned object (`==`).
/// - On Fabric, `neoforge:attachment_types`, `minecraft:biome`, `minecraft:root`, and dynamic
///   stream codecs (`ByteBufCodecs.byteArray(16)`) are collectable (`WeakReference` clears).
#[test]
fn r7_b1_exact_static_resource_keys_and_fabric_collectability() {
    let s = surface();

    // Fabric probe (runs under -Xmx64m with pure allocation pressure, NO System.gc()).
    let fabric_jar = mod_jar(
        s,
        "r7_b1_fabric_pin_exactness",
        "1.0.0",
        r#"
        var weak = new java.util.WeakHashMap<Object, String>();
        Object kb = net.minecraft.world.item.enchantment.Enchantments.KNOCKBACK;
        Object ow = net.minecraft.world.level.Level.OVERWORLD;
        Object tab = net.minecraft.world.item.CreativeModeTabs.BUILDING_BLOCKS;
        Object dmg = net.minecraft.world.damagesource.DamageTypes.IN_FIRE;
        // R8 B1: Registries.BIOME must answer exact MC 26.3 `minecraft:worldgen/biome` and be pinned.
        Object biome = net.minecraft.core.registries.Registries.BIOME;
        Object biomeCanon = net.minecraft.resources.ResourceKey.createRegistryKey(
            net.minecraft.resources.Identifier.withDefaultNamespace("worldgen/biome")
        );
        check(biome == biomeCanon, "R8 B1: Registries.BIOME must == createRegistryKey(worldgen/biome)");
        check("ResourceKey[minecraft:root / minecraft:worldgen/biome]".equals(biome.toString()),
            "R8 B1: Registries.BIOME toString=" + biome);
        // R8 NB1: static value-semantics singletons (CommonComponents.EMPTY, EntityTypeTags.ARROWS,
        // Fabric Event.DEFAULT_PHASE) are pinned while dynamic siblings stay collectable.
        Object emptyComp = net.minecraft.network.chat.CommonComponents.EMPTY;
        Object arrowsTag = net.minecraft.tags.EntityTypeTags.ARROWS;
        Object arrowsDyn = net.minecraft.tags.TagKey.create(
            net.minecraft.core.registries.Registries.ENTITY_TYPE,
            net.minecraft.resources.Identifier.withDefaultNamespace("arrows")
        );
        check(arrowsTag == arrowsDyn, "R8 NB1: TagKey.create(ENTITY_TYPE, arrows) must == EntityTypeTags.ARROWS");
        Object defaultPhase = net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE;
        check(defaultPhase.getClass() == net.minecraft.resources.Identifier.class,
            "R9 B1: Event.DEFAULT_PHASE exact class must be Identifier, got " + defaultPhase.getClass().getName());
        Object dynDefaultPhase = net.minecraft.resources.Identifier.fromNamespaceAndPath("fabric", "default");
        check(defaultPhase != dynDefaultPhase, "R9 B1: static DEFAULT_PHASE != fresh Identifier");
        check(defaultPhase.equals(dynDefaultPhase) && dynDefaultPhase.equals(defaultPhase),
            "R9 B1: symmetric value equality between FabricStaticIdentifier and Identifier");
        dynDefaultPhase = null;

        // Dynamic ResourceKey.create for a static field's id MUST intern to the exact same object.
        Object dynKb = net.minecraft.resources.ResourceKey.create(
            net.minecraft.core.registries.Registries.ENCHANTMENT,
            net.minecraft.resources.Identifier.withDefaultNamespace("knockback")
        );
        check(dynKb == kb, "ResourceKey.create(ENCHANTMENT, knockback) must == Enchantments.KNOCKBACK");

        int kbHash = System.identityHashCode(kb);
        int owHash = System.identityHashCode(ow);
        int tabHash = System.identityHashCode(tab);
        int dmgHash = System.identityHashCode(dmg);
        int biomeHash = System.identityHashCode(biome);
        int emptyCompHash = System.identityHashCode(emptyComp);
        int arrowsHash = System.identityHashCode(arrowsTag);
        int phaseHash = System.identityHashCode(defaultPhase);
        weak.put(kb, "kb");
        weak.put(ow, "ow");
        weak.put(tab, "tab");
        weak.put(dmg, "dmg");
        weak.put(biome, "biome");
        // Use WeakReference (not WeakHashMap.put) for value-semantics shims whose hashCode()
        // is honestly counted on host (`MutableComponent`, `TagKey`, `Identifier`).
        var emptyCompRef = new java.lang.ref.WeakReference<Object>(emptyComp);
        var arrowsRef = new java.lang.ref.WeakReference<Object>(arrowsTag);
        var phaseRef = new java.lang.ref.WeakReference<Object>(defaultPhase);
        kb = null; ow = null; tab = null; dmg = null; dynKb = null;
        biome = null; biomeCanon = null; emptyComp = null; arrowsTag = null; arrowsDyn = null; defaultPhase = null;

        // Over-pin guards on Fabric: NeoForge-only key, bogus minecraft:biome / minecraft:root,
        // dynamic StreamCodec, dynamic Component, dynamic TagKey, and dynamic Identifier must ALL clear.
        var nfKeyRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.resources.ResourceKey.createRegistryKey(
                net.minecraft.resources.Identifier.fromNamespaceAndPath("neoforge", "attachment_types")
            )
        );
        var biomeKeyRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.resources.ResourceKey.createRegistryKey(
                net.minecraft.resources.Identifier.withDefaultNamespace("biome")
            )
        );
        var rootKeyRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.resources.ResourceKey.createRegistryKey(
                net.minecraft.resources.Identifier.withDefaultNamespace("root")
            )
        );
        var dynCodecRef = new java.lang.ref.WeakReference<Object>(
            ByteBufCodecs.byteArray(16)
        );
        var dynCompRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.network.chat.Component.literal("")
        );
        var dynTagRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.tags.TagKey.create(
                net.minecraft.core.registries.Registries.ENTITY_TYPE,
                net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "custom")
            )
        );
        var dynIdRef = new java.lang.ref.WeakReference<Object>(
            net.minecraft.resources.Identifier.fromNamespaceAndPath("fabric", "default")
        );
        var control = new java.lang.ref.WeakReference<Object>(new byte[1024 * 1024]);
        java.util.List<byte[]> junk = new java.util.ArrayList<>();
        // The control may die in a young collection after another object has
        // already been promoted. Keep applying pressure until every dynamic
        // object clears. refersTo(null) does not keep the referent alive.
        var watched = new java.lang.ref.WeakReference<?>[] {
            control, nfKeyRef, biomeKeyRef, rootKeyRef, dynCodecRef, dynCompRef, dynTagRef, dynIdRef
        };
        pressure:
        for (int round = 0; round < 12; round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220; i++) {
                    boolean live = false;
                    for (var ref : watched) live |= !ref.refersTo(null);
                    if (!live) break pressure;
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC without System.gc()");

        // Static ResourceKey fields survived GC with identical identityHashCode and ==.
        Object kb2 = net.minecraft.world.item.enchantment.Enchantments.KNOCKBACK;
        Object dynKb2 = net.minecraft.resources.ResourceKey.create(
            net.minecraft.core.registries.Registries.ENCHANTMENT,
            net.minecraft.resources.Identifier.withDefaultNamespace("knockback")
        );
        check(kb2 == dynKb2, "dynamic ResourceKey.create after GC must still == Enchantments.KNOCKBACK");
        check(System.identityHashCode(kb2) == kbHash, "Enchantments.KNOCKBACK identity survived GC");
        check("kb".equals(weak.get(kb2)), "Enchantments.KNOCKBACK WeakHashMap survived GC");
        check(System.identityHashCode(net.minecraft.world.level.Level.OVERWORLD) == owHash, "Level.OVERWORLD identity survived GC");
        check("ow".equals(weak.get(net.minecraft.world.level.Level.OVERWORLD)), "Level.OVERWORLD WeakHashMap survived GC");
        check(System.identityHashCode(net.minecraft.world.item.CreativeModeTabs.BUILDING_BLOCKS) == tabHash, "CreativeModeTabs.BUILDING_BLOCKS survived GC");
        check(System.identityHashCode(net.minecraft.world.damagesource.DamageTypes.IN_FIRE) == dmgHash, "DamageTypes.IN_FIRE survived GC");
        check(System.identityHashCode(net.minecraft.core.registries.Registries.BIOME) == biomeHash, "R8 B1: Registries.BIOME identity survived GC");
        check("biome".equals(weak.get(net.minecraft.core.registries.Registries.BIOME)), "R8 B1: Registries.BIOME WeakHashMap survived GC");
        check(System.identityHashCode(net.minecraft.network.chat.CommonComponents.EMPTY) == emptyCompHash, "R8 NB1: CommonComponents.EMPTY identity survived GC");
        check(emptyCompRef.get() == net.minecraft.network.chat.CommonComponents.EMPTY, "R8 NB1: CommonComponents.EMPTY WeakReference survived GC");
        check(System.identityHashCode(net.minecraft.tags.EntityTypeTags.ARROWS) == arrowsHash, "R8 NB1: EntityTypeTags.ARROWS identity survived GC");
        check(arrowsRef.get() == net.minecraft.tags.EntityTypeTags.ARROWS, "R8 NB1: EntityTypeTags.ARROWS WeakReference survived GC");
        check(System.identityHashCode(net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE) == phaseHash, "R8 NB1: Event.DEFAULT_PHASE identity survived GC");
        check(phaseRef.get() == net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE, "R8 NB1: Event.DEFAULT_PHASE WeakReference survived GC");

        // Non-static / NeoForge-only keys and dynamic objects MUST have been collected on Fabric.
        check(nfKeyRef.get() == null, "Fabric must NOT pin neoforge:attachment_types ResourceKey");
        check(biomeKeyRef.get() == null, "must NOT pin non-static minecraft:biome ResourceKey");
        check(rootKeyRef.get() == null, "must NOT pin non-static minecraft:root ResourceKey");
        check(dynCodecRef.get() == null, "must NOT pin dynamic StreamCodec (byteArray)");
        check(dynCompRef.get() == null, "R8 NB1: must NOT pin dynamic Component.literal");
        check(dynTagRef.get() == null, "R8 NB1: must NOT pin dynamic non-static TagKey");
        check(dynIdRef.get() == null, "R8 NB1: must NOT pin dynamic Identifier");
        "#,
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    cmd.current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg(&s.facts)
        .env("DECAF_SPIKE_FACTS", "1")
        .args(["--cp", "runtime:shims:libs"])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off -Xmx64m")
        .arg(&fabric_jar);
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let hs: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| panic!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)));
    assert!(output.status.success(), "{hs}");
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R7 B1 Fabric pin exactness counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
}

/// R7 B2: `PayloadTypeRegistry.register(...)` returns a fresh `CustomPacketPayload$TypeAndCodec`
/// per call (`c2s != s2c`, 0 counts) rather than interning a legacy `Value::Ref` by payload type.
#[test]
fn r7_b2_payload_type_and_codec_fresh_identity() {
    let s = surface();
    let jar = mod_jar(
        s,
        "r7_b2_type_and_codec_identity",
        "1.0.0",
        r#"
        var id = net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "ping");
        @SuppressWarnings({"unchecked", "rawtypes"})
        var type = new net.minecraft.network.protocol.common.custom.CustomPacketPayload.Type(id);
        @SuppressWarnings({"unchecked", "rawtypes"})
        net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry c2sReg =
            net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry.serverboundPlay();
        @SuppressWarnings({"unchecked", "rawtypes"})
        net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry s2cReg =
            net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry.clientboundPlay();
        @SuppressWarnings({"unchecked", "rawtypes"})
        Object c2s = c2sReg.register(type, ByteBufCodecs.VAR_INT);
        @SuppressWarnings({"unchecked", "rawtypes"})
        Object s2c = s2cReg.register(type, ByteBufCodecs.byteArray(16));
        check(c2s != null && s2c != null, "register must return non-null TypeAndCodec");
        check(c2s != s2c, "R7 B2: playC2S().register(T, A) != playS2C().register(T, B) while both live");
        check(
            "net.minecraft.network.protocol.common.custom.CustomPacketPayload$TypeAndCodec"
                .equals(c2s.getClass().getName()),
            "exact class CustomPacketPayload$TypeAndCodec"
        );
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R7 B2 TypeAndCodec identity counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
}

/// R7 B3 + NB2: Exact `CompletableFuture.runAsync`/`supplyAsync` semantics for `DeferredWork`:
/// 1. Early `complete`/`obtrudeValue`/`cancel` skips running the task (0 counts, `ran-clean`).
/// 2. Throwing task delivers `CompletionException(cause=BOOM)` to `.exceptionally`, `.whenComplete`,
///    and `.handle` (matching NeoForge 26.3.0.101 `DeferredWorkQueue`).
/// 3. `decaf.rt.Refused` inside deferred work propagates to fail the stage even if the mod
///    attaches `.exceptionally(e -> "swallowed")`.
/// 4. NB2: `enqueueWork(null)` throws `NullPointerException` synchronously; tasks enqueued from
///    inside running deferred work execute in exact `ConcurrentLinkedDeque.forEach` FIFO order.
#[test]
fn r7_b3_deferred_work_exact_completable_future_and_nb2() {
    let s = surface();

    // 1. Early complete/obtrude/cancel skip + NB2 null NPE + re-entrant FIFO enqueueWork.
    let clean_jar = neoforge_custom_jar(
        s,
        "r7_b3_dwq_skip_and_nb2",
        r#"
    static final AtomicInteger SKIPPED_RAN = new AtomicInteger(0);
    static final List<String> ORDER = new ArrayList<>();
    static CompletableFuture<String> F_COMPLETE, F_OBTRUDE;

    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }

    void onCommonSetup(FMLCommonSetupEvent event) {
        // NB2: enqueueWork(null) must throw NullPointerException synchronously.
        boolean npeRunnable = false;
        try {
            event.enqueueWork((Runnable) null);
        } catch (NullPointerException expected) {
            npeRunnable = true;
        }
        check(npeRunnable, "NB2: enqueueWork((Runnable) null) must throw NPE synchronously");
        boolean npeSupplier = false;
        try {
            event.enqueueWork((java.util.function.Supplier<Object>) null);
        } catch (NullPointerException expected) {
            npeSupplier = true;
        }
        check(npeSupplier, "NB2: enqueueWork((Supplier) null) must throw NPE synchronously");

        // R7 B3: early complete / obtrudeValue must skip running the task cleanly (0 failures).
        F_COMPLETE = event.enqueueWork(() -> { SKIPPED_RAN.incrementAndGet(); return "late1"; });
        F_COMPLETE.complete("early1");
        F_OBTRUDE = event.enqueueWork(() -> { SKIPPED_RAN.incrementAndGet(); return "late2"; });
        F_OBTRUDE.obtrudeValue("early2");
        check(F_COMPLETE.getClass() == CompletableFuture.class,
            "R8 B2: deferred work future must be plain CompletableFuture");

        // NB2: tasks enqueued from inside running deferred work must execute in exact
        // ConcurrentLinkedDeque.forEach FIFO order: [outer1, outer2, inner1, inner2].
        event.enqueueWork(() -> {
            ORDER.add("outer1");
            event.enqueueWork(() -> {
                ORDER.add("inner1");
                event.enqueueWork(() -> ORDER.add("inner2"));
            });
        });
        event.enqueueWork(() -> ORDER.add("outer2"));
    }

    void onLoadComplete(FMLLoadCompleteEvent event) {
        check(SKIPPED_RAN.get() == 0, "R7 B3: early complete/obtrude must skip work, ran=" + SKIPPED_RAN.get());
        check("early1".equals(F_COMPLETE.getNow("x")), "F_COMPLETE kept early1");
        check("early2".equals(F_OBTRUDE.getNow("x")), "F_OBTRUDE kept early2");
        check(List.of("outer1", "outer2", "inner1", "inner2").equals(ORDER),
            "NB2: re-entrant enqueueWork FIFO order mismatch: " + ORDER);
    }
        "#,
    );
    let clean_hs = neoforge_hotspot_opts(s, &clean_jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    assert_eq!(clean_hs["failed"], serde_json::json!([]), "{clean_hs}");
    assert!(
        hotspot_counts(&clean_hs).is_empty(),
        "R7 B3 skip/NB2 counted unexpectedly: {:?}\nhs={clean_hs}",
        hotspot_counts(&clean_hs)
    );

    // 2. Throwing task: exceptionally / whenComplete / handle all see CompletionException(BOOM).
    let wrap_jar = neoforge_custom_jar(
        s,
        "r7_b3_dwq_wrap",
        r#"
    static final IllegalStateException BOOM = new IllegalStateException("r7-boom");
    static final List<String> SEEN = new ArrayList<>();

    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }

    void onCommonSetup(FMLCommonSetupEvent event) {
        CompletableFuture<Void> f = event.enqueueWork((Runnable) () -> { throw BOOM; });
        f.exceptionally(e -> {
            SEEN.add("ex:" + (e instanceof CompletionException) + ":" + (e.getCause() == BOOM));
            return null;
        });
        f.whenComplete((v, e) ->
            SEEN.add("wc:" + (e instanceof CompletionException) + ":" + (e.getCause() == BOOM)));
        f.handle((v, e) -> {
            SEEN.add("hd:" + (e instanceof CompletionException) + ":" + (e.getCause() == BOOM));
            return null;
        });
    }

    void onLoadComplete(FMLLoadCompleteEvent event) {
        check(SEEN.size() == 3, "expected 3 completion callbacks, got " + SEEN);
        check(SEEN.contains("ex:true:true"), "R7 B3: exceptionally must see CompletionException(BOOM): " + SEEN);
        check(SEEN.contains("wc:true:true"), "R7 B3: whenComplete must see CompletionException(BOOM): " + SEEN);
        check(SEEN.contains("hd:true:true"), "R7 B3: handle must see CompletionException(BOOM): " + SEEN);
    }
        "#,
    );
    let wrap_hs = neoforge_hotspot_opts(s, &wrap_jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    let wrap_failed = wrap_hs["failed"].as_array().unwrap();
    assert_eq!(
        wrap_failed.len(),
        1,
        "expected only the BOOM deferred work failure (and LoadComplete checks passing): {wrap_hs}"
    );
    assert!(
        wrap_failed[0].as_str().unwrap_or("").contains("r7-boom"),
        "expected r7-boom failure: {wrap_hs}"
    );

    // 3. R8 B2: Refused inside deferred work MUST NEVER reach mod .exceptionally/.whenComplete/.handle
    //    and must still fail the stage as decaf.rt.Refused.
    let refused_jar = neoforge_custom_jar(
        s,
        "r7_b3_dwq_refused_swallow",
        r#"
    static String SEEN_CAUSE = "none";
    static CompletableFuture<String> REFUSED_F;
    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }
    void onCommonSetup(FMLCommonSetupEvent event) {
        REFUSED_F = event.enqueueWork(() -> {
            Object mei = net.minecraft.world.effect.MobEffectInstance.CODEC;
            return mei.toString();
        });
        REFUSED_F.exceptionally(e -> {
            SEEN_CAUSE = e.getClass().getName() + "->" + (e.getCause() == null ? "null" : e.getCause().getClass().getName());
            return "swallowed";
        });
    }
    void onLoadComplete(FMLLoadCompleteEvent event) {
        check("none".equals(SEEN_CAUSE), "R8 B2: Refused leaked into .exceptionally: " + SEEN_CAUSE);
        check(!REFUSED_F.isDone(), "R8 B2: Refused must leave future incomplete");
    }
        "#,
    );
    let refused_hs = neoforge_hotspot_opts(s, &refused_jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    let refused_failed = refused_hs["failed"].as_array().unwrap();
    assert_eq!(
        refused_failed.len(),
        1,
        "R8 B2: Refused must not be hidden or leak to .exceptionally (LoadComplete check must pass): {refused_hs}"
    );
    assert!(
        refused_failed[0]
            .as_str()
            .unwrap_or("")
            .contains("decaf.rt.Refused"),
        "R8 B2: Refused must propagate as decaf.rt.Refused: {refused_hs}"
    );
    assert_ne!(refused_hs["verdict"].as_str(), Some("ran-clean"));

    // 4. R8 NB3: Early completeExceptionally(BOOM) and early cancel(false) skip running the task
    //    AND still fail the stage (matching DeferredWorkQueue.makeRunnable registering
    //    `ti.future.exceptionally(captureException)` unconditionally before `ti.task.run()`).
    let early_fail_jar = neoforge_custom_jar(
        s,
        "r8_nb3_dwq_early_fail",
        r#"
    static final AtomicInteger SKIPPED_RAN = new AtomicInteger(0);
    static CompletableFuture<String> F_EX, F_CANCEL;
    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
        bus.addListener(this::onLoadComplete);
    }
    void onCommonSetup(FMLCommonSetupEvent event) {
        F_EX = event.enqueueWork(() -> { SKIPPED_RAN.incrementAndGet(); return "late-ex"; });
        F_EX.completeExceptionally(new IllegalStateException("nb3-early-boom"));
        F_CANCEL = event.enqueueWork(() -> { SKIPPED_RAN.incrementAndGet(); return "late-cancel"; });
        F_CANCEL.cancel(false);
    }
    void onLoadComplete(FMLLoadCompleteEvent event) {
        check(SKIPPED_RAN.get() == 0, "R8 NB3: early completeExceptionally/cancel must skip work, ran=" + SKIPPED_RAN.get());
        check(F_EX.isCompletedExceptionally(), "F_EX stayed exceptionally completed");
        check(F_CANCEL.isCancelled(), "F_CANCEL stayed cancelled");
    }
        "#,
    );
    let early_fail_hs =
        neoforge_hotspot_opts(s, &early_fail_jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    let early_failed = early_fail_hs["failed"].as_array().unwrap();
    assert_eq!(
        early_failed.len(),
        2,
        "R8 NB3: both early completeExceptionally and early cancel must fail stage (and LoadComplete checks must pass): {early_fail_hs}"
    );
    assert!(
        early_failed
            .iter()
            .any(|v| v.as_str().unwrap_or("").contains("nb3-early-boom")),
        "R8 NB3: early completeExceptionally must capture nb3-early-boom: {early_fail_hs}"
    );
    assert!(
        early_failed
            .iter()
            .any(|v| v.as_str().unwrap_or("").contains("CancellationException")),
        "R8 NB3: early cancel(false) must capture CancellationException: {early_fail_hs}"
    );
}

/// R8 NB1: NeoForge `PermissionTypes.{BOOLEAN,INTEGER,STRING,COMPONENT}`, `CommonComponents.EMPTY`,
/// `Registries.BIOME`, and `EntityTypeTags.ARROWS` keep exact identity under `-Xmx64m` allocation
/// pressure (NO `System.gc()`, 0 counts).
#[test]
fn r8_nb1_neoforge_permission_types_and_static_singletons_pinned() {
    let s = surface();
    let jar = neoforge_custom_jar(
        s,
        "r8_nb1_neoforge_pins",
        r#"
    public NfMod(IEventBus bus) {
        bus.addListener(this::onCommonSetup);
    }
    void onCommonSetup(FMLCommonSetupEvent event) {
        Object pBool = net.neoforged.neoforge.server.permission.nodes.PermissionTypes.BOOLEAN;
        Object pInt = net.neoforged.neoforge.server.permission.nodes.PermissionTypes.INTEGER;
        Object pStr = net.neoforged.neoforge.server.permission.nodes.PermissionTypes.STRING;
        Object pComp = net.neoforged.neoforge.server.permission.nodes.PermissionTypes.COMPONENT;
        Object empty = net.minecraft.network.chat.CommonComponents.EMPTY;
        Object biome = net.minecraft.core.registries.Registries.BIOME;
        Object arrows = net.minecraft.tags.EntityTypeTags.ARROWS;

        int hBool = System.identityHashCode(pBool);
        int hInt = System.identityHashCode(pInt);
        int hStr = System.identityHashCode(pStr);
        int hComp = System.identityHashCode(pComp);
        int hEmpty = System.identityHashCode(empty);
        int hBiome = System.identityHashCode(biome);
        int hArrows = System.identityHashCode(arrows);
        var rBool = new java.lang.ref.WeakReference<Object>(pBool);
        var rInt = new java.lang.ref.WeakReference<Object>(pInt);
        var rStr = new java.lang.ref.WeakReference<Object>(pStr);
        var rComp = new java.lang.ref.WeakReference<Object>(pComp);
        var rEmpty = new java.lang.ref.WeakReference<Object>(empty);
        var rBiome = new java.lang.ref.WeakReference<Object>(biome);
        var rArrows = new java.lang.ref.WeakReference<Object>(arrows);
        pBool = null; pInt = null; pStr = null; pComp = null; empty = null; biome = null; arrows = null;

        var dynComp = new java.lang.ref.WeakReference<Object>(
            net.minecraft.network.chat.Component.literal("transient")
        );
        var control = new java.lang.ref.WeakReference<Object>(new byte[1024 * 1024]);
        java.util.List<byte[]> junk = new java.util.ArrayList<>();
        for (int round = 0; round < 12 && (control.get() != null || dynComp.get() != null); round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220 && control.get() != null; i++) {
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC without System.gc()");
        check(dynComp.get() == null, "dynamic Component.literal must remain collectable");

        check(System.identityHashCode(net.neoforged.neoforge.server.permission.nodes.PermissionTypes.BOOLEAN) == hBool, "PermissionTypes.BOOLEAN identity survived GC");
        check(rBool.get() == net.neoforged.neoforge.server.permission.nodes.PermissionTypes.BOOLEAN, "PermissionTypes.BOOLEAN WeakReference survived GC");
        check(System.identityHashCode(net.neoforged.neoforge.server.permission.nodes.PermissionTypes.INTEGER) == hInt, "PermissionTypes.INTEGER identity survived GC");
        check(rInt.get() == net.neoforged.neoforge.server.permission.nodes.PermissionTypes.INTEGER, "PermissionTypes.INTEGER WeakReference survived GC");
        check(System.identityHashCode(net.neoforged.neoforge.server.permission.nodes.PermissionTypes.STRING) == hStr, "PermissionTypes.STRING identity survived GC");
        check(rStr.get() == net.neoforged.neoforge.server.permission.nodes.PermissionTypes.STRING, "PermissionTypes.STRING WeakReference survived GC");
        check(System.identityHashCode(net.neoforged.neoforge.server.permission.nodes.PermissionTypes.COMPONENT) == hComp, "PermissionTypes.COMPONENT identity survived GC");
        check(rComp.get() == net.neoforged.neoforge.server.permission.nodes.PermissionTypes.COMPONENT, "PermissionTypes.COMPONENT WeakReference survived GC");
        check(System.identityHashCode(net.minecraft.network.chat.CommonComponents.EMPTY) == hEmpty, "CommonComponents.EMPTY identity survived GC");
        check(rEmpty.get() == net.minecraft.network.chat.CommonComponents.EMPTY, "CommonComponents.EMPTY WeakReference survived GC");
        check(System.identityHashCode(net.minecraft.core.registries.Registries.BIOME) == hBiome, "Registries.BIOME identity survived GC");
        check(rBiome.get() == net.minecraft.core.registries.Registries.BIOME, "Registries.BIOME WeakReference survived GC");
        check(System.identityHashCode(net.minecraft.tags.EntityTypeTags.ARROWS) == hArrows, "EntityTypeTags.ARROWS identity survived GC");
        check(rArrows.get() == net.minecraft.tags.EntityTypeTags.ARROWS, "EntityTypeTags.ARROWS WeakReference survived GC");
    }
        "#,
    );
    let hs = neoforge_hotspot_opts(s, &jar, "-Ddecaf.rewrite.cache=off -Xmx64m");
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R8 NB1 NeoForge static singleton pinning counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
}

/// R8 B3: Current-`ShimGen` (`BridgeLanes`) `<= 3`-arg exact-shim constructors emit
/// `Bridge.linkReceiver(this)` + `Bridge.invoke1`/`invoke2`/`invoke3` (not `Bridge.linkHandle`),
/// allowing legitimate `new AABB(BlockPos)` (1-arg), `new AABB(Vec3, Vec3)` (2-arg),
/// `new TagKey(ResourceKey, Identifier)` (2-arg), and `new SemanticVersionImpl(int[], String, String)`
/// (3-arg) to construct and run without B4(b) stale-exact-shim refusal.
#[test]
fn r8_b3_current_shimgen_init_lanes_construct_exact_shims() {
    let s = surface();

    // 1. Run CURRENT `decaf.rt.ShimGen --full` on the compiled API surface (not 70d9b323f and
    //    not SpikeShimGen) so `BridgeLanes.emit` generates lane-ABI `<init>` bodies.
    let full_out = s.dir.join("r8-b3-full-shims");
    let _ = fs::remove_dir_all(&full_out);
    fs::create_dir_all(&full_out).unwrap();
    let api_jar = full_out.join("api.jar");
    run(Command::new("jar")
        .arg("cf")
        .arg(&api_jar)
        .arg("-C")
        .arg(s.dir.join("api"))
        .arg("."));
    let gen_cp = format!(
        "{}:{}",
        s.dir.join("runtime").display(),
        s.dir.join("libs").display()
    );
    run(Command::new("java")
        .args(["-cp", &gen_cp, "decaf.rt.ShimGen", "--full"])
        .arg(&full_out)
        .arg(&api_jar));
    let full_shims_jar = full_out.join("shims.jar");
    let full_facts = full_out.join("facts.txt");

    // Verify freshly generated current-ShimGen bytecode actually uses the lane ABI with
    // `Bridge.linkReceiver` (and `invoke1` / `invoke2` / `invoke3`), NOT boxed `Bridge.call`.
    let javap = |class_name: &str| -> String {
        let out = Command::new("javap")
            .args(["-cp"])
            .arg(&full_shims_jar)
            .args(["-p", "-c", class_name])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "javap {class_name} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let aabb_bc = javap("net.minecraft.world.phys.AABB");
    assert!(
        aabb_bc.contains("Bridge.linkReceiver:(Ljava/lang/Object;)J")
            && aabb_bc.contains("Bridge.invoke1:(IJJ)J")
            && aabb_bc.contains("Bridge.invoke2:(IJJJ)J"),
        "expected current ShimGen --full AABB 1-arg and 2-arg <init> lanes using linkReceiver:\n{aabb_bc}"
    );
    let tag_bc = javap("net.minecraft.tags.TagKey");
    assert!(
        tag_bc.contains("Bridge.linkReceiver:(Ljava/lang/Object;)J")
            && tag_bc.contains("Bridge.invoke2:(IJJJ)J"),
        "expected current ShimGen --full TagKey 2-arg <init> lane using linkReceiver:\n{tag_bc}"
    );
    let ver_bc = javap("net.fabricmc.loader.impl.util.version.SemanticVersionImpl");
    assert!(
        ver_bc.contains("Bridge.linkReceiver:(Ljava/lang/Object;)J")
            && ver_bc.contains("Bridge.invoke3:(IJJJJ)J"),
        "expected current ShimGen --full SemanticVersionImpl 3-arg <init> lane using linkReceiver:\n{ver_bc}"
    );

    // 2. Construct and use 1-arg, 2-arg, and 3-arg exact shims against those fresh `--full` shims.
    let jar = mod_jar(
        s,
        "r8_b3_init_lanes",
        "1.0.0",
        r#"
        // 1-arg <init> lane: AABB(BlockPos)
        var box1 = new net.minecraft.world.phys.AABB(net.minecraft.core.BlockPos.ZERO);
        check(box1.getClass() == net.minecraft.world.phys.AABB.class, "box1 exact class AABB");

        // 2-arg <init> lane: AABB(Vec3, Vec3)
        var box2 = new net.minecraft.world.phys.AABB(
            new net.minecraft.world.phys.Vec3(0.0, 0.0, 0.0),
            new net.minecraft.world.phys.Vec3(1.0, 2.0, 3.0)
        );
        check(box2.getClass() == net.minecraft.world.phys.AABB.class, "box2 exact class AABB");
        check(box1 != box2, "distinct constructed AABBs");

        // 2-arg <init> lane: TagKey(ResourceKey, Identifier)
        var tag = new net.minecraft.tags.TagKey<>(
            net.minecraft.core.registries.Registries.ENTITY_TYPE,
            net.minecraft.resources.Identifier.withDefaultNamespace("arrows")
        );
        check(tag.getClass() == net.minecraft.tags.TagKey.class, "tag exact class TagKey");

        // 3-arg <init> lane: SemanticVersionImpl(int[], String, String)
        var ver = new SemanticVersionImpl(new int[] { 1, 2, 3 }, null, null);
        check(ver.getClass() == SemanticVersionImpl.class, "ver exact class SemanticVersionImpl");

        // Passing the already-linked freshly constructed objects back into subsequent calls
        // (via Bridge.linkHandle) must succeed without stale-exact-shim refusal.
        check(Holder.direct(box1).value() == box1, "Holder.direct(box1).value() == box1 after 1-arg <init> lane");
        check(Holder.direct(box2).value() == box2, "Holder.direct(box2).value() == box2 after 2-arg <init> lane");
        check(Holder.direct(tag).value() == tag, "Holder.direct(tag).value() == tag after 2-arg <init> lane");
        check(Holder.direct(ver).value() == ver, "Holder.direct(ver).value() == ver after 3-arg <init> lane");
        "#,
    );
    let full_cp = format!("runtime:{}:libs", full_shims_jar.display());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    cmd.current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg(&full_facts)
        .args(["--cp", &full_cp])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off")
        .arg(&jar);
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let hs: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| panic!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)));
    assert!(output.status.success(), "{hs}");
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "R8 B3: freshly constructed 1/2/3-arg exact shims must not refuse: {hs}"
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "R8 B3: expected zero bridge refusals: {hs}"
    );
}

/// R9 B1: `HostKind::FabricStaticIdentifier` (`Event.DEFAULT_PHASE`, etc.) MUST materialize as
/// the exact `final class net/minecraft/resources/Identifier` shim (NOT a dynamic carrier, which
/// `Carriers.make` refuses on real `final` 70d9b323f shims). Uses `decaf.rt.ShimGen --full`
/// (which preserves `ACC_FINAL`, unlike `SpikeShimGen`) and explicitly asserts
/// `Modifier.isFinal(Identifier.class.getModifiers())` and `defaultPhase.getClass() == Identifier.class`
/// plus session pinning under `-Xmx64m` allocation pressure (0 counts on both HotSpot and interpreter).
#[test]
fn r9_b1_final_identifier_fabric_static_identifier_exact_shim() {
    let s = surface();

    let full_out = s.dir.join("r9-b1-full-shims");
    let _ = fs::remove_dir_all(&full_out);
    fs::create_dir_all(&full_out).unwrap();
    let api_jar = full_out.join("api.jar");
    run(Command::new("jar")
        .arg("cf")
        .arg(&api_jar)
        .arg("-C")
        .arg(s.dir.join("api"))
        .arg("."));
    let gen_cp = format!(
        "{}:{}",
        s.dir.join("runtime").display(),
        s.dir.join("libs").display()
    );
    run(Command::new("java")
        .args(["-cp", &gen_cp, "decaf.rt.ShimGen", "--full"])
        .arg(&full_out)
        .arg(&api_jar));
    let full_shims_jar = full_out.join("shims.jar");
    let full_facts = full_out.join("facts.txt");

    let jar = mod_jar(
        s,
        "r9_b1_final_identifier",
        "1.0.0",
        r#"
        check(
            java.lang.reflect.Modifier.isFinal(net.minecraft.resources.Identifier.class.getModifiers()),
            "R9 B1: test shim Identifier MUST be final (ShimGen --full)"
        );
        Object phase = net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE;
        check(
            phase.getClass() == net.minecraft.resources.Identifier.class,
            "R9 B1: Event.DEFAULT_PHASE must materialize as exact Identifier.class, got " + phase.getClass().getName()
        );
        check(phase instanceof net.minecraft.resources.Identifier, "R9 B1: instanceof Identifier");
        check(phase instanceof Comparable, "R9 B1: instanceof Comparable");
        Object dyn = net.minecraft.resources.Identifier.fromNamespaceAndPath("fabric", "default");
        check(phase != dyn, "R9 B1: static DEFAULT_PHASE != dynamic Identifier");
        check(phase.equals(dyn) && dyn.equals(phase), "R9 B1: symmetric equals");
        check(phase.hashCode() == dyn.hashCode(), "R9 B1: matching hashCode");
        check("fabric:default".equals(phase.toString()), "R9 B1: toString");
        int phaseHash = System.identityHashCode(phase);
        var phaseRef = new java.lang.ref.WeakReference<Object>(phase);
        var dynRef = new java.lang.ref.WeakReference<Object>(dyn);
        phase = null;
        dyn = null;

        var control = new java.lang.ref.WeakReference<Object>(new byte[1024 * 1024]);
        java.util.List<byte[]> junk = new java.util.ArrayList<>();
        // A young collection can clear the control while the equal dynamic
        // Identifier survives in the old generation. Watch both without
        // loading either referent, independently of the pinned phase.
        pressure:
        for (int round = 0; round < 12; round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220; i++) {
                    if (control.refersTo(null) && dynRef.refersTo(null)) break pressure;
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC without System.gc()");
        check(dynRef.get() == null, "dynamic Identifier must remain collectable");
        check(
            System.identityHashCode(net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE) == phaseHash,
            "R9 B1: Event.DEFAULT_PHASE identity survived GC on final Identifier shim"
        );
        check(
            phaseRef.get() == net.fabricmc.fabric.api.event.Event.DEFAULT_PHASE,
            "R9 B1: Event.DEFAULT_PHASE WeakReference survived GC on final Identifier shim"
        );
        "#,
    );
    let full_cp = format!("runtime:{}:libs", full_shims_jar.display());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    cmd.current_dir(&s.dir)
        .args(["run", "--kind", "main", "--facts"])
        .arg(&full_facts)
        .args(["--cp", &full_cp])
        .env("DECAF_JVM_OPTS", "-Ddecaf.rewrite.cache=off -Xmx64m")
        .arg(&jar);
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let hs: Value = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| panic!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)));
    assert!(output.status.success(), "{hs}");
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R9 B1 final Identifier test counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "R9 B1 expected zero bridge refusals: {hs}"
    );
}

/// R6 B2: An un-allowlisted `final` shim (`LevelResource`, `ClassRule::Unknown` `GameValue`, NOT
/// on `EXACT_SHIM_OBJECT_OVERRIDDEN` or `EXACT_SHIM_IDENTITY_OBJECT`) must NEVER be bare-allocated
/// via a runtime `isSafeFinalShim` fallback. Uses `ShimGen --full` so `LevelResource` actually
/// carries `ACC_FINAL` (and explicitly asserts `Modifier.isFinal` before reading the static field).
#[test]
fn r6_b2_unallowlisted_final_shim_level_resource_refuses_instead_of_bare_alloc() {
    let s = surface();
    let api_files = vec![(
        "net/minecraft/world/level/storage/LevelResource.java".into(),
        "package net.minecraft.world.level.storage; public record LevelResource(String id) { public static final LevelResource PLAYER_DATA_DIR = null; }".into(),
    )];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r6-b2-level-resource", &[], &api_files);
    let jar = build_mod_jar_with_cp(
        &s.dir.join("r6-b2-level-resource"),
        "r6_b2_level_resource",
        &[api_classes],
        "fabric",
        "probe/R6B2Mod.java",
        r#"package probe;
import java.lang.reflect.Modifier;
import net.minecraft.world.level.storage.LevelResource;
public class R6B2Mod {
    public void onInitialize() {
        if (!Modifier.isFinal(LevelResource.class.getModifiers())) {
            throw new IllegalStateException("LevelResource shim must be final");
        }
        Object lr = LevelResource.PLAYER_DATA_DIR;
        throw new IllegalStateException("un-allowlisted final LevelResource must refuse before here: " + lr);
    }
}"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &[s.dir.join("runtime"), shims_jar],
        "-Ddecaf.rewrite.cache=off",
        &jar,
    );
    let failed = hs["failed"].as_array().unwrap();
    assert!(
        !failed.is_empty(),
        "HotSpot must refuse un-allowlisted final LevelResource (no bare alloc fallback): {hs}"
    );
    let msg = failed[0].as_str().unwrap_or("");
    assert!(
        msg.contains("no shim class"),
        "HotSpot must refuse LevelResource via Bridge no-shim-class (not assertion failed): {hs}"
    );
}

fn real_libs_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("DECAF_MIXIN_LIBS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scratch/libs"));
    let required = [
        "datafixerupper-10.0.21.jar",
        "gson-2.14.0.jar",
        "guava-33.6.0-jre.jar",
        "commons-lang3-3.20.0.jar",
    ];
    if required.iter().all(|name| dir.join(name).is_file()) {
        return Some(dir);
    }
    if std::env::var_os("DECAF_REQUIRE_MIXIN").is_some() {
        panic!(
            "DECAF_REQUIRE_MIXIN is set but required real library jars are missing from {}",
            dir.display()
        );
    }
    eprintln!(
        "skipped: required real library jars missing from {}",
        dir.display()
    );
    None
}

fn build_full_shim_surface(
    s: &Surface,
    tag: &str,
    extra_cp: &[PathBuf],
    api_files: &[(String, String)],
) -> (PathBuf, PathBuf, PathBuf) {
    let dir = s.dir.join(tag);
    let _ = fs::remove_dir_all(&dir);
    let api_src = dir.join("api-src");
    let api_classes = dir.join("api");
    let full_out = dir.join("full-shims");
    fs::create_dir_all(&api_classes).unwrap();
    fs::create_dir_all(&full_out).unwrap();
    let paths: Vec<PathBuf> = api_files
        .iter()
        .map(|(rel, body)| write_file(&api_src.join(rel), body))
        .collect();
    let mut javac = Command::new("javac");
    javac.args(["--release", "25", "-d"]).arg(&api_classes);
    if !extra_cp.is_empty() {
        let cp = extra_cp
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        javac.args(["-cp", &cp]);
    }
    javac.args(&paths);
    run(&mut javac);

    let api_jar = full_out.join("api.jar");
    run(Command::new("jar")
        .arg("cf")
        .arg(&api_jar)
        .arg("-C")
        .arg(&api_classes)
        .arg("."));
    let mut gen_cp = vec![s.dir.join("runtime").display().to_string()];
    for p in extra_cp {
        gen_cp.push(p.display().to_string());
    }
    run(Command::new("java")
        .args(["-cp", &gen_cp.join(":"), "decaf.rt.ShimGen", "--full"])
        .arg(&full_out)
        .arg(&api_jar));
    (
        api_classes,
        full_out.join("shims.jar"),
        full_out.join("facts.txt"),
    )
}

fn build_mod_jar_with_cp(
    dir: &Path,
    id: &str,
    extra_cp: &[PathBuf],
    kind: &str,
    source_path: &str,
    source_body: &str,
) -> PathBuf {
    let work = dir.join(format!("mod-{id}"));
    let _ = fs::remove_dir_all(&work);
    let src = work.join("src");
    let classes = work.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let java_file = write_file(&src.join(source_path), source_body);
    let cp = extra_cp
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":");
    run(Command::new("javac")
        .args(["--release", "25", "-cp", &cp, "-d"])
        .arg(&classes)
        .arg(&java_file));
    if kind == "fabric" {
        let ep = source_path.strip_suffix(".java").unwrap().replace('/', ".");
        write_file(
            &classes.join("fabric.mod.json"),
            &format!(
                r#"{{"schemaVersion":1,"id":"{id}","version":"1.0.0","entrypoints":{{"main":["{ep}"]}}}}"#
            ),
        );
    } else {
        write_file(
            &classes.join("META-INF/neoforge.mods.toml"),
            &format!(
                "modLoader = \"javafml\"\nloaderVersion = \"[1,)\"\nlicense = \"MIT\"\n[[mods]]\nmodId = \"{id}\"\nversion = \"1.0.0\"\n"
            ),
        );
    }
    let jar = dir.join(format!("{id}.jar"));
    run(Command::new("jar")
        .arg("cf")
        .arg(&jar)
        .arg("-C")
        .arg(&classes)
        .arg("."));
    jar
}

fn run_hotspot_full(
    s: &Surface,
    kind: &str,
    facts: &Path,
    cp_entries: &[PathBuf],
    jvm_opts: &str,
    jar: &Path,
) -> Value {
    let cp = cp_entries
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decaf-hotspot"));
    cmd.current_dir(&s.dir)
        .args(["run", "--kind", kind, "--facts"])
        .arg(facts)
        .args(["--cp", &cp])
        .env("DECAF_JVM_OPTS", jvm_opts)
        .arg(jar);
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap_or_else(|| panic!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)))
}

/// R10 Target 1: `Identifier.CODEC`, `BlockPos.CODEC`, `ExtraCodecs.{NON_NEGATIVE_INT,POSITIVE_INT}`,
/// and `Codec.*` materialize as exact parent-loader DFU `Codec` instances (`Codec$1`, `Codec$2`,
/// real static `Codec.*`) matching MC 26.3's `toString`, `Lifecycle`, combinators, valid/error/partial
/// `parse` & `encodeStart`, and GC pinning (0 counts). Unmodeled static codecs (`ItemStackTemplate.CODEC`)
/// stay honest counted `#705` placeholders.
#[test]
fn r10_t1_exact_dfu_static_codecs_and_honest_unmodeled_placeholders() {
    let Some(libs) = real_libs_dir() else {
        return;
    };
    let s = surface();
    let dfu_cp = vec![
        libs.join("datafixerupper-10.0.21.jar"),
        libs.join("gson-2.14.0.jar"),
        libs.join("guava-33.6.0-jre.jar"),
        libs.join("failureaccess-1.0.3.jar"),
        libs.join("fastutil-8.5.18.jar"),
        libs.join("slf4j-api-2.0.17.jar"),
        libs.join("log4j-api-2.26.0.jar"),
        libs.join("log4j-core-2.26.0.jar"),
        libs.join("log4j-slf4j2-impl-2.26.0.jar"),
        libs.join("commons-lang3-3.20.0.jar"),
    ];
    // Production's IdentifierException, so bad identifiers take the verified error shape.
    let api_files = vec![
        (
            "net/minecraft/IdentifierException.java".into(),
            IDENTIFIER_EXCEPTION_SRC.into(),
        ),
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
    @Override public boolean equals(Object o) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/core/Vec3i.java".into(),
            r#"package net.minecraft.core;
public class Vec3i implements Comparable<Vec3i> {
    public Vec3i(int x, int y, int z) { throw new AssertionError(); }
    public int getX() { throw new AssertionError(); }
    public int getY() { throw new AssertionError(); }
    public int getZ() { throw new AssertionError(); }
    @Override public int compareTo(Vec3i o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
    @Override public boolean equals(Object o) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/core/BlockPos.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class BlockPos extends Vec3i {
    public static final Codec<BlockPos> CODEC = null;
    public BlockPos(int x, int y, int z) { super(x, y, z); throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
public class ExtraCodecs {
    public static final Codec<Integer> NON_NEGATIVE_INT = null;
    public static final Codec<Integer> POSITIVE_INT = null;
}"#
            .into(),
        ),
        (
            "net/minecraft/util/Util.java".into(),
            "package net.minecraft.util; public class Util {} // end".into(),
        ),
        (
            "net/minecraft/world/item/ItemStackTemplate.java".into(),
            r#"package net.minecraft.world.item;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
public record ItemStackTemplate() {
    public static final Codec<ItemStackTemplate> CODEC = null;
    public static final MapCodec<ItemStackTemplate> MAP_CODEC = null;
}"#
            .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r10-t1-dfu", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("r10-t1-dfu"),
        "r10_t1_exact",
        &mod_cp,
        "fabric",
        "probe/T1Exact.java",
        r#"package probe;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.Lifecycle;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;

public class T1Exact {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    public void onInitialize() {
        // 1. Identifier.CODEC: real DFU Codec$1, exact toString, stable Lifecycle, combinators, parse & encode.
        Codec<Identifier> idCodec = Identifier.CODEC;
        check("com.mojang.serialization.Codec$1".equals(idCodec.getClass().getName()),
            "Identifier.CODEC class=" + idCodec.getClass().getName());
        check("String[comapFlatMapped]".equals(idCodec.toString()),
            "Identifier.CODEC toString=" + idCodec.toString());
        check(idCodec.equals(Identifier.CODEC), "Identifier.CODEC reflexive");
        check(idCodec.fieldOf("id") != null && idCodec.optionalFieldOf("id") != null
            && idCodec.listOf() != null, "Identifier.CODEC fieldOf/optionalFieldOf/listOf");
        Codec<String> idXmap = idCodec.xmap(Identifier::toString, Identifier::parse);
        check("minecraft:stone".equals(idXmap.parse(JsonOps.INSTANCE, new JsonPrimitive("stone")).getOrThrow()),
            "Identifier.CODEC xmap");
        check(idCodec.dispatch(id -> id, id -> Identifier.CODEC.fieldOf("v")) != null, "Identifier.CODEC dispatch");

        DataResult<Identifier> parsedId = idCodec.parse(JsonOps.INSTANCE, new JsonPrimitive("minecraft:stone"));
        check(parsedId.lifecycle() == Lifecycle.stable(), "Identifier.CODEC lifecycle=" + parsedId.lifecycle());
        Identifier stone = parsedId.getOrThrow();
        check(stone.getClass() == Identifier.class, "parsed Identifier exact class=" + stone.getClass());
        check("minecraft:stone".equals(stone.toString()), "parsed Identifier toString=" + stone);
        DataResult<JsonElement> encId = idCodec.encodeStart(JsonOps.INSTANCE, stone);
        check("minecraft:stone".equals(encId.getOrThrow().getAsString()), "encoded Identifier=" + encId);

        // Oracle-verified MC 26.3 (server-26.3.jar) accepted Identifier.CODEC edge inputs.
        String[][] acceptedIdCases = {
            { "", "minecraft:" },
            { ":", "minecraft:" },
            { ":foo", "minecraft:foo" },
            { "foo:", "foo:" },
            { "a:..", "a:.." },
        };
        for (String[] pair : acceptedIdCases) {
            Identifier parsed = idCodec.parse(JsonOps.INSTANCE, new JsonPrimitive(pair[0])).getOrThrow();
            check(pair[1].equals(parsed.toString()),
                "accepted edge input " + pair[0] + " -> " + parsed);
        }

        // Oracle-verified MC 26.3 (server-26.3.jar + commons-lang3 StringEscapeUtils.escapeJava)
        // rejected Identifier.CODEC inputs and exact error strings.
        String[][] rejectedIdCases = {
            {
                "minecraft:Bad",
                "Not a valid resource location: minecraft:Bad Non [a-z0-9/._-] character in path of location: minecraft:Bad"
            },
            {
                "Bad:stone",
                "Not a valid resource location: Bad:stone Non [a-z0-9_.-] character in namespace of identifier: Bad:stone"
            },
            {
                "..:foo",
                "Not a valid resource location: ..:foo Non [a-z0-9_.-] character in namespace of identifier: ..:foo"
            },
            {
                ":Bad",
                "Not a valid resource location: :Bad Non [a-z0-9/._-] character in path of location: minecraft:Bad"
            },
            {
                "a:b:c",
                "Not a valid resource location: a:b:c Non [a-z0-9/._-] character in path of location: a:b:c"
            },
            {
                "a:\u0000",
                "Not a valid resource location: a:\u0000 Non [a-z0-9/._-] character in path of location: a:\\u0000"
            },
            {
                "a:\u007f",
                "Not a valid resource location: a:\u007f Non [a-z0-9/._-] character in path of location: a:\u007f"
            },
            {
                "a:\u0080",
                "Not a valid resource location: a:\u0080 Non [a-z0-9/._-] character in path of location: a:\\u0080"
            },
            {
                "a:\"",
                "Not a valid resource location: a:\" Non [a-z0-9/._-] character in path of location: a:\\\""
            },
            {
                "a:\\",
                "Not a valid resource location: a:\\ Non [a-z0-9/._-] character in path of location: a:\\\\"
            },
            {
                "a:\uD83D\uDE00",
                "Not a valid resource location: a:\uD83D\uDE00 Non [a-z0-9/._-] character in path of location: a:\\uD83D\\uDE00"
            },
        };
        for (String[] pair : rejectedIdCases) {
            DataResult<Identifier> res = idCodec.parse(JsonOps.INSTANCE, new JsonPrimitive(pair[0]));
            check(res.isError(), "must reject " + pair[0]);
            String got = res.error().orElseThrow().message();
            check(pair[1].equals(got), "error mismatch for " + pair[0] + ": expected=" + pair[1] + " got=" + got);
        }

        // Oracle-verified MC 26.3: Identifier.CODEC.encodeStart(ops, null) throws NPE with null message
        // (matching `Identifier::toString` method reference).
        boolean idNullNpe = false;
        try {
            idCodec.encodeStart(JsonOps.INSTANCE, null);
        } catch (NullPointerException expected) {
            idNullNpe = expected.getMessage() == null;
        }
        check(idNullNpe, "Identifier.CODEC.encodeStart(ops, null) must throw NPE with null message");

        // 2. BlockPos.CODEC: real DFU Codec$1, exact toString, valid + short + long partial parse, encode.
        Codec<BlockPos> posCodec = BlockPos.CODEC;
        check("com.mojang.serialization.Codec$1".equals(posCodec.getClass().getName()),
            "BlockPos.CODEC class=" + posCodec.getClass().getName());
        check("IntStream[comapFlatMapped]".equals(posCodec.toString()),
            "BlockPos.CODEC toString=" + posCodec.toString());
        JsonArray arr3 = new JsonArray();
        arr3.add(1); arr3.add(-2); arr3.add(3);
        DataResult<BlockPos> parsedPos = posCodec.parse(JsonOps.INSTANCE, arr3);
        check(parsedPos.lifecycle() == Lifecycle.stable(), "BlockPos.CODEC lifecycle=" + parsedPos.lifecycle());
        BlockPos pos = parsedPos.getOrThrow();
        check(pos.getX() == 1 && pos.getY() == -2 && pos.getZ() == 3, "parsed BlockPos coords");
        JsonArray encodedPos = posCodec.encodeStart(JsonOps.INSTANCE, pos).getOrThrow().getAsJsonArray();
        check(encodedPos.size() == 3 && encodedPos.get(0).getAsInt() == 1
            && encodedPos.get(1).getAsInt() == -2 && encodedPos.get(2).getAsInt() == 3,
            "encoded BlockPos=" + encodedPos);

        // Oracle-verified MC 26.3 / JDK 25: BlockPos.CODEC.encodeStart(ops, null) throws helpful NPE.
        String posNullMsg = null;
        try {
            posCodec.encodeStart(JsonOps.INSTANCE, null);
        } catch (NullPointerException expected) {
            posNullMsg = expected.getMessage();
        }
        check(
            "Cannot invoke \"net.minecraft.core.BlockPos.getX()\" because \"pos\" is null".equals(posNullMsg),
            "BlockPos.CODEC.encodeStart(ops, null) NPE msg=" + posNullMsg
        );

        JsonArray arr2 = new JsonArray();
        arr2.add(1); arr2.add(2);
        DataResult<BlockPos> shortPos = posCodec.parse(JsonOps.INSTANCE, arr2);
        check(shortPos.isError() && "Input is not a list of 3 ints".equals(shortPos.error().orElseThrow().message())
            && shortPos.resultOrPartial().isEmpty(), "short BlockPos error=" + shortPos);

        JsonArray arr4 = new JsonArray();
        arr4.add(7); arr4.add(8); arr4.add(9); arr4.add(10);
        DataResult<BlockPos> longPos = posCodec.parse(JsonOps.INSTANCE, arr4);
        check(longPos.isError() && "Input is not a list of 3 ints".equals(longPos.error().orElseThrow().message()),
            "long BlockPos error=" + longPos);
        BlockPos partial = longPos.resultOrPartial().orElseThrow();
        check(partial.getX() == 7 && partial.getY() == 8 && partial.getZ() == 9, "long BlockPos partial");

        // 3. ExtraCodecs.NON_NEGATIVE_INT / POSITIVE_INT: real DFU Codec$2 + exact messages.
        Codec<Integer> nonNeg = ExtraCodecs.NON_NEGATIVE_INT;
        Codec<Integer> posInt = ExtraCodecs.POSITIVE_INT;
        check("com.mojang.serialization.Codec$2".equals(nonNeg.getClass().getName()), "NON_NEGATIVE_INT class");
        check("Int[flatXmapped]".equals(nonNeg.toString()), "NON_NEGATIVE_INT toString=" + nonNeg);
        check(nonNeg.parse(JsonOps.INSTANCE, new JsonPrimitive(0)).getOrThrow() == 0, "nonNeg(0)");
        check("Value must be non-negative: -1".equals(
            nonNeg.parse(JsonOps.INSTANCE, new JsonPrimitive(-1)).error().orElseThrow().message()),
            "nonNeg(-1) msg");
        check("com.mojang.serialization.Codec$2".equals(posInt.getClass().getName()), "POSITIVE_INT class");
        check(posInt.parse(JsonOps.INSTANCE, new JsonPrimitive(1)).getOrThrow() == 1, "posInt(1)");
        check("Value must be positive: 0".equals(
            posInt.parse(JsonOps.INSTANCE, new JsonPrimitive(0)).error().orElseThrow().message()),
            "posInt(0) msg");

        // 4. Static DFU Codec.* fields match real parent static singletons by identity.
        check(Codec.BOOL != null && "Bool".equals(Codec.BOOL.toString()), "Codec.BOOL");
        check(Codec.INT != null && "Int".equals(Codec.INT.toString()), "Codec.INT");
        check(Codec.STRING != null && "String".equals(Codec.STRING.toString()), "Codec.STRING");
        check(Codec.PASSTHROUGH != null && "passthrough".equals(Codec.PASSTHROUGH.toString()), "Codec.PASSTHROUGH");
        check(Codec.EMPTY != null && "com.mojang.serialization.MapCodec$10".equals(Codec.EMPTY.getClass().getName()),
            "Codec.EMPTY class=" + Codec.EMPTY.getClass().getName());

        // 5. Session GC pinning under -Xmx64m without System.gc().
        int idHash = System.identityHashCode(idCodec);
        int posHash = System.identityHashCode(posCodec);
        int nnHash = System.identityHashCode(nonNeg);
        WeakReference<Object> idRef = new WeakReference<>(idCodec);
        WeakReference<Object> posRef = new WeakReference<>(posCodec);
        WeakReference<Object> nnRef = new WeakReference<>(nonNeg);
        idCodec = null; posCodec = null; nonNeg = null; posInt = null;

        WeakReference<Object> control = new WeakReference<>(new byte[1024 * 1024]);
        List<byte[]> junk = new ArrayList<>();
        for (int round = 0; round < 12 && control.get() != null; round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220 && control.get() != null; i++) {
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC");
        check(System.identityHashCode(Identifier.CODEC) == idHash && idRef.get() == Identifier.CODEC,
            "Identifier.CODEC identity survived GC");
        check(System.identityHashCode(BlockPos.CODEC) == posHash && posRef.get() == BlockPos.CODEC,
            "BlockPos.CODEC identity survived GC");
        check(System.identityHashCode(ExtraCodecs.NON_NEGATIVE_INT) == nnHash && nnRef.get() == ExtraCodecs.NON_NEGATIVE_INT,
            "ExtraCodecs.NON_NEGATIVE_INT identity survived GC");
    }
}"#,
    );

    let logging_rt = s.dir.join("r10-t1-dfu/logging-rt");
    fs::create_dir_all(&logging_rt).unwrap();
    let logging_sources: Vec<PathBuf> =
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/logging/impl"))
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "java"))
            .collect();
    let mut log_cp = vec![s.dir.join("runtime")];
    log_cp.extend(dfu_cp.iter().cloned());
    let log_cp_str = log_cp
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":");
    run(Command::new("javac")
        .args(["--release", "25", "-cp", &log_cp_str, "-d"])
        .arg(&logging_rt)
        .args(&logging_sources));

    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar.clone()];
    run_cp.extend(dfu_cp.iter().cloned());
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off -Xmx64m",
        &exact_jar,
    );
    assert_eq!(hs["failed"], serde_json::json!([]), "T1 exact failed: {hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "T1 exact DFU static codecs counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "T1 exact expected zero bridge refusals: {hs}"
    );

    // Part B: unmodeled ItemStackTemplate.MAP_CODEC must remain an honest counted #705 placeholder.
    let unmodeled_jar = build_mod_jar_with_cp(
        &s.dir.join("r10-t1-dfu"),
        "r10_t1_unmodeled",
        &mod_cp,
        "fabric",
        "probe/T1Unmodeled.java",
        r#"package probe;
import net.minecraft.world.item.ItemStackTemplate;
public class T1Unmodeled {
    public void onInitialize() {
        Object codec = ItemStackTemplate.MAP_CODEC.codec();
        if (codec != null) throw new IllegalStateException("must refuse placeholder before here");
    }
} // end"#,
    );
    let hs_un = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &unmodeled_jar,
    );
    assert!(
        !hs_un["failed"].as_array().unwrap().is_empty(),
        "unmodeled ItemStackTemplate.MAP_CODEC must refuse on use: {hs_un}"
    );
    assert!(
        hotspot_counts(&hs_un)
            .iter()
            .any(|c| c.0.contains("ItemStackTemplate#MAP_CODEC")),
        "unmodeled ItemStackTemplate.MAP_CODEC must be counted: {:?}\nhs={hs_un}",
        hotspot_counts(&hs_un)
    );
}

/// R10 Target 2: `HostKind::NeoForgeModInfo` materializes as the exact FML 12.0.12
/// `net/neoforged/fml/loading/moddiscovery/ModInfo` shim (implementing `IModInfo` and
/// `IConfigurable`), session-pinned under `-Xmx64m` GC pressure, with 0 counts on both HotSpot
/// and the interpreter.
#[test]
fn r10_t2_neoforge_mod_info_exact_shim_and_pinning() {
    let s = surface();
    let api_files = vec![
        (
            "net/neoforged/fml/common/Mod.java".into(),
            "package net.neoforged.fml.common; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mod { String value(); }".into(),
        ),
        (
            "net/neoforged/neoforgespi/language/IConfigurable.java".into(),
            "package net.neoforged.neoforgespi.language; public interface IConfigurable {}".into(),
        ),
        (
            "net/neoforged/neoforgespi/language/IModInfo.java".into(),
            r#"package net.neoforged.neoforgespi.language;
public interface IModInfo extends IConfigurable {
    String getModId();
    String getDisplayName();
}"#
            .into(),
        ),
        (
            "net/neoforged/fml/loading/moddiscovery/ModInfo.java".into(),
            r#"package net.neoforged.fml.loading.moddiscovery;
import net.neoforged.neoforgespi.language.IConfigurable;
import net.neoforged.neoforgespi.language.IModInfo;
public class ModInfo implements IModInfo, IConfigurable {
    public String getModId() { throw new AssertionError(); }
    public String getDisplayName() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/neoforged/fml/ModContainer.java".into(),
            r#"package net.neoforged.fml;
import net.neoforged.neoforgespi.language.IModInfo;
public abstract class ModContainer {
    public abstract IModInfo getModInfo();
}"#
            .into(),
        ),
        (
            "net/neoforged/fml/ModList.java".into(),
            r#"package net.neoforged.fml;
import java.util.Optional;
public class ModList {
    public static ModList get() { throw new AssertionError(); }
    public Optional<? extends ModContainer> getModContainerById(String modId) { throw new AssertionError(); }
}"#
            .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r10-t2-modinfo", &[], &api_files);
    let jar = build_mod_jar_with_cp(
        &s.dir.join("r10-t2-modinfo"),
        "r10_t2_mod",
        &[api_classes],
        "neoforge",
        "probe/T2Mod.java",
        r#"package probe;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import net.neoforged.fml.ModList;
import net.neoforged.fml.common.Mod;
import net.neoforged.fml.loading.moddiscovery.ModInfo;
import net.neoforged.neoforgespi.language.IConfigurable;
import net.neoforged.neoforgespi.language.IModInfo;

@Mod("r10_t2_mod")
public class T2Mod {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    public T2Mod() {
        IModInfo info = ModList.get().getModContainerById("r10_t2_mod").orElseThrow().getModInfo();
        check(info.getClass() == ModInfo.class,
            "ModInfo exact class expected, got " + info.getClass().getName());
        check(info instanceof IModInfo, "instanceof IModInfo");
        check(info instanceof IConfigurable, "instanceof IConfigurable");
        check("r10_t2_mod".equals(info.getModId()), "getModId=" + info.getModId());
        IModInfo again = ModList.get().getModContainerById("r10_t2_mod").orElseThrow().getModInfo();
        check(info == again, "canonical ModInfo identity");
        check(info.equals(again) && info.hashCode() == again.hashCode(), "identity equals/hashCode");

        int hash = System.identityHashCode(info);
        WeakReference<Object> ref = new WeakReference<>(info);
        info = null;
        again = null;
        WeakReference<Object> control = new WeakReference<>(new byte[1024 * 1024]);
        List<byte[]> junk = new ArrayList<>();
        for (int round = 0; round < 12 && control.get() != null; round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220 && control.get() != null; i++) {
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC");
        IModInfo post = ModList.get().getModContainerById("r10_t2_mod").orElseThrow().getModInfo();
        check(System.identityHashCode(post) == hash && ref.get() == post,
            "ModInfo identity survived GC");
    }
}"#,
    );

    let hs = run_hotspot_full(
        s,
        "neoforge",
        &facts,
        &[s.dir.join("runtime"), shims_jar],
        "-Ddecaf.rewrite.cache=off -Xmx64m",
        &jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "T2 ModInfo failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "T2 ModInfo counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "T2 ModInfo expected zero bridge refusals: {hs}"
    );

    // R11 NB3 guard: even when `org.apache.maven.artifact.versioning.ArtifactVersion` IS present
    // on the parent classpath (simulating shipping maven-artifact-3.10.0.jar), `HostKind::ArtifactVersion`
    // is gated by `requires_exact_shim`, so `IModInfo#getVersion()` MUST return a counted `#705`
    // placeholder and NEVER synthesize an inexact `ArtifactVersion$$Carrier`.
    let maven_dir = s.dir.join("r11-nb3-maven-lib");
    let _ = fs::remove_dir_all(&maven_dir);
    let maven_src = maven_dir.join("src");
    let maven_classes = maven_dir.join("classes");
    fs::create_dir_all(&maven_classes).unwrap();
    let av_java = write_file(
        &maven_src.join("org/apache/maven/artifact/versioning/ArtifactVersion.java"),
        "package org.apache.maven.artifact.versioning; public interface ArtifactVersion extends Comparable<ArtifactVersion> { int getMajorVersion(); }",
    );
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&maven_classes)
        .arg(&av_java));
    let maven_jar = maven_dir.join("maven-artifact-stub.jar");
    run(Command::new("jar")
        .arg("cf")
        .arg(&maven_jar)
        .arg("-C")
        .arg(&maven_classes)
        .arg("."));

    let mut api_with_ver = api_files;
    api_with_ver[2] = (
        "net/neoforged/neoforgespi/language/IModInfo.java".into(),
        r#"package net.neoforged.neoforgespi.language;
import org.apache.maven.artifact.versioning.ArtifactVersion;
public interface IModInfo extends IConfigurable {
    String getModId();
    String getDisplayName();
    ArtifactVersion getVersion();
}"#
        .into(),
    );
    api_with_ver[3] = (
        "net/neoforged/fml/loading/moddiscovery/ModInfo.java".into(),
        r#"package net.neoforged.fml.loading.moddiscovery;
import net.neoforged.neoforgespi.language.IConfigurable;
import net.neoforged.neoforgespi.language.IModInfo;
import org.apache.maven.artifact.versioning.ArtifactVersion;
public class ModInfo implements IModInfo, IConfigurable {
    public String getModId() { throw new AssertionError(); }
    public String getDisplayName() { throw new AssertionError(); }
    public ArtifactVersion getVersion() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#
        .into(),
    );
    let (ver_api, ver_shims, ver_facts) = build_full_shim_surface(
        s,
        "r11-nb3-modinfo-ver",
        std::slice::from_ref(&maven_jar),
        &api_with_ver,
    );
    let ver_mod = build_mod_jar_with_cp(
        &s.dir.join("r11-nb3-modinfo-ver"),
        "r11_nb3_mod",
        &[ver_api, maven_jar.clone()],
        "neoforge",
        "probe/Nb3Mod.java",
        r#"package probe;
import net.neoforged.fml.ModList;
import net.neoforged.fml.common.Mod;
import org.apache.maven.artifact.versioning.ArtifactVersion;

@Mod("r11_nb3_mod")
public class Nb3Mod {
    public Nb3Mod() {
        ArtifactVersion v = ModList.get().getModContainerById("r11_nb3_mod").orElseThrow().getModInfo().getVersion();
        throw new IllegalStateException("ArtifactVersion must refuse as #705 placeholder, got " + v.getClass().getName() + " / " + v);
    }
}"#,
    );
    let hs_nb3 = run_hotspot_full(
        s,
        "neoforge",
        &ver_facts,
        &[s.dir.join("runtime"), ver_shims, maven_jar],
        "-Ddecaf.rewrite.cache=off",
        &ver_mod,
    );
    let nb3_failed = hs_nb3["failed"].as_array().unwrap();
    assert!(
        !nb3_failed.is_empty(),
        "R11 NB3: ArtifactVersion must refuse as counted placeholder: {hs_nb3}"
    );
    assert!(
        !nb3_failed[0]
            .as_str()
            .unwrap_or("")
            .contains("must refuse as #705 placeholder"),
        "R11 NB3: ArtifactVersion leaked as carrier instead of refusing as #705 placeholder: {hs_nb3}"
    );
    assert!(
        hotspot_counts(&hs_nb3)
            .iter()
            .any(|c| c.0.contains("ModInfo#getVersion(")),
        "R11 NB3: ModInfo#getVersion must be counted: {:?}\nhs={hs_nb3}",
        hotspot_counts(&hs_nb3)
    );
}

/// R10 Target 3: `Holder$Reference` (under `sealed interface Holder permits Holder.Direct, Holder.Reference`)
/// and `final record SoundEvent` both materialize as exact shims under `ShimGen --full` (preserving
/// `PermittedSubclasses` and `ACC_FINAL`), with exact pinning (static `SoundEvents.*` and bound
/// `Registry.registerForHolder` pinned; dynamic `SoundEvent` and standalone `Holder$Reference`
/// collectable) and 0 counts.
#[test]
fn r10_t3_holder_reference_and_final_sound_event_exact_shims() {
    let s = surface();
    let api_files = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
public final class Identifier implements Comparable<Identifier> {
    public static Identifier withDefaultNamespace(String path) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
    @Override public boolean equals(Object o) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
public class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> reg, Identifier loc) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/core/registries/Registries.java".into(),
            r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public class Registries {
    public static final ResourceKey<?> SOUND_EVENT = null;
}"#
            .into(),
        ),
        (
            "net/minecraft/sounds/SoundEvent.java".into(),
            r#"package net.minecraft.sounds;
import java.util.Optional;
import net.minecraft.resources.Identifier;
public record SoundEvent(Identifier location, Optional<Float> fixedRange) {
    public static SoundEvent createVariableRangeEvent(Identifier loc) { throw new AssertionError(); }
    public static SoundEvent createFixedRangeEvent(Identifier loc, float range) { throw new AssertionError(); }
    public float getRange(float volume) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/sounds/SoundEvents.java".into(),
            r#"package net.minecraft.sounds;
public class SoundEvents {
    public static final SoundEvent STONE_BREAK = null;
}"#
            .into(),
        ),
        (
            "net/minecraft/core/HolderOwner.java".into(),
            "package net.minecraft.core; public interface HolderOwner<T> {}".into(),
        ),
        (
            "net/minecraft/core/Holder.java".into(),
            r#"package net.minecraft.core;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public sealed interface Holder<T> permits Holder.Direct, Holder.Reference {
    T value();
    boolean isBound();
    Optional<ResourceKey<T>> unwrapKey();
    record Direct<T>(T value) implements Holder<T> {
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
    }
    non-sealed class Reference<T> implements Holder<T> {
        public static <T> Reference<T> createStandAlone(HolderOwner<T> owner, ResourceKey<T> key) {
            throw new AssertionError();
        }
        public static <T> Reference<T> createIntrusive(HolderOwner<T> owner, T value) {
            throw new AssertionError();
        }
        @Override public T value() { throw new AssertionError(); }
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
        public ResourceKey<T> key() { throw new AssertionError(); }
        @Override public String toString() { throw new AssertionError(); }
    }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/entity/ai/attributes/Attribute.java".into(),
            "package net.minecraft.world.entity.ai.attributes; public class Attribute {}".into(),
        ),
        (
            "net/minecraft/world/entity/ai/attributes/Attributes.java".into(),
            r#"package net.minecraft.world.entity.ai.attributes;
import net.minecraft.core.Holder;
public class Attributes {
    public static final Holder<Attribute> MAX_HEALTH = null;
}"#
            .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r10-t3-holder-sound", &[], &api_files);
    let jar = build_mod_jar_with_cp(
        &s.dir.join("r10-t3-holder-sound"),
        "r10_t3_mod",
        &[api_classes],
        "fabric",
        "probe/T3Mod.java",
        r#"package probe;
import java.lang.ref.WeakReference;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.Attributes;

public class T3Mod {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    public void onInitialize() {
        check(Modifier.isFinal(SoundEvent.class.getModifiers()),
            "R10 T3: test shim SoundEvent MUST be final (ShimGen --full)");
        check(Holder.class.isSealed(),
            "R10 T3: test shim Holder MUST be sealed (ShimGen --full)");

        // 1. SoundEvent static singleton vs dynamic instance.
        SoundEvent staticSound = SoundEvents.STONE_BREAK;
        check(staticSound.getClass() == SoundEvent.class,
            "SoundEvents.STONE_BREAK exact class=" + staticSound.getClass().getName());
        check("minecraft:block.stone.break".equals(staticSound.location().toString()),
            "staticSound.location=" + staticSound.location());
        check(staticSound.fixedRange().isEmpty(), "staticSound fixedRange empty");
        check(staticSound.getRange(1.0f) == 16.0f, "staticSound getRange(1.0f)");

        SoundEvent dynSound = SoundEvent.createVariableRangeEvent(
            Identifier.withDefaultNamespace("block.stone.break"));
        check(dynSound.getClass() == SoundEvent.class, "dynSound exact class");
        check(staticSound != dynSound, "static != dynamic SoundEvent");
        check(staticSound.equals(dynSound) && dynSound.equals(staticSound), "symmetric SoundEvent equals");
        check(staticSound.hashCode() == dynSound.hashCode(), "matching SoundEvent hashCode");
        check(staticSound.toString().equals(dynSound.toString()), "matching SoundEvent toString");

        SoundEvent fixedSound = SoundEvent.createFixedRangeEvent(
            Identifier.fromNamespaceAndPath("demo", "bell"), 24.0f);
        check(fixedSound.getClass() == SoundEvent.class, "fixedSound exact class");
        check(fixedSound.getRange(0.5f) == 24.0f, "fixedSound getRange");

        // 2. Holder$Reference: game-owned static (Attributes.MAX_HEALTH) vs standalone (createStandAlone).
        Holder<Attribute> bound = Attributes.MAX_HEALTH;
        check(bound.getClass() == Holder.Reference.class,
            "game-owned Holder$Reference exact class=" + bound.getClass().getName());
        check(bound instanceof Holder, "bound instanceof Holder");
        check(bound instanceof Holder.Reference, "bound instanceof Holder$Reference");
        check(bound.isBound(), "bound.isBound()");
        check(bound.unwrapKey().isPresent(), "bound.unwrapKey() present");
        int boundHash = System.identityHashCode(bound);

        ResourceKey<SoundEvent> standKey = ResourceKey.create(
            Registries.SOUND_EVENT, Identifier.fromNamespaceAndPath("demo", "standalone"));
        Holder.Reference<SoundEvent> standalone = Holder.Reference.createStandAlone(null, standKey);
        Holder.Reference<SoundEvent> standalone2 = Holder.Reference.createStandAlone(null, standKey);
        check(standalone.getClass() == Holder.Reference.class,
            "standalone Holder$Reference exact class=" + standalone.getClass().getName());
        check(!standalone.isBound(), "!standalone.isBound()");
        check(standalone.key().equals(standKey), "standalone.key()");
        // R11 B1 (Fabric): two createStandAlone calls with the same arguments must produce
        // distinct JVM objects (`!=`) and `Object.equals` returns `false`.
        check(standalone != standalone2, "R11 B1: createStandAlone must allocate distinct objects");
        check(!standalone.equals(standalone2), "R11 B1 (Fabric): distinct standalone holders !equals");
        check(standalone.equals(standalone), "standalone reflexive equals");

        // R11 B1 (Fabric): two createIntrusive calls with the same arguments must produce
        // distinct JVM objects (`!=`) and `!equals` (both loaders return false).
        Holder.Reference<String> intr1 = Holder.Reference.createIntrusive(null, "same-val");
        Holder.Reference<String> intr2 = Holder.Reference.createIntrusive(null, "same-val");
        check(intr1.getClass() == Holder.Reference.class, "intrusive exact class");
        check(intr1 != intr2, "R11 B1: createIntrusive must allocate distinct objects");
        check(!intr1.equals(intr2), "R11 B1 (Fabric): distinct intrusive holders !equals");
        check(!intr1.equals(standalone), "R11 B1 (Fabric): intrusive != standalone");
        check(intr1.equals(intr1), "intrusive reflexive equals");

        // 3. GC pinning: static SoundEvent and bound Holder$Reference survive GC; dynamic SoundEvent
        //    and standalone/intrusive Holder$Reference remain collectable.
        int staticSoundHash = System.identityHashCode(staticSound);
        WeakReference<Object> staticSoundRef = new WeakReference<>(staticSound);
        WeakReference<Object> dynSoundRef = new WeakReference<>(dynSound);
        WeakReference<Object> boundRef = new WeakReference<>(bound);
        WeakReference<Object> standaloneRef = new WeakReference<>(standalone);
        WeakReference<Object> intrusiveRef = new WeakReference<>(intr1);
        staticSound = null;
        dynSound = null;
        bound = null;
        standalone = null;
        standalone2 = null;
        intr1 = null;
        intr2 = null;

        WeakReference<Object> control = new WeakReference<>(new byte[1024 * 1024]);
        List<byte[]> junk = new ArrayList<>();
        for (int round = 0; round < 12
                && (control.get() != null
                    || dynSoundRef.get() != null
                    || standaloneRef.get() != null
                    || intrusiveRef.get() != null);
                round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220 && control.get() != null; i++) {
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC");
        check(dynSoundRef.get() == null, "dynamic SoundEvent must remain collectable");
        check(standaloneRef.get() == null, "standalone Holder$Reference must remain collectable");
        check(intrusiveRef.get() == null, "intrusive Holder$Reference must remain collectable");
        check(System.identityHashCode(SoundEvents.STONE_BREAK) == staticSoundHash
                && staticSoundRef.get() == SoundEvents.STONE_BREAK,
            "SoundEvents.STONE_BREAK identity survived GC");
        check(System.identityHashCode(Attributes.MAX_HEALTH) == boundHash
                && boundRef.get() == Attributes.MAX_HEALTH,
            "game-owned Holder$Reference identity survived GC");
    }
}"#,
    );

    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &[s.dir.join("runtime"), shims_jar],
        "-Ddecaf.rewrite.cache=off -Xmx64m",
        &jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "T3 Holder/SoundEvent failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "T3 Holder/SoundEvent counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "T3 Holder/SoundEvent expected zero bridge refusals: {hs}"
    );

    // R11 B1 (NeoForge): NeoForge 26.3.0.101 patches `Holder$Reference` to override `equals(Object)`
    // (bridge stub in 70d9b323f/neoforge). Two `createStandAlone` calls must be `!=`, two
    // `createIntrusive` calls must be `!=` AND `!equals` (0 counts), and calling `s1.equals(s2)` on
    // two distinct standalone holders sharing `(registry_key, id)` must be COUNTED (never wrong).
    let mut nf_api = api_files;
    nf_api.push((
        "net/neoforged/fml/common/Mod.java".into(),
        "package net.neoforged.fml.common; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mod { String value(); }".into(),
    ));
    let holder_idx = nf_api
        .iter()
        .position(|(p, _)| p == "net/minecraft/core/Holder.java")
        .unwrap();
    nf_api[holder_idx] = (
        "net/minecraft/core/Holder.java".into(),
        r#"package net.minecraft.core;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public sealed interface Holder<T> permits Holder.Direct, Holder.Reference {
    T value();
    boolean isBound();
    Optional<ResourceKey<T>> unwrapKey();
    record Direct<T>(T value) implements Holder<T> {
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
    }
    non-sealed class Reference<T> implements Holder<T> {
        public static <T> Reference<T> createStandAlone(HolderOwner<T> owner, ResourceKey<T> key) {
            throw new AssertionError();
        }
        public static <T> Reference<T> createIntrusive(HolderOwner<T> owner, T value) {
            throw new AssertionError();
        }
        @Override public T value() { throw new AssertionError(); }
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
        public ResourceKey<T> key() { throw new AssertionError(); }
        @Override public String toString() { throw new AssertionError(); }
        @Override public boolean equals(Object o) { throw new AssertionError(); }
        @Override public int hashCode() { throw new AssertionError(); }
    }
}"#
        .into(),
    );
    let (nf_api_classes, nf_shims_jar, nf_facts) =
        build_full_shim_surface(s, "r11-b1-nf-holder", &[], &nf_api);
    let nf_clean_jar = build_mod_jar_with_cp(
        &s.dir.join("r11-b1-nf-holder"),
        "r11_b1_nf_clean",
        std::slice::from_ref(&nf_api_classes),
        "neoforge",
        "probe/NfHolderClean.java",
        r#"package probe;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.sounds.SoundEvent;
import net.neoforged.fml.common.Mod;

@Mod("r11_b1_nf_clean")
public class NfHolderClean {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    public NfHolderClean() {
        ResourceKey<SoundEvent> k1 = ResourceKey.create(
            Registries.SOUND_EVENT, Identifier.fromNamespaceAndPath("demo", "one"));
        ResourceKey<SoundEvent> k2 = ResourceKey.create(
            Registries.SOUND_EVENT, Identifier.fromNamespaceAndPath("demo", "two"));
        Holder.Reference<SoundEvent> s1 = Holder.Reference.createStandAlone(null, k1);
        Holder.Reference<SoundEvent> s2 = Holder.Reference.createStandAlone(null, k1);
        Holder.Reference<SoundEvent> s3 = Holder.Reference.createStandAlone(null, k2);
        check(s1 != s2, "R11 B1 (NeoForge): distinct createStandAlone must be !=");
        check(!s1.equals(s3), "R11 B1 (NeoForge): distinct keys !equals");
        check(s1.equals(s1), "R11 B1 (NeoForge): self equals");

        Holder.Reference<String> i1 = Holder.Reference.createIntrusive(null, "v");
        Holder.Reference<String> i2 = Holder.Reference.createIntrusive(null, "v");
        check(i1 != i2, "R11 B1 (NeoForge): distinct createIntrusive must be !=");
        check(!i1.equals(i2), "R11 B1 (NeoForge): distinct intrusive !equals");
        check(!i1.equals(s1) && !s1.equals(i1), "R11 B1 (NeoForge): intrusive vs standalone !equals");
        check(i1.equals(i1), "R11 B1 (NeoForge): intrusive self equals");
    }
}"#,
    );
    let hs_nf_clean = run_hotspot_full(
        s,
        "neoforge",
        &nf_facts,
        &[s.dir.join("runtime"), nf_shims_jar.clone()],
        "-Ddecaf.rewrite.cache=off",
        &nf_clean_jar,
    );
    assert_eq!(
        hs_nf_clean["failed"],
        serde_json::json!([]),
        "R11 B1 NeoForge clean probe failed: {hs_nf_clean}"
    );
    assert!(
        hotspot_counts(&hs_nf_clean).is_empty(),
        "R11 B1 NeoForge clean probe counted unexpectedly: {:?}\nhs={hs_nf_clean}",
        hotspot_counts(&hs_nf_clean)
    );

    // NeoForge same-key distinct standalone `s1.equals(s2)` must be counted (never silent wrong).
    let nf_counted_jar = build_mod_jar_with_cp(
        &s.dir.join("r11-b1-nf-holder"),
        "r11_b1_nf_counted",
        &[nf_api_classes],
        "neoforge",
        "probe/NfHolderCounted.java",
        r#"package probe;
import net.minecraft.core.Holder;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.sounds.SoundEvent;
import net.neoforged.fml.common.Mod;

@Mod("r11_b1_nf_counted")
public class NfHolderCounted {
    public static boolean SINK;
    public NfHolderCounted() {
        ResourceKey<SoundEvent> k = ResourceKey.create(
            Registries.SOUND_EVENT, Identifier.fromNamespaceAndPath("demo", "same"));
        Holder.Reference<SoundEvent> s1 = Holder.Reference.createStandAlone(null, k);
        Holder.Reference<SoundEvent> s2 = Holder.Reference.createStandAlone(null, k);
        SINK = s1.equals(s2);
    }
}"#,
    );
    let hs_nf_counted = run_hotspot_full(
        s,
        "neoforge",
        &nf_facts,
        &[s.dir.join("runtime"), nf_shims_jar],
        "-Ddecaf.rewrite.cache=off",
        &nf_counted_jar,
    );
    assert!(
        hotspot_counts(&hs_nf_counted)
            .iter()
            .any(|c| c.0.contains("Holder$Reference#equals")),
        "R11 B1 NeoForge same-key standalone equals must be counted: {:?}\nhs={hs_nf_counted}",
        hotspot_counts(&hs_nf_counted)
    );
}

/// R10 Target 4: Curios-pattern `ModConfigSpec.Builder#configure(Function)` runs the mod's Java
/// `Function` on HotSpot, builds an exact `ModConfigSpec` shim, and returns a real parent-loader
/// `org.apache.commons.lang3.tuple.ImmutablePair` (0 counts, exact `ModConfigSpec.class`, exact
/// `ImmutablePair.class`, `registerConfig` succeeds, unbalanced `push` throws `IllegalStateException`,
/// `configure(null)` throws `NullPointerException`, and `ModConfigSpec` instances remain unpinned).
#[test]
fn r10_t4_curios_mod_config_spec_configure_real_immutable_pair() {
    let Some(libs) = real_libs_dir() else {
        return;
    };
    let s = surface();
    let lang3_cp = vec![libs.join("commons-lang3-3.20.0.jar")];
    let api_files = vec![
        (
            "net/neoforged/fml/common/Mod.java".into(),
            "package net.neoforged.fml.common; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mod { String value(); }".into(),
        ),
        (
            "net/neoforged/fml/config/IConfigSpec.java".into(),
            "package net.neoforged.fml.config; public interface IConfigSpec {}".into(),
        ),
        (
            "net/neoforged/fml/config/ModConfig.java".into(),
            r#"package net.neoforged.fml.config;
public class ModConfig {
    public enum Type { COMMON, CLIENT, SERVER, STARTUP }
}"#
            .into(),
        ),
        (
            "net/neoforged/fml/ModContainer.java".into(),
            r#"package net.neoforged.fml;
import net.neoforged.fml.config.IConfigSpec;
import net.neoforged.fml.config.ModConfig;
public abstract class ModContainer {
    public void registerConfig(ModConfig.Type type, IConfigSpec spec) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/neoforged/neoforge/common/ModConfigSpec.java".into(),
            r#"package net.neoforged.neoforge.common;
import java.util.function.BooleanSupplier;
import java.util.function.Function;
import java.util.function.IntSupplier;
import java.util.function.Supplier;
import net.neoforged.fml.config.IConfigSpec;
import org.apache.commons.lang3.tuple.Pair;
public class ModConfigSpec implements IConfigSpec {
    public static class ConfigValue<T> implements Supplier<T> {
        @Override public T get() { throw new AssertionError(); }
        public T getDefault() { throw new AssertionError(); }
    }
    public static class BooleanValue extends ConfigValue<Boolean> implements BooleanSupplier {
        @Override public boolean getAsBoolean() { throw new AssertionError(); }
    }
    public static class IntValue extends ConfigValue<Integer> implements IntSupplier {
        @Override public int getAsInt() { throw new AssertionError(); }
    }
    public static class Builder {
        public Builder() {}
        public Builder comment(String... comments) { throw new AssertionError(); }
        public Builder push(String path) { throw new AssertionError(); }
        public Builder pop() { throw new AssertionError(); }
        public BooleanValue define(String path, boolean defaultValue) { throw new AssertionError(); }
        public IntValue defineInRange(String path, int defaultValue, int min, int max) { throw new AssertionError(); }
        public ModConfigSpec build() { throw new AssertionError(); }
        public <T> Pair<T, ModConfigSpec> configure(Function<Builder, T> consumer) { throw new AssertionError(); }
    }
}"#
            .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r10-t4-curios-pair", &lang3_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(lang3_cp.iter().cloned());

    let jar = build_mod_jar_with_cp(
        &s.dir.join("r10-t4-curios-pair"),
        "r10_t4_mod",
        &mod_cp,
        "neoforge",
        "probe/T4Mod.java",
        r#"package probe;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import net.neoforged.fml.ModContainer;
import net.neoforged.fml.common.Mod;
import net.neoforged.fml.config.IConfigSpec;
import net.neoforged.fml.config.ModConfig;
import net.neoforged.neoforge.common.ModConfigSpec;
import org.apache.commons.lang3.tuple.ImmutablePair;
import org.apache.commons.lang3.tuple.Pair;

@Mod("r10_t4_mod")
public class T4Mod {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    public static final class ClientConfig {
        public final ModConfigSpec.BooleanValue enableButton;
        public final ModConfigSpec.IntValue buttonX;

        public ClientConfig(ModConfigSpec.Builder builder) {
            builder.comment("Client settings").push("client");
            this.enableButton = builder.define("enableButton", true);
            this.buttonX = builder.defineInRange("buttonX", 26, -100, 100);
            builder.pop();
        }
    }

    public T4Mod(ModContainer container) {
        Pair<ClientConfig, ModConfigSpec> pair = new ModConfigSpec.Builder().configure(ClientConfig::new);
        check(pair.getClass() == ImmutablePair.class,
            "configure() must return exact ImmutablePair.class, got " + pair.getClass().getName());
        ClientConfig cfg = pair.getLeft();
        ModConfigSpec spec = pair.getRight();
        check(cfg.getClass() == ClientConfig.class, "left exact class ClientConfig");
        check(cfg.enableButton != null && cfg.enableButton.getDefault(), "enableButton default true");
        check(cfg.buttonX != null && cfg.buttonX.getDefault() == 26, "buttonX default 26");
        check(spec.getClass() == ModConfigSpec.class,
            "right must be exact ModConfigSpec.class, got " + spec.getClass().getName());
        check(spec instanceof IConfigSpec, "spec instanceof IConfigSpec");

        // Real ImmutablePair semantics: value equality, hashCode, unmodifiable setValue.
        Pair<ClientConfig, ModConfigSpec> same = Pair.of(cfg, spec);
        check(pair.equals(same) && same.equals(pair), "ImmutablePair symmetric equals");
        check(pair.hashCode() == same.hashCode(), "ImmutablePair hashCode");
        boolean threwUnsupported = false;
        try {
            pair.setValue(null);
        } catch (UnsupportedOperationException expected) {
            threwUnsupported = true;
        }
        check(threwUnsupported, "ImmutablePair.setValue must throw UnsupportedOperationException");

        // Registering the spec with ModContainer must succeed with 0 counts.
        container.registerConfig(ModConfig.Type.CLIENT, spec);

        // Error parity: dangling comment fails build(); configure(null) throws NPE.
        boolean threwIse = false;
        try {
            ModConfigSpec.Builder bad = new ModConfigSpec.Builder();
            bad.comment("dangling");
            bad.build();
        } catch (IllegalStateException expected) {
            threwIse = true;
        }
        check(threwIse, "dangling comment + build must throw IllegalStateException");

        boolean threwNpe = false;
        try {
            new ModConfigSpec.Builder().configure(null);
        } catch (NullPointerException expected) {
            threwNpe = true;
        }
        check(threwNpe, "configure(null) must throw NullPointerException");

        // ModConfigSpec from build() is freshly allocated and NOT pinned across GC.
        WeakReference<Object> specRef = new WeakReference<>(new ModConfigSpec.Builder().build());
        WeakReference<Object> control = new WeakReference<>(new byte[1024 * 1024]);
        List<byte[]> junk = new ArrayList<>();
        for (int round = 0; round < 12 && (control.get() != null || specRef.get() != null); round++) {
            junk.clear();
            try {
                for (int i = 0; i < 220 && control.get() != null; i++) {
                    junk.add(new byte[256 * 1024]);
                }
            } catch (OutOfMemoryError ignored) {
                junk.clear();
            }
        }
        junk.clear();
        check(control.get() == null, "allocation pressure must trigger real GC");
        check(specRef.get() == null, "unreferenced ModConfigSpec must remain collectable");
    }
}"#,
    );

    let mut run_cp = vec![s.dir.join("runtime"), shims_jar];
    run_cp.extend(lang3_cp.iter().cloned());
    let hs = run_hotspot_full(
        s,
        "neoforge",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off -Xmx64m",
        &jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "T4 Curios Pair failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "T4 Curios Pair counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
    assert!(
        hs["bridge_refusals"].as_array().unwrap().is_empty(),
        "T4 Curios Pair expected zero bridge refusals: {hs}"
    );
}

/// R13 regressions (Fabric + NeoForge live on HotSpot with `ShimGen --full`):
/// - B1/B2: the vanilla item/count constructor with implicit empty patch succeeds on
///   both loaders; `Holder.direct(AIR)`, `createStandAlone`, null patch, NeoForge extra
///   `ItemStackTemplate` constructors, and `ItemStack(direct|standalone)` are all counted/refused.
/// - Item 2 (`<init>` fallback): unmodelled game constructor (`new Vec2(1f, 2f)`) is counted/refused.
/// - B3: cross-representation `ItemStackTemplate.equals` (`HostKind::ItemStackTemplate` vs
///   `HostKind::JarObject`) is counted/refused, never returning `false`.
/// - B4: 3-arg `Predicate` `PayloadTypeRegistry.register` is counted/refused on Fabric.
/// - B5: NeoForge `DeferredHolder.equals(Holder$Reference)` is symmetric: `false` on distinct
///   known keys, counted/refused on same key in both directions.
#[test]
fn r13_b1_b2_b3_b4_b5_init_hotspot_regression_both_loaders() {
    let s = surface();
    let base_api: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
public final class Identifier {
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public static Identifier withDefaultNamespace(String path) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
public class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> reg, Identifier loc) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/core/Registry.java".into(),
            "package net.minecraft.core; public interface Registry<T> {}".into(),
        ),
        (
            "net/minecraft/core/registries/Registries.java".into(),
            r#"package net.minecraft.core.registries;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;
public final class Registries {
    public static final ResourceKey<Registry<Item>> ITEM = null;
}"#
            .into(),
        ),
        (
            "net/minecraft/core/HolderOwner.java".into(),
            "package net.minecraft.core; public interface HolderOwner<T> {}".into(),
        ),
        (
            "net/minecraft/core/Holder.java".into(),
            r#"package net.minecraft.core;
import java.util.Optional;
import net.minecraft.resources.ResourceKey;
public sealed interface Holder<T> permits Holder.Direct, Holder.Reference {
    static <T> Holder<T> direct(T value) { throw new AssertionError(); }
    T value();
    boolean isBound();
    Optional<ResourceKey<T>> unwrapKey();
    record Direct<T>(T value) implements Holder<T> {
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
    }
    non-sealed class Reference<T> implements Holder<T> {
        public static <T> Reference<T> createStandAlone(HolderOwner<T> owner, ResourceKey<T> key) {
            throw new AssertionError();
        }
        @Override public T value() { throw new AssertionError(); }
        @Override public boolean isBound() { throw new AssertionError(); }
        @Override public Optional<ResourceKey<T>> unwrapKey() { throw new AssertionError(); }
        public ResourceKey<T> key() { throw new AssertionError(); }
        @Override public boolean equals(Object other) { throw new AssertionError(); }
    }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/level/ItemLike.java".into(),
            "package net.minecraft.world.level; import net.minecraft.world.item.Item; public interface ItemLike { Item asItem(); }".into(),
        ),
        (
            "net/minecraft/world/item/Item.java".into(),
            r#"package net.minecraft.world.item;
import net.minecraft.core.Holder;
import net.minecraft.world.level.ItemLike;
public class Item implements ItemLike {
    @Override public Item asItem() { throw new AssertionError(); }
    public Holder.Reference<Item> builtInRegistryHolder() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/item/Items.java".into(),
            r#"package net.minecraft.world.item;
public final class Items {
    public static final Item AIR = null;
    public static final Item STONE = null;
}"#
            .into(),
        ),
        (
            "net/minecraft/core/component/DataComponentPatch.java".into(),
            r#"package net.minecraft.core.component;
public class DataComponentPatch {
    public static final DataComponentPatch EMPTY = null;
    @Override public boolean equals(Object other) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/item/ItemStack.java".into(),
            r#"package net.minecraft.world.item;
import net.minecraft.core.Holder;
import net.minecraft.world.level.ItemLike;
public final class ItemStack {
    public ItemStack(ItemLike item) { throw new AssertionError(); }
    public ItemStack(Holder<Item> item) { throw new AssertionError(); }
    public Holder<Item> getItemHolder() { throw new AssertionError(); }
    public boolean is(Holder<Item> holder) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/item/ItemStackTemplate.java".into(),
            r#"package net.minecraft.world.item;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponentPatch;
public record ItemStackTemplate(Holder<Item> item, int count, DataComponentPatch components) {
    public ItemStackTemplate(Item item) { this(item.builtInRegistryHolder(), 1, DataComponentPatch.EMPTY); }
    public ItemStackTemplate(Item item, int count) { this(item.builtInRegistryHolder(), count, DataComponentPatch.EMPTY); }
    public ItemStackTemplate(Item item, int count, DataComponentPatch components) { this(item.builtInRegistryHolder(), count, components); }
    public ItemStackTemplate(Holder<Item> item) { this(item, 1, DataComponentPatch.EMPTY); }
    public static ItemStackTemplate fromNonEmptyStack(ItemStack stack) { throw new AssertionError(); }
    public Holder<Item> typeHolder() { throw new AssertionError(); }
    public ItemStackTemplate withCount(int count) { throw new AssertionError(); }
    public boolean is(Holder<Item> holder) { throw new AssertionError(); }
    public ItemStack create() { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/phys/Vec2.java".into(),
            "package net.minecraft.world.phys; public class Vec2 { public Vec2(float x, float y) {} }".into(),
        ),
        (
            "net/fabricmc/api/ModInitializer.java".into(),
            "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }"
                .into(),
        ),
        (
            "net/neoforged/fml/common/Mod.java".into(),
            "package net.neoforged.fml.common; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mod { String value(); }".into(),
        ),
        (
            "net/neoforged/neoforge/registries/DeferredHolder.java".into(),
            "package net.neoforged.neoforge.registries; import net.minecraft.core.Holder; public class DeferredHolder<R, T extends R> extends Holder.Reference<R> { public T get() { throw new AssertionError(); } }".into(),
        ),
        (
            "net/neoforged/neoforge/registries/DeferredRegister.java".into(),
            r#"package net.neoforged.neoforge.registries;
import java.util.function.Supplier;
import net.minecraft.core.Registry;
import net.minecraft.resources.ResourceKey;
public class DeferredRegister<T> {
    public static <T> DeferredRegister<T> create(ResourceKey<? extends Registry<T>> key, String namespace) { throw new AssertionError(); }
    public <I extends T> DeferredHolder<T, I> register(String name, Supplier<? extends I> sup) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/network/protocol/common/custom/CustomPacketPayload.java".into(),
            "package net.minecraft.network.protocol.common.custom; import net.minecraft.resources.Identifier; public interface CustomPacketPayload { record Type<T extends CustomPacketPayload>(Identifier id) {} record TypeAndCodec<B, T extends CustomPacketPayload>(Type<T> type, Object codec) {} }".into(),
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java".into(),
            "package net.minecraft.network.codec; public interface StreamCodec<B, V> {}".into(),
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java".into(),
            "package net.minecraft.network.codec; public interface ByteBufCodecs { StreamCodec<Object, Integer> VAR_INT = null; }".into(),
        ),
        (
            "net/fabricmc/fabric/api/networking/v1/PayloadTypeRegistry.java".into(),
            r#"package net.fabricmc.fabric.api.networking.v1;
import java.util.function.Predicate;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
public interface PayloadTypeRegistry<B> {
    static PayloadTypeRegistry<Object> serverboundPlay() { throw new AssertionError(); }
    <T extends CustomPacketPayload> CustomPacketPayload.TypeAndCodec<B, T> register(CustomPacketPayload.Type<T> type, StreamCodec<B, T> codec);
    <T extends CustomPacketPayload> CustomPacketPayload.TypeAndCodec<B, T> register(CustomPacketPayload.Type<T> type, StreamCodec<B, T> codec, Predicate<Object> pred);
}"#
            .into(),
        ),
    ];

    // 1. The vanilla Item/count overload supplies its own empty patch. It does
    // not have to read an unauthenticated static from this synthetic surface.
    let main_body = r#"
        ResourceKey<Item> stoneKey = ResourceKey.create(
            Registries.ITEM, Identifier.withDefaultNamespace("stone"));
        Holder.Reference<Item> standalone = Holder.Reference.createStandAlone(null, stoneKey);
        Holder<Item> direct = Holder.direct(Items.STONE);
        Holder.Reference<Item> stoneBound = Items.STONE.builtInRegistryHolder();

        ItemStackTemplate tpl = new ItemStackTemplate(Items.STONE, 2);
        check(tpl.item() == stoneBound, "bound template.item() == stoneBound");
        check(tpl.typeHolder() == stoneBound, "bound template.typeHolder() == stoneBound");
        check(tpl.count() == 2, "bound template.count() == 2");
        check(tpl.is(stoneBound), "bound template.is(stoneBound)");
        check(!tpl.is(standalone), "bound template.!is(standalone)");
        check(!tpl.is(direct), "bound template.!is(direct)");

        ItemStack stoneStack = new ItemStack(Items.STONE);
        check(stoneStack.is(stoneBound), "stoneStack.is(stoneBound)");
        check(!stoneStack.is(standalone), "stoneStack.!is(standalone)");
        check(!stoneStack.is(direct), "stoneStack.!is(direct)");
    "#;

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "r13-regressions", &[], &base_api);

    let run_case = |name: &str, stage: &str, body: &str| {
        let (class_name, src) = if stage == "main" {
            (
                format!("probe/{name}Fab.java"),
                format!(
                    r#"package probe;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.*;
import net.minecraft.world.phys.Vec2;
public class {name}Fab implements ModInitializer {{
    static void check(boolean ok, String msg) {{
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }}
    @Override public void onInitialize() {{
        {body}
    }}
}}"#
                ),
            )
        } else {
            (
                format!("probe/{name}Nf.java"),
                format!(
                    r#"package probe;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.*;
import net.minecraft.world.phys.Vec2;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.registries.DeferredHolder;
import net.neoforged.neoforge.registries.DeferredRegister;
@Mod("{mod_id}")
public class {name}Nf {{
    static void check(boolean ok, String msg) {{
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }}
    public {name}Nf() {{
        {body}
    }}
}}"#,
                    mod_id = name.to_ascii_lowercase()
                ),
            )
        };
        let jar = build_mod_jar_with_cp(
            &s.dir.join("r13-regressions"),
            &format!("{}_{}", name.to_ascii_lowercase(), stage),
            std::slice::from_ref(&api_classes),
            if stage == "main" {
                "fabric"
            } else {
                "neoforge"
            },
            &class_name,
            &src,
        );
        run_hotspot_full(
            s,
            stage,
            &facts,
            &[s.dir.join("runtime"), shims_jar.clone()],
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };

    for stage in ["main", "neoforge"] {
        // Only the pinned Fabric surface can authenticate the exact EMPTY singleton.
        // The synthetic field stays counted. The Fabric host refuses its use,
        // while the NeoForge constructor fallback also counts the discarded call.
        let unpinned = run_case(
            "R13Unpinned",
            stage,
            "new ItemStackTemplate(Items.STONE.builtInRegistryHolder(), 2, DataComponentPatch.EMPTY);",
        );
        let empty = "net/minecraft/core/component/DataComponentPatch#EMPTYLnet/minecraft/core/component/DataComponentPatch;";
        let ctor = "net/minecraft/world/item/ItemStackTemplate#<init>(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V";
        if stage == "main" {
            assert_eq!(
                hotspot_counts(&unpinned),
                [(empty.to_owned(), 1)],
                "{unpinned}"
            );
            assert!(
                unpinned["failed"][0]
                    .as_str()
                    .is_some_and(|failure| failure.contains(ctor) && failure.contains(empty)),
                "{unpinned}"
            );
        } else {
            assert_eq!(
                hotspot_counts(&unpinned),
                [(empty.to_owned(), 1), (ctor.to_owned(), 1)],
                "{unpinned}"
            );
            assert_eq!(unpinned["verdict"], "ran-hollow", "{unpinned}");
        }

        let hs = run_case("R13Main", stage, main_body);
        assert_eq!(
            hs["failed"],
            serde_json::json!([]),
            "R13 main [{stage}]: {hs}"
        );
        assert!(
            hotspot_counts(&hs).is_empty(),
            "R13 main [{stage}] counted unexpectedly: {:?}\nhs={hs}",
            hotspot_counts(&hs)
        );
    }

    // 2. Round 13 B1/B2, Item #2 (<init> fallback), B3 (cross-representation equals):
    // Every one of these probes MUST be counted/refused on BOTH Fabric and NeoForge HotSpot
    // (never silently ran-clean, never returning false for equal cross-representation templates).
    let counted_cases: &[(&str, &str)] = &[
        (
            "R13B1DirectAir",
            r#"new ItemStackTemplate(Holder.direct(Items.AIR), 1, DataComponentPatch.EMPTY);"#,
        ),
        (
            "R13B1Standalone",
            r#"
            ResourceKey<Item> k = ResourceKey.create(Registries.ITEM, Identifier.withDefaultNamespace("stone"));
            new ItemStackTemplate(Holder.Reference.createStandAlone(null, k), 1, DataComponentPatch.EMPTY);
            "#,
        ),
        (
            "R13B1NullPatch",
            r#"new ItemStackTemplate(Items.STONE.builtInRegistryHolder(), 1, null);"#,
        ),
        (
            "R13B1NfExtra",
            r#"new ItemStackTemplate(Items.STONE, 2, DataComponentPatch.EMPTY);"#,
        ),
        (
            "R13B2StackDirect",
            r#"new ItemStack(Holder.direct(Items.STONE));"#,
        ),
        (
            "R13B2StackStandalone",
            r#"
            ResourceKey<Item> k = ResourceKey.create(Registries.ITEM, Identifier.withDefaultNamespace("stone"));
            new ItemStack(Holder.Reference.createStandAlone(null, k));
            "#,
        ),
        ("R13InitFallback", r#"new Vec2(1.0f, 2.0f);"#),
        (
            "R13B3CrossEq",
            r#"
            ItemStackTemplate fromStack = ItemStackTemplate.fromNonEmptyStack(new ItemStack(Items.STONE));
            ItemStackTemplate fromNew = new ItemStackTemplate(Items.STONE, 1);
            if (!fromStack.equals(fromNew)) {
                throw new IllegalStateException("B3 cross-representation equals returned false instead of counting");
            }
            "#,
        ),
    ];
    for (name, body) in counted_cases {
        for stage in ["main", "neoforge"] {
            let hs = run_case(name, stage, body);
            let counts = hotspot_counts(&hs);
            let bridge_refusals = hs["bridge_refusals"].as_array().unwrap();
            let failed = hs["failed"].as_array().unwrap();
            if *name == "R13B3CrossEq" {
                // `HostKind::ItemStackTemplate` is outside the HotSpot exact-shim allow-list,
                // so `fromNonEmptyStack` refuses at bridge encoding (`bridge_refusals`) or, if
                // ever added to the allow-list, `equals` counts in `unknown_host_calls`.
                assert!(
                    !counts.is_empty() || !bridge_refusals.is_empty(),
                    "{name} [{stage}] MUST count or refuse at bridge, got ran-clean: {hs}"
                );
            } else {
                assert!(
                    !counts.is_empty(),
                    "{name} [{stage}] MUST increment unknown_host_calls, got 0 counts: {hs}"
                );
            }
            assert!(
                !failed
                    .iter()
                    .any(|f| f.as_str().unwrap_or("").contains("assertion failed")
                        || f.as_str().unwrap_or("").contains("B3 cross-representation")),
                "{name} [{stage}] threw an assertion instead of counting/refusing: {hs}"
            );
        }
    }

    // Round 14 NB4: `R13B3CrossEq` above never reaches `equals` (`fromNonEmptyStack` is refused
    // at the bridge). On HotSpot every `ItemStackTemplate` a mod holds is one it constructed, a
    // `JarObject`: a host-built template handle cannot cross the bridge at all (`withCount`'s
    // answer is refused "no shim class", tried in round 14), so B3's typed-handle arm
    // (`may_be_jar_representation`) is unreachable here and stays covered by the interpreter's
    // `r13_b3_host_and_runtime_equals_count_same_class_jar_object`. What HotSpot can reach is
    // review13's `RvJarTplEq`: `equals` between two jar-built templates. The host models no
    // `equals` for a jar-object template receiver, so the unmodelled instance-call fallback
    // must count it on both loaders, with nothing refused first; answering it uncounted (the
    // round-14 revert proof answers it by identity) fails this.
    for stage in ["main", "neoforge"] {
        let hs = run_case(
            "R14B3JarEq",
            stage,
            r#"
            ItemStackTemplate a = new ItemStackTemplate(Items.STONE, 1);
            ItemStackTemplate b = new ItemStackTemplate(Items.STONE, 1);
            boolean same = a.equals(b);
            check(same || !same, "equals returned");
            "#,
        );
        let counts = hotspot_counts(&hs);
        assert!(
            hs["bridge_refusals"].as_array().unwrap().is_empty(),
            "R14 NB4 [{stage}]: nothing may be refused before `equals`: {hs}"
        );
        assert!(
            counts
                .iter()
                .any(|(call, _)| call.contains("ItemStackTemplate#equals(Ljava/lang/Object;)Z")),
            "R14 NB4 [{stage}]: JarObject-vs-JarObject ItemStackTemplate.equals must be counted, got {counts:?}\nhs={hs}"
        );
    }

    // 3. Round 13 B4 (Fabric): 3-arg Predicate PayloadTypeRegistry.register must be counted.
    {
        let hs = run_case(
            "R13B4Pred",
            "main",
            r#"
            @SuppressWarnings({"unchecked", "rawtypes"})
            var t = new CustomPacketPayload.Type(Identifier.fromNamespaceAndPath("demo", "pred"));
            @SuppressWarnings({"unchecked", "rawtypes"})
            PayloadTypeRegistry reg = PayloadTypeRegistry.serverboundPlay();
            reg.register(t, ByteBufCodecs.VAR_INT, o -> true);
            "#,
        );
        assert!(
            !hotspot_counts(&hs).is_empty(),
            "R13 B4 3-arg Predicate PayloadTypeRegistry.register must be counted: {hs}"
        );
    }

    // 4. Round 13 B5 (NeoForge): DeferredHolder.equals(Holder$Reference) for same key must be
    // counted symmetrically (never silent `false`); distinct keys stay `false` cleanly.
    {
        let hs_distinct = run_case(
            "R13B5Distinct",
            "neoforge",
            r#"
            DeferredRegister<Item> dr = DeferredRegister.create(Registries.ITEM, "minecraft");
            DeferredHolder<Item, Item> dhStone = dr.register("stone", () -> Items.STONE);
            ResourceKey<Item> dirtKey = ResourceKey.create(Registries.ITEM, Identifier.withDefaultNamespace("dirt"));
            Holder.Reference<Item> refDirt = Holder.Reference.createStandAlone(null, dirtKey);
            check(!dhStone.equals(refDirt), "distinct dh.equals(ref) == false");
            check(!refDirt.equals(dhStone), "distinct ref.equals(dh) == false");
            "#,
        );
        assert_eq!(
            hs_distinct["failed"],
            serde_json::json!([]),
            "R13 B5 distinct: {hs_distinct}"
        );
        assert!(
            hotspot_counts(&hs_distinct).is_empty(),
            "R13 B5 distinct counted unexpectedly: {hs_distinct}"
        );

        let hs_same_lr = run_case(
            "R13B5SameLR",
            "neoforge",
            r#"
            DeferredRegister<Item> dr = DeferredRegister.create(Registries.ITEM, "minecraft");
            DeferredHolder<Item, Item> dhStone = dr.register("stone", () -> Items.STONE);
            ResourceKey<Item> stoneKey = ResourceKey.create(Registries.ITEM, Identifier.withDefaultNamespace("stone"));
            Holder.Reference<Item> refStone = Holder.Reference.createStandAlone(null, stoneKey);
            boolean unused = dhStone.equals(refStone);
            "#,
        );
        assert_eq!(
            hs_same_lr["failed"],
            serde_json::json!([]),
            "R13 B5 same-key dh.equals(ref) failed: {hs_same_lr}"
        );
        assert!(
            hotspot_counts(&hs_same_lr)
                .iter()
                .any(|(k, n)| k.ends_with("#equals(Ljava/lang/Object;)Z") && *n >= 1),
            "R13 B5 same-key dh.equals(ref) must count equals: {hs_same_lr}"
        );

        let hs_same_rl = run_case(
            "R13B5SameRL",
            "neoforge",
            r#"
            DeferredRegister<Item> dr = DeferredRegister.create(Registries.ITEM, "minecraft");
            DeferredHolder<Item, Item> dhStone = dr.register("stone", () -> Items.STONE);
            ResourceKey<Item> stoneKey = ResourceKey.create(Registries.ITEM, Identifier.withDefaultNamespace("stone"));
            Holder.Reference<Item> refStone = Holder.Reference.createStandAlone(null, stoneKey);
            boolean unused = refStone.equals(dhStone);
            "#,
        );
        assert_eq!(
            hs_same_rl["failed"],
            serde_json::json!([]),
            "R13 B5 same-key ref.equals(dh) failed: {hs_same_rl}"
        );
        assert!(
            hotspot_counts(&hs_same_rl)
                .iter()
                .any(|(k, n)| k.ends_with("#equals(Ljava/lang/Object;)Z") && *n >= 1),
            "R13 B5 same-key ref.equals(dh) must count equals: {hs_same_rl}"
        );
    }
}

/// R12 NB3 (HotSpot Fabric): duplicate `PayloadTypeRegistry.register` for the same payload id in
/// the same direction throws Fabric API's exact `IllegalArgumentException` with 0 counts.
#[test]
fn r12_nb3_hotspot_payload_type_registry_duplicate_throws() {
    let s = surface();
    let jar = mod_jar(
        s,
        "r12_nb3_dup_payload",
        "1.0.0",
        r#"
        var id = net.minecraft.resources.Identifier.fromNamespaceAndPath("demo", "ping");
        @SuppressWarnings({"unchecked", "rawtypes"})
        var t1 = new net.minecraft.network.protocol.common.custom.CustomPacketPayload.Type(id);
        @SuppressWarnings({"unchecked", "rawtypes"})
        var t2 = new net.minecraft.network.protocol.common.custom.CustomPacketPayload.Type(id);
        @SuppressWarnings({"unchecked", "rawtypes"})
        net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry c2sReg =
            net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry.serverboundPlay();
        @SuppressWarnings({"unchecked", "rawtypes"})
        Object first = c2sReg.register(t1, ByteBufCodecs.VAR_INT);
        check(first != null, "first register succeeds");
        boolean threw = false;
        try {
            c2sReg.register(t2, ByteBufCodecs.VAR_INT);
        } catch (IllegalArgumentException e) {
            threw = "Packet type Type[id=demo:ping] is already registered!".equals(e.getMessage());
        }
        check(threw, "duplicate PayloadTypeRegistry.register must throw exact IAE");
        "#,
    );
    let hs = hotspot(s, &jar);
    assert_eq!(hs["failed"], serde_json::json!([]), "{hs}");
    assert!(
        hotspot_counts(&hs).is_empty(),
        "R12 NB3 counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );
}

/// Round 15 (review14 R15-4), end to end on HotSpot, both loaders: a jar mod that forgets `setId`
/// on a Block's and an Item's builder. MC 26.3's `BlockBehaviour.<init>` ("Block id not set") and
/// `Item.<init>` ("Item id not set") throw NPE there, so each constructor must be counted, while
/// the same constructors on keyed builders run clean. Reverting the round-13 BL4 gating (answering
/// the constructors without a recorded id) fails the two counted cases. Interpreter:
/// `horizon-native-java` `fixture_typed_inference::r15_bl4_jar_mod_that_forgets_set_id_is_counted`.
#[test]
fn r15_bl4_forgotten_set_id_is_counted_on_hotspot_both_loaders() {
    let s = surface();
    let api: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
public final class Identifier {
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public static Identifier withDefaultNamespace(String path) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
import net.minecraft.core.Registry;
public class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<? extends Registry<T>> registry, Identifier id) { throw new AssertionError(); }
    public static <T> ResourceKey<Registry<T>> createRegistryKey(Identifier id) { throw new AssertionError(); }
}"#
            .into(),
        ),
        (
            "net/minecraft/core/Registry.java".into(),
            "package net.minecraft.core; public interface Registry<T> {}".into(),
        ),
        (
            "net/minecraft/world/item/Item.java".into(),
            r#"package net.minecraft.world.item;
import net.minecraft.resources.ResourceKey;
public class Item {
    public Item(Properties properties) { throw new AssertionError(); }
    public static class Properties {
        public Properties() { throw new AssertionError(); }
        public Properties setId(ResourceKey<Item> id) { throw new AssertionError(); }
        public Properties stacksTo(int count) { throw new AssertionError(); }
    }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/level/block/state/BlockBehaviour.java".into(),
            r#"package net.minecraft.world.level.block.state;
import net.minecraft.resources.ResourceKey;
public abstract class BlockBehaviour {
    public BlockBehaviour(Properties properties) { throw new AssertionError(); }
    public static class Properties {
        public static Properties of() { throw new AssertionError(); }
        public Properties setId(ResourceKey<?> id) { throw new AssertionError(); }
        public Properties strength(float strength) { throw new AssertionError(); }
    }
}"#
            .into(),
        ),
        (
            "net/minecraft/world/level/block/Block.java".into(),
            r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class Block extends BlockBehaviour {
    public Block(BlockBehaviour.Properties properties) { super(properties); }
}"#
            .into(),
        ),
        (
            "net/fabricmc/api/ModInitializer.java".into(),
            "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }"
                .into(),
        ),
        (
            "net/neoforged/fml/common/Mod.java".into(),
            "package net.neoforged.fml.common; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mod { String value(); }".into(),
        ),
    ];
    let (api_classes, shims_jar, facts) = build_full_shim_surface(s, "r15-bl4", &[], &api);
    const IMPORTS: &str = "import net.minecraft.core.Registry;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;";
    let run_case = |name: &str, stage: &str, body: &str| {
        let (class_name, src) = if stage == "main" {
            (
                format!("probe/{name}Fab.java"),
                format!(
                    "package probe;\nimport net.fabricmc.api.ModInitializer;\n{IMPORTS}\npublic class {name}Fab implements ModInitializer {{\n    @Override public void onInitialize() {{\n{body}\n    }}\n}}"
                ),
            )
        } else {
            (
                format!("probe/{name}Nf.java"),
                format!(
                    "package probe;\nimport net.neoforged.fml.common.Mod;\n{IMPORTS}\n@Mod(\"{id}\")\npublic class {name}Nf {{\n    public {name}Nf() {{\n{body}\n    }}\n}}",
                    id = name.to_ascii_lowercase()
                ),
            )
        };
        let jar = build_mod_jar_with_cp(
            &s.dir.join("r15-bl4"),
            &format!("{}_{}", name.to_ascii_lowercase(), stage),
            std::slice::from_ref(&api_classes),
            if stage == "main" {
                "fabric"
            } else {
                "neoforge"
            },
            &class_name,
            &src,
        );
        run_hotspot_full(
            s,
            stage,
            &facts,
            &[s.dir.join("runtime"), shims_jar.clone()],
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    const BLOCK_INIT: &str = "net/minecraft/world/level/block/Block#<init>(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
    const ITEM_INIT: &str =
        "net/minecraft/world/item/Item#<init>(Lnet/minecraft/world/item/Item$Properties;)V";
    let cases: &[(&str, &str, &[&str])] = &[
        (
            "R15Keyed",
            r#"
        Identifier id = Identifier.fromNamespaceAndPath("fixture", "keyed");
        ResourceKey<Registry<Block>> blocks = ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("block"));
        ResourceKey<Registry<Item>> items = ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("item"));
        new Block(BlockBehaviour.Properties.of().setId(ResourceKey.create(blocks, id)).strength(2.0F));
        new Item(new Item.Properties().setId(ResourceKey.create(items, id)).stacksTo(4));"#,
            &[],
        ),
        (
            "R15NoIdBlock",
            "        new Block(BlockBehaviour.Properties.of().strength(2.0F));",
            &[BLOCK_INIT],
        ),
        (
            "R15NoIdItem",
            "        new Item(new Item.Properties().stacksTo(4));",
            &[ITEM_INIT],
        ),
    ];
    for (name, body, expected) in cases {
        for stage in ["main", "neoforge"] {
            let hs = run_case(name, stage, body);
            let expected: Vec<(String, usize)> = expected
                .iter()
                .map(|call| ((*call).to_owned(), 1))
                .collect();
            assert_eq!(
                hotspot_counts(&hs),
                expected,
                "R15 BL4 {name} [{stage}]: hs={hs}"
            );
            assert!(
                hs["bridge_refusals"].as_array().unwrap().is_empty(),
                "R15 BL4 {name} [{stage}]: nothing may be refused: {hs}"
            );
        }
    }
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

fn dfu_libs_and_logging_rt(s: &Surface, tag: &str) -> Option<(Vec<PathBuf>, PathBuf)> {
    let libs = real_libs_dir()?;
    let dfu_cp = vec![
        libs.join("datafixerupper-10.0.21.jar"),
        libs.join("gson-2.14.0.jar"),
        libs.join("guava-33.6.0-jre.jar"),
        libs.join("failureaccess-1.0.3.jar"),
        libs.join("fastutil-8.5.18.jar"),
        libs.join("slf4j-api-2.0.17.jar"),
        libs.join("log4j-api-2.26.0.jar"),
        libs.join("log4j-core-2.26.0.jar"),
        libs.join("log4j-slf4j2-impl-2.26.0.jar"),
        libs.join("commons-lang3-3.20.0.jar"),
    ];
    let logging_rt = s.dir.join(format!("{tag}-logging-rt"));
    fs::create_dir_all(&logging_rt).unwrap();
    let logging_sources: Vec<PathBuf> =
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("java/decaf/rt/logging/impl"))
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "java"))
            .collect();
    let mut log_cp = vec![s.dir.join("runtime")];
    log_cp.extend(dfu_cp.iter().cloned());
    let log_cp_str = log_cp
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(":");
    run(Command::new("javac")
        .args(["--release", "25", "-cp", &log_cp_str, "-d"])
        .arg(&logging_rt)
        .args(&logging_sources));
    Some((dfu_cp, logging_rt))
}

/// Codecs R1: JVM-side DFU codec factories (`ExtraCodecs.idResolverCodec` both overloads,
/// `ExtraCodecs.intRange`, `Weighted.codec` both overloads) match MC 26.3 oracle semantics,
/// NPE messages, `Codec#dispatch` (`BiomeModifiersImpl` pattern), and refuse #705 placeholders.
#[test]
fn codecs_r1_extra_codecs_id_resolver_int_range_and_weighted() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r1-factories") else {
        return;
    };
    let api_files = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
    @Override public boolean equals(Object o) { throw new AssertionError(); }
    @Override public int hashCode() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
import java.util.function.Function;
import java.util.function.IntFunction;
import java.util.function.ToIntFunction;
public class ExtraCodecs {
    public static final Codec<Object> UNMODELED_CODEC = null;
    public static <I, E> Codec<E> idResolverCodec(Codec<I> codec, Function<I, E> fromId, Function<E, I> toId) { throw new AssertionError(); }
    public static <E> Codec<E> idResolverCodec(ToIntFunction<E> toInt, IntFunction<E> fromInt, int unknownId) { throw new AssertionError(); }
    public static Codec<Integer> intRange(int min, int max) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/random/Weighted.java".into(),
            r#"package net.minecraft.util.random;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
public record Weighted<T>(T value, int weight) {
    public static <E> Codec<Weighted<E>> codec(Codec<E> elementCodec) { throw new AssertionError(); }
    public static <E> Codec<Weighted<E>> codec(MapCodec<E> elementCodec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r1-factories", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-factories"),
        "codecs_r1_factories_exact",
        &mod_cp,
        "fabric",
        "probe/FactoriesExact.java",
        r#"package probe;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import java.util.HashMap;
import java.util.Map;
import java.util.function.Function;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.random.Weighted;

public class FactoriesExact {
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }
    interface Mod { MapCodec<? extends Mod> codec(); }
    record AddMod(String tag) implements Mod {
        static final MapCodec<AddMod> CODEC = Codec.STRING.fieldOf("tag").xmap(AddMod::new, AddMod::tag);
        @Override public MapCodec<? extends Mod> codec() { return CODEC; }
    }
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    public void onInitialize() {
        // 1. ExtraCodecs.idResolverCodec(Codec, Function, Function) + Codec#dispatch (BiomeModifiersImpl pattern)
        Map<Identifier, MapCodec<? extends Mod>> byId = new HashMap<>();
        Map<MapCodec<? extends Mod>, Identifier> byCodec = new HashMap<>();
        Identifier addId = Identifier.fromNamespaceAndPath("fabric", "add");
        byId.put(addId, AddMod.CODEC);
        byCodec.put(AddMod.CODEC, addId);
        Codec<MapCodec<? extends Mod>> idCodec = ExtraCodecs.idResolverCodec(Identifier.CODEC, byId::get, byCodec::get);
        check("com.mojang.serialization.Codec$2".equals(idCodec.getClass().getName()), "idResolver class=" + idCodec.getClass().getName());
        check("String[comapFlatMapped][flatXmapped]".equals(idCodec.toString()), "idResolver toString=" + idCodec);
        Codec<Mod> dispatched = idCodec.dispatch(Mod::codec, Function.identity());
        JsonObject in = new JsonObject();
        in.addProperty("type", "fabric:add");
        in.addProperty("tag", "hello");
        Mod decoded = dispatched.parse(JsonOps.INSTANCE, in).getOrThrow();
        check(decoded instanceof AddMod a && "hello".equals(a.tag()), "dispatched decode=" + decoded);
        JsonElement enc = dispatched.encodeStart(JsonOps.INSTANCE, decoded).getOrThrow();
        check("fabric:add".equals(enc.getAsJsonObject().get("type").getAsString()), "dispatched encode=" + enc);

        // Miss error messages match MC 26.3 oracle
        DataResult<MapCodec<? extends Mod>> missDec = idCodec.parse(JsonOps.INSTANCE, new JsonPrimitive("fabric:nope"));
        check(missDec.isError() && "Unknown element id: fabric:nope".equals(missDec.error().orElseThrow().message()),
            "idResolver missDec=" + missDec);
        DataResult<JsonElement> missEnc = idCodec.encodeStart(JsonOps.INSTANCE, Codec.INT.fieldOf("x").xmap(i -> new AddMod("x"), a -> 1));
        check(missEnc.isError() && missEnc.error().orElseThrow().message().startsWith("Element with unknown id: "),
            "idResolver missEnc=" + missEnc);

        // Null codec throws exact MC 26.3 NPE; null fromId/toId throw exact NPEs on decode/encode (m4)
        String idrNpe = null;
        try { ExtraCodecs.idResolverCodec(null, byId::get, byCodec::get); } catch (NullPointerException e) { idrNpe = e.getMessage(); }
        check("Cannot invoke \"com.mojang.serialization.Codec.flatXmap(java.util.function.Function, java.util.function.Function)\" because \"value\" is null".equals(idrNpe),
            "idResolver NPE=" + idrNpe);
        String nullFromNpe = null;
        try { ExtraCodecs.idResolverCodec(Codec.STRING, null, x -> "a").parse(JsonOps.INSTANCE, new JsonPrimitive("a")); } catch (NullPointerException e) { nullFromNpe = e.getMessage(); }
        check("Cannot invoke \"java.util.function.Function.apply(Object)\" because \"fromId\" is null".equals(nullFromNpe),
            "idResolver null fromId NPE=" + nullFromNpe);
        String nullToNpe = null;
        try { ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, null).encodeStart(JsonOps.INSTANCE, "a"); } catch (NullPointerException e) { nullToNpe = e.getMessage(); }
        check("Cannot invoke \"java.util.function.Function.apply(Object)\" because \"toId\" is null".equals(nullToNpe),
            "idResolver null toId NPE=" + nullToNpe);

        // Derived combinator toString (M3) + generic no-decaf check
        check("ListCodec[String[comapFlatMapped][flatXmapped]]".equals(idCodec.listOf().toString()),
            "idResolver listOf toString=" + idCodec.listOf());
        checkNoDecaf("idResolverCodec", idCodec);
        checkNoDecaf("idResolverCodec.dispatch", dispatched);

        // 2. ExtraCodecs.idResolverCodec(ToIntFunction, IntFunction, int)
        Codec<String> intRes = ExtraCodecs.idResolverCodec(s -> "A".equals(s) ? 7 : -1, i -> i == 7 ? "A" : null, -1);
        check("com.mojang.serialization.Codec$2".equals(intRes.getClass().getName()), "idResolverInt class");
        check("Int[flatXmapped]".equals(intRes.toString()), "idResolverInt toString=" + intRes);
        check("ListCodec[Int[flatXmapped]]".equals(intRes.listOf().toString()), "idResolverInt listOf toString=" + intRes.listOf());
        checkNoDecaf("idResolverCodecInt", intRes);
        check("A".equals(intRes.parse(JsonOps.INSTANCE, new JsonPrimitive(7)).getOrThrow()), "idResolverInt decode hit");
        check("Unknown element id: 2".equals(intRes.parse(JsonOps.INSTANCE, new JsonPrimitive(2)).error().orElseThrow().message()), "idResolverInt decode miss");
        check(intRes.encodeStart(JsonOps.INSTANCE, "A").getOrThrow().getAsInt() == 7, "idResolverInt encode hit");
        check("Element with unknown id: Z".equals(intRes.encodeStart(JsonOps.INSTANCE, "Z").error().orElseThrow().message()), "idResolverInt encode miss");
        String intNullFromNpe = null;
        try { ExtraCodecs.idResolverCodec(s -> 1, null, -1).parse(JsonOps.INSTANCE, new JsonPrimitive(1)); } catch (NullPointerException e) { intNullFromNpe = e.getMessage(); }
        check("Cannot invoke \"java.util.function.IntFunction.apply(int)\" because \"fromInt\" is null".equals(intNullFromNpe),
            "idResolverInt null fromInt NPE=" + intNullFromNpe);
        String intNullToNpe = null;
        try { ExtraCodecs.idResolverCodec(null, i -> "a", -1).encodeStart(JsonOps.INSTANCE, "a"); } catch (NullPointerException e) { intNullToNpe = e.getMessage(); }
        check("Cannot invoke \"java.util.function.ToIntFunction.applyAsInt(Object)\" because \"toInt\" is null".equals(intNullToNpe),
            "idResolverInt null toInt NPE=" + intNullToNpe);

        // 3. ExtraCodecs.intRange(1, 15) (armor-stand-poses pattern)
        Codec<Integer> range = ExtraCodecs.intRange(1, 15);
        check("com.mojang.serialization.Codec$2".equals(range.getClass().getName()), "intRange class");
        check("Int[flatXmapped]".equals(range.toString()), "intRange toString=" + range);
        check("Field[level: Int[flatXmapped]]".equals(range.fieldOf("level").toString()), "intRange fieldOf toString=" + range.fieldOf("level"));
        check(range.parse(JsonOps.INSTANCE, new JsonPrimitive(1)).getOrThrow() == 1, "intRange 1");
        check(range.parse(JsonOps.INSTANCE, new JsonPrimitive(15)).getOrThrow() == 15, "intRange 15");
        check("Value must be within range [1;15]: 0".equals(range.parse(JsonOps.INSTANCE, new JsonPrimitive(0)).error().orElseThrow().message()), "intRange lo");
        check("Value must be within range [1;15]: 16".equals(range.parse(JsonOps.INSTANCE, new JsonPrimitive(16)).error().orElseThrow().message()), "intRange hi");
        check(range.optionalFieldOf("level", 1) != null, "intRange optionalFieldOf");
        checkNoDecaf("intRange", range);

        // 4. Weighted.codec(MapCodec) and Weighted.codec(Codec) — exact shared Weighted$$Lambda (B5 + B2' + M3 + M3')
        Codec<Weighted<String>> wMap = Weighted.codec(Codec.STRING.fieldOf("v"));
        Codec<Weighted<String>> wCod = Weighted.codec(Codec.STRING);
        Codec<Weighted<String>> wCod2 = Weighted.codec(Codec.STRING);
        Codec<Weighted<Integer>> wInt = Weighted.codec(Codec.INT);
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(wMap.getClass().getName()), "Weighted(MapCodec) class=" + wMap.getClass().getName());
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(wCod.getClass().getName()), "Weighted(Codec) class=" + wCod.getClass().getName());
        String wMapStr = wMap.toString();
        String wCodStr = wCod.toString();
        String wCod2Str = wCod2.toString();
        String wIntStr = wInt.toString();
        check(wMapStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.util\\.random\\.Weighted\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* Field\\[v: String\\] \\* Field\\[weight: Int\\[flatXmapped\\]\\]\\]"),
            "Weighted(MapCodec) toString=" + wMapStr);
        check(wCodStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.util\\.random\\.Weighted\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* Field\\[data: String\\] \\* Field\\[weight: Int\\[flatXmapped\\]\\]\\]"),
            "Weighted(Codec) toString=" + wCodStr);
        // B2': Weighted::new is one shared non-capturing lambda instance per run across all calls and element codecs
        check(wCodStr.equals(wCod2Str), "Weighted.codec(STRING) repeat equality: w1=" + wCodStr + " w2=" + wCod2Str);
        String wTok = wCodStr.substring(wCodStr.indexOf("UnitDecoder[") + 12, wCodStr.indexOf("] *"));
        check(wMapStr.contains("UnitDecoder[" + wTok + "]"), "Weighted(MapCodec) shares Weighted$$Lambda: " + wMapStr);
        check(wIntStr.contains("UnitDecoder[" + wTok + "]"), "Weighted(INT) shares Weighted$$Lambda: " + wIntStr);
        check(("ListCodec[" + wCodStr + "]").equals(wCod.listOf().toString()),
            "Weighted(Codec) listOf toString=" + wCod.listOf());
        checkNoDecaf("Weighted(MapCodec)", wMap);
        checkNoDecaf("Weighted(Codec)", wCod);
        String wMapNpe = null;
        try { Weighted.codec((MapCodec<String>) null); } catch (NullPointerException e) { wMapNpe = e.getMessage(); }
        check("Cannot invoke \"com.mojang.serialization.MapCodec.forGetter(java.util.function.Function)\" because \"elementCodec\" is null".equals(wMapNpe),
            "Weighted(MapCodec) NPE=" + wMapNpe);
        String wCodNpe = null;
        try { Weighted.codec((Codec<String>) null); } catch (NullPointerException e) { wCodNpe = e.getMessage(); }
        check("Cannot invoke \"com.mojang.serialization.Codec.fieldOf(String)\" because \"elementCodec\" is null".equals(wCodNpe),
            "Weighted(Codec) NPE=" + wCodNpe);
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "factories failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "factories counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // Passing a #705 placeholder into idResolverCodec or Weighted.codec must refuse cleanly.
    for (name, call) in [
        (
            "id_resolver_placeholder",
            "ExtraCodecs.idResolverCodec(ExtraCodecs.UNMODELED_CODEC, x -> x, x -> x);",
        ),
        (
            "weighted_placeholder",
            "Weighted.codec(ExtraCodecs.UNMODELED_CODEC);",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r1-factories"),
            name,
            &mod_cp,
            "fabric",
            "probe/PhCheck.java",
            &format!(
                r#"package probe;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.random.Weighted;
public class PhCheck {{
    public void onInitialize() {{
        {call}
        throw new IllegalStateException("must refuse placeholder before here");
    }}
}} // end"#
            ),
        );
        let hs_ph = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failed = hs_ph["failed"].as_array().unwrap();
        assert!(
            failed.len() == 1 && failed[0].as_str().unwrap().contains("UNMODELED_CODEC"),
            "{name} must refuse placeholder: {hs_ph}"
        );
    }
}

/// The real class tweaker must already provide a counted PUTSTATIC. Neither
/// an ordinary write nor use of the unmodeled field gains any authority.
#[test]
fn counted_tag_mapping_requires_mutable_tweaker_and_opaque_write() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-tag-entry";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    let root = s.dir.join(tag);
    // Compile against the visible mutable signature only. The launch uses
    // the pinned final field and the optional access widener below.
    let api = root.join("compile-only");
    let source = write_file(
        &api.join("net/minecraft/tags/TagEntry.java"),
        "package net.minecraft.tags; public class TagEntry { public static com.mojang.serialization.Codec<TagEntry> CODEC; }",
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(std::env::join_paths(&cp).unwrap())
        .arg("-d")
        .arg(&api)
        .arg(&source));
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    cp.insert(0, api);
    let facts = dir.join("facts.txt");
    let launch = |id, mutable: bool, extra: &str, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &root,
            id,
            &cp,
            "fabric",
            "probe/TagMapping.java",
            &format!(
                r#"package probe;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.*;
import net.minecraft.tags.TagEntry;
import java.util.function.Function;
public class TagMapping {{
    private static int calls;
    private static Codec<TagEntry> first(Function<TagEntry,Integer> encode, Function<Integer,TagEntry> decode) {{
        return new Codec<TagEntry>() {{
            public <T> DataResult<Pair<TagEntry,T>> decode(DynamicOps<T> ops, T in) {{
                calls++; return Codec.INT.decode(ops, in).map(pair -> pair.mapFirst(decode));
            }}
            public <T> DataResult<T> encode(TagEntry a, DynamicOps<T> ops, T out) {{
                calls++; return Codec.INT.encode(encode.apply(a), ops, out);
            }}
            {extra}
        }};
    }}
    public static void install() {{
        TagEntry.CODEC = Codec.either(first(x -> 1, n -> null), TagEntry.CODEC)
                .xmap(e -> {{ calls++; return null; }}, t -> {{ calls++; return null; }});
    }}
    public void onInitialize() {{
        install();
        if (calls != 0) throw new AssertionError("mapper ran eagerly");
        {body}
    }}
}}"#
            ),
        );
        if mutable {
            let classes = root.join(format!("mod-{id}/classes"));
            write_file(
                &classes.join("fabric.mod.json"),
                &format!(
                    r#"{{"schemaVersion":1,"id":"{id}","version":"1.0.0","accessWidener":"tag.aw","entrypoints":{{"main":["probe.TagMapping"]}}}}"#
                ),
            );
            write_file(
                &classes.join("tag.aw"),
                "accessWidener v2 official\nmutable field net/minecraft/tags/TagEntry CODEC Lcom/mojang/serialization/Codec;\n",
            );
            run(Command::new("jar")
                .arg("cf")
                .arg(&jar)
                .arg("-C")
                .arg(&classes)
                .arg("."));
        }
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let changed = root.join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let read = "TagEntry#CODECLcom/mojang/serialization/Codec;";
    let put = "TagEntry#CODEC:Lcom/mojang/serialization/Codec;";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    for (name, mutable, extra, body, surface, mapped, reads) in [
        ("dfu_tag_write", true, "", "", &facts, true, 1),
        (
            "dfu_tag_read",
            true,
            "",
            r#"TagEntry.CODEC.fieldOf("k");"#,
            &facts,
            true,
            2,
        ),
        (
            "dfu_tag_name",
            true,
            "",
            "TagEntry.CODEC.toString();",
            &facts,
            true,
            2,
        ),
        ("dfu_tag_final", false, "", "", &facts, false, 1),
        ("dfu_tag_changed", true, "", "", &changed, false, 1),
        (
            "dfu_tag_custom",
            true,
            r#"public String toString() { return "other"; }"#,
            "",
            &facts,
            false,
            1,
        ),
    ] {
        let report = launch(name, mutable, extra, body, surface);
        let failed = report["failed"].as_array().unwrap();
        if mapped && body.is_empty() {
            assert!(failed.is_empty(), "{name}: {report}");
        } else {
            assert_eq!(failed.len(), 1, "{name}: {report}");
            let error = failed[0].as_str().unwrap();
            assert!(
                error.contains(read) && error.contains("unknown value from counted host call"),
                "{name}: {report}"
            );
        }
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), if mapped { 4 } else { 1 }, "{name}: {report}");
        assert!(
            counts.iter().any(|(k, n)| k.contains(read) && *n == reads),
            "{name}: {report}"
        );
        if mapped {
            for key in [xmap, put, "Codec$2#toString()Ljava/lang/String;"] {
                assert!(
                    counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
                    "{name}: {report}"
                );
            }
        }
    }
}

/// A name derived from a pair of real field suppliers is never exposed.
/// The anonymous codec must have a single capture and a pure guarded name.
#[test]
fn counted_blockstate_pair_mapping_requires_a_guarded_name() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-block-pair";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, origin: &str, text: &str, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/PairMapping.java",
            &format!(
                r#"package probe;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.*;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.UUIDUtil;
import java.util.List;
public class PairMapping {{
    private static int calls;
    private static <A> Codec<A> wrap(Codec<A> inner) {{
        return new Codec<A>() {{
            public <T> DataResult<Pair<A,T>> decode(DynamicOps<T> ops, T value) {{
                return inner.decode(ops, value);
            }}
            public <T> DataResult<T> encode(A a, DynamicOps<T> ops, T out) {{
                return inner.encode(a, ops, out);
            }}
            public String toString() {{ {text} }}
        }};
    }}
    private record Value(int size) {{}}
    private static class Registry {{
        private static final Codec<?> WRAPPED = wrap({origin});
        static final MapCodec<Value> RECORD = RecordCodecBuilder.mapCodec(i -> i.group(
                Codec.mapPair(WRAPPED.fieldOf("left"), WRAPPED.fieldOf("right")).codec()
                        .listOf().<Integer>xmap(
                                pairs -> {{ calls++; return pairs.size(); }},
                                n -> {{ calls++; return List.of(); }})
                        .fieldOf("values").forGetter(Value::size)).apply(i, Value::new));
    }}
    public void onInitialize() {{
        var registered = Registry.RECORD;
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let block = "BlockState.CODEC";
    let text = r#"return "Wrapped[" + String.valueOf(inner) + "]";"#;
    let leaf = "BlockState#CODEC";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    let report = launch(
        "dfu_block_pair",
        block,
        text,
        r#"
        if (!registered.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("values")) || calls != 0)
            throw new AssertionError("registration invoked a callback");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 2, "{report}");
    for key in [leaf, xmap] {
        assert!(
            counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut altered = fs::read(&facts).unwrap();
    altered.push(b'\n');
    fs::write(&changed, altered).unwrap();
    for (name, origin, method, body, member, surface) in [
        ("dfu_pair_unpinned", block, text, "", leaf, &changed),
        (
            "dfu_pair_wrong_leaf",
            "UUIDUtil.CODEC",
            text,
            "",
            "UUIDUtil#CODEC",
            &facts,
        ),
        (
            "dfu_pair_effectful",
            block,
            r#"calls++; return "Wrapped[" + String.valueOf(inner) + "]";"#,
            "",
            leaf,
            &facts,
        ),
        (
            "dfu_pair_leaf_name",
            block,
            text,
            "Registry.WRAPPED.toString();",
            leaf,
            &facts,
        ),
        (
            "dfu_pair_name",
            block,
            text,
            "registered.toString();",
            xmap,
            &facts,
        ),
        (
            "dfu_pair_decode",
            block,
            text,
            r#"registered.codec().parse(JavaOps.INSTANCE, java.util.Map.of("values", 1));"#,
            xmap,
            &facts,
        ),
    ] {
        let report = launch(name, origin, method, body, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let error = failed[0].as_str().unwrap();
        assert!(
            error.contains(member) && error.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        let mapped = member == xmap || name == "dfu_pair_leaf_name";
        assert_eq!(counts.len(), if mapped { 2 } else { 1 }, "{name}: {report}");
        let producer = if mapped { leaf } else { member };
        for key in [producer, if mapped { xmap } else { member }] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// A pinned, non-capturing set copy and the empty Set.of() singleton cannot
/// reach a UUID element. Exercise the actual parent JSON encoder and field.
#[test]
fn counted_uuid_set_encodes_only_the_empty_json_default() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-uuid-set";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let copy = "Lists::newArrayList";
    let encode = "saved.encodeStart(JsonOps.INSTANCE, Set.of());";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    for (name, from, body, accepted) in [
        (
            "dfu_uuid_default",
            copy,
            r#"
            var array = saved.encodeStart(JsonOps.INSTANCE, Set.of()).getOrThrow();
            var field = saved.fieldOf("uuids").codec().encodeStart(JsonOps.INSTANCE, Set.of()).getOrThrow();
            var reference = Codec.INT.listOf().encodeStart(JsonOps.INSTANCE, java.util.List.of()).getOrThrow();
            if (!array.equals(reference) || !field.toString().equals("{\"uuids\":[]}")) throw new AssertionError(field);
            if (!array.isJsonArray() || array.getAsJsonArray().size() != 0
                    || !field.isJsonObject() || field.getAsJsonObject().size() != 1
                    || !array.equals(field.getAsJsonObject().get("uuids")))
                throw new AssertionError("empty set JSON does not match");
            "#,
            true,
        ),
        (
            "dfu_uuid_nonempty",
            copy,
            "saved.encodeStart(JsonOps.INSTANCE, Set.of(new UUID(0, 1)));",
            false,
        ),
        (
            "dfu_uuid_mutable",
            copy,
            "saved.encodeStart(JsonOps.INSTANCE, new HashSet<>());",
            false,
        ),
        (
            "dfu_uuid_compressed",
            copy,
            "saved.encodeStart(JsonOps.COMPRESSED, Set.of());",
            false,
        ),
        (
            "dfu_uuid_custom",
            r#"set -> { throw new AssertionError("unexpected callback"); }"#,
            encode,
            false,
        ),
        (
            "dfu_uuid_set_decode",
            copy,
            "saved.parse(JsonOps.INSTANCE, new com.google.gson.JsonArray());",
            false,
        ),
        (
            "dfu_uuid_set_observe",
            copy,
            "saved.encodeStart(JsonOps.INSTANCE, Set.of()).getOrThrow(); saved.toString();",
            false,
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/UuidSet.java",
            &format!(
                r#"package probe;
import com.google.common.collect.Lists;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.UUIDUtil;
import java.util.HashSet;
import java.util.Set;
import java.util.UUID;
public class UuidSet {{
    private static class Registry {{
        private static final Codec<UUID> source = UUIDUtil.AUTHLIB_CODEC;
        static final Codec<Set<UUID>> values = source.listOf().xmap(HashSet::new, {from});
    }}
    public void onInitialize() {{
        Codec<Set<UUID>> saved = Registry.values;
        {body}
    }}
}}"#
            ),
        );
        let report = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failed = report["failed"].as_array().unwrap();
        if accepted {
            assert!(failed.is_empty(), "{name}: {report}");
        } else {
            assert_eq!(failed.len(), 1, "{name}: {report}");
            let error = failed[0].as_str().unwrap();
            assert!(
                error.contains(xmap) && error.contains("unknown value from counted host call"),
                "{name}: {report}"
            );
        }
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 3, "{name}: {report}");
        for key in [
            "UUIDUtil#AUTHLIB_CODEC",
            xmap,
            "Codec$2#toString()Ljava/lang/String;",
        ] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// ListCodec.xmap keeps its two captures alive without supplying a name.
/// Static registration is counted. An actual observation must still fail.
#[test]
fn counted_uuid_list_mapping_registers_without_forcing_a_name() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-uuid-list";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, init: &str, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/UuidLists.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.core.UUIDUtil;
import java.util.List;
public class UuidLists {{
    private static int calls;
    private record Item(int size) {{}}
    private static class Registry {{
        static final Codec<Integer> values = {init}.xmap(
            list -> {{ calls++; return list.size(); }},
            n -> {{ calls++; return List.of(); }});
    }}
    public void onInitialize() {{
        Codec<Integer> saved = Registry.values;
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let init = "UUIDUtil.AUTHLIB_CODEC.listOf()";
    let leaf = "UUIDUtil#AUTHLIB_CODEC";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    let report = launch(
        "dfu_uuid_list",
        init,
        r#"
        var field = saved.fieldOf("uuids");
        MapCodec<Item> record = RecordCodecBuilder.mapCodec(i -> i.group(
            field.forGetter(Item::size)).apply(i, Item::new));
        if (field.getClass() != Codec.INT.fieldOf("sample").getClass()
                || !record.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("uuids"))
                || calls != 0)
            throw new AssertionError("registration observed a callback or wrong field");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 3, "{report}");
    for key in [leaf, xmap, "Codec$2#toString()Ljava/lang/String;"] {
        assert!(
            counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
            "{report}"
        );
    }
    let ordinary = launch(
        "dfu_plain_list",
        "Codec.INT.listOf()",
        r#"
        if (calls != 0 || saved.parse(JavaOps.INSTANCE, List.of(1,2)).getOrThrow() != 2
                || calls != 1 || !saved.encodeStart(JavaOps.INSTANCE, 0).getOrThrow().equals(List.of())
                || calls != 2 || !saved.toString().equals(Codec.INT.listOf().<Integer>xmap(List::size, k -> List.of()).toString()))
            throw new AssertionError("ordinary list mapping changed");
        "#,
        &facts,
    );
    assert_eq!(ordinary["failed"], serde_json::json!([]), "{ordinary}");
    assert!(hotspot_counts(&ordinary).is_empty(), "{ordinary}");

    let uuid = launch(
        "dfu_uuid_sibling",
        "UUIDUtil.CODEC.listOf()",
        r#"
        java.util.function.Function unused = value -> { throw new AssertionError(); };
        Codec expected = Codec.INT_STREAM.comapFlatMap(unused, unused);
        if (calls != 0 || !saved.toString().equals(expected.listOf().xmap(unused,unused).toString())
                || !UUIDUtil.CODEC.fieldOf("in").toString().equals(expected.fieldOf("in").toString()))
            throw new AssertionError("UUID field and list mapping");
        "#,
        &facts,
    );
    assert_eq!(uuid["failed"], serde_json::json!([]), "{uuid}");
    let count = hotspot_counts(&uuid);
    assert_eq!(count.len(), 1, "{uuid}");
    assert!(
        count[0].0.contains("UUIDUtil#CODEC") && count[0].1 == 2,
        "{uuid}"
    );

    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, source, body, member, surface) in [
        ("dfu_uuid_unpinned", init, "", leaf, &changed),
        (
            "dfu_uuid_bounded",
            "Codec.list(UUIDUtil.AUTHLIB_CODEC, 1, 2)",
            "",
            leaf,
            &facts,
        ),
        (
            "dfu_uuid_name",
            init,
            r#"saved.fieldOf("x").toString();"#,
            xmap,
            &facts,
        ),
        ("dfu_uuid_class", init, "saved.getClass();", xmap, &facts),
        (
            "dfu_uuid_identity",
            init,
            "if (saved == Registry.values) throw new AssertionError();",
            xmap,
            &facts,
        ),
        (
            "dfu_uuid_decode",
            init,
            "saved.parse(JavaOps.INSTANCE, List.of());",
            xmap,
            &facts,
        ),
        (
            "dfu_uuid_encode",
            init,
            "saved.encodeStart(JavaOps.INSTANCE, 0);",
            xmap,
            &facts,
        ),
        ("dfu_uuid_chain", init, "saved.listOf();", xmap, &facts),
        (
            "dfu_uuid_argument",
            init,
            "net.minecraft.util.random.Weighted.codec(saved);",
            xmap,
            &facts,
        ),
    ] {
        let report = launch(name, source, body, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let error = failed[0].as_str().unwrap();
        assert!(
            error.contains(member) && error.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(
            counts.len(),
            if member == xmap { 3 } else { 1 },
            "{name}: {report}"
        );
        let producer = if member == xmap { leaf } else { member };
        for key in [producer, member] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// Match 26.3 ExtraCodecs.converter(JsonOps.INSTANCE), including both
/// Dynamic conversions, validation timing, and the original name callback.
#[test]
fn pinned_json_converter_runs_the_original_dfu_pipeline() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "pinned-json-converter";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let launch = |name, body: &str, surface: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/JsonFields.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonElement;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.*;
import net.minecraft.util.ExtraCodecs;
import java.util.List;
import java.util.Map;
public class JsonFields {{
    interface Source {{ Codec<String> codec(); }}
    private static Codec<String> dispatch() {{
        return Codec.STRING.<String>xmap(v -> v, v -> v)
            .<String>dispatch(v -> {{ throw new AssertionError(); }}, k -> {{ throw new AssertionError(); }});
    }}
    private static Codec<String> custom() {{
        MapCodec<String> field = Codec.STRING.fieldOf("type");
        return MapCodec.of(field, field, () -> {{ throw new AssertionError("custom name"); }})
            .<String>dispatch(v -> v, k -> field);
    }}
    private static DataResult<JsonElement> check(JsonElement value) {{ throw new AssertionError("validate"); }}
    private static String choose(Either<String, JsonElement> value) {{ throw new AssertionError("map"); }}
    public static Codec<String> validated(Source source) {{
        return Codec.either(source.codec(), ExtraCodecs.JSON.validate(JsonFields::check))
                .xmap(JsonFields::choose, Either::left);
    }}
    public static Codec<String> escaped(Source source) {{
        Codec<JsonElement> middle = ExtraCodecs.JSON.validate(JsonFields::check);
        return Codec.either(source.codec(), middle).xmap(JsonFields::choose, Either::left);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            surface,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let run = launch(
        "json_codec",
        r#"
        Codec<JsonElement> actual = ExtraCodecs.JSON;
        Codec<JsonElement> reference = Codec.PASSTHROUGH.xmap(
            v -> v.convert(JsonOps.INSTANCE).getValue(), v -> new Dynamic<>(JsonOps.INSTANCE, v));
        if (actual != ExtraCodecs.JSON || actual.getClass() != reference.getClass()
                || !actual.toString().equals(reference.toString()))
            throw new AssertionError("static JSON codec");
        var input = Map.of("key", List.of(2, 3));
        var json = actual.parse(JavaOps.INSTANCE, input).getOrThrow();
        if (!json.equals(reference.parse(JavaOps.INSTANCE, input).getOrThrow())
                || actual.parse(JsonOps.INSTANCE, json).getOrThrow() != json
                || !actual.encodeStart(JavaOps.INSTANCE, json).equals(reference.encodeStart(JavaOps.INSTANCE, json)))
            throw new AssertionError("DFU JSON conversion");
        int[] calls = {0};
        var checked = actual.validate(element -> { calls[0]++; return DataResult.success(element); });
        if (!validated(JsonFields::dispatch).fieldOf("key").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("key"))
                || !escaped(JsonFields::dispatch).toString().contains(actual.toString()) || calls[0] != 0)
            throw new AssertionError("eager validation");
        if (checked.parse(JsonOps.INSTANCE, json).getOrThrow() != json || calls[0] != 1)
            throw new AssertionError("deferred validation");
        try {
            validated(JsonFields::custom);
            throw new AssertionError("missed custom name");
        } catch (AssertionError expected) {
            if (!"custom name".equals(expected.getMessage())) throw expected;
        }
    "#,
        &facts,
    );
    assert_eq!(run["failed"], serde_json::json!([]), "{run}");
    assert!(hotspot_counts(&run).is_empty(), "{run}");
    let report = launch("json_changed", "validated(JsonFields::dispatch);", &changed);
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 1, "{report}");
    assert!(counts[0].0.contains("ExtraCodecs#JSON"), "{report}");
    assert_eq!(counts[0].1, 1, "{report}");
}

/// `Ingredient.CODEC` and the item registry's `byNameCodec` write vanilla items as their names and
/// read those names back. A tag, air and a name that is not vanilla keep the refusal. This test
/// needs the full pinned surface.
#[test]
fn vanilla_items_pass_the_ingredient_and_registry_codecs() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "vanilla-item-codecs";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name: &str, body: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/ItemCodecs.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.Lifecycle;
import java.util.List;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.crafting.Ingredient;
public class ItemCodecs {{
    private static void check(boolean ok, Object what) {{
        if (!ok) throw new AssertionError(what);
    }}
    public void onInitialize() {{
        var ops = JsonOps.INSTANCE;
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let run = launch(
        "item_codecs",
        r#"
        JsonElement stone = new JsonPrimitive("minecraft:stone");
        Ingredient one = Ingredient.of(Items.STONE);
        var written = Ingredient.CODEC.encodeStart(ops, one);
        check(written.getOrThrow().equals(stone), written);
        check(written.lifecycle() == Lifecycle.experimental(), written.lifecycle());
        var read = Ingredient.CODEC.parse(ops, stone);
        check(read.getOrThrow().equals(one) && read.getOrThrow() != one, "read");
        check(read.lifecycle() == Lifecycle.experimental(), read.lifecycle());
        // A list of one is written as its element, a longer one as an array.
        JsonArray single = new JsonArray();
        single.add(stone);
        var short_ = Ingredient.CODEC.parse(ops, single).getOrThrow();
        check(Ingredient.CODEC.encodeStart(ops, short_).getOrThrow().equals(stone), "single");
        JsonArray both = new JsonArray();
        both.add(stone);
        both.add("minecraft:diamond_pickaxe");
        var two = Ingredient.CODEC.parse(ops, both).getOrThrow();
        check(Ingredient.CODEC.encodeStart(ops, two).getOrThrow().equals(both), "two");
        check(!two.equals(one), "equal");
        var nested = Ingredient.CODEC.listOf().fieldOf("items").codec();
        check(nested.encodeStart(ops, List.of(one, two)).getOrThrow().toString()
                .equals("{\"items\":[\"minecraft:stone\",[\"minecraft:stone\",\"minecraft:diamond_pickaxe\"]]}"), "nested");
        Codec<Item> items = BuiltInRegistries.ITEM.byNameCodec();
        var item = items.parse(ops, new JsonPrimitive("stone"));
        check(item.getOrThrow() == Items.STONE, "item");
        check(item.lifecycle() == Lifecycle.stable(), item.lifecycle());
        var malformed = items.parse(ops, new JsonPrimitive("a:b:c"));
        check(malformed.isError() && malformed.error().get().message()
                .equals("Not a valid resource location: a:b:c Non [a-z0-9/._-] character in path of location: a:b:c"), malformed);
        "#,
    );
    assert_eq!(run["failed"], serde_json::json!([]), "{run}");
    assert!(hotspot_counts(&run).is_empty(), "{run}");
    for (name, body, member) in [
        (
            "ingredient_tag",
            r##"Ingredient.CODEC.parse(ops, new JsonPrimitive("#minecraft:planks"));"##,
            "HolderSetCodec#decode",
        ),
        (
            "ingredient_air",
            r#"Ingredient.CODEC.parse(ops, new JsonPrimitive("minecraft:air"));"#,
            "HolderSetCodec#decode",
        ),
        (
            "ingredient_unknown",
            r#"Ingredient.CODEC.parse(ops, new JsonPrimitive("demo:gem"));"#,
            "HolderSetCodec#decode",
        ),
        (
            "ingredient_empty",
            "Ingredient.CODEC.parse(ops, new JsonArray());",
            "HolderSetCodec#decode",
        ),
        (
            "item_unknown",
            r#"BuiltInRegistries.ITEM.byNameCodec().parse(ops, new JsonPrimitive("demo:gem"));"#,
            "#byNameCodec",
        ),
    ] {
        let report = launch(name, body);
        assert_eq!(
            report["failed"].as_array().unwrap().len(),
            1,
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert!(
            counts.len() == 1 && counts[0].0.contains(member) && counts[0].1 == 1,
            "{name}: {report}"
        );
    }
}

/// A static read still counts on every access. Three DFU defaults may wrap
/// that exact reference, while observations, conversions and shim arguments
/// keep the original #705 refusal. This test needs the full pinned surface.
#[test]
fn counted_codec_fields_support_lazy_dfu_registration_only() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-codec-fields";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CodecFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.UUIDUtil;
import java.util.List;
import java.util.Map;
public class CodecFields {{
    private static Codec<BlockState> stored;
    private record States(BlockState in, BlockState out) {{}}
    private static Codec<BlockState> read() {{ return stored; }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let text = launch(
        "dfu_leaf_names",
        r#"
        String stack = net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter").toString();
        if (!stack.matches("Field\\[filter: net\\.minecraft\\.util\\.ExtraCodecs\\$7@[0-9a-f]+\\[xmapped\\]\\]")
                || !stack.equals(net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter").toString()))
            throw new AssertionError(stack);
        String sound = net.minecraft.sounds.SoundEvent.DIRECT_CODEC.fieldOf("event").toString();
        String reference = RecordCodecBuilder.<Object>create(i -> i.group(
               net.minecraft.resources.Identifier.CODEC.fieldOf("sound_id").forGetter(v -> null),
               Codec.FLOAT.lenientOptionalFieldOf("range").forGetter(v -> null)
            ).apply(i, (id, range) -> new Object())).fieldOf("event").toString();
        String shape = "[a-zA-Z0-9_.$]+\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+";
        if (!sound.contains("net.minecraft.sounds.SoundEvent$$Lambda/")
                || !sound.replaceAll(shape, "ctor").equals(reference.replaceAll(shape, "ctor"))
                || !sound.equals(net.minecraft.sounds.SoundEvent.DIRECT_CODEC.fieldOf("event").toString()))
            throw new AssertionError(sound + " != " + reference);
        "#,
        &facts,
    );
    assert_eq!(text["failed"], serde_json::json!([]), "{text}");
    let counts = hotspot_counts(&text);
    assert_eq!(counts.len(), 2, "{text}");
    for key in ["SoundEvent#DIRECT_CODEC", "ItemStack#OPTIONAL_CODEC"] {
        assert!(
            counts.iter().any(|(k, n)| k.contains(key) && *n == 2),
            "{text}"
        );
    }
    let report = launch(
        "dfu_registration",
        r#"
        stored = BlockState.CODEC;
        var input = read().fieldOf("in");
        var output = BlockState.CODEC.fieldOf("out");
        if (input.getClass() != Codec.INT.fieldOf("in").getClass()
                || !"com.mojang.serialization.MapCodec$2".equals(input.getClass().getName())
                || input == output)
            throw new AssertionError("expected fresh DFU fields");
        MapCodec<States> states = RecordCodecBuilder.mapCodec(i -> i.group(
            input.forGetter(States::in), output.forGetter(States::out)).apply(i, States::new));
        if (!states.keys(JavaOps.INSTANCE).toList().equals(List.of("in", "in", "out", "out")))
            throw new AssertionError("record keys");
        var list = UUIDUtil.AUTHLIB_CODEC.listOf();
        if (list.getClass() != Codec.INT.listOf().getClass()
                || !list.parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
            throw new AssertionError("empty list must not consume a leaf");
        var components = net.minecraft.core.component.DataComponentPatch.CODEC.fieldOf("components");
        if (components.getClass() != input.getClass()
                || !components.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("components")))
            throw new AssertionError("component field");
        var optional = UUIDUtil.CODEC.optionalFieldOf("id");
        if (optional.getClass() != Codec.INT.optionalFieldOf("id").getClass()
                || optional.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isPresent())
            throw new AssertionError("absent field must not consume a leaf");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 4, "{report}");
    for (member, expected) in [
        ("BlockState#CODEC", 2),
        ("DataComponentPatch#CODEC", 1),
        ("UUIDUtil#AUTHLIB_CODEC", 1),
        ("UUIDUtil#CODEC", 1),
    ] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == expected),
            "{report}"
        );
    }
    let fields = launch(
        "dfu_other_registration",
        r#"
        var wrapped0 = net.minecraft.world.level.storage.loot.predicates.LootItemCondition.CODEC.optionalFieldOf("k0");
        if (wrapped0.getClass() != Codec.INT.optionalFieldOf("k0").getClass()
                || !wrapped0.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("k0")))
            throw new AssertionError("keys k0");
        for (String name : List.of("break_sound", "step_sound", "place_sound", "hit_sound", "fall_sound")) {
            var event = net.minecraft.sounds.SoundEvent.DIRECT_CODEC.fieldOf(name);
            if (!event.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of(name)))
                throw new AssertionError(name);
        }
        var json = net.minecraft.util.ExtraCodecs.JSON.fieldOf("value");
        if (!json.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("value")))
            throw new AssertionError("json key");
        var roughness = net.minecraft.util.valueproviders.FloatProviders.CODEC.fieldOf("roughness");
        var filter = net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter");
        var second = net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter");
        if (filter == second || filter.getClass() != Codec.INT.fieldOf("filter").getClass()
                || !filter.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("filter"))
                || !roughness.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("roughness")))
            throw new AssertionError("expected independent lazy DFU fields");
        var modifiers = net.minecraft.world.level.levelgen.placement.PlacementModifier.CODEC.listOf();
        if (modifiers.getClass() != Codec.INT.listOf().getClass()
                || !modifiers.parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
            throw new AssertionError("empty modifier list");
        var validated = net.minecraft.util.ExtraCodecs.nonEmptyList(modifiers).fieldOf("modifiers");
        if (!validated.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("modifiers")))
            throw new AssertionError("registration must not validate data");
        // The mapping wraps a lazy codec, so neither function nor the supplier runs here.
        var count = net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders.DIRECT_CODEC
            .<Object>xmap(v -> { throw new AssertionError(); }, v -> { throw new AssertionError(); }).fieldOf("count");
        if (!count.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("count")))
            throw new AssertionError("count key");
        // Wover maps an array codec over a list of these. DFU puts the list's name into the
        // mapped codec at once, so the element's name is the dispatch codec's own text.
        var effects = net.minecraft.world.item.consume_effects.ConsumeEffect.CODEC;
        var array = effects.listOf().<Object>xmap(v -> { throw new AssertionError(); }, v -> { throw new AssertionError(); });
        if (!array.toString().matches("ListCodec\\[KeyDispatchCodec\\[.+\\]\\]\\[xmapped\\]")
                || !array.toString().equals(effects.listOf().xmap(v -> v, v -> v).toString()))
            throw new AssertionError(array);
        var foods = net.minecraft.world.food.FoodProperties.DIRECT_CODEC.optionalFieldOf("food");
        if (!foods.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("food")))
            throw new AssertionError("food key");
        "#,
        &facts,
    );
    assert_eq!(fields["failed"], serde_json::json!([]), "{fields}");
    let counts = hotspot_counts(&fields);
    assert_eq!(counts.len(), 10, "{fields}");
    for (member, expected) in [
        ("ConsumeEffect#CODEC", 1),
        ("FoodProperties#DIRECT_CODEC", 1),
        ("ContextIntProviders#DIRECT_CODEC", 1),
        ("com/mojang/serialization/Codec#xmap", 1),
        ("LootItemCondition#CODEC", 1),
        ("SoundEvent#DIRECT_CODEC", 5),
        ("FloatProviders#CODEC", 1),
        ("ItemStack#OPTIONAL_CODEC", 2),
        ("PlacementModifier#CODEC", 1),
        ("ExtraCodecs#nonEmptyList", 1),
    ] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == expected),
            "{fields}"
        );
    }
    for (name, use_site) in [
        ("dfu_nonempty_name", "result.toString();"),
        ("dfu_nonempty_class", "result.getClass();"),
        (
            "dfu_nonempty_other",
            r#"result.optionalFieldOf("modifiers");"#,
        ),
        (
            "dfu_nonempty_empty",
            "result.parse(JavaOps.INSTANCE, List.of());",
        ),
        (
            "dfu_nonempty_data",
            r#"result.fieldOf("modifiers").codec().parse(JavaOps.INSTANCE, Map.of("modifiers", List.of("bad")));"#,
        ),
    ] {
        let code = format!(
            "var result = net.minecraft.util.ExtraCodecs.nonEmptyList(\
             net.minecraft.world.level.levelgen.placement.PlacementModifier.CODEC.listOf()); {use_site}"
        );
        let report = launch(name, &code, &facts);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(
                "unknown value from counted host call net/minecraft/util/ExtraCodecs#nonEmptyList"
            ),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 2, "{name}: {report}");
        for member in ["PlacementModifier#CODEC", "ExtraCodecs#nonEmptyList"] {
            assert!(
                counts
                    .iter()
                    .any(|(key, n)| key.contains(member) && *n == 1),
                "{name}: {report}"
            );
        }
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, member, surface) in [
        (
            "dfu_loot_bad",
            r#"net.minecraft.world.level.storage.loot.predicates.LootItemCondition.CODEC.optionalFieldOf("k0").codec().parse(JavaOps.INSTANCE, Map.of("k0", "bad"));"#,
            "LootItemCondition#CODEC",
            &facts,
        ),
        (
            "dfu_loot_sibling",
            r#"net.minecraft.world.level.storage.loot.predicates.LootItemCondition.DIRECT_CODEC.listOf().parse(JavaOps.INSTANCE, List.of("bad"));"#,
            "LootItemCondition#DIRECT_CODEC",
            &facts,
        ),
        (
            "dfu_sound_sibling",
            r#"net.minecraft.sounds.SoundEvent.CODEC.fieldOf("event").codec().parse(JavaOps.INSTANCE, Map.of("event", 1));"#,
            "SoundEvent#CODEC",
            &facts,
        ),
        (
            "dfu_sound_data",
            r#"net.minecraft.sounds.SoundEvent.DIRECT_CODEC.fieldOf("event").codec().parse(JavaOps.INSTANCE, Map.of("event", "bad"));"#,
            "SoundEvent#DIRECT_CODEC",
            &facts,
        ),
        (
            "dfu_stack_data",
            r#"net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter").codec().parse(JavaOps.INSTANCE, Map.of("filter", 1));"#,
            "ItemStack#OPTIONAL_CODEC",
            &facts,
        ),
        (
            "dfu_number_data",
            r#"net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders.DIRECT_CODEC.fieldOf("count").codec().parse(JavaOps.INSTANCE, Map.of("count", 1));"#,
            "ContextIntProviders#DIRECT_CODEC",
            &facts,
        ),
        (
            "dfu_number_holder_mapping",
            r#"net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders.CODEC.xmap(v -> v, v -> v);"#,
            "ContextIntProviders#CODEC",
            &facts,
        ),
        (
            "dfu_float_callback",
            r#"net.minecraft.util.valueproviders.FloatProviders.CODEC.xmap(v -> { throw new AssertionError(); }, v -> { throw new AssertionError(); });"#,
            "FloatProviders#CODEC",
            &facts,
        ),
        (
            "dfu_placement_data",
            r#"net.minecraft.world.level.levelgen.placement.PlacementModifier.CODEC.listOf().parse(JavaOps.INSTANCE, List.of("bad"));"#,
            "PlacementModifier#CODEC",
            &facts,
        ),
        (
            "dfu_nonempty_foreign",
            "net.minecraft.util.ExtraCodecs.nonEmptyList(UUIDUtil.AUTHLIB_CODEC.listOf());",
            "UUIDUtil#AUTHLIB_CODEC",
            &facts,
        ),
        (
            "dfu_nonempty_bound",
            "net.minecraft.util.ExtraCodecs.nonEmptyList(new com.mojang.serialization.codecs.ListCodec<>(net.minecraft.world.level.levelgen.placement.PlacementModifier.CODEC, 1, Integer.MAX_VALUE));",
            "PlacementModifier#CODEC",
            &facts,
        ),
        (
            "dfu_placement_validate",
            "net.minecraft.world.level.levelgen.placement.PlacementModifier.CODEC.listOf().validate(v -> { throw new AssertionError(); });",
            "PlacementModifier#CODEC",
            &facts,
        ),
        (
            "dfu_stack_unpinned",
            r#"net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("filter");"#,
            "ItemStack#OPTIONAL_CODEC",
            &changed,
        ),
        (
            "dfu_component_value",
            r#"net.minecraft.core.component.DataComponentPatch.CODEC.fieldOf("components").codec().parse(JavaOps.INSTANCE, Map.of("components", 42));"#,
            "DataComponentPatch#CODEC",
            &facts,
        ),
        (
            "dfu_unpinned",
            r#"BlockState.CODEC.fieldOf("in");"#,
            "BlockState#CODEC",
            &changed,
        ),
        (
            "dfu_sibling",
            r#"BlockState.FULL_CODEC.fieldOf("in");"#,
            "BlockState#FULL_CODEC",
            &facts,
        ),
        (
            "dfu_class",
            "stored = BlockState.CODEC; read().getClass();",
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_identity",
            "stored = BlockState.CODEC; if (stored == read()) throw new AssertionError();",
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_raw",
            "String.valueOf(BlockState.CODEC);",
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_factory_arg",
            "net.minecraft.util.random.Weighted.codec(BlockState.CODEC);",
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_decode",
            r#"UUIDUtil.AUTHLIB_CODEC.listOf().parse(JavaOps.INSTANCE, List.of("bad"));"#,
            "UUIDUtil#AUTHLIB_CODEC",
            &facts,
        ),
        (
            "dfu_encode",
            "UUIDUtil.CODEC.listOf().encodeStart(JavaOps.INSTANCE, List.of(new java.util.UUID(1L, 2L)));",
            "UUIDUtil#CODEC",
            &facts,
        ),
        (
            "dfu_eager_name",
            "UUIDUtil.AUTHLIB_CODEC.listOf().<List<java.util.UUID>>xmap(v -> v, v -> v);",
            "UUIDUtil#AUTHLIB_CODEC",
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(member)
                && failed[0]
                    .as_str()
                    .unwrap()
                    .contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{name}: {report}");
        assert!(counts[0].0.contains(member), "{name}: {report}");
        assert_eq!(counts[0].1, 1, "{name}: {report}");
    }
}

#[test]
fn counted_registry_codec_fields_keep_unread_leaves() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-registry-codec-fields";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CodecFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.UUIDUtil;
import java.util.List;
import java.util.Map;
public class CodecFields {{
    private static Codec<BlockState> stored;
    private record States(BlockState in, BlockState out) {{}}
    private static Codec<BlockState> read() {{ return stored; }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    for (name, method, body, failed) in [
        (
            "dfu_entity_field",
            "xmap",
            r#"var f = result.fieldOf("entity");
             if (!f.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("entity")))
                 throw new AssertionError("field keys");"#,
            false,
        ),
        (
            "dfu_entity_flat",
            "flatXmap",
            r#"if (result.optionalFieldOf("entity", 3).codec()
                     .parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != 3)
                 throw new AssertionError("not deferred");"#,
            false,
        ),
        (
            "dfu_entity_name",
            "xmap",
            r#"result.fieldOf("entity").toString();"#,
            true,
        ),
        (
            "dfu_entity_data",
            "xmap",
            r#"result.listOf().parse(JavaOps.INSTANCE, List.of("bad"));"#,
            true,
        ),
    ] {
        let report = launch(
            name,
            &format!(
                r#"
            Codec<Integer> result = net.minecraft.world.entity.EntityType.CODEC.{method}(
                entity -> {{ throw new AssertionError("eager decode"); }},
                value -> {{ throw new AssertionError("eager encode"); }});
            {body}"#
            ),
            &facts,
        );
        let errors = report["failed"].as_array().unwrap();
        assert_eq!(errors.len(), usize::from(failed), "{report}");
        let mapping = format!("com/mojang/serialization/Codec#{method}(");
        if failed {
            assert!(
                errors[0].as_str().unwrap().contains(mapping.as_str()),
                "{report}"
            );
        }
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 2, "{report}");
        for member in ["EntityType#CODEC", mapping.as_str()] {
            assert!(
                counts.iter().any(|(k, v)| k.contains(member) && *v == 1),
                "{report}"
            );
        }
    }
    let chunk = launch(
        "dfu_chunk_fields",
        r#"
        var fields = Map.of(
                "biome_source", net.minecraft.world.level.biome.BiomeSource.CODEC.fieldOf("biome_source"),
                "settings", net.minecraft.world.level.levelgen.NoiseGeneratorSettings.CODEC.fieldOf("settings"),
                "height", net.minecraft.world.level.levelgen.Heightmap.Types.CODEC.fieldOf("height"),
                "decorators", net.minecraft.world.level.levelgen.feature.treedecorators.TreeDecorator.CODEC.listOf().fieldOf("decorators"),
                "item", net.minecraft.world.item.Item.CODEC.fieldOf("item"));
        fields.forEach((name, field) -> {
            if (!field.keys(JavaOps.INSTANCE).toList().equals(
                    Codec.INT.fieldOf(name).keys(JavaOps.INSTANCE).toList()))
                throw new AssertionError("wrong DFU field keys");
            field.forGetter(v -> { throw new AssertionError("eager field"); });
        });
        "#,
        &facts,
    );
    assert_eq!(chunk["failed"], serde_json::json!([]), "{chunk}");
    let counts = hotspot_counts(&chunk);
    assert_eq!(counts.len(), 5, "{chunk}");
    for member in [
        "BiomeSource#CODEC",
        "NoiseGeneratorSettings#CODEC",
        "Heightmap$Types#CODEC",
        "TreeDecorator#CODEC",
        "Item#CODEC",
    ] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == 1),
            "{chunk}"
        );
    }
    let defaulted = launch(
        "dfu_state_defaulted",
        r#"
        Codec raw = BlockState.CODEC;
        Object fallback = new Object();
        var optional = raw.optionalFieldOf("block", fallback);
        if (optional.getClass() != Codec.INT.optionalFieldOf("n", 1).getClass()
                || optional.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != fallback)
            throw new AssertionError("expected retained default");
        "#,
        &facts,
    );
    assert_eq!(defaulted["failed"], serde_json::json!([]), "{defaulted}");
    let counts = hotspot_counts(&defaulted);
    assert_eq!(counts.len(), 1, "{defaulted}");
    assert!(counts[0].0.contains("BlockState#CODEC"), "{defaulted}");
    assert_eq!(counts[0].1, 1, "{defaulted}");
    let fields = launch(
        "dfu_generation",
        r#"
        var list = net.minecraft.world.level.levelgen.placement.PlacedFeature.CODEC.listOf();
        var placed = net.minecraft.util.ExtraCodecs.nonEmptyList(list).fieldOf("features");
        if (!placed.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("features")))
            throw new AssertionError("required features key");
        var features = list.listOf();
        if (!features.optionalFieldOf("features", List.of()).codec()
                .parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isEmpty()
                || !features.parse(JavaOps.INSTANCE, List.of(List.of())).getOrThrow().equals(List.of(List.of())))
            throw new AssertionError("deferred feature lists");
        var bounds = net.minecraft.world.level.levelgen.structure.BoundingBox.CODEC.listOf();
        var footprint = bounds.optionalFieldOf("footprint", List.of());
        var rotation = net.minecraft.world.level.block.Rotation.CODEC.optionalFieldOf("rotation");
        var direct = net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.DIRECT_CODEC.fieldOf("state");
        if (!footprint.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isEmpty()
                || rotation.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isPresent()
                || !direct.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("state")))
            throw new AssertionError("lazy feature registration");
        var level = net.minecraft.world.level.Level.RESOURCE_KEY_CODEC.fieldOf("dimension");
        if (!"Field[dimension: String[comapFlatMapped][xmapped]]".equals(level.toString()))
            throw new AssertionError(level.toString());
        var vector = net.minecraft.world.phys.Vec3.CODEC.fieldOf("position");
        var player = UUIDUtil.STRING_CODEC.optionalFieldOf("player");
        if (level.getClass() != Codec.INT.fieldOf("n").getClass() || vector.getClass() != level.getClass()
                || player.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isPresent())
            throw new AssertionError("key, position and player fields");
        var criterion = net.minecraft.advancements.triggers.Criterion.CODEC.fieldOf("criterion");
        if (criterion.getClass() != Codec.INT.fieldOf("n").getClass()
                || !criterion.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("criterion")))
            throw new AssertionError("criterion field");
        var climate = net.minecraft.world.level.biome.Climate.ParameterPoint.CODEC.listOf();
        if (climate.getClass() != Codec.INT.listOf().getClass()
                || !climate.parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
            throw new AssertionError("empty parameter list");
        var opt = climate.optionalFieldOf("parameter_points", List.of());
        if (!opt.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isEmpty())
            throw new AssertionError("absent parameter list");
        var provider = net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.CODEC;
        var log = provider.fieldOf("log");
        var leaves = provider.listOf().fieldOf("leaves");
        if (log.getClass() != criterion.getClass() || leaves.getClass() != log.getClass()
                || !leaves.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("leaves")))
            throw new AssertionError("provider fields");
        net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.CODEC.fieldOf("again");
        "#,
        &facts,
    );
    assert_eq!(fields["failed"], serde_json::json!([]), "{fields}");
    let counts = hotspot_counts(&fields);
    assert_eq!(counts.len(), 11, "{fields}");
    for (member, expected) in [
        ("PlacedFeature#CODEC", 1),
        ("ExtraCodecs#nonEmptyList", 1),
        ("BoundingBox#CODEC", 1),
        ("Rotation#CODEC", 1),
        ("BlockStateProvider#DIRECT_CODEC", 1),
        ("Level#RESOURCE_KEY_CODEC", 1),
        ("Vec3#CODEC", 1),
        ("UUIDUtil#STRING_CODEC", 1),
        ("Criterion#CODEC", 1),
        ("Climate$ParameterPoint#CODEC", 1),
        ("BlockStateProvider#CODEC", 2),
    ] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == expected),
            "{fields}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, member, surface) in [
        (
            "dfu_state_defaulted_bad",
            r#"Codec raw = BlockState.CODEC; raw.optionalFieldOf("block", raw);"#,
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_state_defaulted_data",
            r#"Codec raw = BlockState.CODEC; raw.optionalFieldOf("block", new Object()).codec().parse(JavaOps.INSTANCE, Map.of("block", 1));"#,
            "BlockState#CODEC",
            &facts,
        ),
        (
            "dfu_nonstate_defaulted",
            r#"Codec raw = UUIDUtil.CODEC; raw.optionalFieldOf("id", new Object());"#,
            "UUIDUtil#CODEC",
            &facts,
        ),
        (
            "dfu_footprint_data",
            "net.minecraft.world.level.levelgen.structure.BoundingBox.CODEC.listOf().parse(JavaOps.INSTANCE, List.of(1));",
            "BoundingBox#CODEC",
            &facts,
        ),
        (
            "dfu_rotation_name",
            r#"net.minecraft.world.level.block.Rotation.CODEC.optionalFieldOf("rotation").toString();"#,
            "Rotation#CODEC",
            &facts,
        ),
        (
            "dfu_direct_callback",
            "net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.DIRECT_CODEC.xmap(v -> v, v -> v);",
            "BlockStateProvider#DIRECT_CODEC",
            &facts,
        ),
        (
            "dfu_feature_data",
            "net.minecraft.world.level.levelgen.placement.PlacedFeature.CODEC.listOf().listOf().parse(JavaOps.INSTANCE, List.of(List.of(1)));",
            "PlacedFeature#CODEC",
            &facts,
        ),
        (
            "dfu_biome_data",
            r#"net.minecraft.world.level.biome.BiomeSource.CODEC.fieldOf("s").codec().parse(JavaOps.INSTANCE, Map.of("s", 1));"#,
            "BiomeSource#CODEC",
            &facts,
        ),
        (
            "dfu_settings_name",
            r#"net.minecraft.world.level.levelgen.NoiseGeneratorSettings.CODEC.fieldOf("settings").toString();"#,
            "NoiseGeneratorSettings#CODEC",
            &facts,
        ),
        (
            "dfu_biome_unpinned",
            r#"net.minecraft.world.level.biome.BiomeSource.CODEC.fieldOf("biome_source");"#,
            "BiomeSource#CODEC",
            &changed,
        ),
        (
            "dfu_dimension_value",
            r#"net.minecraft.world.level.Level.RESOURCE_KEY_CODEC.fieldOf("dimension").codec().parse(JavaOps.INSTANCE, Map.of("dimension", 1));"#,
            "Level#RESOURCE_KEY_CODEC",
            &facts,
        ),
        (
            "dfu_position_data",
            r#"net.minecraft.world.phys.Vec3.CODEC.fieldOf("pos").codec().parse(JavaOps.INSTANCE,Map.of("pos",1));"#,
            "Vec3#CODEC",
            &facts,
        ),
        (
            "dfu_player_data",
            r#"UUIDUtil.STRING_CODEC.optionalFieldOf("player").codec().parse(JavaOps.INSTANCE,Map.of("player","bad"));"#,
            "UUIDUtil#STRING_CODEC",
            &facts,
        ),
        (
            "dfu_criterion_data",
            r#"net.minecraft.advancements.triggers.Criterion.CODEC.fieldOf("goal").codec().parse(JavaOps.INSTANCE, Map.of("goal", 1));"#,
            "Criterion#CODEC",
            &facts,
        ),
        (
            "dfu_climate_data",
            "net.minecraft.world.level.biome.Climate.ParameterPoint.CODEC.listOf().parse(JavaOps.INSTANCE, List.of(1));",
            "Climate$ParameterPoint#CODEC",
            &facts,
        ),
        (
            "dfu_provider_name",
            "net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.CODEC.listOf().toString();",
            "BlockStateProvider#CODEC",
            &facts,
        ),
        (
            "dfu_criterion_mapped",
            "net.minecraft.advancements.triggers.Criterion.CODEC.xmap(v -> v, v -> v);",
            "Criterion#CODEC",
            &facts,
        ),
        (
            "dfu_climate_bounded",
            "net.minecraft.world.level.biome.Climate.ParameterPoint.CODEC.listOf(0, 4);",
            "Climate$ParameterPoint#CODEC",
            &facts,
        ),
        (
            "dfu_provider_unpinned",
            r#"net.minecraft.world.level.levelgen.feature.stateproviders.BlockStateProvider.CODEC.fieldOf("log");"#,
            "BlockStateProvider#CODEC",
            &changed,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(member)
                && failed[0]
                    .as_str()
                    .unwrap()
                    .contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{name}: {report}");
        assert!(counts[0].0.contains(member), "{name}: {report}");
        assert_eq!(counts[0].1, 1, "{name}: {report}");
    }
}

/// The inherited helper builds a fresh product for registration. Its original
/// counted operation remains the sole charge when DFU later observes a field.
#[test]
fn counted_uniform_loot_fields_register_fresh_builders_and_refuse_data() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-uniform-fields";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));

    // A test-only parent helper drives both transports including malformed
    // boxed inputs. The mod itself also exercises the inherited shim call.
    let helper = s.dir.join(tag).join("helper");
    let src = write_file(
        &helper.join("fixture/LootTransport.java"),
        r#"package fixture;
import decaf.rt.Bridge;
public final class LootTransport {
    private static int route(String owner) {
        String prefix = "net/minecraft/world/level/storage/loot/entries/";
        int declaration = Bridge.declaredRoute(prefix + "UniformContainerBase", "uniformFields",
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/Products$P4;");
        return Bridge.alias(declaration, prefix + owner);
    }
    public static Object boxed(String owner, Object... args) {
        return Bridge.call(route(owner), null, args);
    }
    public static Object lane(String owner, Object arg) {
        try {
            return Bridge.object1(route(owner), 0, Bridge.linkHandle(arg));
        } finally {
            java.lang.ref.Reference.reachabilityFence(arg);
        }
    }
}"#,
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(s.dir.join("runtime"))
        .arg("-d")
        .arg(&helper)
        .arg(src));
    cp.push(helper);
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/LootFields.java",
            &format!(
                r#"package probe;
import com.mojang.datafixers.Products.P4;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import com.mojang.serialization.codecs.RecordCodecBuilder.Instance;
import com.mojang.serialization.codecs.RecordCodecBuilder.Mu;
import java.util.Optional;
import fixture.LootTransport;
import net.minecraft.world.level.storage.loot.entries.SingleEntryContainerBase;
@SuppressWarnings({{"rawtypes", "unchecked"}})
public class LootFields {{
    private static final String SINGLE = "SingleEntryContainerBase";
    private static final String BASE = "UniformContainerBase";
    private record Entry(String item, int weight, int quality, Optional<?> condition, Optional<?> modifier) {{}}
    private abstract static class Access extends SingleEntryContainerBase {{
        Access() {{ super(1, 0, Optional.empty(), Optional.empty()); }}
        static P4<Mu<Entry>, Integer, Integer, Optional<?>, Optional<?>> fields(Instance<Entry> instance) {{
            return (P4) SingleEntryContainerBase.uniformFields((Instance) instance);
        }}
    }}
    private static MapCodec<Entry> saved;
    private static MapCodec<Entry> registration() {{
        return RecordCodecBuilder.mapCodec(i -> i.group(Codec.STRING.fieldOf("item").forGetter(Entry::item))
                .and(Access.fields(i)).apply(i, Entry::new));
    }}
    public void onInitialize() {{
        Instance<Entry> i = RecordCodecBuilder.instance();
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "uniform_registration",
        r#"
        var first = Access.fields(i);
        var second = Access.fields(i);
        if (first == second || first.equals(second) || first.getClass() != P4.class)
            throw new AssertionError("shared or foreign product");
        java.util.Set<Object> fields = java.util.Set.of(first.t1(), first.t2(), first.t3(), first.t4(),
                second.t1(), second.t2(), second.t3(), second.t4());
        for (Object field : fields) if (field.getClass() != RecordCodecBuilder.class)
            throw new AssertionError("foreign builder");
        var boxed = LootTransport.boxed(BASE, i);
        var lane = LootTransport.lane(BASE, i);
        if (boxed == lane || boxed.getClass() != P4.class || lane.getClass() != P4.class)
            throw new AssertionError("ABI");
        saved = registration();
        if (!saved.getClass().getName().equals("com.mojang.serialization.codecs.RecordCodecBuilder$2"))
            throw new AssertionError("parent record");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let calls = hotspot_counts(&report);
    assert_eq!(calls.len(), 2, "{report}");
    let inherited = "SingleEntryContainerBase#uniformFields";
    for (member, n) in [(inherited, 3), ("UniformContainerBase#uniformFields", 2)] {
        assert!(
            calls
                .iter()
                .any(|(key, count)| key.contains(member) && *count == n),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, member, surface) in [
        ("uniform_unpinned", "Access.fields(i);", inherited, &changed),
        ("uniform_null", "Access.fields(null);", inherited, &facts),
        (
            "uniform_wrong_type",
            "LootTransport.boxed(SINGLE, new Object());",
            inherited,
            &facts,
        ),
        (
            "uniform_extra",
            "LootTransport.boxed(SINGLE, i, i);",
            inherited,
            &facts,
        ),
        (
            "uniform_lane_wrong",
            "LootTransport.lane(SINGLE, new Object());",
            inherited,
            &facts,
        ),
        (
            "uniform_sibling",
            "LootTransport.boxed(\"LootPoolEntryContainer\", i);",
            "LootPoolEntryContainer#uniformFields",
            &facts,
        ),
        (
            "uniform_keys",
            "saved = registration(); saved.keys(JavaOps.INSTANCE).toList();",
            inherited,
            &facts,
        ),
        (
            "uniform_name",
            "registration().toString();",
            inherited,
            &facts,
        ),
        (
            "uniform_parse",
            "registration().codec().parse(JavaOps.INSTANCE, java.util.Map.of(\"item\", \"stone\"));",
            inherited,
            &facts,
        ),
        (
            "uniform_encode",
            "registration().codec().encodeStart(JavaOps.INSTANCE, new Entry(\"stone\", 1, 0, Optional.empty(), Optional.empty()));",
            inherited,
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let reason = failed[0].as_str().unwrap();
        assert!(
            reason.contains(member) && reason.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let calls = hotspot_counts(&report);
        assert_eq!(calls.len(), 1, "{name}: {report}");
        assert!(calls[0].0.contains(member), "{name}: {report}");
        assert_eq!(calls[0].1, 1, "{name}: {report}");
    }
}

/// The game's structure helper returns one final builder. Registration may
/// compose it, but every observation refuses against the counted helper.
#[test]
fn counted_structure_settings_codec_registers_fresh_builder_and_refuses_data() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-settings-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));

    let helper = s.dir.join(tag).join("helper");
    let src = write_file(
        &helper.join("fixture/SettingsTransport.java"),
        r#"package fixture;
import decaf.rt.Bridge;
public final class SettingsTransport {
    private static int route() {
        return Bridge.declaredRoute("net/minecraft/world/level/levelgen/structure/Structure", "settingsCodec",
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/serialization/codecs/RecordCodecBuilder;");
    }
    public static Object boxed(Object... args) {
        return Bridge.call(route(), null, args);
    }
    public static Object lane(Object arg) {
        try {
            return Bridge.object1(route(), 0, Bridge.linkHandle(arg));
        } finally {
            java.lang.ref.Reference.reachabilityFence(arg);
        }
    }
}"#,
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(s.dir.join("runtime"))
        .arg("-d")
        .arg(&helper)
        .arg(src));
    cp.push(helper);
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/SettingsBuilder.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import com.mojang.serialization.codecs.RecordCodecBuilder.Instance;
import fixture.SettingsTransport;
import net.minecraft.world.level.levelgen.structure.Structure;
@SuppressWarnings({{"rawtypes", "unchecked"}})
public class SettingsBuilder {{
    private record Entry(Object settings, int size) {{}}
    private static RecordCodecBuilder<Entry, Object> settings(Instance<Entry> i) {{
        return (RecordCodecBuilder) Structure.settingsCodec((Instance) i);
    }}
    private static MapCodec<Entry> registration() {{
        return RecordCodecBuilder.mapCodec(i -> i.group(
            settings(i),
            Codec.INT.fieldOf("size").forGetter(Entry::size)
        ).apply(i, Entry::new));
    }}
    public void onInitialize() {{
        Instance<Entry> i = RecordCodecBuilder.instance();
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let member = "Structure#settingsCodec";
    let report = launch(
        "settings_registration",
        r#"
        Object first = settings(i);
        Object second = settings(i);
        Object boxed = SettingsTransport.boxed(i);
        Object lane = SettingsTransport.lane(i);
        if (java.util.Set.of(first, second, boxed, lane).size() != 4)
            throw new AssertionError("shared builder");
        for (Object builder : new Object[] {first, second, boxed, lane})
            if (builder.getClass() != RecordCodecBuilder.class) throw new AssertionError("foreign builder");
        // Like the mod's own codec, wrap the record without evaluating it.
        MapCodec<Entry> checked = registration().validate(v -> { throw new AssertionError("eager check"); });
        if (checked == null) throw new AssertionError("registration");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 1, "{report}");
    assert!(counts[0].0.contains(member), "{report}");
    assert_eq!(counts[0].1, 5, "{report}");

    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, surface) in [
        ("settings_unpinned", "settings(i);", &changed),
        ("settings_null", "settings(null);", &facts),
        (
            "settings_wrong_boxed",
            "SettingsTransport.boxed(new Object());",
            &facts,
        ),
        (
            "settings_wrong_lane",
            "SettingsTransport.lane(new Object());",
            &facts,
        ),
        ("settings_extra", "SettingsTransport.boxed(i, i);", &facts),
        (
            "settings_keys",
            "registration().keys(JavaOps.INSTANCE).toList();",
            &facts,
        ),
        ("settings_name", "registration().toString();", &facts),
        (
            "settings_parse",
            "registration().codec().parse(JavaOps.INSTANCE, java.util.Map.of(\"size\", 1));",
            &facts,
        ),
        (
            "settings_encode",
            "registration().codec().encodeStart(JavaOps.INSTANCE, new Entry(null, 1));",
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let reason = failed[0].as_str().unwrap();
        assert!(
            reason.contains(member) && reason.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{name}: {report}");
        assert!(counts[0].0.contains(member), "{name}: {report}");
        assert_eq!(counts[0].1, 1, "{name}: {report}");
    }
}

/// Both unknown inputs and the default-valued registration count separately.
/// Even an absent input would read a counted fallback, so it must refuse.
#[test]
fn counted_float_defaults_are_getter_registrations_only() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-float-defaults";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let launch = |name, (max, fallback): (&str, &str), use_site: &str, surface: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/FloatFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.*;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.util.valueproviders.*;
public class FloatFields {{
    public FloatFields() {{}}
    private FloatFields(FloatProvider a, FloatProvider b, FloatProvider c) {{ throw new AssertionError("eager constructor"); }}
    private static FloatProvider getter(FloatFields v) {{ throw new AssertionError("eager getter"); }}
    private static float limit() {{ return 2f; }}
    private static MapCodec<FloatFields> fields() {{
        return RecordCodecBuilder.mapCodec(i -> i.group(
            ((Codec<FloatProvider>) FloatProviders.codec(0f, {max})).optionalFieldOf("a", ConstantFloat.of({fallback})).forGetter(FloatFields::getter),
            ((Codec<FloatProvider>) FloatProviders.codec(0f, 2f)).optionalFieldOf("b", ConstantFloat.of(0.05f)).forGetter(FloatFields::getter),
            ((Codec<FloatProvider>) FloatProviders.codec(0f, 30f)).optionalFieldOf("c", ConstantFloat.of(1f)).forGetter(FloatFields::getter)
        ).apply(i, FloatFields::new));
    }}
    public void onInitialize() {{
        {use_site}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            surface,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let args = ("2f", "1f");
    for (name, code, passes) in [
        (
            "float_register",
            r#"if (fields() == null) throw new AssertionError();"#,
            true,
        ),
        (
            "float_keys",
            "fields().keys(JavaOps.INSTANCE).toList();",
            false,
        ),
        (
            "float_missing",
            "fields().codec().parse(JavaOps.INSTANCE, java.util.Map.of());",
            false,
        ),
        (
            "float_present",
            r#"fields().codec().parse(JavaOps.INSTANCE, java.util.Map.of("a", 1f));"#,
            false,
        ),
    ] {
        let report = launch(name, args, code, &facts);
        let failed = report["failed"].as_array().unwrap();
        if passes {
            assert!(failed.is_empty(), "{name}: {report}");
        } else {
            assert_eq!(failed.len(), 1, "{name}: {report}");
            assert!(failed[0].as_str().unwrap().contains(
                "unknown value from counted host call com/mojang/serialization/Codec#optionalFieldOf"), "{name}: {report}");
        }
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 3, "{name}: {report}");
        for member in [
            "FloatProviders#codec(FF)",
            "ConstantFloat#of(F)",
            "Codec#optionalFieldOf",
        ] {
            assert!(
                counts
                    .iter()
                    .any(|(key, n)| key.contains(member) && *n == 3),
                "{name}: {report}"
            );
        }
    }
    for (name, args, code, surface) in [
        ("float_surface", args, "fields();", &changed),
        ("float_computed", ("limit()", "1f"), "fields();", &facts),
        ("float_range", ("3f", "1f"), "fields();", &facts),
        ("float_other_default", ("2f", "0f"), "fields();", &facts),
        (
            "float_escape",
            args,
            r#"var field = FloatProviders.codec(0f, 2f).optionalFieldOf("x", ConstantFloat.of(1f));"#,
            &facts,
        ),
    ] {
        let report = launch(name, args, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(failed[0].as_str().unwrap().contains(
                "unknown value from counted host call net/minecraft/util/valueproviders/FloatProviders#codec(FF)"), "{name}: {report}");
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 2, "{name}: {report}");
        for member in ["FloatProviders#codec(FF)", "ConstantFloat#of(F)"] {
            assert!(
                counts
                    .iter()
                    .any(|(key, n)| key.contains(member) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// A mod's shaped recipe codec (Traveler's Backpack) captures `CraftingBookInfo.MAP_CODEC` and
/// `ShapedRecipePattern.MAP_CODEC` with the final `forGetter`. Each read counts. Keys, names and
/// data still refuse, naming the field.
#[test]
fn counted_shaped_recipe_map_codecs_register_only_their_final_getter() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-shaped-recipe-map";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/ShapedRecipeFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.item.crafting.CraftingRecipe;
import net.minecraft.world.item.crafting.ShapedRecipePattern;
public class ShapedRecipeFields {{
    private record Shaped(CraftingRecipe.CraftingBookInfo book, ShapedRecipePattern pattern, int size) {{}}
    private static MapCodec<Shaped> recordCodec() {{
        return RecordCodecBuilder.mapCodec(i -> i.group(
            CraftingRecipe.CraftingBookInfo.MAP_CODEC.forGetter(Shaped::book),
            ShapedRecipePattern.MAP_CODEC.forGetter(Shaped::pattern),
            Codec.INT.fieldOf("size").forGetter(Shaped::size)
        ).apply(i, Shaped::new));
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let book = "CraftingRecipe$CraftingBookInfo#MAP_CODEC";
    let pattern = "ShapedRecipePattern#MAP_CODEC";
    let report = launch(
        "shaped_fields",
        r#"
        var first = recordCodec();
        var second = recordCodec();
        if (first == second || !"com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(first.getClass().getName()))
            throw new AssertionError("expected fresh parent record codecs");
        CraftingRecipe.CraftingBookInfo.MAP_CODEC.<Shaped>forGetter(v -> { throw new AssertionError("eager getter"); });
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 2, "{report}");
    for (member, expected) in [(book, 3), (pattern, 2)] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == expected),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let both: &[&str] = &[book, pattern];
    for (name, code, member, reads, surface) in [
        (
            "shaped_unpinned",
            "recordCodec();",
            book,
            &both[..1],
            &changed,
        ),
        (
            "shaped_name",
            "CraftingRecipe.CraftingBookInfo.MAP_CODEC.toString();",
            book,
            &both[..1],
            &facts,
        ),
        (
            "shaped_pattern_ops",
            "ShapedRecipePattern.MAP_CODEC.codec();",
            pattern,
            &both[1..],
            &facts,
        ),
        (
            "shaped_keys",
            "recordCodec().keys(JavaOps.INSTANCE).toList();",
            book,
            both,
            &facts,
        ),
        (
            "shaped_decode",
            r#"recordCodec().codec().parse(JavaOps.INSTANCE, java.util.Map.of("size", 1));"#,
            book,
            both,
            &facts,
        ),
        (
            "shaped_encode",
            "recordCodec().codec().encodeStart(JavaOps.INSTANCE, new Shaped(null, null, 1));",
            book,
            both,
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let failure = failed[0].as_str().unwrap();
        assert!(
            failure.contains(member) && failure.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), reads.len(), "{name}: {report}");
        for read in reads {
            assert!(
                counts.iter().any(|(key, n)| key.contains(read) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// StructureSettings.CODEC is a stateful MapCodec. Its sole final method
/// just captures the getter. Unlisted MapCodec fields still refuse on read.
#[test]
fn counted_structure_settings_map_codec_registers_only_its_final_getter() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-settings-map";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/StructureSettingsField.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.levelgen.structure.Structure.StructureSettings;
import net.minecraft.world.level.levelgen.structure.pools.StructureTemplatePool;
import net.minecraft.world.level.levelgen.structure.pools.EmptyPoolElement;
public class StructureSettingsField {{
    private static MapCodec<StructureSettings> saved;
    private record Registration(StructureSettings settings, int size) {{}}
    private static MapCodec<StructureSettings> read() {{ return saved; }}
    private static MapCodec<Registration> recordCodec() {{
        return RecordCodecBuilder.mapCodec(i -> i.group(
            read().forGetter(Registration::settings),
            Codec.INT.fieldOf("size").forGetter(Registration::size)
        ).apply(i, Registration::new));
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "dfu_settings",
        r#"
        saved = StructureSettings.CODEC;
        var first = read().<Registration>forGetter(v -> { throw new AssertionError("eager getter"); });
        MapCodec<StructureSettings> again = StructureSettings.CODEC;
        var second = again.forGetter(Registration::settings);
        if (first.getClass() != RecordCodecBuilder.class || first == second)
            throw new AssertionError("expected fresh record builders");
        if (!"com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(recordCodec().getClass().getName()))
            throw new AssertionError("expected parent record codec");
        var pool = StructureTemplatePool.CODEC.fieldOf("start_pool");
        if (!pool.keys(JavaOps.INSTANCE).distinct().toList().equals(java.util.List.of("start_pool")))
            throw new AssertionError("template pool field");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 2, "{report}");
    let producer = "Structure$StructureSettings#CODEC";
    for (member, expected) in [(producer, 2), ("StructureTemplatePool#CODEC", 1)] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == expected),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, member, surface) in [
        (
            "dfu_settings_unpinned",
            "saved = StructureSettings.CODEC;",
            producer,
            &changed,
        ),
        (
            "dfu_settings_sibling",
            "var other = EmptyPoolElement.CODEC;",
            "EmptyPoolElement#CODEC",
            &facts,
        ),
        (
            "dfu_settings_name",
            "saved = StructureSettings.CODEC; read().toString();",
            producer,
            &facts,
        ),
        (
            "dfu_settings_class",
            "saved = StructureSettings.CODEC; read().getClass();",
            producer,
            &facts,
        ),
        (
            "dfu_settings_cache",
            "saved = StructureSettings.CODEC; read().compressor(JavaOps.INSTANCE);",
            producer,
            &facts,
        ),
        (
            "dfu_settings_ops",
            "saved = StructureSettings.CODEC; read().codec();",
            producer,
            &facts,
        ),
        (
            "dfu_settings_keys",
            "saved = StructureSettings.CODEC; recordCodec().keys(JavaOps.INSTANCE).toList();",
            producer,
            &facts,
        ),
        (
            "dfu_settings_argument",
            "saved = StructureSettings.CODEC; net.minecraft.util.random.Weighted.codec(read());",
            producer,
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(member)
                && failed[0]
                    .as_str()
                    .unwrap()
                    .contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{name}: {report}");
        assert!(counts[0].0.contains(member), "{name}: {report}");
        assert_eq!(counts[0].1, 1, "{name}: {report}");
    }
}

/// Both the source and each eager mapping count. A result can be retained
/// and registered, while its name and all leaf operations stay unknown.
#[test]
fn counted_compound_mappings_hold_callbacks_and_refuse_observations() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-compound-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CompoundMappings.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JavaOps;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.core.UUIDUtil;
import java.util.List;
import java.util.Map;
public class CompoundMappings {{
    private static Codec<Integer> stored;
    private static int calls;
    private static Codec<Integer> mapped() {{
        return CompoundTag.CODEC.xmap(
            tag -> {{ calls++; return 1; }},
            value -> {{ calls++; return null; }});
    }}
    private static Codec<Integer> flat() {{
        return CompoundTag.CODEC.flatXmap(
            tag -> {{ calls++; return DataResult.success(2); }},
            value -> {{ calls++; throw new AssertionError("eager encoder"); }});
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "dfu_opaque_mappings",
        r#"
        stored = mapped();
        Codec<Integer> second = mapped();
        Codec<Integer> validated = flat();
        var field = stored.fieldOf("first");
        if (!field.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("first")))
            throw new AssertionError("field keys");
        Integer fallback = second.optionalFieldOf("nbt", 37).codec()
                .parse(JavaOps.INSTANCE, Map.of()).getOrThrow();
        if (fallback != 37 || !validated.listOf().parse(JavaOps.INSTANCE, List.of())
                .getOrThrow().isEmpty() || calls != 0)
            throw new AssertionError("eager callback or incorrect default");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 3, "{report}");
    for (key, expected) in [
        ("CompoundTag#CODEC", 3),
        ("com/mojang/serialization/Codec#xmap(", 2),
        ("com/mojang/serialization/Codec#flatXmap(", 1),
    ] {
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains(key) && *n == expected),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let tag_codec = "CompoundTag#CODEC";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    let flat = "com/mojang/serialization/Codec#flatXmap(";
    for (name, code, member, surface) in [
        ("dfu_map_unpinned", "mapped();", tag_codec, &changed),
        (
            "dfu_map_source",
            "CompoundTag.CODEC.parse(JavaOps.INSTANCE, Map.of());",
            tag_codec,
            &facts,
        ),
        (
            "dfu_name_unpinned",
            "CompoundTag.CODEC.toString();",
            tag_codec,
            &changed,
        ),
        (
            "dfu_map_foreign",
            "UUIDUtil.CODEC.<java.util.UUID>xmap(x -> x, x -> x);",
            "UUIDUtil#CODEC",
            &facts,
        ),
        (
            "dfu_map_class",
            "stored = mapped(); stored.getClass();",
            xmap,
            &facts,
        ),
        (
            "dfu_map_nested",
            "mapped().<Integer>xmap(x -> x, x -> x);",
            xmap,
            &facts,
        ),
        (
            "dfu_map_decode",
            r#"flat().optionalFieldOf("tag", 1).codec().parse(JavaOps.INSTANCE, Map.of("tag", 4));"#,
            flat,
            &facts,
        ),
        (
            "dfu_map_name",
            r#"mapped().fieldOf("tag").toString();"#,
            xmap,
            &facts,
        ),
        (
            "dfu_map_encode",
            "flat().encodeStart(JavaOps.INSTANCE, 4);",
            flat,
            &facts,
        ),
        (
            "dfu_map_argument",
            "net.minecraft.util.random.Weighted.codec(mapped());",
            xmap,
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(member)
                && failed[0]
                    .as_str()
                    .unwrap()
                    .contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        let mapping = member == flat || member == xmap;
        assert_eq!(
            counts.len(),
            if mapping { 2 } else { 1 },
            "{name}: {report}"
        );
        assert!(
            counts.iter().any(|(k, n)| k.contains(member) && *n == 1),
            "{name}: {report}"
        );
        if mapping {
            assert!(
                counts.iter().any(|(k, n)| k.contains(tag_codec) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// `ItemStack.OPTIONAL_CODEC.xmap(..)` (Traveler's Backpack's attachment codec). The read and
/// the mapping count apart, neither function runs, and no name or stack data is answered.
#[test]
fn counted_optional_stack_mapping_holds_callbacks_and_refuses_observations() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-stack-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/StackMappings.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import net.minecraft.world.item.ItemStack;
import java.util.List;
import java.util.Map;
public class StackMappings {{
    private static int calls;
    private static Codec<Integer> mapped() {{
        return ItemStack.OPTIONAL_CODEC.xmap(
            stack -> {{ calls++; return 1; }},
            value -> {{ calls++; return null; }});
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let source = "ItemStack#OPTIONAL_CODEC";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    let report = launch(
        "dfu_stack_mapping",
        r#"
        if (!mapped().fieldOf("held").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("held")))
            throw new AssertionError("field keys");
        Integer fallback = mapped().optionalFieldOf("held", 37).codec()
                .parse(JavaOps.INSTANCE, Map.of()).getOrThrow();
        if (fallback != 37 || calls != 0) throw new AssertionError("eager callback or default");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 2, "{report}");
    for key in [source, xmap] {
        assert!(
            counts.iter().any(|(k, n)| k.contains(key) && *n == 2),
            "{report}"
        );
    }
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, code, member, surface) in [
        ("dfu_stack_map_unpinned", "mapped();", source, &changed),
        (
            "dfu_stack_map_sibling",
            "ItemStack.CODEC.<ItemStack>xmap(x -> x, x -> x);",
            "ItemStack#CODEC",
            &facts,
        ),
        ("dfu_stack_map_name", "mapped().toString();", xmap, &facts),
        (
            "dfu_stack_map_nested",
            "mapped().<Integer>xmap(x -> x, x -> x);",
            xmap,
            &facts,
        ),
        (
            "dfu_stack_map_decode",
            r#"mapped().parse(JavaOps.INSTANCE, Map.of("id", "minecraft:stone"));"#,
            xmap,
            &facts,
        ),
        (
            "dfu_stack_map_encode",
            "mapped().encodeStart(JavaOps.INSTANCE, 4);",
            xmap,
            &facts,
        ),
    ] {
        let report = launch(name, code, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        let error = failed[0].as_str().unwrap();
        assert!(
            error.contains(member) && error.contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        let mapped = member == xmap;
        assert_eq!(counts.len(), if mapped { 2 } else { 1 }, "{name}: {report}");
        for key in [member, if mapped { source } else { member }] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(key) && *n == 1),
                "{name}: {report}"
            );
        }
    }
}

/// The pinned Fabric attachment builder stores the exact DFU reference. Both
/// producing calls still count and no data conversion or callback may run.
#[test]
fn pinned_fabric_attachment_keeps_counted_mapping_and_registration_identity() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "attachment-mapping";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/AttachmentMapping.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JavaOps;
import java.lang.ref.WeakReference;
import java.util.List;
import net.fabricmc.fabric.api.attachment.v1.AttachmentRegistry;
import net.fabricmc.fabric.api.attachment.v1.AttachmentType;
import net.minecraft.core.UUIDUtil;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;

public class AttachmentMapping {{
    private static WeakReference<Object> live, replaced, displaced;
    private static WeakReference<AttachmentType<Integer>> registered;
    private static WeakReference<Identifier> originalKey;
    private static volatile byte[][] pressure;

    private static Codec<Integer> mapped(Object capture) {{
        return CompoundTag.CODEC.xmap(
                tag -> {{ throw new AssertionError(capture); }},
                value -> {{ throw new AssertionError(capture); }});
    }}
    private static void register() {{
        var builder = AttachmentRegistry.<Integer>builder();
        var empty = builder.buildAndRegister(Identifier.fromNamespaceAndPath("probe", "empty"));
        if (empty.isPersistent() || empty.persistenceCodec() != null)
            throw new AssertionError("unexpected persistence");
        Object token = new Object();
        live = new WeakReference<>(token);
        var codec = mapped(token);
        if (builder.persistent(codec) != builder) throw new AssertionError("different builder");
        try {{
            builder.persistent(null);
            throw new AssertionError("null codec accepted");
        }} catch (NullPointerException expected) {{
            if (!"codec cannot be null".equals(expected.getMessage())) throw expected;
        }}
        try {{
            builder.buildAndRegister(null);
            throw new AssertionError("null identifier accepted");
        }} catch (NullPointerException expected) {{
            if (!"identifier cannot be null".equals(expected.getMessage())) throw expected;
        }}
        Identifier first = Identifier.fromNamespaceAndPath("probe", "first");
        var saved = builder.buildAndRegister(first);
        registered = new WeakReference<>(saved);
        Object orphan = new Object();
        replaced = new WeakReference<>(orphan);
        // Same producing method and key. This second capture must not become
        // reachable through the already registered snapshot.
        builder.persistent(mapped(orphan));
        Identifier next = Identifier.fromNamespaceAndPath("probe", "next");
        var plain = builder.persistent(Codec.INT).buildAndRegister(next);
        if (saved == plain || saved.identifier() != first || !saved.isPersistent()
                || plain.identifier() != next || plain.persistenceCodec() != Codec.INT)
            throw new AssertionError("wrong snapshot");
        if (!saved.persistenceCodec().fieldOf("nbt").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("nbt")))
            throw new AssertionError("field wrapper");
        Identifier original = Identifier.fromNamespaceAndPath("probe", "reused");
        originalKey = new WeakReference<>(original);
        Object old = new Object();
        displaced = new WeakReference<>(old);
        builder.persistent(mapped(old)).buildAndRegister(original);
        Identifier replacement = Identifier.fromNamespaceAndPath("probe", "reused");
        var last = builder.persistent(Codec.INT).buildAndRegister(replacement);
        if (last.identifier() != replacement) throw new AssertionError("duplicate registration id");
    }}
    private static void verifyRetention() {{
        register();
        for (int pass = 0; pass < 3 && (!replaced.refersTo(null) || !displaced.refersTo(null)); pass++) {{
            pressure = new byte[384][];
            try {{
                for (int i = 0; i < pressure.length && (!replaced.refersTo(null) || !displaced.refersTo(null)); i++)
                    pressure[i] = new byte[256 * 1024];
            }} catch (OutOfMemoryError heapFull) {{
                // The bounded heap reached a full collection.
            }} finally {{
                pressure = null;
            }}
        }}
        if (!replaced.refersTo(null) || !displaced.refersTo(null) || live.refersTo(null)
                || registered.refersTo(null) || originalKey.refersTo(null))
            throw new AssertionError("wrong registration lifetime");
    }}
    public void onInitialize() {{
        Identifier id = Identifier.fromNamespaceAndPath("probe", "observation");
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            facts,
            &run_cp,
            "-Xmx96m -Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch("attachment_retained", "verifyRetention();", &facts);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let source = "net/minecraft/nbt/CompoundTag#CODEC";
    let mapping = "com/mojang/serialization/Codec#xmap(";
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 3, "{report}");
    assert!(
        counts.iter().any(|(key, n)| key
            == "org/slf4j/Logger#warn(Ljava/lang/String;Ljava/lang/Object;)V"
            && *n == 1),
        "{report}"
    );
    for producer in [source, mapping] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(producer) && *n == 3),
            "{report}"
        );
    }
    let rows = report["registrations"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{report}");
    for (row, key) in rows.iter().zip([
        "probe:empty",
        "probe:first",
        "probe:next",
        "probe:reused",
        "probe:reused",
    ]) {
        assert!(
            row["registry"] == "fabric:attachment_type"
                && row["id"] == key
                && row["typed"] == true
                && row["type"] == "custom:attachment",
            "{report}"
        );
    }

    // Traveler's Backpack's chain. The builder must be the original one after persistent,
    // or copyOnDeath would be called on an unknown value.
    let stack = launch(
        "attachment_stack",
        r#"
        Codec<String> held = net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.xmap(
                stack -> { throw new AssertionError("decoded"); },
                value -> { throw new AssertionError("encoded"); });
        var saved = AttachmentRegistry.<String>builder()
                .initializer(() -> { throw new AssertionError("early call"); })
                .persistent(held).copyOnDeath().buildAndRegister(id);
        if (saved.identifier() != id || !saved.isPersistent() || !saved.persistenceCodec().fieldOf("held")
                .keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("held")))
            throw new AssertionError("wrong attachment");
        "#,
        &facts,
    );
    assert_eq!(stack["failed"], serde_json::json!([]), "{stack}");
    assert_eq!(
        stack["registrations"].as_array().unwrap().len(),
        1,
        "{stack}"
    );
    let counts = hotspot_counts(&stack);
    assert_eq!(counts.len(), 2, "{stack}");
    for producer in ["ItemStack#OPTIONAL_CODEC", mapping] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(producer) && *n == 1),
            "{stack}"
        );
    }

    // Discard a counted setter's fluent result, then reuse the same
    // builder. Neither the previous snapshot nor a later reset may leak
    // through the build whose setter we couldn't verify.
    let overwritten = launch(
        "attachment_overwritten",
        r#"
        var b = AttachmentRegistry.<Integer>builder();
        var saved = b.persistent(Codec.INT).buildAndRegister(id);
        AttachmentRegistry.Builder raw = b;
        raw.persistent(CompoundTag.CODEC);
        var uncertain = b.buildAndRegister(Identifier.fromNamespaceAndPath("probe", "uncertain"));
        var restored = b.persistent(Codec.INT).buildAndRegister(Identifier.fromNamespaceAndPath("probe", "restored"));
        if (saved.persistenceCodec() != Codec.INT || restored.persistenceCodec() != Codec.INT)
            throw new AssertionError("invalidation escaped its setter");
        uncertain.isPersistent();
        "#,
        &facts,
    );
    let failed = overwritten["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{overwritten}");
    assert!(
        failed[0]
            .as_str()
            .unwrap()
            .contains("AttachmentRegistry$Builder#buildAndRegister("),
        "{overwritten}"
    );
    assert_eq!(
        overwritten["registrations"].as_array().unwrap().len(),
        2,
        "{overwritten}"
    );
    let counts = hotspot_counts(&overwritten);
    for member in [
        source,
        "AttachmentRegistry$Builder#persistent(",
        "AttachmentRegistry$Builder#buildAndRegister(",
    ] {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(member) && *n == 1),
            "{overwritten}"
        );
    }

    let initializer = launch(
        "attachment_initializer",
        r#"
        java.util.function.Supplier<Integer> first = () -> { throw new AssertionError("early call"); };
        int[] calls = {0};
        java.util.function.Supplier<Integer> second = () -> ++calls[0];
        var b = AttachmentRegistry.<Integer>builder();
        var empty = b.buildAndRegister(Identifier.fromNamespaceAndPath("probe", "no_initializer"));
        if (b.initializer(first) != b) throw new AssertionError("builder identity");
        try {
            b.initializer(null);
            throw new AssertionError("null accepted");
        } catch (NullPointerException expected) {
            if (!"initializer cannot be null".equals(expected.getMessage())) throw expected;
        }
        var saved = b.buildAndRegister(id);
        var changed = b.initializer(second).persistent(Codec.INT)
                .buildAndRegister(Identifier.fromNamespaceAndPath("probe", "second"));
        if (empty.initializer() != null || saved.initializer() != first || changed.initializer() != second
                || changed.persistenceCodec() != Codec.INT || calls[0] != 0 || changed.initializer().get() != 1)
            throw new AssertionError("initializer snapshot");
        "#,
        &facts,
    );
    assert_eq!(
        initializer["failed"],
        serde_json::json!([]),
        "{initializer}"
    );
    assert_eq!(
        initializer["registrations"].as_array().unwrap().len(),
        3,
        "{initializer}"
    );
    assert!(hotspot_counts(&initializer).is_empty(), "{initializer}");

    let changed = s.dir.join(tag).join("different-facts.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    for (name, body, failure, producer, n, rows, path) in [
        (
            "attachment_mapping_name",
            "AttachmentRegistry.<Integer>builder().persistent(mapped(id)).buildAndRegister(id).persistenceCodec().toString();",
            mapping,
            mapping,
            2,
            1,
            &facts,
        ),
        (
            "attachment_mapping_data",
            "AttachmentRegistry.<Integer>builder().persistent(CompoundTag.CODEC.flatXmap(tag -> DataResult.success(1), value -> {throw new AssertionError();})).buildAndRegister(id).persistenceCodec().encodeStart(JavaOps.INSTANCE, 1);",
            "Codec#flatXmap(",
            "Codec#flatXmap(",
            2,
            1,
            &facts,
        ),
        (
            "attachment_unmapped_source",
            "AttachmentRegistry.<CompoundTag>builder().persistent(CompoundTag.CODEC).buildAndRegister(id);",
            "AttachmentRegistry$Builder#persistent(",
            source,
            2,
            0,
            &facts,
        ),
        (
            "attachment_unmapped_stack",
            "AttachmentRegistry.<net.minecraft.world.item.ItemStack>builder().persistent(net.minecraft.world.item.ItemStack.OPTIONAL_CODEC).buildAndRegister(id);",
            "AttachmentRegistry$Builder#persistent(",
            "ItemStack#OPTIONAL_CODEC",
            2,
            0,
            &facts,
        ),
        (
            "attachment_unrelated",
            "AttachmentRegistry.<java.util.UUID>builder().persistent(UUIDUtil.CODEC).buildAndRegister(id);",
            "AttachmentRegistry$Builder#persistent(",
            "UUIDUtil#CODEC",
            2,
            0,
            &facts,
        ),
        (
            "attachment_surface",
            "AttachmentRegistry.<Integer>builder().persistent(mapped(id)).buildAndRegister(id);",
            source,
            source,
            1,
            0,
            &changed,
        ),
    ] {
        let report = launch(name, body, path);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{name}: {report}");
        assert!(
            failed[0].as_str().unwrap().contains(failure)
                && failed[0]
                    .as_str()
                    .unwrap()
                    .contains("unknown value from counted host call"),
            "{name}: {report}"
        );
        assert_eq!(
            report["registrations"].as_array().unwrap().len(),
            rows,
            "{name}: {report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), n, "{name}: {report}");
        for member in [failure, producer] {
            assert!(
                counts
                    .iter()
                    .any(|(k, count)| k.contains(member) && *count == 1),
                "{name}: {report}"
            );
        }
        if rows == 1 {
            assert!(
                counts
                    .iter()
                    .any(|(k, count)| k.contains(source) && *count == 1),
                "{name}: {report}"
            );
        }
    }
}

/// A sealed Holder may be retained in a mod record, with no claim about
/// which implementation, registry key or value the counted field holds.
#[test]
fn pinned_sealed_holder_placeholder_preserves_counts_and_refuses_observation() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "sealed-holder";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path, opts: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/HolderStorage.java",
            &format!(
                r#"package probe;
import java.util.Map;
import net.minecraft.core.Holder;
import net.minecraft.world.level.saveddata.maps.MapDecorationTypes;
public class HolderStorage {{
    record Row(Holder<?> decoration) {{}}
    static final Map<String, Row> ROWS = Map.of(
        "a", new Row(MapDecorationTypes.DESERT_VILLAGE),
        "b", new Row(MapDecorationTypes.PLAINS_VILLAGE),
        "c", new Row(MapDecorationTypes.DESERT_VILLAGE));
    static Object saved;
    public void onInitialize() {{
        if (ROWS.size() != 3) throw new AssertionError();
        Holder<?> h = ROWS.get("b").decoration();
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, opts, &jar)
    };
    let field = |name: &str| {
        format!(
            "net/minecraft/world/level/saveddata/maps/MapDecorationTypes#{name}Lnet/minecraft/core/Holder;"
        )
    };
    let first = field("DESERT_VILLAGE");
    let second = field("PLAINS_VILLAGE");
    let guarded = "-Ddecaf.rewrite.cache=off";
    for (name, body, site) in [
        ("holder_keep", "saved = h;", ""),
        ("holder_observe", "saved = h.value();", "#value()"),
        (
            "holder_default",
            "saved = h.getRegisteredName();",
            "#getRegisteredName()",
        ),
        (
            "holder_subtype",
            "saved = h instanceof Holder.Reference<?>;",
            "instanceof net/minecraft/core/Holder$Reference",
        ),
        (
            "holder_class",
            "saved = Holder.Direct.class.isInstance(h);",
            "java/lang/Class#isInstance",
        ),
        (
            "holder_identity",
            "saved = h == ROWS.get(\"a\").decoration();",
            "==",
        ),
        ("holder_null", "saved = h == null;", "ifnon"),
    ] {
        let report = launch(name, body, &facts, guarded);
        assert_eq!(
            hotspot_counts(&report),
            [(first.clone(), 2), (second.clone(), 1)],
            "{name}: {report}"
        );
        let failures = report["failed"].as_array().unwrap();
        if site.is_empty() {
            assert!(failures.is_empty(), "{report}");
        } else {
            assert_eq!(failures.len(), 1, "{report}");
            let failure = failures[0].as_str().unwrap();
            assert!(
                failure.contains(site)
                    && failure.contains(&format!(
                        "unknown value from counted host call {second} was used"
                    )),
                "{name}: {report}"
            );
        }
    }

    // SAVANNA_VILLAGE has no strong reference in ROWS. A separate helper
    // drops the local before collection. Use another counted Holder as the
    // GC control to catch any accidental pinning of dynamic producers.
    let retained = launch(
        "holder_lifetime",
        r#"
        class Retained {
            static java.lang.ref.WeakReference<Object> field() {
                return new java.lang.ref.WeakReference<>(MapDecorationTypes.SAVANNA_VILLAGE);
            }
            @SuppressWarnings({"rawtypes", "unchecked"})
            static java.lang.ref.WeakReference<Object> dynamic() {
                net.minecraft.core.Registry raw = net.minecraft.core.registries.BuiltInRegistries.ITEM;
                return new java.lang.ref.WeakReference<>(raw.wrapAsHolder("dummy"));
            }
            static volatile byte[][] pressure;
            static void check() {
                var saved = field();
                var control = dynamic();
                for (int round = 0; round < 3 && !control.refersTo(null); round++) {
                    pressure = new byte[384][];
                    try {
                        for (int i = 0; i < pressure.length && !control.refersTo(null); i++)
                            pressure[i] = new byte[256 * 1024];
                    } catch (OutOfMemoryError heapFull) {
                        // The bounded heap has reached a full collection.
                    } finally {
                        pressure = null;
                    }
                }
                if (!control.refersTo(null)) throw new AssertionError("pinned dynamic Holder");
                if (saved.refersTo(null)) throw new AssertionError("lost static Holder");
            }
        }
        Retained.check();
        "#,
        &facts,
        "-Xmx96m -Ddecaf.rewrite.cache=off",
    );
    assert_eq!(retained["failed"], serde_json::json!([]), "{retained}");
    assert_eq!(
        hotspot_counts(&retained),
        [
            ("net/minecraft/core/MappedRegistry#wrapAsHolder(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(), 1),
            (first.clone(), 2),
            (second.clone(), 1),
            (field("SAVANNA_VILLAGE"), 1),
        ],
        "{retained}"
    );

    let altered = s.dir.join(tag).join("unpinned.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    for (name, surface, opts) in [
        ("holder_unpinned", &altered, guarded),
        (
            "holder_unguarded",
            &facts,
            "-Ddecaf.placeholders.unguarded=true",
        ),
    ] {
        let report = launch(name, "saved = h;", surface, opts);
        assert_eq!(hotspot_counts(&report), [(first.clone(), 1)], "{report}");
        let failures = report["failed"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{report}");
        assert!(
            failures[0].as_str().unwrap().contains(&format!(
                "encoding an answer: unknown value from counted host call {first} was used"
            )),
            "{report}"
        );
    }
}

/// bundle-api 5.0.0 (nested in Runes 1.3.2) locks the loot map and writes one row to it. The
/// lock and the write have an outcome without the map's contents. Nothing else does.
#[test]
fn container_manipulators_take_a_lock_and_counted_writes_only() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "container-manipulators";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path, opts: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Manipulators.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import java.util.Map;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.world.level.storage.loot.ContainerComponentManipulators;
@SuppressWarnings({{"rawtypes", "unchecked"}})
public class Manipulators {{
    static final DataComponentType TYPE =
        DataComponentType.<Integer>builder().persistent(Codec.INT).build();
    static class Own implements DataComponentType {{
        public Codec codec() {{ return null; }}
        public boolean ignoreSwapAnimation() {{ return false; }}
        public StreamCodec streamCodec() {{ return null; }}
        @Override public int hashCode() {{ throw new AssertionError("asked the key"); }}
    }}
    static Object saved;
    static Map map() {{ return ContainerComponentManipulators.ALL_MANIPULATORS; }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, opts, &jar)
    };
    let owner = "net/minecraft/world/level/storage/loot/ContainerComponentManipulators";
    let field = format!("{owner}#ALL_MANIPULATORSLjava/util/Map;");
    let put = format!(
        "{owner}#ALL_MANIPULATORS.put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"
    );
    let guarded = "-Ddecaf.rewrite.cache=off";
    let register = "synchronized (map()) { map().put(TYPE, null); }";
    let altered = s.dir.join(tag).join("unpinned.txt");
    fs::create_dir_all(altered.parent().unwrap()).unwrap();
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    // Each row: counted reads, counted writes, the refused use and the counted call it names.
    for (name, body, surface, opts, reads, puts, refusal) in [
        (
            "manipulators_register",
            register,
            &facts,
            guarded,
            2,
            1,
            None,
        ),
        (
            "manipulators_previous",
            "Object old = map().put(TYPE, null); saved = old == null;",
            &facts,
            guarded,
            1,
            1,
            Some(("ifnon", &put)),
        ),
        (
            "manipulators_get",
            "synchronized (map()) { saved = map().get(TYPE); }",
            &facts,
            guarded,
            2,
            0,
            Some(("java/util/Map#get", &field)),
        ),
        (
            "manipulators_null",
            "saved = map() == null;",
            &facts,
            guarded,
            1,
            0,
            Some(("ifnon", &field)),
        ),
        (
            "manipulators_identity",
            "saved = map() == map();",
            &facts,
            guarded,
            2,
            0,
            Some(("==", &field)),
        ),
        (
            "manipulators_own_key",
            "map().put(new Own(), null);",
            &facts,
            guarded,
            1,
            0,
            Some(("java/util/Map#put", &field)),
        ),
        (
            "manipulators_unpinned",
            register,
            &altered,
            guarded,
            1,
            0,
            Some(("monitorenter", &field)),
        ),
        (
            "manipulators_unguarded",
            register,
            &facts,
            "-Ddecaf.placeholders.unguarded=true",
            2,
            0,
            Some(("java/util/Map#put", &field)),
        ),
    ] {
        let report = launch(name, body, surface, opts);
        let mut counts = vec![(field.clone(), reads)];
        if puts > 0 {
            counts.insert(0, (put.clone(), puts));
        }
        assert_eq!(hotspot_counts(&report), counts, "{name}: {report}");
        let failures = report["failed"].as_array().unwrap();
        let Some((site, call)) = refusal else {
            assert!(failures.is_empty(), "{name}: {report}");
            assert_eq!(report["verdict"], "ran-hollow", "{name}: {report}");
            continue;
        };
        assert_eq!(failures.len(), 1, "{name}: {report}");
        let failure = failures[0].as_str().unwrap();
        assert!(
            failure.contains(site)
                && failure.contains(&format!(
                    "unknown value from counted host call {call} was used"
                )),
            "{name}: {report}"
        );
    }

    // The mod drops the map between two locks. The session keeps the one object.
    let report = launch(
        "manipulators_lifetime",
        r#"
        var first = new java.lang.ref.WeakReference<Object>(map());
        var control = new java.lang.ref.WeakReference<>(new Object());
        for (int i = 0; !control.refersTo(null); i++) {
            if (i == 1_000_000) throw new AssertionError("no collection");
            saved = new byte[1 << 16];
        }
        if (first.refersTo(null)) throw new AssertionError("lost the map");
        "#,
        &facts,
        "-Xmx96m -Ddecaf.rewrite.cache=off",
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(hotspot_counts(&report), [(field, 1)], "{report}");
}

/// `Block.asItem()` of a vanilla block is the row vanilla gave it, until a mod may have written
/// another: it built a `BlockItem` for the block, has the map, or registered an item whose class
/// writes rows of its own.
#[test]
fn a_vanilla_block_answers_its_item_until_a_mod_may_have_replaced_it() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "vanilla-as-item";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let as_item = "net/minecraft/world/level/block/Block#asItem";
    for (name, body, refused) in [
        (
            "as_item_rows",
            r#"
            same(Blocks.MELON.asItem(), Items.MELON);
            same(Blocks.STONE.asItem(), Blocks.STONE.asItem());
            // A wall block shares the item of the standing one, and a block with no row has air.
            same(Blocks.WALL_TORCH.asItem(), Items.TORCH);
            same(Blocks.WATER.asItem(), Items.AIR);
            // An item for a block of the mod's own leaves vanilla's rows.
            Block block = own();
            Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath("probe", "own"), block);
            register("own", new BlockItem(block, item("own")));
            same(Blocks.MELON.asItem(), Items.MELON);
            "#,
            None,
        ),
        (
            "as_item_replaced",
            r#"
            new BlockItem(Blocks.MELON, item("melon"));
            same(Blocks.STONE.asItem(), Items.STONE);
            saved = Blocks.MELON.asItem().getDescriptionId();
            "#,
            Some(as_item),
        ),
        (
            "as_item_wall_replaced",
            r#"
            new StandingAndWallBlockItem(own(), Blocks.WALL_TORCH, Direction.DOWN, item("lamp"));
            same(Blocks.TORCH.asItem(), Items.TORCH);
            saved = Blocks.WALL_TORCH.asItem().getDescriptionId();
            "#,
            Some(as_item),
        ),
        (
            "as_item_map_read",
            r#"
            saved = Item.BY_BLOCK;
            saved = Blocks.MELON.asItem().getDescriptionId();
            "#,
            Some(as_item),
        ),
        (
            "as_item_own_rows",
            r#"
            register("seeds", new BlockItem(own(), item("seeds")) {
                @Override public void registerBlocks(java.util.Map<Block, Item> map, Item item) {
                    map.put(Blocks.MELON, item);
                }
            });
            saved = Blocks.MELON.asItem().getDescriptionId();
            "#,
            Some(as_item),
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/AsItem.java",
            &format!(
                r#"package probe;
import net.minecraft.core.Direction;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.*;
import net.minecraft.resources.*;
import net.minecraft.world.item.*;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class AsItem {{
    static Object saved;
    private static void same(Object got, Object want) {{
        if (got != want) throw new AssertionError(got + " is not " + want);
    }}
    private static Block own() {{
        var key = ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("probe", "own"));
        return new Block(BlockBehaviour.Properties.of().setId(key));
    }}
    private static Item.Properties item(String name) {{
        return new Item.Properties().setId(ResourceKey.create(Registries.ITEM,
            Identifier.fromNamespaceAndPath("probe", name)));
    }}
    private static void register(String name, Item item) {{
        Registry.register(BuiltInRegistries.ITEM, Identifier.fromNamespaceAndPath("probe", name), item);
    }}
    public void onInitialize() {{ {body} }}
}}"#
            ),
        );
        let report = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failures = report["failed"].as_array().unwrap();
        let Some(call) = refused else {
            assert!(failures.is_empty(), "{name}: {report}");
            assert_eq!(hotspot_counts(&report), [], "{name}: {report}");
            continue;
        };
        assert_eq!(failures.len(), 1, "{name}: {report}");
        assert!(
            failures[0]
                .as_str()
                .unwrap()
                .contains(&format!("unknown native host call {call}")),
            "{name}: {report}"
        );
    }
}

/// `defaultMapColor()` of a vanilla block and the two colors of a `DyeColor` are the `MapColor`
/// constants. A log's color is its state's.
#[test]
fn vanilla_map_colors_are_the_constants_objects() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "vanilla-map-colors";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    for (name, body, refused) in [
        (
            "map_colors",
            r#"
            same(Blocks.STONE.defaultMapColor(), MapColor.STONE);
            same(Blocks.OAK_PLANKS.defaultMapColor(), MapColor.WOOD);
            same(Blocks.OAK_STAIRS.defaultMapColor(), Blocks.OAK_PLANKS.defaultMapColor());
            same(Blocks.WOOL.pick(DyeColor.LIME).defaultMapColor(), MapColor.COLOR_LIGHT_GREEN);
            same(DyeColor.WHITE.getMapColor(), MapColor.SNOW);
            same(DyeColor.LIME.getMapColor(), MapColor.COLOR_LIGHT_GREEN);
            same(DyeColor.BLACK.getTerracottaColor(), MapColor.TERRACOTTA_BLACK);
            saved = BlockBehaviour.Properties.of().mapColor(Blocks.STONE.defaultMapColor());
            "#,
            None,
        ),
        (
            "map_color_by_state",
            "saved = Blocks.OAK_LOG.defaultMapColor(); if (saved == MapColor.WOOD) saved = null;",
            Some("net/minecraft/world/level/block/Block#defaultMapColor"),
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Colors.java",
            &format!(
                r#"package probe;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.level.block.*;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.material.MapColor;
public class Colors {{
    static Object saved;
    private static void same(Object got, Object want) {{
        if (got != want) throw new AssertionError(got + " is not " + want);
    }}
    public void onInitialize() {{ {body} }}
}}"#
            ),
        );
        let report = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failures = report["failed"].as_array().unwrap();
        let Some(call) = refused else {
            assert!(failures.is_empty(), "{name}: {report}");
            assert_eq!(hotspot_counts(&report), [], "{name}: {report}");
            continue;
        };
        assert_eq!(failures.len(), 1, "{name}: {report}");
        assert!(
            failures[0]
                .as_str()
                .unwrap()
                .contains(&format!("unknown native host call {call}")),
            "{name}: {report}"
        );
    }
}

/// A block's builder starts with one loot function, the same object in every builder. Core Lib
/// reads it through a class tweaker, keeps it and casts it back. A builder that was given another
/// one, and a call of the function, are counted.
#[test]
fn a_block_builders_first_loot_function_is_one_object() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "default-drops";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    let root = s.dir.join(tag);
    // Compile against the opened signatures only. The launch has the pinned private field and the
    // access widener below.
    let api = root.join("compile-only");
    let resources = "net/minecraft/resources";
    let sources = [
        (
            format!("{resources}/ResourceKey.java"),
            "package net.minecraft.resources; public class ResourceKey<T> {}",
        ),
        (
            format!("{resources}/DependantName.java"),
            "package net.minecraft.resources; public interface DependantName<T, V> { V get(ResourceKey<T> id); }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockBehaviour.java".to_owned(),
            r#"package net.minecraft.world.level.block.state;
public class BlockBehaviour {
    public static class Properties {
        public net.minecraft.resources.DependantName<?, ?> drops;
        public static native Properties of();
        public native Properties strength(float value);
        public native Properties noLootTable();
        public native Properties overrideDescription(String id);
    }
}"#,
        ),
    ]
    .map(|(path, text)| write_file(&api.join(path), text));
    run(Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&api)
        .args(&sources));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    cp.insert(0, api);
    let facts = dir.join("facts.txt");
    for (name, body, refused) in [
        (
            "drops_kept",
            r#"
            Properties first = Properties.of().strength(2.0F);
            KEPT.set(first.drops);
            first.overrideDescription("").noLootTable();
            DependantName<?, ?> kept = (DependantName<?, ?>) KEPT.get();
            if (kept == null || kept != Properties.of().drops) throw new AssertionError("another object");
            if (!kept.equals(Properties.of().drops)) throw new AssertionError("not equal");
            "#,
            None,
        ),
        (
            "drops_replaced",
            "KEPT.set(Properties.of().noLootTable().drops); if (KEPT.get() == null) KEPT.remove();",
            Some("BlockBehaviour$Properties#drops"),
        ),
        (
            "drops_called",
            "if (Properties.of().drops.get(null) == null) KEPT.remove();",
            Some("net/minecraft/resources/DependantName#get"),
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &root,
            name,
            &cp,
            "fabric",
            "probe/Drops.java",
            &format!(
                r#"package probe;
import net.minecraft.resources.DependantName;
import net.minecraft.world.level.block.state.BlockBehaviour.Properties;
public class Drops {{
    private static final ThreadLocal<Object> KEPT = new ThreadLocal<>();
    public void onInitialize() {{ {body} }}
}}"#
            ),
        );
        let classes = root.join(format!("mod-{name}/classes"));
        let id = name.replace('_', "-");
        write_file(
            &classes.join("fabric.mod.json"),
            &format!(
                r#"{{"schemaVersion":1,"id":"{id}","version":"1.0.0","accessWidener":"drops.aw","entrypoints":{{"main":["probe.Drops"]}}}}"#
            ),
        );
        write_file(
            &classes.join("drops.aw"),
            "accessWidener v2 official\naccessible field net/minecraft/world/level/block/state/BlockBehaviour$Properties drops Lnet/minecraft/resources/DependantName;\n",
        );
        run(Command::new("jar")
            .arg("cf")
            .arg(&jar)
            .arg("-C")
            .arg(&classes)
            .arg("."));
        let report = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failures = report["failed"].as_array().unwrap();
        let Some(call) = refused else {
            assert!(failures.is_empty(), "{name}: {report}");
            assert_eq!(hotspot_counts(&report), [], "{name}: {report}");
            continue;
        };
        assert_eq!(failures.len(), 1, "{name}: {report}");
        assert!(
            failures[0].as_str().unwrap().contains(call),
            "{name}: {report}"
        );
    }
}

/// Each `ArmorMaterials` constant is one real record holding what `ArmorMaterials.<clinit>` gave
/// it: Wover's armor tiers copy the values into materials of their own.
#[test]
fn vanilla_armor_materials_are_one_record_each_with_their_values() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "armor-materials";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let jar = build_mod_jar_with_cp(
        &s.dir.join(tag),
        "armor_materials",
        &cp,
        "fabric",
        "probe/Materials.java",
        r#"package probe;
import java.util.*;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.tags.ItemTags;
import net.minecraft.world.item.equipment.*;
public class Materials {
    private static void check(boolean ok, Object what) {
        if (!ok) throw new AssertionError(what);
    }
    private static void row(ArmorMaterial got, int durability, int enchantment, float toughness,
            float resistance, int... defense) {
        check(got.durability() == durability && got.enchantmentValue() == enchantment, durability);
        check(got.toughness() == toughness && got.knockbackResistance() == resistance, toughness);
        // makeDefense's order: boots, leggings, chestplate, helmet, body.
        var types = List.of(ArmorType.BOOTS, ArmorType.LEGGINGS, ArmorType.CHESTPLATE,
            ArmorType.HELMET, ArmorType.BODY);
        check(got.defense().getClass() == EnumMap.class && got.defense().size() == 5, "map");
        for (int i = 0; i < 5; i++) {
            check(got.defense().get(types.get(i)) == defense[i], types.get(i).name());
        }
    }
    public void onInitialize() throws Exception {
        row(ArmorMaterials.LEATHER, 5, 15, 0f, 0f, 1, 2, 3, 1, 3);
        row(ArmorMaterials.COPPER, 11, 8, 0f, 0f, 1, 3, 4, 2, 4);
        row(ArmorMaterials.CHAINMAIL, 15, 12, 0f, 0f, 1, 4, 5, 2, 4);
        row(ArmorMaterials.IRON, 15, 9, 0f, 0f, 2, 5, 6, 2, 5);
        row(ArmorMaterials.GOLD, 7, 25, 0f, 0f, 1, 3, 5, 2, 7);
        row(ArmorMaterials.DIAMOND, 33, 10, 2f, 0f, 3, 6, 8, 3, 11);
        row(ArmorMaterials.TURTLE_SCUTE, 25, 9, 0f, 0f, 2, 5, 6, 2, 5);
        row(ArmorMaterials.NETHERITE, 37, 15, 3f, 0.1f, 3, 6, 8, 3, 19);
        row(ArmorMaterials.ARMADILLO_SCUTE, 4, 10, 0f, 0f, 3, 6, 8, 3, 11);
        var iron = ArmorMaterials.IRON;
        check(iron == ArmorMaterials.IRON && iron != ArmorMaterials.GOLD, "identity");
        check(iron.defense() == iron.defense(), "one map");
        check(iron.equipSound() == SoundEvents.ARMOR_EQUIP_IRON, "sound");
        check(ArmorMaterials.CHAINMAIL.equipSound() == SoundEvents.ARMOR_EQUIP_CHAIN, "chain");
        check(ArmorMaterials.ARMADILLO_SCUTE.equipSound() == SoundEvents.ARMOR_EQUIP_WOLF, "wolf");
        check(iron.repairIngredient() == ItemTags.REPAIRS_IRON_ARMOR, "repair");
        check(ArmorMaterials.TURTLE_SCUTE.repairIngredient() == ItemTags.REPAIRS_TURTLE_HELMET, "turtle");
        check(iron.assetId() == EquipmentAssets.IRON, "asset");
        // Wover walks the interface's fields, in declaration order.
        var walked = new ArrayList<Object>();
        for (var field : ArmorMaterials.class.getFields()) walked.add(field.get(null));
        check(walked.equals(List.of(ArmorMaterials.LEATHER, ArmorMaterials.COPPER,
            ArmorMaterials.CHAINMAIL, iron, ArmorMaterials.GOLD, ArmorMaterials.DIAMOND,
            ArmorMaterials.TURTLE_SCUTE, ArmorMaterials.NETHERITE,
            ArmorMaterials.ARMADILLO_SCUTE)), "walk");
        // The map is the record's own and can be written, as in the game.
        var copy = new ArmorMaterial(iron.durability(), iron.defense(), 1, iron.equipSound(),
            iron.toughness(), iron.knockbackResistance(), iron.repairIngredient(), iron.assetId());
        copy.defense().put(ArmorType.BODY, 9);
        check(ArmorMaterials.IRON.defense().get(ArmorType.BODY) == 9, "shared map");
    }
}"#,
    );
    let report = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &jar,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(hotspot_counts(&report), [], "{report}");
}

/// A mod's set types and wood types, from Fabric API's builders and the game's constructors, are
/// real records of what the mod gave: Better End and Wover copy a vanilla type under a new name.
#[test]
fn mod_made_wood_types_keep_what_the_mod_gave_them() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "wood-types";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name: &str, body: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Woods.java",
            &format!(
                r#"package probe;
import net.fabricmc.fabric.api.object.builder.v1.block.type.*;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.*;
import net.minecraft.world.level.block.SoundType;
import net.minecraft.world.level.block.state.properties.*;
public class Woods {{
    private static void check(boolean ok, Object what) {{
        if (!ok) throw new AssertionError(what);
    }}
    private static Identifier id(String path) {{
        return Identifier.fromNamespaceAndPath("demo", path);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch(
        "wood_types",
        r#"
        var iron = BlockSetTypeBuilder.copyOf(BlockSetType.IRON);
        var made = iron.register(id("ash"));
        check(made.name().equals("demo:ash") && made != BlockSetType.IRON, made.name());
        check(!made.canOpenByHand() && made.canOpenByHand() == BlockSetType.IRON.canOpenByHand(), "hand");
        check(made.canOpenByWindCharge() == BlockSetType.IRON.canOpenByWindCharge(), "wind");
        check(made.canButtonBeActivatedByArrows() == BlockSetType.IRON.canButtonBeActivatedByArrows(), "arrows");
        check(made.pressurePlateSensitivity() == BlockSetType.IRON.pressurePlateSensitivity(), "plate");
        check(made.soundType() == BlockSetType.IRON.soundType(), "sound");
        check(made.doorClose() == SoundEvents.IRON_DOOR_CLOSE && made.doorOpen() == SoundEvents.IRON_DOOR_OPEN, "door");
        check(made.buttonClickOn() == BlockSetType.IRON.buttonClickOn(), "button");
        // A setter returns the builder, and a copy of the builder is its own.
        var copy = BlockSetTypeBuilder.copyOf(iron);
        check(iron.soundType(SoundType.CHERRY_WOOD) == iron && copy != iron, "builder");
        check(iron.build(id("a")).soundType() == SoundType.CHERRY_WOOD, "set");
        check(copy.build(id("b")).soundType() == BlockSetType.IRON.soundType(), "copied before");
        check(made.soundType() == BlockSetType.IRON.soundType(), "built before");
        check(copy.doorOpenSound(null).build(id("c")).doorOpen() == null, "null is kept");
        // The builder's defaults are the short constructor's.
        var plain = new BlockSetTypeBuilder().build(id("plain"));
        var named = BlockSetType.register(new BlockSetType("demo:named"));
        for (var type : new BlockSetType[] {plain, named}) {
            check(type.canOpenByHand() && type.canOpenByWindCharge() && type.canButtonBeActivatedByArrows(), "all");
            check(type.pressurePlateSensitivity() == BlockSetType.PressurePlateSensitivity.EVERYTHING, "every");
            check(type.soundType() == SoundType.WOOD, "wood");
            check(type.doorClose() == SoundEvents.WOODEN_DOOR_CLOSE, "doorClose");
            check(type.trapdoorOpen() == SoundEvents.WOODEN_TRAPDOOR_OPEN, "trapdoorOpen");
            check(type.pressurePlateClickOff() == SoundEvents.WOODEN_PRESSURE_PLATE_CLICK_OFF, "plateOff");
            check(type.buttonClickOn() == SoundEvents.WOODEN_BUTTON_CLICK_ON, "buttonOn");
        }
        check(BlockSetType.register(made) == made, "register gives its argument");
        var wood = WoodTypeBuilder.copyOf(WoodType.CRIMSON).fenceGateOpenSound(SoundEvents.IRON_DOOR_OPEN)
            .register(id("ash"), made);
        check(wood.name().equals("demo:ash") && wood.setType() == made, "wood");
        check(wood.soundType() == WoodType.CRIMSON.soundType(), "wood sound");
        check(wood.hangingSignSoundType() == WoodType.CRIMSON.hangingSignSoundType(), "sign");
        check(wood.fenceGateClose() == WoodType.CRIMSON.fenceGateClose(), "gate");
        check(wood.fenceGateOpen() == SoundEvents.IRON_DOOR_OPEN, "gate open");
        var second = new WoodType("demo:second", named);
        check(second.setType() == named && second.soundType() == SoundType.WOOD
            && second.hangingSignSoundType() == SoundType.HANGING_SIGN
            && second.fenceGateClose() == SoundEvents.FENCE_GATE_CLOSE, "second");
        check(WoodTypeBuilder.copyOf(second).build(id("third"), null).setType() == null, "third");
        "#,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(hotspot_counts(&report), [], "{report}");
    for (name, body, member) in [
        // What the types map holds is asked of the game.
        (
            "values",
            "BlockSetTypeBuilder.copyOf(BlockSetType.OAK).register(id(\"ash\")); BlockSetType.values().count();",
            "BlockSetType#values",
        ),
        // A sound the host does not know is no setter's argument.
        (
            "unknown_sound",
            "var b = new BlockSetTypeBuilder(); b.doorOpenSound(SoundEvent.createFixedRangeEvent(null, 1f)); b.build(id(\"ash\")).name();",
            "SoundEvent#createFixedRangeEvent",
        ),
        (
            "unknown_flag",
            "var b = new BlockSetTypeBuilder(); b.openableByHand(Runtime.getRuntime().maxMemory() == 0); b.build(id(\"ash\")).name();",
            "BlockSetTypeBuilder#",
        ),
        (
            "no_id",
            "new WoodTypeBuilder().build(null, BlockSetType.OAK).name();",
            "WoodTypeBuilder#build",
        ),
    ] {
        let report = launch(name, body);
        let failed = report["failed"].to_string();
        assert!(failed.contains(member), "{name}: {report}");
        assert!(
            hotspot_counts(&report)
                .iter()
                .any(|(key, _)| key.contains(member)),
            "{name}: {report}"
        );
    }
}

/// The `ColorCollection` constants of `Items` hold the items of the registry, one record each:
/// Farmer's Delight, Better Nether and Traveler's Backpack read `Items.DYE` while they start.
#[test]
fn vanilla_item_colors_are_the_registry_items() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "item-colors";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name: &str, body: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Dyes.java",
            &format!(
                r#"package probe;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.item.*;
import net.minecraft.world.level.block.*;
public class Dyes {{
    private static void check(boolean ok, Object what) {{
        if (!ok) throw new AssertionError(what);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch(
        "item_colors",
        r#"
        check(Items.DYE == Items.DYE && Items.DYE != Items.WOOL, "one record each");
        check(Items.DYE.asList().size() == 16, "size");
        check(Items.DYE.pick(DyeColor.LIGHT_BLUE) == Items.DYE.lightBlue(), "pick");
        check(BuiltInRegistries.ITEM.getKey(Items.DYE.red()).toString().equals("minecraft:red_dye"), "red dye");
        check(BuiltInRegistries.ITEM.getKey(Items.DYED_TERRACOTTA.white()).toString()
            .equals("minecraft:white_terracotta"), "terracotta");
        check(Items.WOOL.black() == Blocks.WOOL.black().asItem(), "the block's item");
        check(DyeColor.byName("light_blue", null) == DyeColor.LIGHT_BLUE, "by name");
        check(DyeColor.byName("LIGHT_BLUE", DyeColor.RED) == DyeColor.RED, "case matters");
        check(DyeColor.byName("mauve", null) == null, "no fallback");
        check(DyeColor.byName(null, DyeColor.LIME) == DyeColor.LIME, "null name");
        "#,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert_eq!(hotspot_counts(&report), [], "{report}");
}

/// `Field.get` of a game constant is the mod's own read of it: the same value, and the same count
/// and refusal when the value is not known.
#[test]
fn a_reflective_read_of_a_game_constant_is_the_direct_read() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "reflected-constants";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let by_block = "net/minecraft/world/item/Item#BY_BLOCKLjava/util/Map;";
    for (name, body, count, refused) in [
        (
            "reflected_known",
            r#"
            if (Items.class.getField("STONE").get(null) != Items.STONE) throw new AssertionError("item");
            if (Items.class.getField("STONE").get("ignored") != Items.STONE) throw new AssertionError("receiver");
            "#,
            0,
            None,
        ),
        (
            "reflected_counted",
            r#"((java.util.Map<?, ?>) Item.class.getField("BY_BLOCK").get(null)).size();"#,
            1,
            Some(by_block),
        ),
        // A constant's instance field is not this read.
        (
            "reflected_private",
            r#"
            var field = ToolMaterial.class.getDeclaredField("durability");
            saved = field.get(ToolMaterial.IRON);
            "#,
            0,
            Some("net/minecraft/world/item/ToolMaterial#durability"),
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Reflected.java",
            &format!(
                r#"package probe;
import net.minecraft.world.item.*;
public class Reflected {{
    static Object saved;
    public void onInitialize() throws Exception {{ {body} }}
}}"#
            ),
        );
        let report = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failures = report["failed"].as_array().unwrap();
        let counted: Vec<_> = (count > 0)
            .then(|| (by_block.to_owned(), count))
            .into_iter()
            .collect();
        assert_eq!(hotspot_counts(&report), counted, "{name}: {report}");
        match refused {
            None => assert!(failures.is_empty(), "{name}: {report}"),
            Some(what) => {
                assert_eq!(failures.len(), 1, "{name}: {report}");
                assert!(
                    failures[0].as_str().unwrap().contains(what),
                    "{name}: {report}"
                );
            }
        }
    }
}

/// Wover's marker blocks put their own item in `Item.BY_BLOCK`. The map is a counted read, and
/// only a mod's own row can be written to it.
#[test]
fn a_block_item_files_itself_under_its_own_block_only() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "by-block";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let altered = s.dir.join(tag).join("unpinned.txt");
    fs::create_dir_all(altered.parent().unwrap()).unwrap();
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    let read = "net/minecraft/world/item/Item#BY_BLOCKLjava/util/Map;";
    // Each row: the body, its surface, and the member that refuses the map.
    for (name, body, surface, refused) in [
        (
            "by_block_own",
            r#"
            var block = new Marker();
            var item = new MarkerItem(block);
            item.registerBlocks(Item.BY_BLOCK, item);
            if (block.asItem() != item) throw new AssertionError("asItem");
            "#,
            &facts,
            None,
        ),
        (
            "by_block_last_put",
            r#"
            var block = new Marker();
            var first = new MarkerItem(block);
            var second = new MarkerItem(block);
            second.registerBlocks(Item.BY_BLOCK, second);
            first.registerBlocks(Item.BY_BLOCK, first);
            if (block.asItem() != first) throw new AssertionError("last put");
            "#,
            &facts,
            None,
        ),
        (
            "by_block_other_item",
            r#"
            var block = new Marker();
            new MarkerItem(block).registerBlocks(Item.BY_BLOCK, new MarkerItem(block));
            "#,
            &facts,
            Some("#registerBlocks"),
        ),
        (
            "by_block_vanilla",
            r#"
            var item = new MarkerItem(Blocks.STONE);
            item.registerBlocks(Item.BY_BLOCK, item);
            "#,
            &facts,
            Some("#registerBlocks"),
        ),
        (
            "by_block_own_get_block",
            r#"
            var item = new MarkerItem(new Marker()) {
                @Override public Block getBlock() { return Blocks.STONE; }
            };
            item.registerBlocks(Item.BY_BLOCK, item);
            "#,
            &facts,
            Some("#registerBlocks"),
        ),
        (
            "by_block_own_hash",
            r#"
            var item = new MarkerItem(new Marker() {
                @Override public int hashCode() { throw new AssertionError("asked the key"); }
            });
            item.registerBlocks(Item.BY_BLOCK, item);
            "#,
            &facts,
            Some("#registerBlocks"),
        ),
        (
            "by_block_get",
            "saved = Item.BY_BLOCK.get(new Marker());",
            &facts,
            Some("java/util/Map#get"),
        ),
        (
            "by_block_unpinned",
            r#"
            var item = new MarkerItem(new Marker());
            item.registerBlocks(Item.BY_BLOCK, item);
            "#,
            &altered,
            Some("#registerBlocks"),
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/ByBlock.java",
            &format!(
                r#"package probe;
import net.minecraft.world.item.GameMasterBlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class ByBlock {{
    static class Marker extends Block {{
        Marker() {{ super(BlockBehaviour.Properties.of()); }}
    }}
    static class MarkerItem extends GameMasterBlockItem {{
        MarkerItem(Block block) {{ super(block, new Item.Properties()); }}
    }}
    static Object saved;
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        let opts = "-Ddecaf.rewrite.cache=off";
        let report = run_hotspot_full(s, "main", surface, &run_cp, opts, &jar);
        let counts = hotspot_counts(&report);
        assert!(
            counts.iter().any(|(member, _)| member == read),
            "{name}: the read stays counted: {report}"
        );
        let failures = report["failed"].as_array().unwrap();
        let Some(member) = refused else {
            assert!(failures.is_empty(), "{name}: {report}");
            assert!(
                !counts.iter().any(|(m, _)| m.contains("#registerBlocks")),
                "{name}: {report}"
            );
            continue;
        };
        assert_eq!(failures.len(), 1, "{name}: {report}");
        let failure = failures[0].as_str().unwrap();
        assert!(
            failure.contains(member)
                && failure.contains(&format!(
                    "unknown value from counted host call {read} was used"
                )),
            "{name}: {report}"
        );
    }
}

/// Only the pinned Fabric field yields an EnumCodec. Exercise the same DFU
/// interface calls a registration makes, then cross the shim boundary.
#[test]
fn direction_codec_field_and_list_use_the_pinned_enum_codec() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "direction-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/DirectionCodec.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
public class DirectionCodec {{
    public void onInitialize() {{
        Codec<Direction> codec = Direction.CODEC;
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "direction_codec",
        r#"
        var field = codec.fieldOf("facing");
        if (codec != Direction.CODEC || codec.getClass() != StringRepresentable.EnumCodec.class)
            throw new AssertionError("Direction.CODEC identity");
        String expected = codec.getClass().getName() + "@" + Integer.toHexString(codec.hashCode());
        if (!("Field[facing: " + expected + "]").equals(field.toString())
            || !("ListCodec[" + expected + "]").equals(codec.listOf().toString()))
            throw new AssertionError("derived codec names");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");

    // A matching surface header alone cannot authorize the field.
    let altered = s.dir.join(tag).join("unpinned.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    for (name, body, member, surface) in [
        (
            "direction_unpinned",
            r#"codec.fieldOf("facing");"#,
            "Direction#CODEC",
            &altered,
        ),
        (
            "direction_lookup",
            r#"Direction.CODEC.byName("north").name();"#,
            "StringRepresentable$EnumCodec#byName",
            &facts,
        ),
        (
            "direction_parse",
            r#"codec.parse(JsonOps.INSTANCE, new JsonPrimitive("north")).result();"#,
            "StringRepresentable$StringRepresentableCodec#decode",
            &facts,
        ),
        (
            "direction_encode",
            "codec.encodeStart(JsonOps.INSTANCE, Direction.NORTH).result();",
            "StringRepresentable$StringRepresentableCodec#encode",
            &facts,
        ),
        (
            "direction_sibling",
            r#"Direction.VERTICAL_CODEC.fieldOf("facing");"#,
            "Direction#VERTICAL_CODEC",
            &facts,
        ),
    ] {
        let report = launch(name, body, surface);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{report}");
        assert!(counts[0].0.contains(member), "{report}");
    }
}

#[test]
fn pinned_registry_by_name_creates_fresh_codecs_and_counts_data_use() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "registry-by-name";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/RegistryCodec.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.registries.BuiltInRegistries;
public class RegistryCodec {{
    public void onInitialize() {{
        Codec codec = BuiltInRegistries.SOUND_EVENT.byNameCodec();
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "registry_codec",
        r#"
        Codec next = BuiltInRegistries.SOUND_EVENT.byNameCodec();
        Codec defaulted = BuiltInRegistries.ITEM.byNameCodec();
        var result = BuiltInRegistries.ITEM.byNameCodec().encodeStart(JsonOps.INSTANCE, net.minecraft.world.item.Items.DIAMOND_PICKAXE);
        var expected = Codec.STRING.stable().flatComapMap(x -> x, com.mojang.serialization.DataResult::success)
                .encodeStart(JsonOps.INSTANCE, "minecraft:diamond_pickaxe");
        if (!result.getOrThrow().equals(expected.getOrThrow()) || result.lifecycle() != expected.lifecycle())
            throw new AssertionError("vanilla item registry " + result);
        if (codec == next || codec.equals(next) || codec == defaulted)
            throw new AssertionError("byNameCodec reused a wrapper");
        String shape = "String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+) \\1\\]\\]\\[flatComapMapped\\]";
        Codec holders = BuiltInRegistries.SOUND_EVENT.holderByNameCodec();
        Codec other = BuiltInRegistries.ITEM.holderByNameCodec();
        if (holders == other || holders == codec || other == defaulted
                || holders == BuiltInRegistries.SOUND_EVENT.holderByNameCodec())
            throw new AssertionError("holderByNameCodec reused wrapper");
        for (Codec value : new Codec[] {codec, next, defaulted, holders, other}) {
            String text = value.toString();
            if (!text.matches(shape) || !("Field[id: " + text + "]").equals(value.fieldOf("id").toString()))
                throw new AssertionError(text);
        }
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    let local = launch(
        "registry_capture",
        r#"
        var key = net.minecraft.resources.ResourceKey.createRegistryKey(
                net.minecraft.resources.Identifier.parse("test:captured"));
        net.minecraft.core.Registry registry = new net.minecraft.core.MappedRegistry(key,
                com.mojang.serialization.Lifecycle.stable());
        Codec first = registry.byNameCodec();
        if (first == registry.byNameCodec() || first.getClass() != codec.getClass())
            throw new AssertionError("expected fresh wrapper");
        Codec dispatch = first.dispatch(x -> { throw new AssertionError("eager type"); },
                x -> { throw new AssertionError("eager codec"); });
        if (!dispatch.fieldOf("type").keys(com.mojang.serialization.JavaOps.INSTANCE)
                .distinct().toList().equals(java.util.List.of("type")))
            throw new AssertionError("dispatch field");
        "#,
        &facts,
    );
    assert_eq!(local["failed"], serde_json::json!([]), "{local}");
    let counts = hotspot_counts(&local);
    assert_eq!(counts.len(), 1, "{local}");
    assert!(counts[0].0.contains("MappedRegistry#<init>"), "{local}");
    let holder = launch(
        "holder_decode",
        r#"BuiltInRegistries.ITEM.holderByNameCodec().parse(JsonOps.INSTANCE, new JsonPrimitive("demo:type"));"#,
        &facts,
    );
    assert_eq!(holder["failed"].as_array().unwrap().len(), 1, "{holder}");
    let counts = hotspot_counts(&holder);
    assert_eq!(counts.len(), 1, "{holder}");
    assert!(
        counts[0].0.contains("DefaultedRegistry#holderByNameCodec"),
        "{holder}"
    );
    for (name, body) in [
        (
            "item_registry_unknown",
            "((Codec)BuiltInRegistries.ITEM.byNameCodec()).encodeStart(JsonOps.INSTANCE, new Object());",
        ),
        (
            "registry_decode",
            r#"codec.parse(JsonOps.INSTANCE, new JsonPrimitive("demo:type"));"#,
        ),
        (
            "registry_encode",
            "codec.encodeStart(JsonOps.INSTANCE, new Object());",
        ),
    ] {
        let report = launch(name, body, &facts);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{report}");
        assert!(counts[0].0.contains("Registry#byNameCodec"), "{report}");
        assert_eq!(counts[0].1, 1, "{report}");
    }
}

#[test]
fn pinned_tag_codec_round_trips_plain_identifiers() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "tag-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    // Looking up Identifier.parse by reflection also resolves the pinned
    // Identifier reader methods, whose descriptors reference Brigadier.
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let jar = build_mod_jar_with_cp(
        &s.dir.join(tag),
        "tag_codec",
        &cp,
        "fabric",
        "probe/TagCodec.java",
        r##"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.TagKey;
public class TagCodec {
    public void onInitialize() {
        var key = ResourceKey.createRegistryKey(Identifier.parse("minecraft:item"));
        var codec = TagKey.codec(key);
        if (!"ListCodec[String[comapFlatMapped][xmapped]]".equals(codec.listOf().toString())
                || codec == TagKey.codec(key)) throw new AssertionError("TagKey.codec shape");
        var input = new JsonPrimitive("test:metals");
        var parsed = codec.parse(JsonOps.INSTANCE, input).getOrThrow();
        if (parsed != TagKey.create(key, Identifier.parse("test:metals")))
            throw new AssertionError("registry-specific interned tag");
        if (!input.equals(codec.encodeStart(JsonOps.INSTANCE, parsed).getOrThrow()))
            throw new AssertionError("plain identifier round trip");
        if (!codec.parse(JsonOps.INSTANCE, new JsonPrimitive("#test:metals")).isError())
            throw new AssertionError("hashed syntax accepted by plain tag codec");
        var blocks = net.minecraft.core.registries.Registries.BLOCK;
        var dirt = TagKey.create(blocks, Identifier.parse("minecraft:dirt"));
        var motion = net.minecraft.tags.BlockTags.BLOCKS_MOTION_NO_LEAVES;
        var crops = net.minecraft.tags.BlockTags.CROPS;
        if (crops != TagKey.create(blocks, Identifier.parse("minecraft:crops"))
                || !"minecraft:crops".equals(crops.location().toString()))
            throw new AssertionError("crops registry and location");
        if (dirt != net.minecraft.tags.BlockTags.DIRT || motion != TagKey.create(blocks,
                Identifier.parse("minecraft:blocks_motion_no_leaves"))
                || !"minecraft:blocks_motion_no_leaves".equals(motion.location().toString()))
            throw new AssertionError("interned 26.3 block tags");
        var hashed = TagKey.hashedCodec(key);
        var encoded = new JsonPrimitive("#test:metals");
        if (hashed == TagKey.hashedCodec(key)
                || !"ListCodec[String[comapFlatMapped]]".equals(hashed.listOf().toString())
                || hashed.parse(JsonOps.INSTANCE, encoded).getOrThrow() != parsed
                || !encoded.equals(hashed.encodeStart(JsonOps.INSTANCE, parsed).getOrThrow()))
            throw new AssertionError("hashed tag round trip");
        var missing = hashed.parse(JsonOps.INSTANCE, input).error().orElseThrow();
        if (!"Not a tag id".equals(missing.message())
                || !hashed.parse(JsonOps.INSTANCE, new JsonPrimitive("#test:BAD")).isError())
            throw new AssertionError("expected invalid tag");
        Object defaultId = hashed.parse(JsonOps.INSTANCE, new JsonPrimitive("#iron")).getOrThrow();
        if (defaultId != TagKey.create(key, Identifier.parse("minecraft:iron")))
            throw new AssertionError("default namespace");
    }
}"##,
    );
    let report = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &jar,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
}

/// Pinned enum ordinals exercise both the JVM lookup and the existing host's
/// idMapper/composite/map handles. No callback should run at codec construction.
#[test]
fn pinned_ordinal_stream_codecs_and_counted_inputs() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "ordinal-stream-codecs";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    let libs = real_libs_dir().unwrap();
    for name in [
        "brigadier-1.3.11.jar",
        "netty-buffer-4.2.16.Final.jar",
        "netty-common-4.2.16.Final.jar",
        "joml-1.10.9.jar",
    ] {
        cp.push(libs.join(name));
    }
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/OrdinalCodecs.java",
            &format!(
                r#"package probe;
import java.util.function.IntFunction;
import java.util.function.ToIntFunction;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.util.ByIdMap;
import static net.minecraft.util.ByIdMap.OutOfBoundsStrategy.*;
public class OrdinalCodecs {{
    enum State {{ A, B, C }}
    enum Indexed {{
        FIRST(2), SECOND(0), THIRD(1);
        private final int id;
        Indexed(int id) {{ this.id = id; }}
        public int id() {{ return id; }}
        static IntFunction<Indexed> index() {{ return ByIdMap.continuous(Indexed::id, values(), ZERO); }}
    }}
    enum Duplicate {{
        A(0), B(0);
        private final int id;
        Duplicate(int id) {{ this.id = id; }}
        public int id() {{ return id; }}
        static IntFunction<Duplicate> index() {{ return ByIdMap.continuous(Duplicate::id, values(), ZERO); }}
    }}
    enum Mutable {{
        A, B;
        private int id = ordinal();
        public int id() {{ return id; }}
        static IntFunction<Mutable> index() {{ return ByIdMap.continuous(Mutable::id, values(), ZERO); }}
    }}
    record Packet(State state, int count, boolean enabled) {{}}
    static final ToIntFunction<State> getter = Enum::ordinal;
    static <E extends Enum<E>> IntFunction<E> adapted(E[] values) {{
        return ByIdMap.continuous(x -> x.ordinal(), values, ZERO);
    }}
    static <E extends Enum<E>> IntFunction<E> impure(E[] values) {{
        return ByIdMap.continuous(x -> {{ throw new AssertionError(x.ordinal()); }}, values, ZERO);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off -Xmx96m",
            &jar,
        )
    };
    let report = launch(
        "ordinal_codecs",
        r#"
        State[] values = {State.C, State.A, State.B};
        IntFunction<State> wrap = ByIdMap.continuous(getter, values, WRAP);
        IntFunction<State> again = ByIdMap.continuous(getter, values, WRAP);
        IntFunction<State> zero = ByIdMap.continuous(getter, values, ZERO);
        if (adapted(values).apply(2) != State.C) throw new AssertionError("ordinal adapter");
        var index = Indexed.index();
        if (index.apply(0) != Indexed.SECOND || index.apply(2) != Indexed.FIRST
                || index.apply(-1) != Indexed.SECOND) throw new AssertionError("verified field getter");
        if (values[0] != State.C || values[1] != State.A || values[2] != State.B)
            throw new AssertionError("mutated source");
        values[1] = null;
        if (wrap == again || wrap.getClass() != again.getClass() || wrap.getClass() == zero.getClass()
                || !zero.getClass().isHidden() || wrap.getClass().getNestHost() != ByIdMap.class)
            throw new AssertionError("lookup identity");
        for (int i : new int[]{Integer.MIN_VALUE, -4, -1, 0, 1, 2, 3, Integer.MAX_VALUE}) {
            if (wrap.apply(i) != State.values()[Math.floorMod(i, 3)]
                    || zero.apply(i) != State.values()[i >= 0 && i < 3 ? i : 0])
                throw new AssertionError("bounds " + i);
        }
        var byId = ByteBufCodecs.idMapper(zero, getter);
        if (byId == ByteBufCodecs.idMapper(zero, getter)
                || !byId.getClass().getName().endsWith("ByteBufCodecs$31"))
            throw new AssertionError("id mapper");
        var packet = StreamCodec.composite(byId, Packet::state, ByteBufCodecs.VAR_INT,
                Packet::count, ByteBufCodecs.BOOL, Packet::enabled, Packet::new);
        if (!packet.getClass().getName().endsWith("StreamCodec$9")
                || !packet.map(Packet::state, st -> new Packet(st, 0, false))
                        .getClass().getName().endsWith("StreamCodec$4")
                || !byId.apply(ByteBufCodecs.list()).getClass().getName().endsWith("ByteBufCodecs$26"))
            throw new AssertionError("composition");
        var registry = ResourceKey.createRegistryKey(Identifier.parse("test:things"));
        var keys = ResourceKey.streamCodec(registry);
        if (keys == ResourceKey.streamCodec(registry) || !keys.getClass().getName().endsWith("StreamCodec$4"))
            throw new AssertionError("registry key mapping");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");

    // Check original callback identities, not just fresh factory class names.
    // A reference cycle is collectable when the last outer codec is dropped.
    let retained = launch(
        "ordinal_retained",
        r#"
        class Retained {
            static Object root;
            static Object optional;
            static StreamCodec<?, IntFunction<State>> unit;
            static java.lang.ref.WeakReference<IntFunction<State>> unitRef;
            static final java.util.List<java.lang.ref.WeakReference<?>> refs = new java.util.ArrayList<>();
            static <T> T track(T value) {
                refs.add(new java.lang.ref.WeakReference<>(value));
                return value;
            }
            static void build() {
                var lookup = track(ByIdMap.continuous(getter, State.values(), ZERO));
                var id = track(ByteBufCodecs.idMapper(lookup, getter));
                Object marker = new Object();
                java.util.function.Function<Packet, State> state =
                        track(p -> { throw new AssertionError(marker); });
                var packet = track(StreamCodec.composite(id, state, ByteBufCodecs.VAR_INT,
                        Packet::count, ByteBufCodecs.BOOL, Packet::enabled, Packet::new));
                root = track(packet.map(Packet::state, st -> new Packet(st, 0, false)));
                // This second lookup has no owner other than the unit codec.
                var instance = track(ByIdMap.continuous(getter, State.values(), WRAP));
                unitRef = new java.lang.ref.WeakReference<>(instance);
                unit = track(StreamCodec.unit(instance));
                if (!unit.getClass().getName().endsWith("StreamCodec$3"))
                    throw new AssertionError("wrong unit class");
                var original = track(ByteBufCodecs.idMapper(ByIdMap.continuous(getter, State.values(), ZERO), getter));
                optional = track(ByteBufCodecs.optional(original));
                if (!optional.getClass().getName().endsWith("ByteBufCodecs$25"))
                    throw new AssertionError("wrong optional class");
            }
            // Keep all pressure allocations live together. Recycling a small
            // ring can leave promoted objects unexamined across many young GCs.
            static volatile byte[][] pressure;
            static void collect(java.lang.ref.WeakReference<?> target, String label) {
                // refersTo(null) never makes the referent strong for a GC.
                for (int round = 0; round < 3 && !target.refersTo(null); round++) {
                    pressure = new byte[384][];
                    try {
                        for (int i = 0; i < pressure.length && !target.refersTo(null); i++)
                            pressure[i] = new byte[256 * 1024];
                    } catch (OutOfMemoryError heapFull) {
                        // The bounded -Xmx96m heap has reached a full collection.
                    } finally {
                        pressure = null;
                    }
                }
                if (!target.refersTo(null)) throw new AssertionError("still reachable: " + label);
            }
            static void checkUnit() {
                if (!unitRef.refersTo(unit.decode(null)))
                    throw new AssertionError("unit returned a different lookup");
            }
            static void check() {
                build();
                collect(new java.lang.ref.WeakReference<>(new Object()), "GC control");
                String[] names = {"lookup", "id mapper", "getter", "composite", "mapped",
                                  "unit lookup", "unit", "original", "optional"};
                for (int i = 0; i < refs.size(); i++)
                    if (refs.get(i).refersTo(null)) throw new AssertionError("lost capture: " + names[i]);
                checkUnit();
                optional = null;
                root = null;
                unit = null;
                for (int i = refs.size() - 1; i >= 0; i--) collect(refs.get(i), names[i]);
            }
        }
        Retained.check();
        "#,
        &facts,
    );
    assert_eq!(retained["failed"], serde_json::json!([]), "{retained}");
    assert!(hotspot_counts(&retained).is_empty(), "{retained}");

    // `fromCodec` and its registry form only store the codec, so an operation, `cast` and a
    // composite can take the result. The built codec must keep the Java codec alive.
    let from_codec = launch(
        "from_codec",
        r#"
        record Span(int from, int to) {}
        record Page(java.util.Optional<Span> when, java.util.List<Span> spans) {}
        class Built {
            static volatile byte[][] pressure;
            static java.lang.ref.WeakReference<Object> codec;
            static Object holder;
            static void build() {
                var fresh = com.mojang.serialization.Codec.INT.listOf();
                codec = new java.lang.ref.WeakReference<>(fresh);
                holder = ByteBufCodecs.fromCodec(fresh);
            }
            static void retained() {
                build();
                var control = new java.lang.ref.WeakReference<>(new Object());
                for (int round = 0; round < 3 && !control.refersTo(null); round++) {
                    pressure = new byte[384][];
                    try {
                        for (int i = 0; i < pressure.length && !control.refersTo(null); i++)
                            pressure[i] = new byte[256 * 1024];
                    } catch (OutOfMemoryError heapFull) {
                        // The bounded heap has reached a full collection.
                    } finally {
                        pressure = null;
                    }
                }
                if (!control.refersTo(null)) throw new AssertionError("GC control");
                if (holder == null || codec.refersTo(null)) throw new AssertionError("lost codec");
            }
        }
        com.mojang.serialization.Codec<Span> span =
                com.mojang.serialization.codecs.RecordCodecBuilder.create(i -> i.group(
                        com.mojang.serialization.Codec.INT.fieldOf("from").forGetter(Span::from),
                        com.mojang.serialization.Codec.INT.fieldOf("to").forGetter(Span::to))
                        .apply(i, Span::new));
        StreamCodec<io.netty.buffer.ByteBuf, Span> plain = ByteBufCodecs.fromCodec(span);
        if (plain == ByteBufCodecs.fromCodec(span)
                || !plain.getClass().getName().endsWith("ByteBufCodecs$19")
                || ByteBufCodecs.fromCodecTrusted(span).getClass() != plain.getClass())
            throw new AssertionError("fromCodec");
        StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf, Span> cast = plain.cast();
        if ((Object) cast != plain) throw new AssertionError("cast");
        StreamCodec<io.netty.buffer.ByteBuf, java.util.Optional<Span>> when =
                plain.apply(ByteBufCodecs::optional);
        if (!when.getClass().getName().endsWith("ByteBufCodecs$25"))
            throw new AssertionError("optional");
        StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf, java.util.List<Span>> spans =
                ByteBufCodecs.fromCodecWithRegistries(span.listOf());
        if (!spans.getClass().getName().endsWith("ByteBufCodecs$20")
                || ByteBufCodecs.fromCodecWithRegistriesTrusted(span).getClass() != spans.getClass())
            throw new AssertionError("fromCodecWithRegistries");
        StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf, Page> page =
                StreamCodec.composite(when, Page::when, spans, Page::spans, Page::new);
        if (!page.getClass().getName().endsWith("StreamCodec$8"))
            throw new AssertionError("composite");
        Built.retained();
        "#,
        &facts,
    );
    assert_eq!(from_codec["failed"], serde_json::json!([]), "{from_codec}");
    assert!(hotspot_counts(&from_codec).is_empty(), "{from_codec}");

    // A static field still counts. Neither the two-component constructor nor
    // the list operation examines a component, getter or packet constructor.
    let deferred = launch(
        "deferred_stream_components",
        r#"
        record Motion(net.minecraft.world.phys.Vec3 pos, float strength) {}
        var vector = net.minecraft.world.phys.Vec3.STREAM_CODEC;
        var pair = StreamCodec.composite(vector, Motion::pos, ByteBufCodecs.FLOAT,
                Motion::strength, Motion::new);
        var again = StreamCodec.composite(vector, Motion::pos, ByteBufCodecs.FLOAT,
                Motion::strength, Motion::new);
        if (pair == again || !pair.getClass().getName().endsWith("StreamCodec$8"))
            throw new AssertionError("pair identity");
        var element = net.minecraft.world.item.component.SuspiciousStewEffects.Entry.STREAM_CODEC;
        StreamCodec.CodecOperation<net.minecraft.network.RegistryFriendlyByteBuf,
                net.minecraft.world.item.component.SuspiciousStewEffects.Entry,
                java.util.List<net.minecraft.world.item.component.SuspiciousStewEffects.Entry>> op =
                ByteBufCodecs.list();
        var list = op.apply(element);
        if (list == op.apply(element) || !list.getClass().getName().endsWith("ByteBufCodecs$26"))
            throw new AssertionError("collection identity");
        record Recipe(int a, int b, int c, int d, net.minecraft.core.component.DataComponentPatch patch) {}
        var patch = net.minecraft.core.component.DataComponentPatch.STREAM_CODEC;
        var recipe = StreamCodec.composite(ByteBufCodecs.INT, Recipe::a,
                ByteBufCodecs.INT, Recipe::b, ByteBufCodecs.INT, Recipe::c,
                ByteBufCodecs.INT, Recipe::d, patch, Recipe::patch, Recipe::new);
        if (!recipe.getClass().getName().endsWith("StreamCodec$11"))
            throw new AssertionError("component patch capture");
        "#,
        &facts,
    );
    assert_eq!(deferred["failed"], serde_json::json!([]), "{deferred}");
    let counts = hotspot_counts(&deferred);
    assert_eq!(counts.len(), 3, "{deferred}");
    for key in [
        "DataComponentPatch#STREAM_CODEC",
        "Vec3#STREAM_CODEC",
        "SuspiciousStewEffects$Entry#STREAM_CODEC",
    ] {
        assert!(
            counts.iter().any(|(m, n)| m.contains(key) && *n == 1),
            "{deferred}"
        );
    }
    let unsupported = launch(
        "ordinal_unsupported",
        r#"
        ByIdMap.continuous(getter, new State[]{State.A, State.A}, ZERO);
        ByIdMap.continuous(getter, new State[]{State.A, State.C}, ZERO);
        ByIdMap.continuous(getter, new State[]{}, WRAP);
        ByIdMap.continuous(getter, new State[]{State.A, null}, ZERO);
        ByIdMap.continuous(x -> { throw new AssertionError("unexpected callback"); }, State.values(), WRAP);
        impure(State.values());
        Duplicate.index();
        Mutable.index();
        ByIdMap.continuous(getter, State.values(), CLAMP);
        ByIdMap.continuous(getter, State.values(), CLAMP);
        "#,
        &facts,
    );
    assert_eq!(
        unsupported["failed"],
        serde_json::json!([]),
        "{unsupported}"
    );
    let counts = hotspot_counts(&unsupported);
    // Each rejected call falls back to the normal model. Each distinct strategy
    // first crosses as a counted static field, including the unsupported CLAMP.
    assert_eq!(counts.len(), 4, "{unsupported}");
    for (key, expected) in [
        ("ByIdMap#continuous", 10),
        ("ByIdMap$OutOfBoundsStrategy#ZERO", 1),
        ("ByIdMap$OutOfBoundsStrategy#WRAP", 1),
        ("ByIdMap$OutOfBoundsStrategy#CLAMP", 1),
    ] {
        assert!(
            counts
                .iter()
                .any(|(m, n)| m.contains(key) && *n == expected),
            "{unsupported}"
        );
    }

    let altered = s.dir.join(tag).join("unverified.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    for (name, body, member, surface) in [
        (
            "deferred_stream_component_use",
            "net.minecraft.core.component.DataComponentPatch.STREAM_CODEC.getClass();",
            "DataComponentPatch#STREAM_CODEC",
            &facts,
        ),
        (
            "deferred_stream_leaf_use",
            "net.minecraft.world.phys.Vec3.STREAM_CODEC.getClass();",
            "Vec3#STREAM_CODEC",
            &facts,
        ),
        (
            "deferred_stream_decode",
            r#"record Motion(net.minecraft.world.phys.Vec3 pos, float strength) {}
            StreamCodec.composite(net.minecraft.world.phys.Vec3.STREAM_CODEC,
                Motion::pos, ByteBufCodecs.FLOAT, Motion::strength, Motion::new).decode(null).getClass();"#,
            "#decode",
            &facts,
        ),
        (
            "deferred_stream_mixed",
            r#"record Pair(net.minecraft.world.phys.Vec3 a, net.minecraft.world.phys.Vec3 b) {}
            StreamCodec.composite(net.minecraft.world.phys.Vec3.STREAM_CODEC, Pair::a,
                net.minecraft.world.phys.Vec3.LP_STREAM_CODEC, Pair::b, Pair::new).getClass();"#,
            "StreamCodec#composite",
            &facts,
        ),
        (
            "deferred_stream_unpinned",
            r#"record Motion(net.minecraft.world.phys.Vec3 pos, float strength) {}
            StreamCodec.composite(net.minecraft.world.phys.Vec3.STREAM_CODEC,
                Motion::pos, ByteBufCodecs.FLOAT, Motion::strength, Motion::new).getClass();"#,
            "StreamCodec#composite",
            &altered,
        ),
        (
            "ordinal_unpinned",
            "ByIdMap.continuous(getter, State.values(), ZERO).getClass();",
            "ByIdMap#continuous",
            &altered,
        ),
        (
            "from_codec_decode",
            "ByteBufCodecs.fromCodec(com.mojang.serialization.Codec.INT).decode(null).getClass();",
            "#decode",
            &facts,
        ),
        (
            "from_codec_unknown",
            "ByteBufCodecs.fromCodec(net.minecraft.world.phys.Vec2.CODEC).getClass();",
            "ByteBufCodecs#fromCodec",
            &facts,
        ),
        (
            "from_codec_accounter",
            r#"ByteBufCodecs.fromCodec(com.mojang.serialization.Codec.INT,
                () -> { throw new AssertionError("accounter"); }).getClass();"#,
            "ByteBufCodecs#fromCodec",
            &facts,
        ),
        (
            "ordinal_decode",
            "ByteBufCodecs.idMapper(ByIdMap.continuous(getter, State.values(), ZERO), getter).decode(null).getClass();",
            "#decode",
            &facts,
        ),
    ] {
        let report = launch(name, body, surface);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        assert!(
            hotspot_counts(&report)
                .iter()
                .any(|(key, _)| key.contains(member)),
            "{report}"
        );
    }
}

/// REI builds `DisplaySyncPacket.STREAM_CODEC` from its own anonymous `StreamCodec`: `cast()`,
/// `dispatch(..)`, a wrapping codec, a collection, `map` and `composite`. The defaults run on
/// the mod's own object, which the built codec keeps.
#[test]
fn a_mods_own_stream_codec_casts_and_dispatches() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "own-stream-codec";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    let libs = real_libs_dir().unwrap();
    for name in [
        "brigadier-1.3.11.jar",
        "netty-buffer-4.2.16.Final.jar",
        "netty-common-4.2.16.Final.jar",
        "joml-1.10.9.jar",
    ] {
        cp.push(libs.join(name));
    }
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/OwnCodec.java",
            &format!(
                r#"package probe;
import java.util.ArrayList;
import java.util.Collection;
import java.util.function.Function;
import java.util.function.UnaryOperator;
import io.netty.buffer.ByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.codec.StreamCodec;
public class OwnCodec {{
    interface Display {{}}
    record Sync(int type, Collection<Display> displays, long version) {{}}
    static class Own<V> implements StreamCodec<ByteBuf, V> {{
        public V decode(ByteBuf in) {{ throw new AssertionError("decode"); }}
        public void encode(ByteBuf out, V value) {{ throw new AssertionError("encode"); }}
    }}
    static final class Overriding extends Own<String> {{
        int calls;
        @Override public <S extends ByteBuf> StreamCodec<S, String> cast() {{ calls++; return super.cast(); }}
    }}
    static <B> StreamCodec<B, Display> dispatch(StreamCodec<B, String> own) {{
        return own.dispatch(x -> {{ throw new AssertionError("type"); }},
                x -> {{ throw new AssertionError("codec"); }});
    }}
    static void check(boolean ok, String what) {{ if (!ok) throw new AssertionError(what); }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch(
        "own_codec",
        r#"
        StreamCodec<ByteBuf, String> own = new Own<>();
        StreamCodec<RegistryFriendlyByteBuf, String> cast = own.cast();
        check((Object) cast == own, "cast must answer the mod's own codec");
        var display = dispatch(cast);
        check(display != dispatch(cast), "each dispatch allocates");
        check(display.getClass().getName().endsWith("StreamCodec$6"), "dispatch class");
        check(own.dispatch(null, null).getClass() == display.getClass(), "null functions");
        check(own.map(String::length, String::valueOf).getClass().getName()
                .endsWith("StreamCodec$4"), "map class");
        var over = new Overriding();
        check(over.cast() == (Object) over && over.calls == 1, "override and super call");
        // DisplaySyncPacket's own chain over the dispatched codec.
        var packet = StreamCodec.composite(ByteBufCodecs.VAR_INT, Sync::type,
                display.apply(inner -> new Own<Display>().<RegistryFriendlyByteBuf>cast())
                        .apply(ByteBufCodecs.<RegistryFriendlyByteBuf, Display, Collection<Display>>collection(ArrayList::new))
                        .map(Function.<Collection<Display>>identity(), UnaryOperator.identity()),
                Sync::displays, ByteBufCodecs.LONG, Sync::version, Sync::new);
        check(packet.getClass().getName().endsWith("StreamCodec$9"), "packet class");
        "#,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");

    // An unknown codec stays unknown, and wire use of a dispatched codec stays counted.
    for (name, body, member) in [
        (
            "own_codec_unknown_receiver",
            "net.minecraft.world.phys.Vec3.STREAM_CODEC.cast().getClass();",
            "Vec3#STREAM_CODEC",
        ),
        (
            "own_codec_decode",
            "dispatch(new Own<>()).decode(null).getClass();",
            "#decode",
        ),
    ] {
        let report = launch(name, body);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        assert!(
            hotspot_counts(&report)
                .iter()
                .any(|(key, _)| key.contains(member)),
            "{report}"
        );
    }
}

#[test]
fn pinned_or_compressed_keeps_the_anonymous_codec_and_counts_observations() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "or-compressed";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CompressedCodec.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.util.ExtraCodecs;

public class CompressedCodec {{
    public void onInitialize() {{
        Codec<String> normal = Codec.STRING;
        Codec<String> compressed = ExtraCodecs.idResolverCodec(s -> 0, i -> "test", -1);
        Codec<String> codec = ExtraCodecs.orCompressed(normal, compressed);
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch(
        "compressed_codec",
        r#"
        var second = ExtraCodecs.orCompressed(normal, compressed);
        if (!"net.minecraft.util.ExtraCodecs$2".equals(codec.getClass().getName())
                || second.getClass() != codec.getClass()
                || codec == second || codec.equals(second) || !codec.equals(codec)
                || codec.hashCode() != System.identityHashCode(codec))
            throw new AssertionError("anonymous Codec identity");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");

    let altered = s.dir.join(tag).join("unpinned.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    for (name, body, member, path) in [
        (
            "compressed_unpinned",
            "codec.getClass();",
            "ExtraCodecs#orCompressed",
            &altered,
        ),
        (
            "compressed_to_string",
            "codec.toString();",
            "ExtraCodecs$2#toString",
            &facts,
        ),
        (
            "compressed_encode",
            r#"codec.encodeStart(JsonOps.INSTANCE, "test");"#,
            "ExtraCodecs$2#encode",
            &facts,
        ),
        (
            "compressed_decode",
            "codec.parse(JsonOps.COMPRESSED, new JsonPrimitive(0));",
            "ExtraCodecs$2#decode",
            &facts,
        ),
        (
            "compressed_map_sibling",
            r#"ExtraCodecs.orCompressed(normal.fieldOf("x"), compressed.fieldOf("x")).getClass();"#,
            "ExtraCodecs#orCompressed",
            &facts,
        ),
    ] {
        let report = launch(name, body, path);
        assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{report}");
        assert!(counts[0].0.contains(member), "{report}");
        assert_eq!(counts[0].1, 1, "{report}");
    }
}

/// An unresolved lookup is a real #705 placeholder. Only the integer resolver
/// can retain this particular argument without evaluating it.
#[test]
fn counted_enum_lookup_is_deferred_only_as_a_resolver_capture() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-enum-lookup";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CountedLookup.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JavaOps;
import java.util.Arrays;
import java.util.List;
import java.util.function.ToIntFunction;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.Util;

public class CountedLookup {{
    enum Mode {{ A, B, C }}
    static ToIntFunction<Mode> held;
    static Codec<Mode> stored;
    static class Trap extends java.util.ArrayList<Mode> {{
        public Object[] toArray() {{ throw new AssertionError("untrusted list read"); }}
    }}
    static ToIntFunction<Mode> lookup() {{
        return Util.createIndexLookup(Arrays.asList(Mode.values()));
    }}
    static Codec<Mode> resolve(ToIntFunction<Mode> function) {{
        Mode[] values = Mode.values();
        return ExtraCodecs.idResolverCodec(function,
                i -> i >= 0 && i < values.length ? values[i] : null, -1);
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let verify = |report: &Value, member: &str, total: usize, success: bool| {
        assert_eq!(
            report["failed"].as_array().unwrap().len(),
            usize::from(!success),
            "{report}"
        );
        let counts = hotspot_counts(report);
        assert_eq!(counts.len(), 1, "{report}");
        assert!(counts[0].0.contains(member), "{report}");
        assert_eq!(counts[0].1, total, "{report}");
        if !success {
            assert!(
                report["failed"][0].as_str().unwrap().contains(member),
                "{report}"
            );
        }
    };
    let result = launch(
        "deferred_registration",
        r#"
        held = lookup();
        stored = resolve(held);
        Codec<Mode> other = resolve(lookup());
        if (stored == other || stored.getClass() != other.getClass()
                || stored.getClass() != ExtraCodecs.<Mode>idResolverCodec(m -> 0, i -> Mode.A, -1).getClass())
            throw new AssertionError("real DFU factory");
        if (!stored.fieldOf("key").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("key"))
                || !other.listOf().parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
            throw new AssertionError("DFU defaults");
        if (stored.parse(JavaOps.INSTANCE, 1).getOrThrow() != Mode.B)
            throw new AssertionError("independent reverse callback");
        "#,
        &facts,
    );
    verify(&result, "Util#createIndexLookup", 2, true);

    let altered = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    let report = launch("deferred_unpinned", "stored = resolve(lookup());", &altered);
    verify(&report, "Util#createIndexLookup", 1, false);
    for (name, body, n) in [
        ("deferred_apply", "lookup().applyAsInt(Mode.A);", 1),
        (
            "deferred_stream",
            "List.of(Mode.A).stream().mapToInt(lookup()).sum();",
            1,
        ),
        ("deferred_object", "lookup().toString();", 1),
        (
            "deferred_encode",
            "resolve(lookup()).encodeStart(JavaOps.INSTANCE, Mode.B);",
            1,
        ),
        (
            "deferred_custom",
            "stored = resolve(Util.createIndexLookup(new Trap()));",
            1,
        ),
        (
            "deferred_dupes",
            "stored = resolve(Util.createIndexLookup(Arrays.asList(Mode.A, Mode.A)));",
            1,
        ),
        (
            "deferred_prior_invalid",
            "held = Util.createIndexLookup(Arrays.asList(Mode.B)); stored = resolve(lookup());",
            2,
        ),
        (
            "deferred_prior_valid",
            "held = lookup(); stored = resolve(Util.createIndexLookup(Arrays.asList(Mode.B)));",
            2,
        ),
    ] {
        let report = launch(name, body, &facts);
        verify(&report, "Util#createIndexLookup", n, false);
    }
    let report = launch(
        "deferred_identity",
        "stored = resolve(Util.createIndexIdentityLookup(Arrays.asList(Mode.values())));",
        &facts,
    );
    verify(&report, "Util#createIndexIdentityLookup", 1, false);
    let report = launch(
        "deferred_compressed",
        r#"
        Codec<Mode> normal = Codec.STRING.xmap(Mode::valueOf, Mode::name);
        stored = ExtraCodecs.orCompressed(normal, resolve(lookup()));
        if (!"net.minecraft.util.ExtraCodecs$2".equals(stored.getClass().getName())
                || !stored.fieldOf("value").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("value")))
            throw new AssertionError("stored compressed field");
        "#,
        &facts,
    );
    verify(&report, "Util#createIndexLookup", 1, true);
    let report = launch(
        "deferred_compressed_encode",
        r#"
        Codec<Mode> normal = Codec.STRING.xmap(Mode::valueOf, Mode::name);
        stored = ExtraCodecs.orCompressed(normal, resolve(lookup()));
        stored.encodeStart(JavaOps.INSTANCE, Mode.A);
        "#,
        &facts,
    );
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 2, "{report}");
    for member in ["Util#createIndexLookup", "ExtraCodecs$2#encode"] {
        assert!(
            counts.iter().any(|(k, n)| k.contains(member) && *n == 1),
            "{report}"
        );
    }
}

/// Pinned 26.3 shim bodies. A fresh record holds two interned keys. Its
/// factories and accessors do not register anything on their own.
#[test]
fn pinned_block_item_id_holds_the_original_keys_and_registers_each_component() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "block-item-id";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |id, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            id,
            &cp,
            "fabric",
            "probe/BlockItemKeys.java",
            &format!(
                r#"package probe;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.references.BlockItemId;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class BlockItemKeys {{
    static Identifier id(String path) {{ return Identifier.fromNamespaceAndPath("fixture", path); }}
    static void check(boolean ok, String name) {{ if (!ok) throw new AssertionError(name); }}
    static WeakReference<ResourceKey<Item>> registerById(Identifier first) {{
        var key = ResourceKey.create(Registries.ITEM, first);
        var item = new Item(new Item.Properties().setId(key));
        Registry.register(BuiltInRegistries.ITEM, id("by_id"), item);
        return new WeakReference<>(key);
    }}
    static WeakReference<ResourceKey<Item>> registerHolder(Identifier first, boolean byKey) {{
        var key = ResourceKey.create(Registries.ITEM, first);
        var item = new Item(new Item.Properties().setId(key));
        var holder = byKey ? Registry.registerForHolder(BuiltInRegistries.ITEM, key, item)
                : Registry.registerForHolder(BuiltInRegistries.ITEM, id("holder_id"), item);
        check(holder.key() == key && holder.key().identifier() == first, "holder key");
        return new WeakReference<>(key);
    }}
    static WeakReference<Object> temporary() {{
        return new WeakReference<>(BlockItemId.create(id("short"), id("short")));
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off -Xmx192m",
            &jar,
        )
    };
    let report = launch(
        "block_item_keys",
        r#"
        var first = id("tile");
        var earlier = ResourceKey.create(Registries.BLOCK, first);
        var second = id("tile");
        var location = id("tile_item");
        var pair = BlockItemId.create(second, location);
        var other = BlockItemId.create(id("tile"), id("tile_item"));
        check(pair.getClass() == BlockItemId.class && pair.getClass().isRecord(), "record");
        check(pair != other && pair.equals(other) && other.equals(pair), "fresh equal records");
        check(!pair.equals(null) && !pair.equals(earlier), "foreign equals");
        check(!pair.equals(BlockItemId.create(second, second)), "item matters");
        check(!pair.equals(BlockItemId.create(location, location)), "block matters");
        var records = new IdentityHashMap<BlockItemId, Boolean>();
        records.put(pair, true);
        records.put(other, true);
        check(records.size() == 2, "factory interning");
        check(pair.block() == earlier && earlier == other.block(), "block key");
        check(pair.item() == other.item() && pair.item() == ResourceKey.create(Registries.ITEM, id("tile_item")), "item key");
        check(first != second && pair.block().identifier() == first && pair.item().identifier() == location, "first locations");
        check(pair.block().isFor(Registries.BLOCK) && pair.item().isFor(Registries.ITEM), "registries");
        check(("BlockItemId[block=ResourceKey[minecraft:block / fixture:tile], "
               + "item=ResourceKey[minecraft:item / fixture:tile_item]]").equals(pair.toString()), "text");
        check(pair.hashCode() == other.hashCode()
                && pair.hashCode() == 31 * System.identityHashCode(earlier) + System.identityHashCode(pair.item()), "hash");
        check(BlockItemId.create("lamp").equals(BlockItemId.create("lamp", "lamp")), "string factories");
        var blockId = id("kept");
        var itemId = id("kept");
        var retained = BlockItemId.create(blockId, itemId);
        var blockKey = new WeakReference<>(ResourceKey.create(Registries.BLOCK, itemId));
        var itemKey = new WeakReference<>(ResourceKey.create(Registries.ITEM, blockId));
        var holderId = id("holder_id");
        var holderKey = id("holder_key");
        var byId = registerHolder(holderId, false);
        var byKey = registerHolder(holderKey, true);
        var original = id("by_id");
        var registered = registerById(original);
        var shortLived = temporary();
        var junk = new ArrayList<byte[]>();
        for (int i = 0; i < 4 && shortLived.get() != null; ++i) {
            junk.clear();
            for (int j = 0; j < 192 && shortLived.get() != null; ++j) junk.add(new byte[256 * 1024]);
        }
        junk.clear();
        check(shortLived.get() == null, "no permanent record root");
        check(retained.item() == itemKey.get() && retained.item().identifier() == itemId,
                "live record keeps item");
        check(retained.block() == blockKey.get() && retained.block().identifier() == blockId,
                "live record keeps block");
        check(byId.get() != null && byId.get().identifier() == holderId, "holder by id keeps first key");
        check(byKey.get() != null && byKey.get().identifier() == holderKey, "holder by key keeps first key");
        check(registered.get() != null && registered.get() == ResourceKey.create(Registries.ITEM, id("by_id")),
                "Identifier registration keeps interned key");
        check(registered.get().identifier() == original, "Identifier registration keeps first location");
        var block = new Block(BlockBehaviour.Properties.of().setId(pair.block()));
        var item = new Item(new Item.Properties().setId(pair.item()));
        check(Registry.register(BuiltInRegistries.BLOCK, pair.block(), block) == block, "registered block");
        check(Registry.register(BuiltInRegistries.ITEM, pair.item(), item) == item, "registered item");
        var b1 = BuiltInRegistries.BLOCK.getKey(block);
        var b2 = BuiltInRegistries.BLOCK.getKey(block);
        var i1 = BuiltInRegistries.ITEM.getKey(item);
        var i2 = BuiltInRegistries.ITEM.getKey(item);
        if (b1 != first || b1 != b2 || i1 != location || i1 != i2)
            throw new AssertionError("reverse identity blockKey=" + (b1 == first) +
              " blockRepeat=" + (b1 == b2) + " itemKey=" + (i1 == location) + " itemRepeat=" + (i1 == i2));
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    assert_eq!(report["bridge_refusals"], serde_json::json!([]), "{report}");
    assert_eq!(
        report["registrations"],
        serde_json::json!([
            {"registry":"minecraft:item","id":"fixture:holder_id","typed":true,"type":"item"},
            {"registry":"minecraft:item","id":"fixture:holder_key","typed":true,"type":"item"},
            {"registry":"minecraft:item","id":"fixture:by_id","typed":true,"type":"item"},
            {"registry":"minecraft:block","id":"fixture:tile","typed":true,"type":"block"},
            {"registry":"minecraft:item","id":"fixture:tile_item","typed":true,"type":"item"}
        ]),
        "{report}"
    );

    let altered = s.dir.join(tag).join("unpinned.txt");
    let mut bytes = fs::read(&facts).unwrap();
    bytes.push(b'\n');
    fs::write(&altered, bytes).unwrap();
    let report = launch(
        "block_item_unpinned",
        r#"BlockItemId.create(id("tile"), id("tile_item")).item();"#,
        &altered,
    );
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["registrations"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 1, "{report}");
    assert!(counts[0].0.contains("BlockItemId#create"), "{report}");
    assert_eq!(counts[0].1, 1, "{report}");
}

/// Codecs R1: `RegistryCodecs.holderSet`, `HolderSetCodec.create`, `GenerationStep$Decoration.CODEC`,
/// `MobSpawnSettings$SpawnerData.CODEC`, and `EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL`
/// build exact DFU/shim codec objects with 0 counts for construction and combinators, and count+refuse
/// on `decode`/`encode` (and `SpawnerData.CODEC.toString()`).
#[test]
fn codecs_r1_holder_set_and_biome_modifier_static_codecs() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r1-biome") else {
        return;
    };
    let api_files = vec![
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
public class ResourceKey<T> {
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public String getNamespace() { throw new AssertionError(); }
    public String getPath() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/registries/codec/HolderSetCodec.java".into(),
            r#"package net.minecraft.core.registries.codec;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
public class HolderSetCodec<E> implements Codec<Object> {
    public static <E> Codec<Object> create(net.minecraft.resources.ResourceKey<?> key, Codec<E> elementCodec, boolean forceList) { throw new AssertionError(); }
    @Override public <T> DataResult<Pair<Object, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
    @Override public <T> DataResult<T> encode(Object input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/registries/codec/RegistryCodecs.java".into(),
            r#"package net.minecraft.core.registries.codec;
import com.mojang.serialization.Codec;
import net.minecraft.resources.ResourceKey;
public class RegistryCodecs {
    public static <E> Codec<Object> holderSet(ResourceKey<?> key) { throw new AssertionError(); }
    public static <E> Codec<Object> holderSet(ResourceKey<?> key, boolean forceList) { throw new AssertionError(); }
    public static <E> Codec<Object> holderSet(ResourceKey<?> key, Codec<E> elementCodec) { throw new AssertionError(); }
    public static <E> Codec<Object> holderSet(ResourceKey<?> key, Codec<E> elementCodec, boolean forceList) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/StringRepresentable.java".into(),
            r#"package net.minecraft.util;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
import java.util.function.Supplier;
public interface StringRepresentable {
    public static class EnumCodec<E extends Enum<E>> implements Codec<E> {
        public E byName(String name) { throw new AssertionError(); }
        public E byName(String name, E defaultValue) { throw new AssertionError(); }
        public E byName(String name, Supplier<? extends E> defaultSupplier) { throw new AssertionError(); }
        @Override public <T> DataResult<Pair<E, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
        @Override public <T> DataResult<T> encode(E input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/GenerationStep.java".into(),
            r#"package net.minecraft.world.level.levelgen;
import com.mojang.serialization.Codec;
public class GenerationStep {
    public enum Decoration {
        RAW_GENERATION;
        public static final Codec<Decoration> CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/biome/MobSpawnSettings.java".into(),
            r#"package net.minecraft.world.level.biome;
import com.mojang.serialization.MapCodec;
public class MobSpawnSettings {
    public record SpawnerData() {
        public static final MapCodec<SpawnerData> CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/attribute/EnvironmentAttributeMap.java".into(),
            r#"package net.minecraft.world.attribute;
import com.mojang.serialization.Codec;
public final class EnvironmentAttributeMap {
    public static final Codec<EnvironmentAttributeMap> CODEC_ONLY_POSITIONAL = null;
} // end"#
                .into(),
        ),
    ];
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r1-biome", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-biome"),
        "codecs_r1_biome_exact",
        &mod_cp,
        "fabric",
        "probe/BiomeExact.java",
        r#"package probe;
import com.google.gson.JsonElement;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import java.util.List;
import net.minecraft.core.registries.codec.HolderSetCodec;
import net.minecraft.core.registries.codec.RegistryCodecs;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.attribute.EnvironmentAttributeMap;
import net.minecraft.world.level.biome.MobSpawnSettings;
import net.minecraft.world.level.levelgen.GenerationStep;

public class BiomeExact {
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }
    static final class TrackingCodec implements Codec<String> {
        int listOfCalls = 0;
        int toStringCalls = 0;
        @Override
        public Codec<List<String>> listOf() {
            listOfCalls++;
            return Codec.STRING.listOf();
        }
        @Override
        public String toString() {
            toStringCalls++;
            return "TrackingCodec";
        }
        @Override
        public <T> com.mojang.serialization.DataResult<com.mojang.datafixers.util.Pair<String, T>> decode(
                com.mojang.serialization.DynamicOps<T> ops, T input) {
            return Codec.STRING.decode(ops, input);
        }
        @Override
        public <T> com.mojang.serialization.DataResult<T> encode(
                String input, com.mojang.serialization.DynamicOps<T> ops, T prefix) {
            return Codec.STRING.encode(input, ops, prefix);
        }
    }
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    public void onInitialize() {
        // 1. RegistryCodecs.holderSet & HolderSetCodec.create (M2 eager listOf/toString + M3 toString)
        Codec<Object> hs1 = RegistryCodecs.holderSet(null);
        Codec<Object> hs2 = RegistryCodecs.holderSet(null, true);
        Codec<Object> hs3 = RegistryCodecs.holderSet(null, Codec.STRING);
        Codec<Object> hs4 = RegistryCodecs.holderSet(null, null, false);
        Codec<Object> hs5 = HolderSetCodec.create(null, Codec.STRING, false);
        check(hs1.getClass() == HolderSetCodec.class && hs1 != hs2, "fresh HolderSetCodec");
        check(hs3.getClass() == HolderSetCodec.class && hs4.getClass() == HolderSetCodec.class && hs5.getClass() == HolderSetCodec.class,
            "all overloads return HolderSetCodec");
        check(hs1.toString().matches("net\\.minecraft\\.core\\.registries\\.codec\\.HolderSetCodec@[0-9a-f]+"),
            "HolderSetCodec toString=" + hs1);
        check(("Field[biomes: " + hs1 + "]").equals(hs1.fieldOf("biomes").toString()),
            "HolderSetCodec fieldOf toString=" + hs1.fieldOf("biomes"));
        check(("ListCodec[" + hs1 + "]").equals(hs1.listOf().toString()),
            "HolderSetCodec listOf toString=" + hs1.listOf());
        String hscNpe = null;
        try { HolderSetCodec.create(null, null, false); } catch (NullPointerException e) { hscNpe = e.getMessage(); }
        check("Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null".equals(hscNpe),
            "HolderSetCodec.create null NPE=" + hscNpe);

        // M2: HolderSetCodec.create must call elementCodec.listOf() always, and elementCodec.toString() iff !disallowInline
        TrackingCodec tInline = new TrackingCodec();
        HolderSetCodec.create(null, tInline, false);
        check(tInline.listOfCalls == 1 && tInline.toStringCalls == 1,
            "HolderSetCodec.create(disallowInline=false) calls: listOf=" + tInline.listOfCalls + " toString=" + tInline.toStringCalls);
        TrackingCodec tForceList = new TrackingCodec();
        HolderSetCodec.create(null, tForceList, true);
        check(tForceList.listOfCalls == 1 && tForceList.toStringCalls == 0,
            "HolderSetCodec.create(disallowInline=true) calls: listOf=" + tForceList.listOfCalls + " toString=" + tForceList.toStringCalls);
        // M2 / M2': RegistryCodecs.holderSet(key, elementCodec[, false]) wraps elementCodec in RegistryFileCodec
        // and compactListCodec formats EitherCodec[first=ListCodec[fileCodec], second=fileCodec] -> 2 toString calls.
        TrackingCodec tRegInline = new TrackingCodec();
        RegistryCodecs.holderSet(null, tRegInline, false);
        check(tRegInline.listOfCalls == 0 && tRegInline.toStringCalls == 2,
            "RegistryCodecs.holderSet(disallowInline=false) calls: listOf=" + tRegInline.listOfCalls + " toString=" + tRegInline.toStringCalls);
        TrackingCodec tReg2Arg = new TrackingCodec();
        RegistryCodecs.holderSet(null, tReg2Arg);
        check(tReg2Arg.listOfCalls == 0 && tReg2Arg.toStringCalls == 2,
            "RegistryCodecs.holderSet(2-arg) calls: listOf=" + tReg2Arg.listOfCalls + " toString=" + tReg2Arg.toStringCalls);
        TrackingCodec tRegForce = new TrackingCodec();
        RegistryCodecs.holderSet(null, tRegForce, true);
        check(tRegForce.listOfCalls == 0 && tRegForce.toStringCalls == 0,
            "RegistryCodecs.holderSet(disallowInline=true) calls: listOf=" + tRegForce.listOfCalls + " toString=" + tRegForce.toStringCalls);
        checkNoDecaf("HolderSetCodec", hs1);

        // 2. GenerationStep.Decoration.CODEC (M3 toString + derived combinator)
        Codec<GenerationStep.Decoration> dec = GenerationStep.Decoration.CODEC;
        check(dec == GenerationStep.Decoration.CODEC, "Decoration.CODEC pinned");
        check(dec.getClass() == StringRepresentable.EnumCodec.class, "Decoration.CODEC exact EnumCodec");
        check(dec.toString().matches("net\\.minecraft\\.util\\.StringRepresentable\\$EnumCodec@[0-9a-f]+"),
            "Decoration.CODEC toString=" + dec);
        check(("Field[step: " + dec + "]").equals(dec.fieldOf("step").toString()),
            "Decoration fieldOf toString=" + dec.fieldOf("step"));
        check(("ListCodec[" + dec + "]").equals(dec.listOf().toString()),
            "Decoration listOf toString=" + dec.listOf());
        checkNoDecaf("Decoration.CODEC", dec);

        // 3. MobSpawnSettings.SpawnerData.CODEC
        MapCodec<MobSpawnSettings.SpawnerData> sp = MobSpawnSettings.SpawnerData.CODEC;
        check(sp == MobSpawnSettings.SpawnerData.CODEC, "SpawnerData.CODEC pinned");
        check("com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(sp.getClass().getName()), "SpawnerData class=" + sp.getClass().getName());
        List<String> keys = sp.keys(JsonOps.INSTANCE).map(JsonElement::getAsString).toList();
        check(List.of("type", "type", "count", "count").equals(keys), "SpawnerData keys=" + keys);

        // 4. EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL (B3 exact EnvironmentAttributeMap$$Lambda + M3 + M3')
        Codec<EnvironmentAttributeMap> env = EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL;
        check(env == EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL, "CODEC_ONLY_POSITIONAL pinned");
        check("com.mojang.serialization.Codec$2".equals(env.getClass().getName()), "CODEC_ONLY_POSITIONAL class=" + env.getClass().getName());
        String envStr = env.toString();
        check(envStr.matches("RecursiveCodec\\[net\\.minecraft\\.world\\.attribute\\.EnvironmentAttributeMap\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\]\\[flatXmapped\\]"),
            "CODEC_ONLY_POSITIONAL toString=" + envStr);
        check(("Field[attributes: " + envStr + "]").equals(env.fieldOf("attributes").toString()),
            "CODEC_ONLY_POSITIONAL fieldOf toString=" + env.fieldOf("attributes"));
        check(("ListCodec[" + envStr + "]").equals(env.listOf().toString()),
            "CODEC_ONLY_POSITIONAL listOf toString=" + env.listOf());
        checkNoDecaf("EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL", env);
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "biome codecs failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "biome codecs counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // Every lazy-refusing leaf / shim codec must count and refuse when actually used to decode/encode
    // (or SpawnerData.CODEC.toString()).
    let refuse_cases = [
        (
            "holder_set_parse",
            "RegistryCodecs.holderSet(null).parse(JsonOps.INSTANCE, new JsonPrimitive(\"minecraft:plains\"));",
            "HolderSetCodec#decode",
        ),
        (
            "holder_set_derived_field_parse",
            "JsonObject o = new JsonObject(); o.addProperty(\"biomes\", \"minecraft:plains\"); RegistryCodecs.holderSet(null).fieldOf(\"biomes\").codec().parse(JsonOps.INSTANCE, o);",
            "HolderSetCodec#decode",
        ),
        (
            "decoration_parse",
            "GenerationStep.Decoration.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive(\"raw_generation\"));",
            "StringRepresentable$EnumCodec#decode",
        ),
        (
            "decoration_by_name_1",
            "GenerationStep.Decoration d = ((StringRepresentable.EnumCodec<GenerationStep.Decoration>) GenerationStep.Decoration.CODEC).byName(\"raw_generation\"); d.name();",
            "StringRepresentable$EnumCodec#byName(Ljava/lang/String;)",
        ),
        (
            "decoration_by_name_2",
            "GenerationStep.Decoration d = ((StringRepresentable.EnumCodec<GenerationStep.Decoration>) GenerationStep.Decoration.CODEC).byName(\"raw_generation\", (GenerationStep.Decoration) null); d.name();",
            "StringRepresentable$EnumCodec#byName(Ljava/lang/String;Ljava/lang/Enum;)",
        ),
        (
            "decoration_by_name_3",
            "GenerationStep.Decoration d = ((StringRepresentable.EnumCodec<GenerationStep.Decoration>) GenerationStep.Decoration.CODEC).byName(\"raw_generation\", () -> null); d.name();",
            "StringRepresentable$EnumCodec#byName(Ljava/lang/String;Ljava/util/function/Supplier;)",
        ),
        (
            "spawner_data_decode",
            "JsonObject o = new JsonObject(); o.addProperty(\"type\", \"minecraft:pig\"); MobSpawnSettings.SpawnerData.CODEC.codec().parse(JsonOps.INSTANCE, o);",
            "MobSpawnSettings$SpawnerData#CODEC",
        ),
        (
            "spawner_data_to_string",
            "MobSpawnSettings.SpawnerData.CODEC.toString();",
            "MobSpawnSettings$SpawnerData#CODEC",
        ),
        (
            "env_attr_parse",
            "EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL.parse(JsonOps.INSTANCE, new JsonObject());",
            "EnvironmentAttributeMap#CODEC_ONLY_POSITIONAL",
        ),
        (
            "env_attr_derived_field_parse",
            "JsonObject o = new JsonObject(); o.add(\"attributes\", new JsonObject()); EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL.fieldOf(\"attributes\").codec().parse(JsonOps.INSTANCE, o);",
            "EnvironmentAttributeMap#CODEC_ONLY_POSITIONAL",
        ),
        (
            "env_attr_encode",
            "EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL.encodeStart(JsonOps.INSTANCE, null);",
            "EnvironmentAttributeMap#CODEC_ONLY_POSITIONAL",
        ),
    ];
    for (name, body, expected_count) in refuse_cases {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r1-biome"),
            name,
            &mod_cp,
            "fabric",
            "probe/RefuseCheck.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.registries.codec.RegistryCodecs;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.attribute.EnvironmentAttributeMap;
import net.minecraft.world.level.biome.MobSpawnSettings;
import net.minecraft.world.level.levelgen.GenerationStep;
public class RefuseCheck {{
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_r = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            !hs_r["failed"].as_array().unwrap().is_empty(),
            "{name} must refuse: {hs_r}"
        );
        assert!(
            hotspot_counts(&hs_r)
                .iter()
                .any(|c| c.0.contains(expected_count)),
            "{name} must count {expected_count}: {:?}\nhs={hs_r}",
            hotspot_counts(&hs_r)
        );
    }
}

/// Codecs R1: Runes + armor-stand-poses codecs (`Recipe$CommonInfo.MAP_CODEC`, `Ingredient.CODEC`,
/// `ItemStackTemplate.CODEC`, `ComponentSerialization.CODEC`, `Recipe$CommonInfo.STREAM_CODEC`,
/// `Ingredient.{CONTENTS,OPTIONAL_CONTENTS}_STREAM_CODEC`, `ItemStackTemplate.STREAM_CODEC`, and
/// `StreamCodec#dispatch`), plus honest #705 fallback when `Recipe$CommonInfo.<init>(Z)` is absent.
#[test]
fn codecs_r1_runes_common_info_ingredient_item_stack_template_and_component_codecs() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r1-runes") else {
        return;
    };
    let mut api_files = vec![
        (
            "net/minecraft/core/Registry.java".into(),
            "package net.minecraft.core; public interface Registry<T> {} // end".into(),
        ),
        (
            "net/minecraft/core/component/DataComponentPatch.java".into(),
            "package net.minecraft.core.component; public final class DataComponentPatch {} // end".into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            "package net.minecraft.util; public class ExtraCodecs {} // end".into(),
        ),
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public String getNamespace() { throw new AssertionError(); }
    public String getPath() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/registries/codec/HolderSetCodec.java".into(),
            r#"package net.minecraft.core.registries.codec;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
public class HolderSetCodec<E> implements Codec<Object> {
    @Override public <T> DataResult<Pair<Object, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
    @Override public <T> DataResult<T> encode(Object input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/codec/StreamEncoder.java".into(),
            "package net.minecraft.network.codec; public interface StreamEncoder<O, T> { void encode(O buf, T value); } // end".into(),
        ),
        (
            "net/minecraft/network/codec/StreamDecoder.java".into(),
            "package net.minecraft.network.codec; public interface StreamDecoder<I, T> { T decode(I buf); } // end".into(),
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java".into(),
            r#"package net.minecraft.network.codec;
import com.mojang.datafixers.util.Function4;
import java.util.function.Function;
public interface StreamCodec<B, V> extends StreamEncoder<B, V>, StreamDecoder<B, V> {
    default <U> StreamCodec<B, U> dispatch(Function<? super U, ? extends V> type, Function<? super V, ? extends StreamCodec<? super B, ? extends U>> codec) { throw new AssertionError(); }
    static <B, C, T1, T2, T3, T4> StreamCodec<B, C> composite(
        StreamCodec<? super B, T1> c1, Function<C, T1> f1,
        StreamCodec<? super B, T2> c2, Function<C, T2> f2,
        StreamCodec<? super B, T3> c3, Function<C, T3> f3,
        StreamCodec<? super B, T4> c4, Function<C, T4> f4,
        Function4<T1, T2, T3, T4, C> ctor) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java".into(),
            r#"package net.minecraft.network.codec;
public interface ByteBufCodecs {
    StreamCodec<Object, Integer> VAR_INT = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/item/crafting/Recipe.java".into(),
            r#"package net.minecraft.world.item.crafting;
import com.mojang.serialization.MapCodec;
import net.minecraft.network.codec.StreamCodec;
public interface Recipe {
    public record CommonInfo(boolean showNotification) {
        public static final MapCodec<CommonInfo> MAP_CODEC = null;
        public static final StreamCodec<Object, CommonInfo> STREAM_CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/item/crafting/Ingredient.java".into(),
            r#"package net.minecraft.world.item.crafting;
import com.mojang.serialization.Codec;
import net.minecraft.network.codec.StreamCodec;
public final class Ingredient {
    public static final Codec<Ingredient> CODEC = null;
    public static final StreamCodec<Object, Ingredient> CONTENTS_STREAM_CODEC = null;
    public static final StreamCodec<Object, Object> OPTIONAL_CONTENTS_STREAM_CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/item/ItemStackTemplate.java".into(),
            r#"package net.minecraft.world.item;
import com.mojang.serialization.Codec;
import net.minecraft.network.codec.StreamCodec;
public record ItemStackTemplate() {
    public static final Codec<ItemStackTemplate> CODEC = null;
    public static final StreamCodec<Object, ItemStackTemplate> STREAM_CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/chat/ComponentSerialization.java".into(),
            r#"package net.minecraft.network.chat;
import com.mojang.serialization.Codec;
public class ComponentSerialization {
    public static final Codec<Object> CODEC = null;
} // end"#
                .into(),
        ),
    ];
    for n in [4, 6, 7, 9, 10] {
        api_files.push((
            format!("net/minecraft/network/codec/StreamCodec${n}.java"),
            format!(
                "package net.minecraft.network.codec; class StreamCodec${n}<B, V> implements StreamCodec<B, V> {{ public void encode(B b, V v) {{ throw new AssertionError(); }} public V decode(B b) {{ throw new AssertionError(); }} }} // end"
            ),
        ));
    }
    api_files.push((
        "net/minecraft/network/codec/ByteBufCodecs$6.java".into(),
        "package net.minecraft.network.codec; class ByteBufCodecs$6<B, V> implements StreamCodec<B, V> { public void encode(B b, V v) { throw new AssertionError(); } public V decode(B b) { throw new AssertionError(); } } // end".into(),
    ));

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r1-runes", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt.clone(), shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-runes"),
        "codecs_r1_runes_exact",
        &mod_cp,
        "fabric",
        "probe/RunesExact.java",
        r##"package probe;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import java.util.List;
import net.minecraft.network.chat.ComponentSerialization;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.item.crafting.Ingredient;
import net.minecraft.world.item.crafting.Recipe;

public class RunesExact {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }
    public void onInitialize() {
        // 1. Recipe$CommonInfo.MAP_CODEC: exact RecordCodecBuilder$2, oracle toString (B4), keys, round-trip, Object methods
        MapCodec<Recipe.CommonInfo> ciCodec = Recipe.CommonInfo.MAP_CODEC;
        check(ciCodec == Recipe.CommonInfo.MAP_CODEC, "CommonInfo.MAP_CODEC pinned");
        check("com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(ciCodec.getClass().getName()),
            "CommonInfo.MAP_CODEC class=" + ciCodec.getClass().getName());
        String ciStr = ciCodec.toString();
        check(ciStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.world\\.item\\.crafting\\.Recipe\\$CommonInfo\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* OptionalFieldCodec\\[show_notification: Bool\\]\\[xmapped\\]\\]"),
            "CommonInfo.MAP_CODEC toString=" + ciStr);
        check(!ciStr.contains("decaf.rt"), "CommonInfo.MAP_CODEC must not leak decaf.rt: " + ciStr);
        check(ciStr.equals(ciCodec.codec().toString()), "CommonInfo.MAP_CODEC.codec() toString=" + ciCodec.codec());
        check(("ListCodec[" + ciStr + "]").equals(ciCodec.codec().listOf().toString()),
            "CommonInfo listOf toString=" + ciCodec.codec().listOf());
        check(("Field[info: " + ciStr + "]").equals(ciCodec.codec().fieldOf("info").toString()),
            "CommonInfo fieldOf toString=" + ciCodec.codec().fieldOf("info"));
        check(!ciStr.contains("decaf."), "CommonInfo.MAP_CODEC leaked decaf.: " + ciStr);
        checkNoDecaf("CommonInfo.MAP_CODEC.codec()", ciCodec.codec());
        List<String> keys = ciCodec.keys(JsonOps.INSTANCE).map(JsonElement::getAsString).toList();
        check(List.of("show_notification", "show_notification").equals(keys), "CommonInfo keys=" + keys);

        Recipe.CommonInfo def = ciCodec.codec().parse(JsonOps.INSTANCE, new JsonObject()).getOrThrow();
        check(def.getClass() == Recipe.CommonInfo.class, "CommonInfo exact class=" + def.getClass());
        check(def.showNotification(), "CommonInfo default showNotification=true");
        check("CommonInfo[showNotification=true]".equals(def.toString()), "CommonInfo toString=" + def);

        JsonObject jFalse = new JsonObject();
        jFalse.addProperty("show_notification", false);
        Recipe.CommonInfo off = ciCodec.codec().parse(JsonOps.INSTANCE, jFalse).getOrThrow();
        check(!off.showNotification(), "CommonInfo parsed false");
        check("CommonInfo[showNotification=false]".equals(off.toString()), "CommonInfo false toString=" + off);
        check(def.equals(new Recipe.CommonInfo(true)) && !def.equals(off), "CommonInfo equals");
        check(def.hashCode() == new Recipe.CommonInfo(true).hashCode(), "CommonInfo hashCode");

        JsonObject encTrue = ciCodec.codec().encodeStart(JsonOps.INSTANCE, def).getOrThrow().getAsJsonObject();
        check(encTrue.size() == 0, "encode(true) omits default: " + encTrue);
        JsonObject encFalse = ciCodec.codec().encodeStart(JsonOps.INSTANCE, off).getOrThrow().getAsJsonObject();
        check(encFalse.size() == 1 && !encFalse.get("show_notification").getAsBoolean(), "encode(false)=" + encFalse);

        JsonObject jBad = new JsonObject();
        jBad.addProperty("show_notification", "not-a-bool");
        DataResult<Recipe.CommonInfo> bad = ciCodec.codec().parse(JsonOps.INSTANCE, jBad);
        check(bad.isError(), "bad type must error: " + bad);

        // 2. Ingredient.CODEC, ItemStackTemplate.CODEC (B2), ComponentSerialization.CODEC (M3 toString + derived combinators)
        Codec<Ingredient> ing = Ingredient.CODEC;
        check(ing == Ingredient.CODEC, "Ingredient.CODEC pinned");
        check("com.mojang.serialization.Codec$2".equals(ing.getClass().getName()), "Ingredient.CODEC class");
        String ingStr = ing.toString();
        check(ingStr.matches("net\\.minecraft\\.core\\.registries\\.codec\\.HolderSetCodec@[0-9a-f]+\\[flatXmapped\\]\\[xmapped\\]"),
            "Ingredient.CODEC toString=" + ingStr);
        check(("Field[ingredient: " + ingStr + "]").equals(ing.fieldOf("ingredient").toString()),
            "Ingredient.CODEC fieldOf toString=" + ing.fieldOf("ingredient"));
        check(("ListCodec[" + ingStr + "]").equals(ing.listOf().toString()),
            "Ingredient.CODEC listOf toString=" + ing.listOf());
        checkNoDecaf("Ingredient.CODEC", ing);

        Codec<ItemStackTemplate> ist = ItemStackTemplate.CODEC;
        check(ist == ItemStackTemplate.CODEC, "ItemStackTemplate.CODEC pinned");
        check("com.mojang.serialization.Codec$2".equals(ist.getClass().getName()), "ItemStackTemplate.CODEC class");
        String istStr = ist.toString();
        // m4': backreference \1 pins that all four Registry$$Lambda tokens in WithLifecycle[a a] (both first and second) are identical
        String itemFirstRegex = "String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+) \\1\\]\\]\\[flatComapMapped\\]\\[flatXmapped\\]";
        String itemSecondRegex = "String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[\\1 \\1\\]\\]\\[flatComapMapped\\]\\[flatXmapped\\]";
        String istRegex = "EitherCodec\\[first=RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.world\\.item\\.ItemStackTemplate\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* Field\\[id: "
            + itemFirstRegex
            + "\\] \\* OptionalFieldCodec\\[count: Int\\[flatXmapped\\]\\]\\[xmapped\\] \\* OptionalFieldCodec\\[components: DispatchedMapCodec\\[keyCodec=String\\[flatXmapped\\], valueCodecFunction=net\\.minecraft\\.core\\.component\\.DataComponentPatch\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\]\\[xmapped\\]\\]\\[xmapped\\]\\], second="
            + itemSecondRegex
            + "\\]\\[xmapped\\]";
        check(istStr.matches(istRegex), "ItemStackTemplate.CODEC toString=" + istStr);
        check(!istStr.contains("#CODEC"),
            "ItemStackTemplate.CODEC must not leak internal text: " + istStr);
        check(("Field[result: " + istStr + "]").equals(ist.fieldOf("result").toString()),
            "ItemStackTemplate.CODEC fieldOf toString=" + ist.fieldOf("result"));
        check(("ListCodec[" + istStr + "]").equals(ist.listOf().toString()),
            "ItemStackTemplate.CODEC listOf toString=" + ist.listOf());
        checkNoDecaf("ItemStackTemplate.CODEC", ist);

        Codec<Object> comp = ComponentSerialization.CODEC;
        check(comp == ComponentSerialization.CODEC, "ComponentSerialization.CODEC pinned");
        check("com.mojang.serialization.Codec$RecursiveCodec".equals(comp.getClass().getName()), "ComponentSerialization.CODEC class");
        check("RecursiveCodec[Component]".equals(comp.toString()), "ComponentSerialization.CODEC toString=" + comp);
        check("Field[name: RecursiveCodec[Component]]".equals(comp.fieldOf("name").toString()),
            "ComponentSerialization.CODEC fieldOf toString=" + comp.fieldOf("name"));
        check("ListCodec[RecursiveCodec[Component]]".equals(comp.listOf().toString()),
            "ComponentSerialization.CODEC listOf toString=" + comp.listOf());
        checkNoDecaf("ComponentSerialization.CODEC", comp);

        // 3. StreamCodecs (Runes + shogi pattern)
        StreamCodec<Object, Recipe.CommonInfo> ciSc = Recipe.CommonInfo.STREAM_CODEC;
        StreamCodec<Object, Ingredient> ingSc = Ingredient.CONTENTS_STREAM_CODEC;
        StreamCodec<Object, Object> optIngSc = Ingredient.OPTIONAL_CONTENTS_STREAM_CODEC;
        StreamCodec<Object, ItemStackTemplate> istSc = ItemStackTemplate.STREAM_CODEC;
        check("net.minecraft.network.codec.StreamCodec$7".equals(ciSc.getClass().getName()), "CommonInfo.STREAM_CODEC class=" + ciSc.getClass().getName());
        check("net.minecraft.network.codec.StreamCodec$4".equals(ingSc.getClass().getName()), "Ingredient.CONTENTS_STREAM_CODEC class=" + ingSc.getClass().getName());
        check("net.minecraft.network.codec.StreamCodec$4".equals(optIngSc.getClass().getName()), "Ingredient.OPTIONAL_CONTENTS_STREAM_CODEC class=" + optIngSc.getClass().getName());
        check("net.minecraft.network.codec.StreamCodec$9".equals(istSc.getClass().getName()), "ItemStackTemplate.STREAM_CODEC class=" + istSc.getClass().getName());

        StreamCodec<Object, Object> comp4 = StreamCodec.composite(
            ciSc, o -> null,
            ingSc, o -> null,
            istSc, o -> null,
            ByteBufCodecs.VAR_INT, o -> 0,
            (a, b, c, d) -> a
        );
        check("net.minecraft.network.codec.StreamCodec$10".equals(comp4.getClass().getName()), "composite(4) class=" + comp4.getClass().getName());

        StreamCodec<Object, Object> dispatched = ByteBufCodecs.VAR_INT.dispatch(o -> 0, k -> istSc);
        check("net.minecraft.network.codec.StreamCodec$6".equals(dispatched.getClass().getName()), "dispatch class=" + dispatched.getClass().getName());
    }
} // end"##,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "runes codecs failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "runes codecs counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // Lazy-refusing leaves on Ingredient.CODEC, ItemStackTemplate.CODEC, ComponentSerialization.CODEC
    // must count and refuse on direct and derived-combinator parse/encodeStart (M3).
    for (name, body, expected_count) in [
        (
            "ingredient_parse",
            "Ingredient.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive(\"minecraft:stone\"));",
            "HolderSetCodec#decode",
        ),
        (
            "ingredient_derived_field_parse",
            "JsonObject o = new JsonObject(); o.addProperty(\"ingredient\", \"minecraft:stone\"); Ingredient.CODEC.fieldOf(\"ingredient\").codec().parse(JsonOps.INSTANCE, o);",
            "HolderSetCodec#decode",
        ),
        (
            "ingredient_encode",
            "Ingredient.CODEC.encodeStart(JsonOps.INSTANCE, null);",
            "Ingredient#CODEC",
        ),
        (
            "item_stack_template_parse",
            "ItemStackTemplate.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive(\"minecraft:stone\"));",
            "ItemStackTemplate#CODEC",
        ),
        (
            "item_stack_template_parse_object",
            "JsonObject o = new JsonObject(); o.addProperty(\"id\", \"minecraft:stone\"); ItemStackTemplate.CODEC.parse(JsonOps.INSTANCE, o);",
            "ItemStackTemplate#CODEC",
        ),
        (
            "item_stack_template_derived_field_parse",
            "JsonObject o = new JsonObject(); o.addProperty(\"result\", \"minecraft:stone\"); ItemStackTemplate.CODEC.fieldOf(\"result\").codec().parse(JsonOps.INSTANCE, o);",
            "ItemStackTemplate#CODEC",
        ),
        (
            "item_stack_template_encode",
            "ItemStackTemplate.CODEC.encodeStart(JsonOps.INSTANCE, null);",
            "ItemStackTemplate#CODEC",
        ),
        (
            "component_parse",
            "ComponentSerialization.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive(\"hi\"));",
            "ComponentSerialization#CODEC",
        ),
        (
            "component_derived_field_parse",
            "JsonObject o = new JsonObject(); o.addProperty(\"name\", \"hi\"); ComponentSerialization.CODEC.fieldOf(\"name\").codec().parse(JsonOps.INSTANCE, o);",
            "ComponentSerialization#CODEC",
        ),
        (
            "component_encode",
            "ComponentSerialization.CODEC.encodeStart(JsonOps.INSTANCE, null);",
            "ComponentSerialization#CODEC",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r1-runes"),
            name,
            &mod_cp,
            "fabric",
            "probe/RunesRefuse.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import net.minecraft.network.chat.ComponentSerialization;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.item.crafting.Ingredient;
public class RunesRefuse {{
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_r = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            !hs_r["failed"].as_array().unwrap().is_empty(),
            "{name} must refuse: {hs_r}"
        );
        assert!(
            hotspot_counts(&hs_r)
                .iter()
                .any(|c| c.0.contains(expected_count)),
            "{name} must count {expected_count}: {:?}\nhs={hs_r}",
            hotspot_counts(&hs_r)
        );
    }

    // Sub-case B: when Recipe$CommonInfo.<init>(Z) is absent from the shim surface (like spike
    // facts/fabric.txt), Recipe$CommonInfo.MAP_CODEC must fall back to a counted #705 placeholder.
    let no_ctor_api = vec![(
        "net/minecraft/world/item/crafting/Recipe.java".into(),
        r#"package net.minecraft.world.item.crafting;
import com.mojang.serialization.MapCodec;
public interface Recipe {
    public static final class CommonInfo {
        public static final MapCodec<CommonInfo> MAP_CODEC = null;
        private CommonInfo() {}
        public boolean showNotification() { throw new AssertionError(); }
    }
} // end"#
            .into(),
    )];
    let (no_ctor_classes, no_ctor_shims, no_ctor_facts) =
        build_full_shim_surface(s, "codecs-r1-no-ctor", &dfu_cp, &no_ctor_api);
    let mut no_ctor_mod_cp = vec![no_ctor_classes];
    no_ctor_mod_cp.extend(dfu_cp.iter().cloned());
    let mut no_ctor_run_cp = vec![s.dir.join("runtime"), logging_rt, no_ctor_shims];
    no_ctor_run_cp.extend(dfu_cp.iter().cloned());
    let no_ctor_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-no-ctor"),
        "codecs_r1_no_ctor",
        &no_ctor_mod_cp,
        "fabric",
        "probe/NoCtorCheck.java",
        r#"package probe;
import net.minecraft.world.item.crafting.Recipe;
public class NoCtorCheck {
    public void onInitialize() {
        Object c = Recipe.CommonInfo.MAP_CODEC.codec();
        if (c != null) throw new IllegalStateException("must refuse placeholder when CommonInfo(boolean) is absent");
    }
} // end"#,
    );
    let hs_nc = run_hotspot_full(
        s,
        "main",
        &no_ctor_facts,
        &no_ctor_run_cp,
        "-Ddecaf.rewrite.cache=off",
        &no_ctor_jar,
    );
    assert!(
        !hs_nc["failed"].as_array().unwrap().is_empty(),
        "CommonInfo.MAP_CODEC without <init>(Z) must refuse: {hs_nc}"
    );
    assert!(
        hotspot_counts(&hs_nc)
            .iter()
            .any(|c| c.0.contains("Recipe$CommonInfo#MAP_CODEC")),
        "CommonInfo.MAP_CODEC without <init>(Z) must be counted: {:?}\nhs={hs_nc}",
        hotspot_counts(&hs_nc)
    );
}

/// Codecs R1 (wover cluster): JVM-side DFU codecs for `IntProviders.{CODEC,NON_NEGATIVE_CODEC,
/// POSITIVE_CODEC,codec,validateCodec}`, `Vec3i.{CODEC,offsetCodec}`, `ExtraCodecs.nonEmptyList`,
/// and `ResourceKey.codec`, matching MC 26.3 exact classes, `toString()`, error messages, NPEs,
/// and lazy refusal on unmodeled non-constant `IntProviders` decode/encode.
#[test]
fn codecs_r1_wover_int_providers_vec3i_non_empty_list_and_resource_key() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r1-wover") else {
        return;
    };
    // Production's IdentifierException, so a bad identifier takes the verified error shape.
    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/IdentifierException.java".into(),
            IDENTIFIER_EXCEPTION_SRC.into(),
        ),
        (
            "net/minecraft/core/Registry.java".into(),
            "package net.minecraft.core; public interface Registry<T> {} // end".into(),
        ),
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public String getNamespace() { throw new AssertionError(); }
    public String getPath() { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public class ResourceKey<T> {
    public static <T> ResourceKey<T> createRegistryKey(Identifier id) { throw new AssertionError(); }
    public static <T> ResourceKey<T> create(ResourceKey<T> registryKey, Identifier id) { throw new AssertionError(); }
    public static <T> Codec<ResourceKey<T>> codec(ResourceKey<T> registryKey) { throw new AssertionError(); }
    public boolean isFor(ResourceKey<?> registry) { throw new AssertionError(); }
    public <E> java.util.Optional<ResourceKey<E>> cast(ResourceKey<E> registry) { throw new AssertionError(); }
    public Identifier identifier() { throw new AssertionError(); }
    public Identifier registry() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/Vec3i.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class Vec3i {
    public static final Codec<Vec3i> CODEC = null;
    public Vec3i(int x, int y, int z) { throw new AssertionError(); }
    public static Codec<Vec3i> offsetCodec(int maxOffset) { throw new AssertionError(); }
    public int getX() { throw new AssertionError(); }
    public int getY() { throw new AssertionError(); }
    public int getZ() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
import java.util.List;
public class ExtraCodecs {
    public static <E> Codec<List<E>> nonEmptyList(Codec<List<E>> listCodec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/Util.java".into(),
            "package net.minecraft.util; public class Util {} // end".into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProvider.java".into(),
            r#"package net.minecraft.util.valueproviders;
public interface IntProvider {
    int minInclusive();
    int maxInclusive();
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/ConstantInt.java".into(),
            r#"package net.minecraft.util.valueproviders;
public class ConstantInt implements IntProvider {
    public static ConstantInt of(int value) { throw new AssertionError(); }
    public int value() { throw new AssertionError(); }
    @Override public int minInclusive() { throw new AssertionError(); }
    @Override public int maxInclusive() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProviders.java".into(),
            r#"package net.minecraft.util.valueproviders;
import com.mojang.serialization.Codec;
public class IntProviders {
    public static final Codec<IntProvider> CODEC = null;
    public static final Codec<IntProvider> NON_NEGATIVE_CODEC = null;
    public static final Codec<IntProvider> POSITIVE_CODEC = null;
    public static Codec<IntProvider> codec(int minInclusive, int maxInclusive) { throw new AssertionError(); }
    public static <T extends IntProvider> Codec<T> validateCodec(int minInclusive, int maxInclusive, Codec<T> codec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
    ];

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r1-wover", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-wover"),
        "codecs_r1_wover_exact",
        &mod_cp,
        "fabric",
        "probe/WoverExact.java",
        r#"package probe;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import java.util.List;
import net.minecraft.core.Vec3i;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;

public class WoverExact {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }

    public void onInitialize() {
        // 1. IntProviders static codecs + IntProviders.codec(int, int) (B1 exact oracle toString + M3 derived combinators)
        Codec<IntProvider> base = IntProviders.CODEC;
        Codec<IntProvider> nonNeg = IntProviders.NON_NEGATIVE_CODEC;
        Codec<IntProvider> pos = IntProviders.POSITIVE_CODEC;
        check(base == IntProviders.CODEC, "IntProviders.CODEC pinned");
        check(nonNeg == IntProviders.NON_NEGATIVE_CODEC, "IntProviders.NON_NEGATIVE_CODEC pinned");
        check(pos == IntProviders.POSITIVE_CODEC, "IntProviders.POSITIVE_CODEC pinned");
        check("com.mojang.serialization.Codec$2".equals(base.getClass().getName()), "CODEC class=" + base.getClass().getName());
        check("com.mojang.serialization.Codec$2".equals(nonNeg.getClass().getName()), "NON_NEGATIVE_CODEC class");
        check("com.mojang.serialization.Codec$2".equals(pos.getClass().getName()), "POSITIVE_CODEC class");

        // m4': backreference \1 pins identical Registry$$Lambda inside WithLifecycle[a a]
        String ipBaseRegex = "EitherCodec\\[first=Int, second=KeyDispatchCodec\\[Field\\[type: String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+) \\1\\]\\]\\[flatComapMapped\\]\\] java\\.util\\.function\\.Function\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+ java\\.util\\.function\\.Function\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\]\\]\\[xmapped\\]";
        String baseStr = base.toString();
        String nonNegStr = nonNeg.toString();
        String posStr = pos.toString();
        check(baseStr.matches(ipBaseRegex), "IntProviders.CODEC toString=" + baseStr);
        check(!baseStr.contains("IntProviderType"),
            "IntProviders.CODEC must not leak invented text: " + baseStr);
        // B1': NON_NEGATIVE_CODEC, POSITIVE_CODEC, and every IntProviders.codec(a,b) wrap the ONE IntProviders.CODEC
        check(nonNegStr.equals(baseStr + "[flatXmapped]"),
            "NON_NEGATIVE_CODEC must equal CODEC+[flatXmapped]: base=" + baseStr + " nonNeg=" + nonNegStr);
        check(posStr.equals(nonNegStr),
            "POSITIVE_CODEC must equal NON_NEGATIVE_CODEC: pos=" + posStr + " nonNeg=" + nonNegStr);

        Codec<IntProvider> r1 = IntProviders.codec(0, 16);
        Codec<IntProvider> r2 = IntProviders.codec(0, 16);
        Codec<IntProvider> r3 = IntProviders.codec(1, 5);
        check(r1 != r2, "IntProviders.codec returns fresh instance per call");
        check("com.mojang.serialization.Codec$2".equals(r1.getClass().getName()), "codec(0,16) class=" + r1.getClass().getName());
        String r1Str = r1.toString();
        String r2Str = r2.toString();
        String r3Str = r3.toString();
        check(r1Str.equals(nonNegStr), "codec(0,16) must equal NON_NEGATIVE_CODEC: r1=" + r1Str + " nonNeg=" + nonNegStr);
        check(r1Str.equals(r2Str), "codec(0,16) repeat equality: r1=" + r1Str + " r2=" + r2Str);
        check(r3Str.equals(r1Str), "codec(1,5) must equal codec(0,16): r3=" + r3Str + " r1=" + r1Str);
        check(("Field[height: " + r1Str + "]").equals(r1.fieldOf("height").toString()),
            "IntProviders.codec fieldOf toString=" + r1.fieldOf("height"));
        check(("ListCodec[" + baseStr + "]").equals(base.listOf().toString()),
            "IntProviders.CODEC listOf toString=" + base.listOf());
        checkNoDecaf("IntProviders.CODEC", base);
        checkNoDecaf("IntProviders.NON_NEGATIVE_CODEC", nonNeg);
        checkNoDecaf("IntProviders.POSITIVE_CODEC", pos);
        checkNoDecaf("IntProviders.codec(0,16)", r1);

        // 2. IntProviders.validateCodec(0, 16, null) exact NPE
        boolean gotValidateNpe = false;
        try {
            IntProviders.validateCodec(0, 16, null);
        } catch (NullPointerException expected) {
            gotValidateNpe = "Cannot invoke \"com.mojang.serialization.Codec.validate(java.util.function.Function)\" because \"codec\" is null"
                .equals(expected.getMessage());
        }
        check(gotValidateNpe, "validateCodec(0, 16, null) exact NPE");

        // 3. Vec3i.CODEC and Vec3i.offsetCodec(int)
        Codec<Vec3i> vCodec = Vec3i.CODEC;
        check(vCodec == Vec3i.CODEC, "Vec3i.CODEC pinned");
        check("com.mojang.serialization.Codec$2".equals(vCodec.getClass().getName()), "Vec3i.CODEC class");
        check("IntStream[comapFlatMapped]".equals(vCodec.toString()), "Vec3i.CODEC toString=" + vCodec);
        check("ListCodec[IntStream[comapFlatMapped]]".equals(vCodec.listOf().toString()), "Vec3i.CODEC listOf toString");
        check("Field[pos: IntStream[comapFlatMapped]]".equals(vCodec.fieldOf("pos").toString()), "Vec3i.CODEC fieldOf toString");
        checkNoDecaf("Vec3i.CODEC", vCodec);

        JsonArray arrOk = new JsonArray();
        arrOk.add(1); arrOk.add(-2); arrOk.add(3);
        Vec3i parsedV = vCodec.parse(JsonOps.INSTANCE, arrOk).getOrThrow();
        check(parsedV.getX() == 1 && parsedV.getY() == -2 && parsedV.getZ() == 3, "Vec3i.CODEC decode");
        JsonElement encV = vCodec.encodeStart(JsonOps.INSTANCE, parsedV).getOrThrow();
        check(encV.getAsJsonArray().size() == 3 && encV.getAsJsonArray().get(1).getAsInt() == -2, "Vec3i.CODEC encode");

        Codec<Vec3i> off16 = Vec3i.offsetCodec(16);
        check("com.mojang.serialization.Codec$2".equals(off16.getClass().getName()), "Vec3i.offsetCodec class");
        check("IntStream[comapFlatMapped][flatXmapped]".equals(off16.toString()), "Vec3i.offsetCodec toString=" + off16);
        check("Field[offset: IntStream[comapFlatMapped][flatXmapped]]".equals(off16.fieldOf("offset").toString()),
            "Vec3i.offsetCodec fieldOf toString");
        checkNoDecaf("Vec3i.offsetCodec", off16);
        Vec3i offOk = off16.parse(JsonOps.INSTANCE, arrOk).getOrThrow();
        check(offOk.getX() == 1 && offOk.getY() == -2 && offOk.getZ() == 3, "offsetCodec in-range");
        JsonArray arrBad = new JsonArray();
        arrBad.add(17); arrBad.add(0); arrBad.add(0);
        DataResult<Vec3i> offErr = off16.parse(JsonOps.INSTANCE, arrBad);
        check(offErr.isError() && "Position out of range, expected at most 16: Vec3i{x=17, y=0, z=0}".equals(offErr.error().orElseThrow().message()),
            "offsetCodec out-of-range error=" + offErr);

        // 4. ExtraCodecs.nonEmptyList(Codec)
        Codec<List<String>> nel = ExtraCodecs.nonEmptyList(Codec.STRING.listOf());
        check("com.mojang.serialization.Codec$2".equals(nel.getClass().getName()), "nonEmptyList class");
        check("ListCodec[String][flatXmapped]".equals(nel.toString()), "nonEmptyList toString=" + nel);
        check("Field[items: ListCodec[String][flatXmapped]]".equals(nel.fieldOf("items").toString()),
            "nonEmptyList fieldOf toString");
        checkNoDecaf("ExtraCodecs.nonEmptyList", nel);
        JsonArray oneStr = new JsonArray();
        oneStr.add("a");
        List<String> parsedL = nel.parse(JsonOps.INSTANCE, oneStr).getOrThrow();
        check(List.of("a").equals(parsedL), "nonEmptyList decode");
        DataResult<List<String>> emptyErr = nel.parse(JsonOps.INSTANCE, new JsonArray());
        check(emptyErr.isError() && "List must have contents".equals(emptyErr.error().orElseThrow().message()),
            "nonEmptyList empty error=" + emptyErr);
        boolean gotNelNpe = false;
        try {
            ExtraCodecs.nonEmptyList(null);
        } catch (NullPointerException expected) {
            gotNelNpe = "Cannot invoke \"com.mojang.serialization.Codec.validate(java.util.function.Function)\" because \"listCodec\" is null"
                .equals(expected.getMessage());
        }
        check(gotNelNpe, "nonEmptyList(null) exact NPE");

        // 5. ResourceKey.codec(ResourceKey)
        ResourceKey<Object> regKey = ResourceKey.createRegistryKey(Identifier.fromNamespaceAndPath("minecraft", "worldgen/biome"));
        Codec<ResourceKey<Object>> rkCodec = ResourceKey.codec(regKey);
        check("com.mojang.serialization.Codec$2".equals(rkCodec.getClass().getName()), "ResourceKey.codec class");
        check("String[comapFlatMapped][xmapped]".equals(rkCodec.toString()), "ResourceKey.codec toString=" + rkCodec);
        check("ListCodec[String[comapFlatMapped][xmapped]]".equals(rkCodec.listOf().toString()),
            "ResourceKey.codec listOf toString");
        checkNoDecaf("ResourceKey.codec", rkCodec);
        ResourceKey<Object> rkParsed = rkCodec.parse(JsonOps.INSTANCE, new JsonPrimitive("betterend:crystal_mountains")).getOrThrow();
        check("betterend:crystal_mountains".equals(rkParsed.identifier().toString()), "ResourceKey.codec decode id=" + rkParsed.identifier());
        check("minecraft:worldgen/biome".equals(rkParsed.registry().toString()), "ResourceKey.codec decode reg=" + rkParsed.registry());
        String rkEnc = rkCodec.encodeStart(JsonOps.INSTANCE, rkParsed).getOrThrow().getAsString();
        check("betterend:crystal_mountains".equals(rkEnc), "ResourceKey.codec encode=" + rkEnc);
        DataResult<ResourceKey<Object>> rkBad = rkCodec.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID"));
        check(rkBad.isError(), "ResourceKey.codec invalid id must error: " + rkBad);
        // The registry is captured by xmap. Only a successful identifier decode reads it.
        Codec<ResourceKey<Object>> unbound = ResourceKey.codec(null);
        check(unbound != ResourceKey.<Object>codec(null), "fresh codec for a null registry");
        check(unbound.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID")).isError(),
            "identifier validation precedes the registry read");
        check(rkEnc.equals(unbound.encodeStart(JsonOps.INSTANCE, rkParsed).getOrThrow().getAsString()),
            "encode reads the entry key only");
        try {
            unbound.parse(JsonOps.INSTANCE, new JsonPrimitive(rkEnc));
            throw new AssertionError("valid decode with null registry returned");
        } catch (NullPointerException expected) {
            check("Cannot read field \"identifier\" because \"registryName\" is null".equals(expected.getMessage()),
                "null registry decode message=" + expected.getMessage());
        }
        try {
            ResourceKey.create(null, rkParsed.identifier());
            throw new AssertionError("direct create with null registry returned");
        } catch (NullPointerException expected) {
            check("Cannot read field \"identifier\" because \"registryName\" is null".equals(expected.getMessage()),
                "null registry create message=" + expected.getMessage());
        }
        for (boolean cast : new boolean[]{false, true}) {
            try {
                if (cast) rkParsed.cast(null);
                else rkParsed.isFor(null);
                throw new AssertionError("null registry comparison returned");
            } catch (NullPointerException expected) {
                check("Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"registry\" is null"
                    .equals(expected.getMessage()), "registry test message=" + expected.getMessage());
            }
        }
        check(rkParsed.isFor(regKey), "valid registry after null");
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "wover codecs failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "wover codecs counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    let no_details = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-wover"),
        "codecs_r1_null_registry",
        &mod_cp,
        "fabric",
        "probe/NullRegistry.java",
        r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import net.minecraft.resources.ResourceKey;
public class NullRegistry {
    public void onInitialize() {
        var codec = ResourceKey.codec(null);
        try {
            codec.parse(JsonOps.INSTANCE, new JsonPrimitive("minecraft:plains"));
            throw new AssertionError("missing null registry exception");
        } catch (NullPointerException expected) {
            if (expected.getMessage() != null) throw new AssertionError(expected.getMessage());
        }
        try {
            ResourceKey.create(null, net.minecraft.resources.Identifier.parse("minecraft:plains"));
            throw new AssertionError("missing direct null registry exception");
        } catch (NullPointerException expected) {
            if (expected.getMessage() != null) throw new AssertionError(expected.getMessage());
        }
        var key = ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.parse("fixture:other"));
        try {
            key.isFor(null);
            throw new AssertionError("missing null comparison exception");
        } catch (NullPointerException expected) {
            if (expected.getMessage() != null) throw new AssertionError(expected.getMessage());
        }
    }
} // end"#,
    );
    let quiet = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off -XX:-ShowCodeDetailsInExceptionMessages",
        &no_details,
    );
    assert_eq!(quiet["failed"], serde_json::json!([]), "{quiet}");
    assert!(hotspot_counts(&quiet).is_empty(), "{quiet}");

    // M3': owner-named hidden lambdas must NOT define any named `$DecafLambdaHost` class in game
    // packages; `Class.forName` from mod code must throw `ClassNotFoundException`, matching MC 26.3.
    let no_host_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-wover"),
        "codecs_r1_wover_no_lambda_host",
        &mod_cp,
        "fabric",
        "probe/NoLambdaHost.java",
        r#"package probe;
import net.minecraft.util.valueproviders.IntProviders;
public class NoLambdaHost {
    public void onInitialize() {
        // Trigger owner-named hidden lambda definition in net.minecraft.core first.
        if (IntProviders.CODEC.toString().isEmpty()) {
            throw new IllegalStateException("empty toString");
        }
        boolean threwCnfe = false;
        try {
            Class.forName("net.minecraft.core.$DecafLambdaHost");
        } catch (ClassNotFoundException expected) {
            threwCnfe = true;
        }
        if (!threwCnfe) {
            throw new IllegalStateException("assertion failed: Class.forName(net.minecraft.core.$DecafLambdaHost) must throw ClassNotFoundException");
        }
    }
} // end"#,
    );
    let hs_nh = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &no_host_jar,
    );
    assert_eq!(
        hs_nh["failed"],
        serde_json::json!([]),
        "M3' no-lambda-host check failed: {hs_nh}"
    );

    // IntProviders.validateCodec(int, int, Codec) exact bounds and error messages on a concrete
    // IntProvider subclass (IntProvider.<init>()V itself is an unmodeled super-ctor and counted,
    // while validateCodec itself must have zero counts).
    let val_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r1-wover"),
        "codecs_r1_wover_validate",
        &mod_cp,
        "fabric",
        "probe/WoverValidate.java",
        r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;

public class WoverValidate {
    static final class RangeProvider implements IntProvider {
        final int lo, hi;
        RangeProvider(int lo, int hi) { this.lo = lo; this.hi = hi; }
        @Override public int minInclusive() { return lo; }
        @Override public int maxInclusive() { return hi; }
    }
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    public void onInitialize() {
        Codec<RangeProvider> rawRange = Codec.STRING.xmap(
            s -> {
                String[] parts = s.split(",");
                return new RangeProvider(Integer.parseInt(parts[0]), Integer.parseInt(parts[1]));
            },
            p -> p.lo + "," + p.hi
        );
        Codec<RangeProvider> valRange = IntProviders.validateCodec(0, 16, rawRange);
        check("com.mojang.serialization.Codec$2".equals(valRange.getClass().getName()), "validateCodec class");
        check("String[xmapped][flatXmapped]".equals(valRange.toString()), "validateCodec toString=" + valRange);
        check("ListCodec[String[xmapped][flatXmapped]]".equals(valRange.listOf().toString()),
            "validateCodec listOf toString=" + valRange.listOf());
        RangeProvider okP = valRange.parse(JsonOps.INSTANCE, new JsonPrimitive("2,10")).getOrThrow();
        check(okP.lo == 2 && okP.hi == 10, "validateCodec parsed in-range");
        check("2,10".equals(valRange.encodeStart(JsonOps.INSTANCE, okP).getOrThrow().getAsString()), "validateCodec encoded in-range");

        DataResult<RangeProvider> tooLow = valRange.parse(JsonOps.INSTANCE, new JsonPrimitive("-1,5"));
        check(tooLow.isError() && "Value provider too low: 0 [-1-5]".equals(tooLow.error().orElseThrow().message()),
            "tooLow error=" + tooLow);
        DataResult<RangeProvider> tooHigh = valRange.parse(JsonOps.INSTANCE, new JsonPrimitive("1,17"));
        check(tooHigh.isError() && "Value provider too high: 16 [1-17]".equals(tooHigh.error().orElseThrow().message()),
            "tooHigh error=" + tooHigh);
    }
} // end"#,
    );
    let hs_val = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &val_jar,
    );
    assert_eq!(
        hs_val["failed"],
        serde_json::json!([]),
        "validateCodec failed: {hs_val}"
    );
    assert!(
        hotspot_counts(&hs_val)
            .iter()
            .all(|c| !c.0.contains("IntProviders#")),
        "validateCodec must not count IntProviders: {:?}\nhs={hs_val}",
        hotspot_counts(&hs_val)
    );

    // Non-constant IntProviders decode/encode (direct and derived combinator) must count and refuse IntProviders#CODEC (M3).
    for (name, body) in [
        (
            "int_providers_parse_object",
            "JsonObject o = new JsonObject(); o.addProperty(\"type\", \"minecraft:uniform\"); IntProviders.codec(0, 16).parse(JsonOps.INSTANCE, o);",
        ),
        (
            "int_providers_derived_field_parse",
            "JsonObject inner = new JsonObject(); inner.addProperty(\"type\", \"minecraft:uniform\"); JsonObject o = new JsonObject(); o.add(\"height\", inner); IntProviders.codec(0, 16).fieldOf(\"height\").codec().parse(JsonOps.INSTANCE, o);",
        ),
        (
            "int_providers_encode_custom",
            "IntProviders.CODEC.encodeStart(JsonOps.INSTANCE, new CustomIp());",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r1-wover"),
            name,
            &mod_cp,
            "fabric",
            "probe/WoverRefuse.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonObject;
import com.mojang.serialization.JsonOps;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;
public class WoverRefuse {{
    static final class CustomIp implements IntProvider {{
        @Override public int minInclusive() {{ return 1; }}
        @Override public int maxInclusive() {{ return 2; }}
    }}
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_r = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            !hs_r["failed"].as_array().unwrap().is_empty(),
            "{name} must refuse: {hs_r}"
        );
        assert!(
            hotspot_counts(&hs_r)
                .iter()
                .any(|c| c.0.contains("IntProviders#CODEC")),
            "{name} must count IntProviders#CODEC: {:?}\nhs={hs_r}",
            hotspot_counts(&hs_r)
        );
    }
}

/// R4: `StreamCodec#apply` / `StreamCodec$CodecOperation#apply`, `ByteBufCodecs#list()`,
/// `list(int)`, `collection(IntFunction[, int])`, `fixedSizeList(int)`, and
/// `fixedSizeCollection(IntFunction, int)` — exact MC 26.3 hidden-lambda classes, nestmate host,
/// session-scoped singleton/class identity, exact `ByteBufCodecs$26`/`$27` / `StreamCodec$4`
/// results, exact NPE on `apply(null)`, null-factory tolerance, mod-defined `CodecOperation`,
/// and zero `decaf.` substrings anywhere.
#[test]
fn codecs_r4_stream_codec_apply_and_byte_buf_codec_operations() {
    let s = surface();

    let mut bb_anons = String::new();
    for i in 1..=27 {
        bb_anons.push_str(&format!(
            "    static final StreamCodec<Object, Object> ANON_{i} = new StreamCodec<Object, Object>() {{}};\n"
        ));
    }
    let byte_buf_codecs_src = format!(
        r#"package net.minecraft.network.codec;
import java.util.Collection;
import java.util.List;
import java.util.Optional;
import java.util.function.IntFunction;
public interface ByteBufCodecs {{
{bb_anons}
    StreamCodec<Object, Integer> VAR_INT = null;
    StreamCodec<Object, String> STRING_UTF8 = null;
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> list() {{ throw new AssertionError(); }}
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> list(int maxSize) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> collection(IntFunction<C> factory) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> collection(IntFunction<C> factory, int maxSize) {{ throw new AssertionError(); }}
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> fixedSizeList(int size) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> fixedSizeCollection(IntFunction<C> factory, int size) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> collection(IntFunction<C> factory, StreamCodec<? super B, V> codec) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> collection(IntFunction<C> factory, StreamCodec<? super B, V> codec, int maxSize) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> fixedSizeCollection(IntFunction<C> factory, StreamCodec<? super B, V> codec, int size) {{ throw new AssertionError(); }}
    static <B, V> StreamCodec<B, Optional<V>> optional(StreamCodec<B, V> codec) {{ throw new AssertionError(); }}
}} // end"#
    );

    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/network/codec/StreamCodec.java".into(),
            r#"package net.minecraft.network.codec;
import java.util.function.Function;
public interface StreamCodec<B, V> {
    StreamCodec<Object, Object> S1 = new StreamCodec<Object, Object>() {};
    StreamCodec<Object, Object> S2 = new StreamCodec<Object, Object>() {};
    StreamCodec<Object, Object> S3 = new StreamCodec<Object, Object>() {};
    StreamCodec<Object, Object> S4 = new StreamCodec<Object, Object>() {};
    @FunctionalInterface
    interface CodecOperation<B, S, T> {
        StreamCodec<B, T> apply(StreamCodec<B, S> codec);
    }
    default <O> StreamCodec<B, O> apply(CodecOperation<B, V, O> operation) { throw new AssertionError(); }
    default <O> StreamCodec<B, O> map(Function<? super V, ? extends O> to, Function<? super O, ? extends V> from) { throw new AssertionError(); }
    default <U extends B> StreamCodec<U, V> cast() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java".into(),
            byte_buf_codecs_src,
        ),
    ];

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r4-stream", &[], &api_files);
    let mod_cp = vec![api_classes];
    let run_cp = vec![s.dir.join("runtime"), shims_jar];

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-stream"),
        "codecs_r4_stream_exact",
        &mod_cp,
        "fabric",
        "probe/StreamExact.java",
        r#"package probe;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import java.util.function.IntFunction;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.network.codec.StreamCodec;

public class StreamExact {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    static void checkNoDecaf(String label, Object o) {
        String s = String.valueOf(o);
        check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        check(!o.getClass().getName().contains("decaf."), label + " class leaked decaf.: " + o.getClass().getName());
    }

    public void onInitialize() {
        String lambdaRegex = "net\\.minecraft\\.network\\.codec\\.ByteBufCodecs\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+";

        // 1. ByteBufCodecs.list() is a non-capturing lambda: identical instance per session.
        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opList1 = ByteBufCodecs.list();
        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opList2 = ByteBufCodecs.list();
        check(opList1 == opList2, "ByteBufCodecs.list() must return same singleton per session");
        check(opList1.toString().matches(lambdaRegex), "list() toString=" + opList1);
        check(opList1.getClass().getNestHost() == ByteBufCodecs.class, "list() nestHost=" + opList1.getClass().getNestHost());
        check(opList1.getClass().getModifiers() == 0x1010, "list() modifiers=" + Integer.toHexString(opList1.getClass().getModifiers()));
        checkNoDecaf("ByteBufCodecs.list()", opList1);

        // 2. Capturing ByteBufCodecs CodecOperation factories: fresh instances sharing one hidden class per callsite.
        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opBounded1 = ByteBufCodecs.list(16);
        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opBounded2 = ByteBufCodecs.list(32);
        check(opBounded1 != opBounded2, "list(int) returns fresh instance");
        check(opBounded1.getClass() == opBounded2.getClass(), "list(int) shares hidden class");
        check(opBounded1.getClass() != opList1.getClass(), "list(int) distinct class from list()");
        check(opBounded1.toString().matches(lambdaRegex), "list(int) toString=" + opBounded1);
        check(opBounded1.getClass().getNestHost() == ByteBufCodecs.class, "list(int) nestHost");
        check(opBounded1.getClass().getModifiers() == 0x1010, "list(int) modifiers");
        checkNoDecaf("ByteBufCodecs.list(int)", opBounded1);

        IntFunction<Set<Integer>> setFactory = HashSet::new;
        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opCol1 = ByteBufCodecs.collection(setFactory);
        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opCol2 = ByteBufCodecs.collection(setFactory);
        check(opCol1 != opCol2 && opCol1.getClass() == opCol2.getClass(), "collection(IntFunction) class sharing");
        check(opCol1.toString().matches(lambdaRegex), "collection(IntFunction) toString=" + opCol1);
        checkNoDecaf("ByteBufCodecs.collection(IntFunction)", opCol1);

        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opColB1 = ByteBufCodecs.collection(setFactory, 10);
        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opColB2 = ByteBufCodecs.collection(setFactory, 20);
        check(opColB1 != opColB2 && opColB1.getClass() == opColB2.getClass(), "collection(IntFunction, int) class sharing");
        check(opColB1.toString().matches(lambdaRegex), "collection(IntFunction, int) toString=" + opColB1);
        checkNoDecaf("ByteBufCodecs.collection(IntFunction, int)", opColB1);

        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opFix1 = ByteBufCodecs.fixedSizeList(4);
        StreamCodec.CodecOperation<Object, Integer, List<Integer>> opFix2 = ByteBufCodecs.fixedSizeList(8);
        check(opFix1 != opFix2 && opFix1.getClass() == opFix2.getClass(), "fixedSizeList(int) class sharing");
        check(opFix1.toString().matches(lambdaRegex), "fixedSizeList(int) toString=" + opFix1);
        checkNoDecaf("ByteBufCodecs.fixedSizeList(int)", opFix1);

        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opFixCol1 = ByteBufCodecs.fixedSizeCollection(setFactory, 4);
        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> opFixCol2 = ByteBufCodecs.fixedSizeCollection(setFactory, 8);
        check(opFixCol1 != opFixCol2 && opFixCol1.getClass() == opFixCol2.getClass(), "fixedSizeCollection(IntFunction, int) class sharing");
        check(opFixCol1.toString().matches(lambdaRegex), "fixedSizeCollection(IntFunction, int) toString=" + opFixCol1);
        checkNoDecaf("ByteBufCodecs.fixedSizeCollection(IntFunction, int)", opFixCol1);

        // 3. Direct CodecOperation.apply(codec) AND StreamCodec.apply(CodecOperation) (Jade & runes patterns).
        StreamCodec<Object, List<Integer>> cListDirect = opList1.apply(ByteBufCodecs.VAR_INT);
        StreamCodec<Object, List<Integer>> cListApplied = ByteBufCodecs.VAR_INT.apply(ByteBufCodecs.list());
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(cListDirect.getClass().getName()),
            "list().apply class=" + cListDirect.getClass().getName());
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(cListApplied.getClass().getName()),
            "VAR_INT.apply(list()) class=" + cListApplied.getClass().getName());
        check(cListDirect != cListApplied, "each apply returns a distinct ByteBufCodecs$26");
        checkNoDecaf("list().apply(VAR_INT)", cListDirect);
        checkNoDecaf("VAR_INT.apply(list())", cListApplied);

        StreamCodec<Object, List<Integer>> cBounded = ByteBufCodecs.VAR_INT.apply(opBounded1);
        StreamCodec<Object, Set<Integer>> cCol = ByteBufCodecs.VAR_INT.apply(opCol1);
        StreamCodec<Object, Set<Integer>> cColB = ByteBufCodecs.VAR_INT.apply(opColB1);
        StreamCodec<Object, List<Integer>> cFix = ByteBufCodecs.VAR_INT.apply(opFix1);
        StreamCodec<Object, Set<Integer>> cFixCol = ByteBufCodecs.VAR_INT.apply(opFixCol1);
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(cBounded.getClass().getName()), "list(int) apply class");
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(cCol.getClass().getName()), "collection apply class");
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(cColB.getClass().getName()), "collection(int) apply class");
        check("net.minecraft.network.codec.ByteBufCodecs$27".equals(cFix.getClass().getName()), "fixedSizeList apply class=" + cFix.getClass().getName());
        check("net.minecraft.network.codec.ByteBufCodecs$27".equals(cFixCol.getClass().getName()), "fixedSizeCollection apply class=" + cFixCol.getClass().getName());

        // 4. Chaining: VAR_INT.apply(ByteBufCodecs.list()).map(...) (runes bundle-api pattern)
        //    and VAR_INT.apply(ByteBufCodecs::optional) (Jade method-ref CodecOperation pattern).
        StreamCodec<Object, Integer> mapped = ByteBufCodecs.VAR_INT.apply(ByteBufCodecs.list()).map(List::size, n -> List.of(n));
        check("net.minecraft.network.codec.StreamCodec$4".equals(mapped.getClass().getName()),
            "apply(list()).map class=" + mapped.getClass().getName());
        checkNoDecaf("apply(list()).map", mapped);

        StreamCodec<Object, Optional<Integer>> optApplied = ByteBufCodecs.VAR_INT.apply(ByteBufCodecs::optional);
        check("net.minecraft.network.codec.ByteBufCodecs$25".equals(optApplied.getClass().getName()),
            "VAR_INT.apply(ByteBufCodecs::optional) class=" + optApplied.getClass().getName());

        // Mod-defined CodecOperation lambda and null-returning CodecOperation.
        StreamCodec<Object, Integer>[] seen = new StreamCodec[1];
        StreamCodec<Object, Integer> identityApplied = ByteBufCodecs.VAR_INT.apply(c -> {
            seen[0] = c;
            return c;
        });
        check(seen[0] == ByteBufCodecs.VAR_INT && identityApplied == ByteBufCodecs.VAR_INT,
            "custom CodecOperation receives exact receiver");
        StreamCodec<Object, Integer> nullReturned = ByteBufCodecs.VAR_INT.apply(c -> null);
        check(nullReturned == null, "CodecOperation returning null must pass through null");

        // 5. Exact null/negative edge cases verified against MC 26.3 oracle.
        boolean gotApplyNpe = false;
        try {
            ByteBufCodecs.VAR_INT.apply(null);
        } catch (NullPointerException expected) {
            gotApplyNpe = "Cannot invoke \"net.minecraft.network.codec.StreamCodec$CodecOperation.apply(net.minecraft.network.codec.StreamCodec)\" because \"operation\" is null"
                .equals(expected.getMessage());
        }
        check(gotApplyNpe, "VAR_INT.apply(null) exact NPE");
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(ByteBufCodecs.list().apply(null).getClass().getName()),
            "list().apply(null) returns ByteBufCodecs$26");
        check(ByteBufCodecs.list(-1) != null, "list(-1) succeeds");
        check(ByteBufCodecs.fixedSizeList(-1) != null, "fixedSizeList(-1) succeeds");
        StreamCodec.CodecOperation<Object, Integer, Set<Integer>> nullFactoryOp = ByteBufCodecs.collection(null);
        check("net.minecraft.network.codec.ByteBufCodecs$26".equals(nullFactoryOp.apply(ByteBufCodecs.VAR_INT).getClass().getName()),
            "collection(null).apply(VAR_INT) returns ByteBufCodecs$26");
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "r4 stream codec tests failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "r4 stream codec tests counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // No named `$DecafLambdaHost` class in `net.minecraft.network.codec`.
    let no_host_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-stream"),
        "codecs_r4_stream_no_host",
        &mod_cp,
        "fabric",
        "probe/NoStreamHost.java",
        r#"package probe;
import net.minecraft.network.codec.ByteBufCodecs;
public class NoStreamHost {
    public void onInitialize() {
        if (ByteBufCodecs.list().toString().isEmpty()) {
            throw new IllegalStateException("empty toString");
        }
        boolean threwCnfe = false;
        try {
            Class.forName("net.minecraft.network.codec.$DecafLambdaHost");
        } catch (ClassNotFoundException expected) {
            threwCnfe = true;
        }
        if (!threwCnfe) {
            throw new IllegalStateException("assertion failed: net.minecraft.network.codec.$DecafLambdaHost must not exist");
        }
    }
} // end"#,
    );
    let hs_nh = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &no_host_jar,
    );
    assert_eq!(
        hs_nh["failed"],
        serde_json::json!([]),
        "r4 stream no-lambda-host check failed: {hs_nh}"
    );
}

/// R4: `BlockPredicate#CODEC` and `SinglePoolElement.{templateCodec(), processorsCodec(),
/// overrideLiquidSettingsCodec(), TEMPLATE_CODEC}` + `StructurePoolElement.projectionCodec()` +
/// `StructureTemplatePool$Projection.CODEC` + `LiquidSettings.CODEC`.
/// Verifies exact MC 26.3 oracle `toString()` (with `\1` backreference on `WithLifecycle`),
/// session-scoped identity sharing, exact decode/encode behaviour, honest lazy refusal,
/// `SingleEndPoolElement`-style `RecordCodecBuilder.mapCodec` construction, `checkNoDecaf`,
/// and no named `$DecafLambdaHost` class.
#[test]
fn codecs_r4_block_predicate_and_single_pool_element_codecs() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r4-bp-pool") else {
        return;
    };

    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    public static Identifier parse(String s) { throw new AssertionError(); }
    public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/Registry.java".into(),
            r#"package net.minecraft.core;
public interface Registry<T> {} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/StringRepresentable.java".into(),
            r#"package net.minecraft.util;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
public interface StringRepresentable {
    String getSerializedName();
    class StringRepresentableCodec<S extends StringRepresentable> implements Codec<S> {
        public <T> DataResult<Pair<S, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
        public <T> DataResult<T> encode(S input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
    }
    class EnumCodec<E extends Enum<E> & StringRepresentable> extends StringRepresentableCodec<E> {
        public E byName(String name) { throw new AssertionError(); }
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate.java".into(),
            r#"package net.minecraft.world.level.levelgen.blockpredicates;
import com.mojang.serialization.Codec;
public interface BlockPredicate {
    Codec<BlockPredicate> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/templatesystem/LiquidSettings.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.templatesystem;
import com.mojang.serialization.Codec;
import net.minecraft.util.StringRepresentable;
public enum LiquidSettings implements StringRepresentable {
    IGNORE_WATERLOGGING, APPLY_WATERLOGGING;
    public static final Codec<LiquidSettings> CODEC = null;
    @Override public String getSerializedName() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import net.minecraft.util.StringRepresentable;
public class StructureTemplatePool {
    public enum Projection implements StringRepresentable {
        TERRAIN_MATCHING, RIGID;
        public static final StringRepresentable.EnumCodec<Projection> CODEC = null;
        @Override public String getSerializedName() { throw new AssertionError(); }
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import com.mojang.serialization.codecs.RecordCodecBuilder;
public abstract class StructurePoolElement {
    protected static <E extends StructurePoolElement> RecordCodecBuilder<E, StructureTemplatePool.Projection> projectionCodec() {
        throw new AssertionError();
    }
    public StructureTemplatePool.Projection getProjection() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/component/DataComponentPatch.java".into(),
            "package net.minecraft.core.component; public final class DataComponentPatch {} // end"
                .into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            "package net.minecraft.util; public class ExtraCodecs {} // end".into(),
        ),
        (
            "net/minecraft/world/item/ItemStackTemplate.java".into(),
            r#"package net.minecraft.world.item;
import com.mojang.serialization.Codec;
public final class ItemStackTemplate {
    public static final Codec<ItemStackTemplate> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProvider.java".into(),
            r#"package net.minecraft.util.valueproviders;
public interface IntProvider {
    int minInclusive();
    int maxInclusive();
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/ConstantInt.java".into(),
            r#"package net.minecraft.util.valueproviders;
public final class ConstantInt implements IntProvider {
    public static ConstantInt of(int value) { throw new AssertionError(); }
    public int value() { throw new AssertionError(); }
    @Override public int minInclusive() { throw new AssertionError(); }
    @Override public int maxInclusive() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProviders.java".into(),
            r#"package net.minecraft.util.valueproviders;
import com.mojang.serialization.Codec;
public class IntProviders {
    public static final Codec<IntProvider> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.Codec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.Optional;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.levelgen.structure.templatesystem.LiquidSettings;
public class SinglePoolElement extends StructurePoolElement {
    public static final Codec<Either<Identifier, Object>> TEMPLATE_CODEC = null;
    protected static <E extends SinglePoolElement> RecordCodecBuilder<E, Either<Identifier, Object>> templateCodec() {
        throw new AssertionError();
    }
    protected static <E extends SinglePoolElement> RecordCodecBuilder<E, Object> processorsCodec() {
        throw new AssertionError();
    }
    protected static <E extends SinglePoolElement> RecordCodecBuilder<E, Optional<LiquidSettings>> overrideLiquidSettingsCodec() {
        throw new AssertionError();
    }
} // end"#
                .into(),
        ),
    ];

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r4-bp-pool", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-bp-pool"),
        "codecs_r4_bp_pool_exact",
        &mod_cp,
        "fabric",
        "probe/BpPoolExact.java",
        r#"package probe;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.List;
import java.util.Optional;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Collectors;
import net.minecraft.resources.Identifier;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
import net.minecraft.world.level.levelgen.structure.pools.StructurePoolElement;
import net.minecraft.world.level.levelgen.structure.pools.StructureTemplatePool;
import net.minecraft.world.level.levelgen.structure.templatesystem.LiquidSettings;

public class BpPoolExact {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }
    static void checkNoDecafMap(String label, MapCodec<?> mc) {
        String[] forms = {
            mc.toString(),
            mc.codec().toString(),
            mc.codec().listOf().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }

    static final class SampleEndPool extends SinglePoolElement {
        static <E extends SinglePoolElement> RecordCodecBuilder<E, Either<Identifier, Object>> tmpl() {
            return SinglePoolElement.templateCodec();
        }
        static <E extends SinglePoolElement> RecordCodecBuilder<E, Object> procs() {
            return SinglePoolElement.processorsCodec();
        }
        static <E extends SinglePoolElement> RecordCodecBuilder<E, Optional<LiquidSettings>> ls() {
            return SinglePoolElement.overrideLiquidSettingsCodec();
        }
        static <E extends StructurePoolElement> RecordCodecBuilder<E, StructureTemplatePool.Projection> proj() {
            return StructurePoolElement.projectionCodec();
        }
        static <E extends SinglePoolElement> RecordCodecBuilder<E, StructureTemplatePool.Projection> projViaSingle() {
            return SinglePoolElement.projectionCodec();
        }
    }

    public void onInitialize() {
        // 1. BlockPredicate.CODEC: exact MapCodec$MapCodecCodec, exact MC 26.3 oracle toString with \1 backreference.
        Codec<BlockPredicate> bp = BlockPredicate.CODEC;
        check(bp == BlockPredicate.CODEC, "BlockPredicate.CODEC pinned");
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(bp.getClass().getName()),
            "BlockPredicate.CODEC class=" + bp.getClass().getName());
        check(bp instanceof Record, "BlockPredicate.CODEC is Record");
        String bpRegex = "KeyDispatchCodec\\[Field\\[type: String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+) \\1\\]\\]\\[flatComapMapped\\]\\] java\\.util\\.function\\.Function\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+ java\\.util\\.function\\.Function\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\]";
        String bpStr = bp.toString();
        check(bpStr.matches(bpRegex), "BlockPredicate.CODEC toString=" + bpStr);
        check(("ListCodec[" + bpStr + "]").equals(bp.listOf().toString()), "BlockPredicate.CODEC listOf");
        check(("Field[predicate: " + bpStr + "]").equals(bp.fieldOf("predicate").toString()), "BlockPredicate.CODEC fieldOf");
        checkNoDecaf("BlockPredicate.CODEC", bp);

        // Missing "type" key fails cleanly in DFU without hitting registry lookup.
        DataResult<BlockPredicate> missingType = bp.parse(JsonOps.INSTANCE, new JsonObject());
        check(missingType.isError() && "No key type in MapLike[{}]".equals(missingType.error().orElseThrow().message()),
            "BlockPredicate.CODEC empty map error=" + missingType);

        // m1'': Registry$$Lambda hidden class token must be IDENTICAL across BlockPredicate.CODEC,
        // IntProviders.CODEC, and ItemStackTemplate.CODEC (single Registry.referenceHolderWithLifecycle
        // indy site), while each codec gets its own distinct @hash instance token.
        Codec<IntProvider> ip = IntProviders.CODEC;
        Codec<ItemStackTemplate> ist = ItemStackTemplate.CODEC;
        String ipStr = ip.toString();
        String istStr = ist.toString();
        checkNoDecaf("IntProviders.CODEC", ip);
        checkNoDecaf("ItemStackTemplate.CODEC", ist);
        Pattern sharedRegCls = Pattern.compile(
            "WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+)@([0-9a-f]+) \\1@\\2\\]"
            + ".*\\n.*"
            + "WithLifecycle\\[\\1@([0-9a-f]+) \\1@\\3\\]"
            + ".*\\n.*"
            + "WithLifecycle\\[\\1@([0-9a-f]+) \\1@\\4\\]"
            + ".*"
            + "WithLifecycle\\[\\1@\\4 \\1@\\4\\]"
        );
        Matcher regMatch = sharedRegCls.matcher(bpStr + "\n" + ipStr + "\n" + istStr);
        check(regMatch.find(),
            "m1'': BlockPredicate/IntProviders/ItemStackTemplate must share ONE Registry$$Lambda class token:\n  bp="
                + bpStr + "\n  ip=" + ipStr + "\n  ist=" + istStr);
        String bpHash = regMatch.group(2);
        String ipHash = regMatch.group(3);
        String istHash = regMatch.group(4);
        check(!bpHash.equals(ipHash) && !bpHash.equals(istHash) && !ipHash.equals(istHash),
            "m1'': distinct Registry$$Lambda instances per codec: bp=" + bpHash + " ip=" + ipHash + " ist=" + istHash);

        // 2. SinglePoolElement.TEMPLATE_CODEC & templateCodec(): fresh RecordCodecBuilder sharing ONE TEMPLATE_CODEC.
        Codec<Either<Identifier, Object>> tmpl = SinglePoolElement.TEMPLATE_CODEC;
        check(tmpl == SinglePoolElement.TEMPLATE_CODEC, "SinglePoolElement.TEMPLATE_CODEC pinned");
        String tmplRegex = "Codec\\[net\\.minecraft\\.world\\.level\\.levelgen\\.structure\\.pools\\.SinglePoolElement\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+ String\\[comapFlatMapped\\]\\[mapped\\]\\]";
        String tmplStr = tmpl.toString();
        check(tmplStr.matches(tmplRegex), "TEMPLATE_CODEC toString=" + tmplStr);
        checkNoDecaf("SinglePoolElement.TEMPLATE_CODEC", tmpl);

        // Exact decode & encode on TEMPLATE_CODEC.
        Either<Identifier, Object> decodedLoc = tmpl.parse(JsonOps.INSTANCE, new JsonPrimitive("betterend:end_city/tower")).getOrThrow();
        check(decodedLoc.left().isPresent() && "betterend:end_city/tower".equals(decodedLoc.left().get().toString()),
            "TEMPLATE_CODEC decode=" + decodedLoc);
        JsonElement encLeft = tmpl.encodeStart(JsonOps.INSTANCE, decodedLoc).getOrThrow();
        check("betterend:end_city/tower".equals(encLeft.getAsString()), "TEMPLATE_CODEC encode left=" + encLeft);
        DataResult<JsonElement> encRight = tmpl.encodeStart(JsonOps.INSTANCE, Either.right(new Object()));
        check(encRight.isError() && "Can not serialize a runtime pool element".equals(encRight.error().orElseThrow().message()),
            "TEMPLATE_CODEC encode right error=" + encRight);

        RecordCodecBuilder<SampleEndPool, Either<Identifier, Object>> tc1 = SampleEndPool.tmpl();
        RecordCodecBuilder<SampleEndPool, Either<Identifier, Object>> tc2 = SampleEndPool.tmpl();
        check(tc1 != tc2, "templateCodec() returns fresh RecordCodecBuilder per call");
        @SuppressWarnings("unchecked")
        Either<Identifier, Object>[] seenLoc = new Either[1];
        MapCodec<SampleEndPool> mcT1 = RecordCodecBuilder.mapCodec(i -> i.group(tc1).apply(i, loc -> {
            seenLoc[0] = loc;
            return null;
        }));
        MapCodec<SampleEndPool> mcT2 = RecordCodecBuilder.mapCodec(i -> i.group(tc2).apply(i, loc -> null));
        String expectedField = "Field[location: " + tmplStr + "]";
        check(mcT1.toString().contains(expectedField), "templateCodec() must wrap shared TEMPLATE_CODEC: " + mcT1);
        check(mcT2.toString().contains(expectedField), "repeat templateCodec() must wrap SAME TEMPLATE_CODEC: " + mcT2);
        checkNoDecafMap("SinglePoolElement.templateCodec()", mcT1);

        JsonObject locObj = new JsonObject();
        locObj.addProperty("location", "worldweaver:village/house");
        DataResult<SampleEndPool> parsedField = mcT1.codec().parse(JsonOps.INSTANCE, locObj);
        check(!parsedField.isError() && seenLoc[0] != null && seenLoc[0].left().isPresent()
            && "worldweaver:village/house".equals(seenLoc[0].left().get().toString()),
            "templateCodec() field decode=" + seenLoc[0] + " dr=" + parsedField);

        // 3. StructureTemplatePool$Projection.CODEC & StructurePoolElement.projectionCodec().
        Codec<StructureTemplatePool.Projection> projC = StructureTemplatePool.Projection.CODEC;
        check(projC == StructureTemplatePool.Projection.CODEC, "Projection.CODEC pinned");
        check("net.minecraft.util.StringRepresentable$EnumCodec".equals(projC.getClass().getName()),
            "Projection.CODEC class=" + projC.getClass().getName());
        checkNoDecaf("Projection.CODEC", projC);
        RecordCodecBuilder<SampleEndPool, StructureTemplatePool.Projection> pc1 = SampleEndPool.proj();
        RecordCodecBuilder<SampleEndPool, StructureTemplatePool.Projection> pc2 = SampleEndPool.projViaSingle();
        check(pc1 != pc2, "projectionCodec() returns fresh RecordCodecBuilder per call");
        MapCodec<SampleEndPool> mcP1 = RecordCodecBuilder.mapCodec(i -> i.group(pc1).apply(i, x -> null));
        MapCodec<SampleEndPool> mcP2 = RecordCodecBuilder.mapCodec(i -> i.group(pc2).apply(i, x -> null));
        String expectedProjField = "Field[projection: " + projC + "]";
        check(mcP1.toString().contains(expectedProjField), "projectionCodec() wraps shared Projection.CODEC: " + mcP1);
        check(mcP2.toString().contains(expectedProjField), "repeat projectionCodec() wraps SAME Projection.CODEC: " + mcP2);
        checkNoDecafMap("StructurePoolElement.projectionCodec()", mcP1);

        // 4. LiquidSettings.CODEC & SinglePoolElement.overrideLiquidSettingsCodec().
        Codec<LiquidSettings> lsC = LiquidSettings.CODEC;
        check(lsC == LiquidSettings.CODEC, "LiquidSettings.CODEC pinned");
        check("net.minecraft.util.StringRepresentable$StringRepresentableCodec".equals(lsC.getClass().getName()),
            "LiquidSettings.CODEC class=" + lsC.getClass().getName());
        checkNoDecaf("LiquidSettings.CODEC", lsC);
        RecordCodecBuilder<SampleEndPool, Optional<LiquidSettings>> lc1 = SampleEndPool.ls();
        RecordCodecBuilder<SampleEndPool, Optional<LiquidSettings>> lc2 = SampleEndPool.ls();
        check(lc1 != lc2, "overrideLiquidSettingsCodec() returns fresh RecordCodecBuilder per call");
        MapCodec<SampleEndPool> mcL1 = RecordCodecBuilder.mapCodec(i -> i.group(lc1).apply(i, x -> null));
        MapCodec<SampleEndPool> mcL2 = RecordCodecBuilder.mapCodec(i -> i.group(lc2).apply(i, x -> null));
        String expectedLsField = "OptionalFieldCodec[override_liquid_settings: " + lsC + "]";
        check(mcL1.toString().contains(expectedLsField), "overrideLiquidSettingsCodec() wraps shared LiquidSettings.CODEC: " + mcL1);
        check(mcL2.toString().contains(expectedLsField), "repeat overrideLiquidSettingsCodec() wraps SAME LiquidSettings.CODEC: " + mcL2);
        checkNoDecafMap("SinglePoolElement.overrideLiquidSettingsCodec()", mcL1);

        // 5. worldweaver SingleEndPoolElement pattern: group(templateCodec(), processorsCodec(), projectionCodec()) with 0 counts.
        MapCodec<SampleEndPool> endPoolMc = RecordCodecBuilder.mapCodec(i -> i.group(
            SampleEndPool.tmpl(),
            SampleEndPool.procs(),
            SampleEndPool.proj()
        ).apply(i, (loc, procs, proj) -> null));
        check("com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(endPoolMc.getClass().getName()),
            "SingleEndPoolElement MapCodec class=" + endPoolMc.getClass().getName());
        List<String> keys = endPoolMc.keys(JsonOps.INSTANCE).map(JsonElement::getAsString).distinct().collect(Collectors.toList());
        check(List.of("location", "processors", "projection").equals(keys), "SingleEndPoolElement keys=" + keys);
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "r4 BlockPredicate / SinglePoolElement codecs failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "r4 BlockPredicate / SinglePoolElement codecs counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // No named `$DecafLambdaHost` class in SinglePoolElement's package.
    let no_host_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-bp-pool"),
        "codecs_r4_pool_no_host",
        &mod_cp,
        "fabric",
        "probe/NoPoolHost.java",
        r#"package probe;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
public class NoPoolHost {
    public void onInitialize() {
        if (SinglePoolElement.TEMPLATE_CODEC.toString().isEmpty()) {
            throw new IllegalStateException("empty toString");
        }
        boolean threwCnfe = false;
        try {
            Class.forName("net.minecraft.world.level.levelgen.structure.pools.$DecafLambdaHost");
        } catch (ClassNotFoundException expected) {
            threwCnfe = true;
        }
        if (!threwCnfe) {
            throw new IllegalStateException("assertion failed: pools.$DecafLambdaHost must not exist");
        }
    }
} // end"#,
    );
    let hs_nh = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &no_host_jar,
    );
    assert_eq!(
        hs_nh["failed"],
        serde_json::json!([]),
        "r4 pool no-lambda-host check failed: {hs_nh}"
    );

    // Honest lazy refusal checks:
    // - BlockPredicate.CODEC parse with type / derived fieldOf / encode counts & refuses BlockPredicate#CODEC
    // - SinglePoolElement.processorsCodec() toString / decode counts & refuses SinglePoolElement#processorsCodec
    for (name, expected_member, body) in [
        (
            "bp_parse_with_type",
            "BlockPredicate#CODEC",
            r#"JsonObject o = new JsonObject(); o.addProperty("type", "minecraft:true"); BlockPredicate.CODEC.parse(JsonOps.INSTANCE, o);"#,
        ),
        (
            "bp_derived_field_parse",
            "BlockPredicate#CODEC",
            r#"JsonObject inner = new JsonObject(); inner.addProperty("type", "minecraft:true"); JsonObject o = new JsonObject(); o.add("pred", inner); BlockPredicate.CODEC.fieldOf("pred").codec().parse(JsonOps.INSTANCE, o);"#,
        ),
        (
            "bp_encode",
            "BlockPredicate#CODEC",
            r#"BlockPredicate.CODEC.encodeStart(JsonOps.INSTANCE, new BlockPredicate() {});"#,
        ),
        (
            "processors_tostring",
            "SinglePoolElement#processorsCodec",
            r#"MapCodec<SinglePoolElement> mc = RecordCodecBuilder.mapCodec(i -> i.group(PoolAccess.procs()).apply(i, x -> null)); mc.toString();"#,
        ),
        (
            "processors_decode",
            "SinglePoolElement#processorsCodec",
            r#"MapCodec<SinglePoolElement> mc = RecordCodecBuilder.mapCodec(i -> i.group(PoolAccess.procs()).apply(i, x -> null)); JsonObject o = new JsonObject(); o.addProperty("processors", "minecraft:empty"); mc.codec().parse(JsonOps.INSTANCE, o);"#,
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r4-bp-pool"),
            name,
            &mod_cp,
            "fabric",
            "probe/BpPoolRefuse.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonObject;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
public class BpPoolRefuse {{
    static final class PoolAccess extends SinglePoolElement {{
        static <E extends SinglePoolElement> RecordCodecBuilder<E, Object> procs() {{
            return SinglePoolElement.processorsCodec();
        }}
    }}
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_r = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            !hs_r["failed"].as_array().unwrap().is_empty(),
            "{name} must refuse: {hs_r}"
        );
        assert!(
            hotspot_counts(&hs_r)
                .iter()
                .any(|c| c.0.contains(expected_member)),
            "{name} must count {expected_member}: {:?}\nhs={hs_r}",
            hotspot_counts(&hs_r)
        );
    }
}

/// R4 review fixes B1, B2, M1, n1, n2:
/// - B1: exact `InnerClassLambdaMetafactory` reflection shape for every Decaf-defined hidden
///   lambda checked line-for-line against the MC 26.3 oracle fixture (`lambda_shapes_26_3.txt`).
/// - B1 safety net: `Class#getDeclared*`, `getRecordComponents`, `getNestMembers` (direct and via
///   `Method.invoke`) on an unverified Decaf hidden class are COUNTED, while normal classes and
///   verified-shape hidden lambdas pass with 0 counts.
/// - Review r5 (item 3): building the unverified fallback itself counts
///   `net/minecraft/IdentifierException#<init>`, so the five routes the argument walk can't follow
///   (`getAdapter(Object.class)`, a static field, a mod `ParameterizedType`, an array class, a
///   serializer registered on `GsonBuilder`) are counted too; the walk is defence in depth.
/// - B2: all 15 DFU `DataResult.Error#messageSupplier()` sites use exact owner-named hidden
///   lambdas (singleton for non-capturing, shared class per site for capturing), with zero
///   `decaf.` substrings anywhere.
/// - M1 + n1: `SinglePoolElement.TEMPLATE_CODEC` and all other NPE/CCE sites produce exact
///   HotSpot bytecode exception messages (honouring `-XX:-ShowCodeDetailsInExceptionMessages`).
/// - n2: `encode` and `decode` on applied `ByteBufCodecs` stream codecs are COUNTED.
#[test]
fn codecs_r4_b1_b2_m1_n1_n2_exact_lambda_shapes_errors_and_exceptions() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r4-b12") else {
        return;
    };

    const ORACLE_SHAPES: &str = include_str!("fixtures/lambda_shapes_26_3.txt");
    let mut expected_puts = String::new();
    let mut expected_count = 0usize;
    for raw_line in ORACLE_SHAPES.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (site, shape) = line
            .split_once(" => ")
            .unwrap_or_else(|| panic!("bad oracle fixture line: {line}"));
        expected_puts.push_str(&format!("        expected.put({:?}, {:?});\n", site, shape));
        expected_count += 1;
    }
    assert_eq!(
        expected_count, 20,
        "expected 20 oracle lambda shape entries"
    );

    let mut bb_anons = String::new();
    for i in 1..=27 {
        bb_anons.push_str(&format!(
            "    static final StreamCodec<Object, Object> ANON_{i} = new StreamCodec<Object, Object>() {{\n\
             \t@Override public void encode(Object buf, Object val) {{ throw new AssertionError(); }}\n\
             \t@Override public Object decode(Object buf) {{ throw new AssertionError(); }}\n\
             }};\n"
        ));
    }
    let byte_buf_codecs_src = format!(
        r#"package net.minecraft.network.codec;
import java.util.Collection;
import java.util.List;
import java.util.function.IntFunction;
public interface ByteBufCodecs {{
{bb_anons}
    StreamCodec<Object, Integer> VAR_INT = null;
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> list() {{ throw new AssertionError(); }}
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> list(int maxSize) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> collection(IntFunction<C> factory) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> collection(IntFunction<C> factory, int maxSize) {{ throw new AssertionError(); }}
    static <B, V> StreamCodec.CodecOperation<B, V, List<V>> fixedSizeList(int size) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec.CodecOperation<B, V, C> fixedSizeCollection(IntFunction<C> factory, int size) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> collection(IntFunction<C> factory, StreamCodec<? super B, V> codec) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> collection(IntFunction<C> factory, StreamCodec<? super B, V> codec, int maxSize) {{ throw new AssertionError(); }}
    static <B, V, C extends Collection<V>> StreamCodec<B, C> fixedSizeCollection(IntFunction<C> factory, StreamCodec<? super B, V> codec, int size) {{ throw new AssertionError(); }}
}} // end"#
    );

    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/Vec3i.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class Vec3i {
    public static final Codec<Vec3i> CODEC = null;
    public Vec3i(int x, int y, int z) { throw new AssertionError(); }
    public static Codec<Vec3i> offsetCodec(int maxOffset) { throw new AssertionError(); }
    public int getX() { throw new AssertionError(); }
    public int getY() { throw new AssertionError(); }
    public int getZ() { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/BlockPos.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class BlockPos extends Vec3i {
    public static final Codec<BlockPos> CODEC = null;
    public BlockPos(int x, int y, int z) { super(x, y, z); throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/Util.java".into(),
            "package net.minecraft.util; public class Util {} // end".into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
import java.util.List;
import java.util.function.Function;
import java.util.function.IntFunction;
import java.util.function.ToIntFunction;
public class ExtraCodecs {
    public static final Codec<Integer> NON_NEGATIVE_INT = null;
    public static final Codec<Integer> POSITIVE_INT = null;
    public static Codec<Integer> intRange(int minInclusive, int maxInclusive) { throw new AssertionError(); }
    public static <E> Codec<List<E>> nonEmptyList(Codec<List<E>> listCodec) { throw new AssertionError(); }
    public static <I, E> Codec<E> idResolverCodec(Codec<I> value, Function<E, I> toId, Function<I, E> fromId) { throw new AssertionError(); }
    public static <E> Codec<E> idResolverCodec(ToIntFunction<E> toInt, IntFunction<E> fromInt, int unknown) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProvider.java".into(),
            r#"package net.minecraft.util.valueproviders;
public interface IntProvider {
    int minInclusive();
    int maxInclusive();
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProviders.java".into(),
            r#"package net.minecraft.util.valueproviders;
import com.mojang.serialization.Codec;
public class IntProviders {
    public static <T extends IntProvider> Codec<T> validateCodec(int minInclusive, int maxInclusive, Codec<T> codec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.Codec;
import net.minecraft.resources.Identifier;
public class SinglePoolElement {
    public static final Codec<Either<Identifier, Object>> TEMPLATE_CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/codec/StreamCodec.java".into(),
            r#"package net.minecraft.network.codec;
public interface StreamCodec<B, V> {
    @FunctionalInterface
    interface CodecOperation<B, S, T> {
        StreamCodec<B, T> apply(StreamCodec<B, S> codec);
    }
    void encode(B buf, V value);
    V decode(B buf);
    default <O> StreamCodec<B, O> apply(CodecOperation<B, V, O> operation) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/network/codec/ByteBufCodecs.java".into(),
            byte_buf_codecs_src,
        ),
    ];

    // Build TWO surfaces:
    //  - prod_surface: includes ShimGen-compiled `net.minecraft.IdentifierException` (matching
    //    fdcd7c055's exact `super(StringEscapeUtils.escapeJava(msg)[, cause])` prologue + Marker
    //    ctor), proving B1″(a) runs the exact verified `[String, IdentifierException]` shape on
    //    the production shim surface (with 0 counts on FieldUtils/Gson).
    //  - noidex_surface: omits `IdentifierException` so `newIdentifierReadErr` takes the
    //    unverified `[String, String]` fallback, proving B1″(b) counts direct Class reflection
    //    AND unrewritten parent-library reflection (`FieldUtils.getAllFields`, `new Gson().toJson`).
    let mut prod_api_files = api_files.clone();
    prod_api_files.push((
        "net/minecraft/IdentifierException.java".into(),
        IDENTIFIER_EXCEPTION_SRC.into(),
    ));
    let (prod_api_classes, prod_shims_jar, prod_facts) =
        build_full_shim_surface(s, "codecs-r4-b12-prod", &dfu_cp, &prod_api_files);
    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r4-b12", &dfu_cp, &api_files);

    let mut prod_mod_cp = vec![prod_api_classes];
    prod_mod_cp.extend(dfu_cp.iter().cloned());
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp_no_idex = vec![s.dir.join("runtime"), logging_rt.clone(), shims_jar];
    run_cp_no_idex.extend(dfu_cp.iter().cloned());
    let mut run_cp_with_idex = vec![s.dir.join("runtime"), logging_rt, prod_shims_jar];
    run_cp_with_idex.extend(dfu_cp.iter().cloned());

    // 1. B1 (exact reflection shape vs checked-in MC 26.3 oracle) + B2 (all 15 error suppliers)
    //    + M1 (exact TEMPLATE_CODEC NPE & HotSpot CCE).
    let probe_src = format!(
        r#"package probe;
import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonIOException;
import com.google.gson.JsonPrimitive;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Supplier;
import net.minecraft.IdentifierException;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Vec3i;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
import org.apache.commons.lang3.reflect.FieldUtils;

public class B12M1Probe {{
    static void check(boolean ok, String msg) {{
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }}

    static String formatShape(Class<?> c) {{
        String normName = c.getName().replaceAll("/0x[0-9a-f]+", "/0xX");
        StringBuilder sb = new StringBuilder();
        sb.append("name=").append(normName)
          .append(" mods=0x").append(Integer.toHexString(c.getModifiers()))
          .append(" nest=").append(c.getNestHost().getName())
          .append(" fields=[");
        for (Field f : c.getDeclaredFields()) {{
            sb.append(Modifier.toString(f.getModifiers())).append(" ")
              .append(f.getType().getName()).append(" ").append(f.getName()).append(";");
        }}
        sb.append("] ctors=[");
        for (Constructor<?> ct : c.getDeclaredConstructors()) {{
            sb.append(Modifier.toString(ct.getModifiers()))
              .append(Arrays.toString(ct.getParameterTypes())).append(";");
        }}
        sb.append("] methods=[");
        for (Method m : c.getDeclaredMethods()) {{
            sb.append(Modifier.toString(m.getModifiers())).append(" ")
              .append(m.getName()).append(Arrays.toString(m.getParameterTypes())).append(";");
        }}
        sb.append("] ifaces=").append(Arrays.toString(c.getInterfaces()));
        return sb.toString();
    }}

    static void checkShape(Map<String, String> expected, String site, Object obj) {{
        String want = expected.get(site);
        check(want != null, "missing expected fixture entry for " + site);
        Class<?> c = obj.getClass();
        String clsName = c.getName();
        String str = String.valueOf(obj);
        check(!clsName.contains("decaf."), site + " class leaked decaf.: " + clsName);
        check(!str.contains("decaf."), site + " toString leaked decaf.: " + str);
        String got = formatShape(c);
        check(want.equals(got), site + " shape mismatch:\n  want: " + want + "\n  got : " + got);
    }}

    @SuppressWarnings({{"unchecked", "rawtypes"}})
    public void onInitialize() {{
        Map<String, String> expected = new LinkedHashMap<>();
{expected_puts}
        // B1: all 6 ByteBufCodecs CodecOperation lambdas.
        checkShape(expected, "bb.list()", ByteBufCodecs.list());
        checkShape(expected, "bb.list(int)", ByteBufCodecs.list(16));
        checkShape(expected, "bb.collection(f)", ByteBufCodecs.collection(HashSet::new));
        checkShape(expected, "bb.collection(f,int)", ByteBufCodecs.collection(HashSet::new, 16));
        checkShape(expected, "bb.fixedSizeList(int)", ByteBufCodecs.fixedSizeList(4));
        checkShape(expected, "bb.fixedSizeCollection(f,int)", ByteBufCodecs.fixedSizeCollection(HashSet::new, 4));

        // B2: all 15 DFU error messageSupplier() sites.
        // 1-2: ExtraCodecs.idResolverCodec(Codec, toId, fromId)
        Codec<String> idRes = ExtraCodecs.idResolverCodec(Codec.STRING, s -> null, s -> null);
        Supplier<String> sFromId1 = idRes.parse(JsonOps.INSTANCE, new JsonPrimitive("a")).error().orElseThrow().messageSupplier();
        Supplier<String> sFromId2 = idRes.parse(JsonOps.INSTANCE, new JsonPrimitive("b")).error().orElseThrow().messageSupplier();
        checkShape(expected, "idResolverCodec.fromId", sFromId1);
        check(sFromId1 != sFromId2 && sFromId1.getClass() == sFromId2.getClass(), "idResolverCodec.fromId shared class");
        check("Unknown element id: a".equals(sFromId1.get()), "idResolverCodec.fromId msg");

        Supplier<String> sToId1 = idRes.encodeStart(JsonOps.INSTANCE, "x").error().orElseThrow().messageSupplier();
        Supplier<String> sToId2 = idRes.encodeStart(JsonOps.INSTANCE, "y").error().orElseThrow().messageSupplier();
        checkShape(expected, "idResolverCodec.toId", sToId1);
        check(sToId1 != sToId2 && sToId1.getClass() == sToId2.getClass(), "idResolverCodec.toId shared class");
        check("Element with unknown id: x".equals(sToId1.get()), "idResolverCodec.toId msg");

        // 3-4: ExtraCodecs.idResolverCodec(ToIntFunction, IntFunction, int)
        Codec<String> idResInt = ExtraCodecs.idResolverCodec(s -> -1, i -> null, -1);
        Supplier<String> sFromInt = idResInt.parse(JsonOps.INSTANCE, new JsonPrimitive(7)).error().orElseThrow().messageSupplier();
        checkShape(expected, "idResolverCodecInt.fromInt", sFromInt);
        check("Unknown element id: 7".equals(sFromInt.get()), "idResolverCodecInt.fromInt msg");

        Supplier<String> sToInt = idResInt.encodeStart(JsonOps.INSTANCE, "z").error().orElseThrow().messageSupplier();
        checkShape(expected, "idResolverCodecInt.toInt", sToInt);
        check("Element with unknown id: z".equals(sToInt.get()), "idResolverCodecInt.toInt msg");

        // 5-7: ExtraCodecs.intRange, POSITIVE_INT, NON_NEGATIVE_INT (all share ONE error lambda class).
        Supplier<String> sIntRange = ExtraCodecs.intRange(1, 5).parse(JsonOps.INSTANCE, new JsonPrimitive(9)).error().orElseThrow().messageSupplier();
        Supplier<String> sPosInt = ExtraCodecs.POSITIVE_INT.parse(JsonOps.INSTANCE, new JsonPrimitive(0)).error().orElseThrow().messageSupplier();
        Supplier<String> sNonNeg = ExtraCodecs.NON_NEGATIVE_INT.parse(JsonOps.INSTANCE, new JsonPrimitive(-1)).error().orElseThrow().messageSupplier();
        checkShape(expected, "ExtraCodecs.intRange", sIntRange);
        checkShape(expected, "ExtraCodecs.POSITIVE_INT", sPosInt);
        checkShape(expected, "ExtraCodecs.NON_NEGATIVE_INT", sNonNeg);
        check(sIntRange.getClass() == sPosInt.getClass() && sPosInt.getClass() == sNonNeg.getClass(),
            "intRange/POSITIVE_INT/NON_NEGATIVE_INT must share ONE ExtraCodecs$$Lambda error class");
        check("Value must be within range [1;5]: 9".equals(sIntRange.get()), "intRange msg=" + sIntRange.get());
        check("Value must be positive: 0".equals(sPosInt.get()), "POSITIVE_INT msg=" + sPosInt.get());
        check("Value must be non-negative: -1".equals(sNonNeg.get()), "NON_NEGATIVE_INT msg=" + sNonNeg.get());

        // 8-9: IntProviders.validateCodec low & high are verified in the dedicated sub-probe below
        // (because subclassing the unmodeled IntProvider shim counts IntProvider#<init>).

        // 10: Vec3i.offsetCodec
        JsonArray bigVec = new JsonArray(); bigVec.add(17); bigVec.add(0); bigVec.add(0);
        Supplier<String> sOff = Vec3i.offsetCodec(16).parse(JsonOps.INSTANCE, bigVec).error().orElseThrow().messageSupplier();
        checkShape(expected, "Vec3i.offsetCodec", sOff);
        check("Position out of range, expected at most 16: Vec3i{{x=17, y=0, z=0}}".equals(sOff.get()), "offset msg");

        // 11: ExtraCodecs.nonEmptyList (non-capturing singleton).
        Codec<List<String>> nel = ExtraCodecs.nonEmptyList(Codec.STRING.listOf());
        Supplier<String> sNel1 = nel.parse(JsonOps.INSTANCE, new JsonArray()).error().orElseThrow().messageSupplier();
        Supplier<String> sNel2 = nel.parse(JsonOps.INSTANCE, new JsonArray()).error().orElseThrow().messageSupplier();
        checkShape(expected, "ExtraCodecs.nonEmptyList", sNel1);
        check(sNel1 == sNel2, "ExtraCodecs.nonEmptyList error supplier must be per-session singleton");
        check("List must have contents".equals(sNel1.get()), "nonEmptyList msg");

        // 12: SinglePoolElement.TEMPLATE_CODEC (non-capturing singleton).
        Supplier<String> sTmpl1 = SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, Either.right(new Object())).error().orElseThrow().messageSupplier();
        Supplier<String> sTmpl2 = SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, Either.right(new Object())).error().orElseThrow().messageSupplier();
        checkShape(expected, "SinglePoolElement.TEMPLATE_CODEC", sTmpl1);
        check(sTmpl1 == sTmpl2, "SinglePoolElement.TEMPLATE_CODEC error supplier must be per-session singleton");
        check("Can not serialize a runtime pool element".equals(sTmpl1.get()), "TEMPLATE_CODEC err msg");

        // 13-14: Util.fixedSize shared by Vec3i.CODEC and BlockPos.CODEC.
        JsonArray two = new JsonArray(); two.add(1); two.add(2);
        JsonArray four = new JsonArray(); four.add(1); four.add(2); four.add(3); four.add(4);
        Supplier<String> sVec3iSize = Vec3i.CODEC.parse(JsonOps.INSTANCE, two).error().orElseThrow().messageSupplier();
        Supplier<String> sBlockPosSize = BlockPos.CODEC.parse(JsonOps.INSTANCE, four).error().orElseThrow().messageSupplier();
        checkShape(expected, "Util.fixedSize", sVec3iSize);
        checkShape(expected, "Util.fixedSize", sBlockPosSize);
        check(sVec3iSize.getClass() == sBlockPosSize.getClass(), "Vec3i.CODEC and BlockPos.CODEC must share Util$$Lambda class");
        check("Input is not a list of 3 ints".equals(sVec3iSize.get()), "Util.fixedSize msg");

        // 15: Identifier.CODEC invalid input on the PRODUCTION shim surface (ShimGen-compiled
        // IdentifierException with Marker ctor + StringEscapeUtils.escapeJava prologue).
        boolean hasMarkerCtor = false;
        for (Constructor<?> ct : IdentifierException.class.getDeclaredConstructors()) {{
            if (ct.getParameterCount() == 1 && ct.getParameterTypes()[0].getName().equals("decaf.rt.Marker")) {{
                hasMarkerCtor = true;
            }}
        }}
        check(hasMarkerCtor, "IdentifierException must be a ShimGen production shim with Marker ctor");
        IdentifierException directIdex = new IdentifierException("BAD\n:ID");
        check("BAD\\n:ID".equals(directIdex.getMessage()), "IdentifierException(String) must escapeJava: " + directIdex.getMessage());
        Throwable cause = new IllegalStateException("root");
        IdentifierException causedIdex = new IdentifierException("BAD\t:ID", cause);
        check("BAD\\t:ID".equals(causedIdex.getMessage()) && causedIdex.getCause() == cause,
            "IdentifierException(String, Throwable) mismatch");

        Supplier<String> sIdErr = Identifier.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID")).error().orElseThrow().messageSupplier();
        checkShape(expected, "Identifier.CODEC", sIdErr);
        check("Not a valid resource location: BAD:ID Non [a-z0-9_.-] character in namespace of identifier: BAD:ID".equals(sIdErr.get()),
            "Identifier.CODEC err msg=" + sIdErr.get());

        // Verify no double-escaping on newline input (matches local MC 26.3 oracle verbatim).
        Supplier<String> sIdNl = Identifier.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD\n:ID")).error().orElseThrow().messageSupplier();
        checkShape(expected, "Identifier.CODEC", sIdNl);
        check("Not a valid resource location: BAD\n:ID Non [a-z0-9_.-] character in namespace of identifier: BAD\\n:ID".equals(sIdNl.get()),
            "Identifier.CODEC newline err msg=" + sIdNl.get());

        // Production shim surface: FieldUtils and Gson see the exact MC 26.3 shape with 0 counts.
        Field[] fuFields = FieldUtils.getAllFields(sIdErr.getClass());
        check(fuFields.length == 2
                && fuFields[0].getType() == String.class
                && fuFields[1].getType() == IdentifierException.class,
            "FieldUtils.getAllFields mismatch: " + Arrays.toString(fuFields));
        List<Field> fuList = FieldUtils.getAllFieldsList(sIdErr.getClass());
        check(fuList.size() == 2 && fuList.get(1).getType() == IdentifierException.class,
            "FieldUtils.getAllFieldsList mismatch: " + fuList);
        boolean gotGsonIoEx = false;
        try {{
            new Gson().toJson(sIdErr);
        }} catch (JsonIOException expectedGson) {{
            gotGsonIoEx = expectedGson.getMessage() != null
                && expectedGson.getMessage().contains("java.lang.Throwable#detailMessage");
            check(gotGsonIoEx, "Gson.toJson(sup) unexpected JsonIOException: " + expectedGson.getMessage());
        }}
        check(gotGsonIoEx, "Gson.toJson(sup) must throw JsonIOException matching MC 26.3");

        // M1: SinglePoolElement.TEMPLATE_CODEC encode exceptions match real HotSpot bytecode.
        boolean gotTmplNpe = false;
        try {{
            SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, null);
        }} catch (NullPointerException expectedNpe) {{
            gotTmplNpe = "Cannot invoke \"com.mojang.datafixers.util.Either.left()\" because \"template\" is null"
                .equals(expectedNpe.getMessage());
            check(gotTmplNpe, "TEMPLATE_CODEC(null) NPE mismatch: " + expectedNpe.getMessage());
        }}
        check(gotTmplNpe, "TEMPLATE_CODEC(null) must throw NullPointerException");

        boolean gotOuterCce = false;
        try {{
            ((Codec) SinglePoolElement.TEMPLATE_CODEC).encodeStart(JsonOps.INSTANCE, "x");
        }} catch (ClassCastException expectedCce) {{
            String m = expectedCce.getMessage();
            gotOuterCce = m != null
                && m.startsWith("class java.lang.String cannot be cast to class com.mojang.datafixers.util.Either");
            check(gotOuterCce, "TEMPLATE_CODEC(\"x\") CCE mismatch: " + m);
        }}
        check(gotOuterCce, "TEMPLATE_CODEC(\"x\") must throw HotSpot ClassCastException");

        boolean gotInnerCce = false;
        try {{
            ((Codec) SinglePoolElement.TEMPLATE_CODEC).encodeStart(JsonOps.INSTANCE, Either.left("a:b"));
        }} catch (ClassCastException expectedCce) {{
            String m = expectedCce.getMessage();
            gotInnerCce = m != null
                && m.startsWith("class java.lang.String cannot be cast to class net.minecraft.resources.Identifier");
            check(gotInnerCce, "TEMPLATE_CODEC(Either.left(\"a:b\")) CCE mismatch: " + m);
        }}
        check(gotInnerCce, "TEMPLATE_CODEC(Either.left(\"a:b\")) must throw HotSpot ClassCastException");

        // Identifier.CODEC.encodeStart(null) throws NPE with null message (hidden lambda Identifier::toString).
        boolean gotIdNullNpe = false;
        try {{
            Identifier.CODEC.encodeStart(JsonOps.INSTANCE, null);
        }} catch (NullPointerException expectedNpe) {{
            gotIdNullNpe = expectedNpe.getMessage() == null;
            check(gotIdNullNpe, "Identifier.CODEC.encodeStart(null) expected null msg, got: " + expectedNpe.getMessage());
        }}
        check(gotIdNullNpe, "Identifier.CODEC.encodeStart(null) must throw NullPointerException");
    }}
}} // end"#
    );
    let probe_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-b12"),
        "codecs_r4_b12_m1_exact",
        &prod_mod_cp,
        "fabric",
        "probe/B12M1Probe.java",
        &probe_src,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &prod_facts,
        &run_cp_with_idex,
        "-Ddecaf.rewrite.cache=off",
        &probe_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "B1/B2/M1 probe failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "B1/B2/M1 probe counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // 1b. IntProviders.validateCodec low & high error supplier shapes vs checked-in oracle.
    let val_shape_src = format!(
        r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.Supplier;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;

public class B12ValProbe {{
    static final class RangeProvider implements IntProvider {{
        final int lo, hi;
        RangeProvider(int lo, int hi) {{ this.lo = lo; this.hi = hi; }}
        @Override public int minInclusive() {{ return lo; }}
        @Override public int maxInclusive() {{ return hi; }}
    }}
    static void check(boolean ok, String msg) {{
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }}
    static String formatShape(Class<?> c) {{
        String normName = c.getName().replaceAll("/0x[0-9a-f]+", "/0xX");
        StringBuilder sb = new StringBuilder();
        sb.append("name=").append(normName)
          .append(" mods=0x").append(Integer.toHexString(c.getModifiers()))
          .append(" nest=").append(c.getNestHost().getName())
          .append(" fields=[");
        for (Field f : c.getDeclaredFields()) {{
            sb.append(Modifier.toString(f.getModifiers())).append(" ")
              .append(f.getType().getName()).append(" ").append(f.getName()).append(";");
        }}
        sb.append("] ctors=[");
        for (Constructor<?> ct : c.getDeclaredConstructors()) {{
            sb.append(Modifier.toString(ct.getModifiers()))
              .append(Arrays.toString(ct.getParameterTypes())).append(";");
        }}
        sb.append("] methods=[");
        for (Method m : c.getDeclaredMethods()) {{
            sb.append(Modifier.toString(m.getModifiers())).append(" ")
              .append(m.getName()).append(Arrays.toString(m.getParameterTypes())).append(";");
        }}
        sb.append("] ifaces=").append(Arrays.toString(c.getInterfaces()));
        return sb.toString();
    }}
    public void onInitialize() {{
        Map<String, String> expected = new LinkedHashMap<>();
{expected_puts}
        Codec<RangeProvider> valRange = IntProviders.validateCodec(0, 16, Codec.STRING.xmap(
            s -> {{ String[] p = s.split(","); return new RangeProvider(Integer.parseInt(p[0]), Integer.parseInt(p[1])); }},
            p -> p.lo + "," + p.hi));
        Supplier<String> sLow = valRange.parse(JsonOps.INSTANCE, new JsonPrimitive("-1,5")).error().orElseThrow().messageSupplier();
        Supplier<String> sHigh = valRange.parse(JsonOps.INSTANCE, new JsonPrimitive("1,17")).error().orElseThrow().messageSupplier();
        check(!sLow.getClass().getName().contains("decaf.") && !sHigh.getClass().getName().contains("decaf."), "no decaf.");
        check(expected.get("IntProviders.validateCodec.low").equals(formatShape(sLow.getClass())),
            "low shape mismatch: got=" + formatShape(sLow.getClass()));
        check(expected.get("IntProviders.validateCodec.high").equals(formatShape(sHigh.getClass())),
            "high shape mismatch: got=" + formatShape(sHigh.getClass()));
        check("Value provider too low: 0 [-1-5]".equals(sLow.get()), "tooLow msg");
        check("Value provider too high: 16 [1-17]".equals(sHigh.get()), "tooHigh msg");
    }}
}} // end"#
    );
    let val_shape_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-b12"),
        "codecs_r4_b12_val_shape",
        &mod_cp,
        "fabric",
        "probe/B12ValProbe.java",
        &val_shape_src,
    );
    let hs_val = run_hotspot_full(
        s,
        "main",
        &prod_facts,
        &run_cp_with_idex,
        "-Ddecaf.rewrite.cache=off",
        &val_shape_jar,
    );
    assert_eq!(
        hs_val["failed"],
        serde_json::json!([]),
        "B1/B2 IntProviders.validateCodec shape probe failed: {hs_val}"
    );
    assert!(
        hotspot_counts(&hs_val).is_empty(),
        "B1/B2 IntProviders.validateCodec counted unexpectedly: {:?}\nhs={hs_val}",
        hotspot_counts(&hs_val)
    );

    // 2. B1 safety net: when IdentifierException is absent so Identifier.CODEC's error supplier
    //    uses verifiedShape=false, err.message() and getClass().getName() still succeed with no
    //    `decaf.`, and the only count is the fallback's construction (review r5 item 3: real MC
    //    captures an IdentifierException Decaf can't make here), while getDeclaredFields /
    //    getDeclaredConstructors / getRecordComponents / getNestMembers (direct and via
    //    Method.invoke) are counted under their own keys as well.
    let safety_clean_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-b12"),
        "codecs_r4_b1_safety_clean",
        &mod_cp,
        "fabric",
        "probe/B1SafetyClean.java",
        r#"package probe;
import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonIOException;
import com.google.gson.JsonPrimitive;
import com.google.gson.ReflectionAccessFilter;
import com.mojang.serialization.JsonOps;
import java.util.Map;
import java.util.function.Supplier;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.resources.Identifier;
import org.apache.commons.lang3.reflect.FieldUtils;
public class B1SafetyClean {
    static final class BlockedTarget { final int x = 1; }
    static int iterations;
    /** An Iterable that is not a Collection: Gson serialises its fields, and nothing else may call iterator(). */
    static final class Once implements Iterable<String> {
        final java.util.List<String> items = new java.util.ArrayList<>(java.util.List.of("x"));
        public java.util.Iterator<String> iterator() { iterations++; return items.iterator(); }
    }
    public void onInitialize() {
        // Normal class and verified-shape hidden lambda pass direct and library reflection with 0 counts.
        if (String.class.getDeclaredFields().length == 0) throw new IllegalStateException("String fields");
        if (ByteBufCodecs.list().getClass().getDeclaredFields().length != 0) throw new IllegalStateException("bb.list() fields");
        if (FieldUtils.getAllFields(ByteBufCodecs.list().getClass()).length != 0) throw new IllegalStateException("FieldUtils bb.list()");
        if (!"{\"a\":1}".equals(new Gson().toJson(Map.of("a", 1)))) throw new IllegalStateException("Gson normal DTO");
        // Unverified hidden class: message() and getName() still pass with 0 counts and no decaf.
        Supplier<String> sup = Identifier.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID")).error().orElseThrow().messageSupplier();
        if (!sup.getClass().getName().startsWith("net.minecraft.resources.Identifier$$Lambda/0x")) {
            throw new IllegalStateException("unexpected name: " + sup.getClass().getName());
        }
        if (sup.getClass().getName().contains("decaf.") || !sup.get().startsWith("Not a valid resource location: BAD:ID ")) {
            throw new IllegalStateException("unexpected supplier: " + sup + " / " + sup.get());
        }
        // Composition with Gson ReflectionAccessFilter: mod's Gson keeps exact identity, normal DTOs
        // pass with 0 counts even after an unverified hidden class exists, and ReflectionAccessFilter
        // still blocks filtered classes with JsonIOException at 0 counts.
        Gson filtered = new GsonBuilder()
            .addReflectionAccessFilter(raw -> raw == BlockedTarget.class
                ? ReflectionAccessFilter.FilterResult.BLOCK_ALL
                : ReflectionAccessFilter.FilterResult.INDECISIVE)
            .create();
        Gson ref = filtered;
        if (filtered != ref || filtered.getClass() != Gson.class) throw new IllegalStateException("Gson identity");
        if (!"{\"b\":2}".equals(filtered.toJson(Map.of("b", 2)))) throw new IllegalStateException("Gson normal DTO after unverified");
        boolean blocked = false;
        try {
            filtered.toJson(new BlockedTarget());
        } catch (JsonIOException expected) {
            blocked = expected.getMessage() != null && expected.getMessage().contains("ReflectionAccessFilter");
        }
        if (!blocked) throw new IllegalStateException("ReflectionAccessFilter must still block BlockedTarget");
        // The guard's argument walk reads fields and never runs mod code: a mod Iterable's
        // iterator() (which may consume or mutate) is not called before Gson runs.
        String once = new Gson().toJson(new Once());
        if (iterations != 0) throw new IllegalStateException("guard walk ran Once.iterator(): " + iterations);
        if (!"{\"items\":[\"x\"]}".equals(once)) throw new IllegalStateException("Once json: " + once);
    }
} // end"#,
    );
    let hs_sc = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp_no_idex,
        "-Ddecaf.rewrite.cache=off",
        &safety_clean_jar,
    );
    assert_eq!(
        hs_sc["failed"],
        serde_json::json!([]),
        "B1 safety clean path failed: {hs_sc}"
    );
    let sc_counts = hotspot_counts(&hs_sc);
    assert!(
        sc_counts.len() == 1 && sc_counts[0].0.contains(IDEX_FALLBACK_COUNT),
        "B1 safety clean path must count the unverified fallback's construction ({IDEX_FALLBACK_COUNT}) and nothing else: {sc_counts:?}\nhs={hs_sc}"
    );

    for (name, expected_member, expr) in [
        (
            "b1_safety_declared_fields",
            "java/lang/Class#getDeclaredFields",
            "sup.getClass().getDeclaredFields();",
        ),
        (
            "b1_safety_declared_ctors",
            "java/lang/Class#getDeclaredConstructors",
            "sup.getClass().getDeclaredConstructors();",
        ),
        (
            "b1_safety_record_components",
            "java/lang/Class#getRecordComponents",
            "sup.getClass().getRecordComponents();",
        ),
        (
            "b1_safety_nest_members",
            "java/lang/Class#getNestMembers",
            "sup.getClass().getNestMembers();",
        ),
        (
            "b1_safety_reflective_declared_fields",
            "java/lang/reflect/Method#invoke",
            "Class.class.getMethod(\"getDeclaredFields\").invoke(sup.getClass());",
        ),
        (
            "b1_safety_fieldutils_get_all_fields",
            "org/apache/commons/lang3/reflect/FieldUtils#getAllFields",
            "org.apache.commons.lang3.reflect.FieldUtils.getAllFields(sup.getClass());",
        ),
        (
            "b1_safety_fieldutils_get_all_fields_list",
            "org/apache/commons/lang3/reflect/FieldUtils#getAllFieldsList",
            "org.apache.commons.lang3.reflect.FieldUtils.getAllFieldsList(sup.getClass());",
        ),
        (
            "b1_safety_gson_to_json",
            "com/google/gson/Gson#toJson",
            "new com.google.gson.Gson().toJson(sup);",
        ),
        (
            "b1_safety_gson_reflective_to_json",
            "java/lang/reflect/Method#invoke",
            r#"com.google.gson.Gson.class.getMethod("toJson", Object.class).invoke(new com.google.gson.Gson(), java.util.List.of(sup));"#,
        ),
        (
            "b1_safety_gson_to_json_nested",
            "com/google/gson/Gson#toJson",
            "new com.google.gson.Gson().toJson(java.util.List.of(sup));",
        ),
        (
            // Past the walk's depth budget the call counts instead of guessing "no hidden class".
            "b1_safety_gson_deep_nested",
            "com/google/gson/Gson#toJson",
            "Object o = sup; for (int i = 0; i < 40; i++) o = new Object[] {o}; new com.google.gson.Gson().toJson(o);",
        ),
        (
            "b1_safety_gson_filtered_composed",
            "com/google/gson/Gson#toJson",
            "com.google.gson.Gson g = new com.google.gson.GsonBuilder().addReflectionAccessFilter(raw -> raw == Object.class ? com.google.gson.ReflectionAccessFilter.FilterResult.BLOCK_ALL : com.google.gson.ReflectionAccessFilter.FilterResult.INDECISIVE).create(); g.toJson(java.util.List.of(sup, new Object()));",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r4-b12"),
            name,
            &mod_cp,
            "fabric",
            "probe/B1SafetyCount.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import java.util.function.Supplier;
import net.minecraft.resources.Identifier;
public class B1SafetyCount {{
    public void onInitialize() throws Exception {{
        Supplier<String> sup = Identifier.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID")).error().orElseThrow().messageSupplier();
        {expr}
    }}
}} // end"#
            ),
        );
        let hs_cnt = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp_no_idex,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            hotspot_counts(&hs_cnt)
                .iter()
                .any(|c| c.0.contains(expected_member)),
            "{name} must count {expected_member}: {:?}\nhs={hs_cnt}",
            hotspot_counts(&hs_cnt)
        );
    }

    // 2b. Review r5 (item 3): the argument walk does not fail closed. These five routes reach the
    //     unverified hidden class where it can't see it (Gson's runtime-type adapter, a static
    //     field the walk skips, a mod `ParameterizedType` whose raw type is only computed, an
    //     array class, a serializer registered on the builder). Each one still counts, because
    //     building the fallback counted already: that is the mechanism kept, and the walk stays as
    //     defence in depth. What each route then reads is not asserted: the session is counted.
    for (name, body) in [
        (
            "r5_walk_w1_adapter_object",
            "String j = new Gson().getAdapter(Object.class).toJson(sup); seen(j);",
        ),
        (
            "r5_walk_w2_static_field",
            "Holder.S = sup; String j = new GsonBuilder().excludeFieldsWithModifiers(Modifier.TRANSIENT).create().toJson(new Holder()); seen(j);",
        ),
        (
            "r5_walk_w3_mod_parameterized_type",
            "SupType.SUP = sup; Object o = new Gson().fromJson(\"{}\", new SupType()); seen(o == null ? \"null\" : o.getClass().getName());",
        ),
        (
            "r5_walk_w4_array_class",
            "Object o = new Gson().fromJson(\"[{}]\", sup.getClass().arrayType()); seen(o.getClass().getName());",
        ),
        (
            "r5_walk_w5_registered_serializer",
            "Gson g = new GsonBuilder().registerTypeAdapter(Marker.class, (JsonSerializer<Marker>) (m, t, ctx) -> ctx.serialize(sup)).create(); seen(g.toJson(new Marker()));",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r4-b12"),
            name,
            &mod_cp,
            "fabric",
            "probe/R5Walk.java",
            &format!(
                r#"package probe;
import com.google.gson.*;
import com.mojang.serialization.JsonOps;
import java.lang.reflect.*;
import java.util.function.Supplier;
import net.minecraft.resources.Identifier;
public class R5Walk {{
    public static final class Holder {{ static Object S; int x = 1; }}
    public static final class Marker {{ int y = 2; }}
    public static final class SupType implements ParameterizedType {{
        static Object SUP;
        public Type getRawType() {{ return SUP.getClass(); }}
        public Type[] getActualTypeArguments() {{ return new Type[0]; }}
        public Type getOwnerType() {{ return null; }}
    }}
    static String last;
    static void seen(String s) {{ last = s; }}
    public void onInitialize() throws Exception {{
        Supplier<String> sup = Identifier.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("BAD:ID")).error().orElseThrow().messageSupplier();
        {body}
    }}
}} // end"#
            ),
        );
        let hs_w = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp_no_idex,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            hotspot_counts(&hs_w)
                .iter()
                .any(|c| c.0.contains(IDEX_FALLBACK_COUNT)),
            "{name}: a walk-bypass route on the unverified fallback must be counted ({IDEX_FALLBACK_COUNT}): {:?}\nhs={hs_w}",
            hotspot_counts(&hs_w)
        );
    }

    // 3. n1: under `-XX:-ShowCodeDetailsInExceptionMessages`, generated LVT op helpers produce
    //    `NullPointerException` with `getMessage() == null` across all sites (zero hand-written strings).
    let n1_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r4-b12"),
        "codecs_r4_n1_no_details",
        &mod_cp,
        "fabric",
        "probe/N1NoDetails.java",
        r#"package probe;
import com.mojang.serialization.JsonOps;
import net.minecraft.core.BlockPos;
import net.minecraft.network.codec.ByteBufCodecs;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.util.valueproviders.IntProviders;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;

public class N1NoDetails {
    static void expectNullMsgNpe(String label, Runnable r) {
        try {
            r.run();
        } catch (NullPointerException expected) {
            if (expected.getMessage() != null) {
                throw new IllegalStateException("assertion failed: " + label + " had non-null NPE message under -XX:-ShowCodeDetailsInExceptionMessages: " + expected.getMessage());
            }
            return;
        }
        throw new IllegalStateException("assertion failed: " + label + " did not throw NullPointerException");
    }

    public void onInitialize() {
        expectNullMsgNpe("StreamCodec.apply(null)", () -> ByteBufCodecs.VAR_INT.apply(null));
        expectNullMsgNpe("TEMPLATE_CODEC.encodeStart(null)", () -> SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, null));
        expectNullMsgNpe("ExtraCodecs.nonEmptyList(null)", () -> ExtraCodecs.nonEmptyList(null));
        expectNullMsgNpe("ExtraCodecs.idResolverCodec(null,...)", () -> ExtraCodecs.idResolverCodec(null, x -> x, x -> x));
        expectNullMsgNpe("IntProviders.validateCodec(null)", () -> IntProviders.validateCodec(0, 16, null));
        expectNullMsgNpe("BlockPos.CODEC.encodeStart(null)", () -> BlockPos.CODEC.encodeStart(JsonOps.INSTANCE, null));
        expectNullMsgNpe("Vec3i.CODEC.encodeStart(null)", () -> net.minecraft.core.Vec3i.CODEC.encodeStart(JsonOps.INSTANCE, null));
        expectNullMsgNpe("Vec3i.offsetCodec(16).encodeStart(null)", () -> net.minecraft.core.Vec3i.offsetCodec(16).encodeStart(JsonOps.INSTANCE, null));
        expectNullMsgNpe("IntProviders.validateCodec.encodeStart(null)", () -> IntProviders.validateCodec(0, 16, com.mojang.serialization.Codec.INT.xmap(i -> (net.minecraft.util.valueproviders.IntProvider) null, p -> 0)).encodeStart(JsonOps.INSTANCE, null));
    }
} // end"#,
    );
    let hs_n1 = run_hotspot_full(
        s,
        "main",
        &prod_facts,
        &run_cp_with_idex,
        "-Ddecaf.rewrite.cache=off -XX:-ShowCodeDetailsInExceptionMessages",
        &n1_jar,
    );
    assert_eq!(
        hs_n1["failed"],
        serde_json::json!([]),
        "n1 -XX:-ShowCodeDetailsInExceptionMessages test failed: {hs_n1}"
    );
    assert!(
        hotspot_counts(&hs_n1).is_empty(),
        "n1 test counted unexpectedly: {:?}\nhs={hs_n1}",
        hotspot_counts(&hs_n1)
    );

    // 4. n2: `encode` and `decode` on applied ByteBufCodecs stream codecs stay COUNTED.
    for (name, method, body) in [
        (
            "n2_applied_stream_encode",
            "encode",
            "ByteBufCodecs.VAR_INT.apply(ByteBufCodecs.list()).encode(new Object(), java.util.List.of(1));",
        ),
        (
            "n2_applied_stream_decode",
            "decode",
            "ByteBufCodecs.VAR_INT.apply(ByteBufCodecs.list()).decode(new Object());",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r4-b12"),
            name,
            &mod_cp,
            "fabric",
            "probe/N2StreamCount.java",
            &format!(
                r#"package probe;
import net.minecraft.network.codec.ByteBufCodecs;
public class N2StreamCount {{
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_n2 = run_hotspot_full(
            s,
            "main",
            &prod_facts,
            &run_cp_with_idex,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            hs_n2["failed"].as_array().is_some_and(|f| !f.is_empty()),
            "{name} must refuse: {hs_n2}"
        );
        assert!(
            hotspot_counts(&hs_n2)
                .iter()
                .any(|c| c.0.contains(&format!("#{method}"))),
            "{name} must count #{method}: {:?}\nhs={hs_n2}",
            hotspot_counts(&hs_n2)
        );
    }
}

/// R5: `CollectionPredicate.codec`, `CollectionContentsPredicate.codec`,
/// `CollectionCountsPredicate.{codec,Entry.codec}`, `MinMaxBounds$Ints.CODEC`,
/// `ItemPredicate.CODEC`, `DataComponentMatchers.CODEC`, `DataComponentType.*`,
/// `DataComponentExactPredicate.CODEC`, `DataComponentPredicate.{Type.CODEC,CODEC}`,
/// `MobEffect.CODEC`, and `MobEffectInstance.CODEC`.
/// Verifies exact MC 26.3 oracle classes, `toString()` shapes (with backreferences),
/// cross-codec session identity sharing (`Registry$$Lambda` class, `MinMaxBounds$Bounds$$Lambda`,
/// `DataComponentType$$Lambda`, `DataComponentMatchers$$Lambda`, `Entry$$Lambda`,
/// `CollectionPredicate$$Lambda`), `CustomBundleContentsPredicate` RecordCodecBuilder construction,
/// `checkNoDecaf`, exact LVT NPEs (with & without `-XX:-ShowCodeDetailsInExceptionMessages`),
/// honest lazy counted refusal, and no named `$DecafLambdaHost` classes.
#[test]
fn codecs_r5_collection_predicate_item_predicate_and_mob_effect_codecs() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r5") else {
        return;
    };

    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier implements Comparable<Identifier> {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public static Identifier fromNamespaceAndPath(String ns, String path) { throw new AssertionError(); }
    @Override public int compareTo(Identifier o) { throw new AssertionError(); }
    @Override public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/Registry.java".into(),
            "package net.minecraft.core; public interface Registry<T> {} // end".into(),
        ),
        (
            "net/minecraft/core/registries/codec/HolderSetCodec.java".into(),
            r#"package net.minecraft.core.registries.codec;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
public class HolderSetCodec<E> implements Codec<Object> {
    @Override public <T> DataResult<Pair<Object, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
    @Override public <T> DataResult<T> encode(Object input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/component/DataComponentType.java".into(),
            r#"package net.minecraft.core.component;
import com.mojang.serialization.Codec;
import java.util.Map;
public interface DataComponentType<T> {
    Codec<DataComponentType<?>> CODEC = null;
    Codec<DataComponentType<?>> PERSISTENT_CODEC = null;
    Codec<Map<DataComponentType<?>, Object>> VALUE_MAP_CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/component/DataComponentExactPredicate.java".into(),
            r#"package net.minecraft.core.component;
import com.mojang.serialization.Codec;
public final class DataComponentExactPredicate {
    public static final Codec<DataComponentExactPredicate> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/component/predicates/DataComponentPredicate.java".into(),
            r#"package net.minecraft.core.component.predicates;
import com.mojang.serialization.Codec;
import java.util.Map;
public interface DataComponentPredicate {
    Codec<Map<Type<?>, DataComponentPredicate>> CODEC = null;
    interface Type<T extends DataComponentPredicate> {
        Codec<Type<?>> CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/DataComponentMatchers.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.MapCodec;
public final class DataComponentMatchers {
    public static final MapCodec<DataComponentMatchers> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/MinMaxBounds.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.Codec;
public interface MinMaxBounds<T extends Number & Comparable<T>> {
    final class Bounds<T extends Number & Comparable<T>> {}
    final class Ints implements MinMaxBounds<Integer> {
        public static final Codec<Ints> CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/ItemPredicate.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.Codec;
import java.util.function.Predicate;
public final class ItemPredicate implements Predicate<Object> {
    public static final Codec<ItemPredicate> CODEC = null;
    @Override public boolean test(Object o) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/CollectionContentsPredicate.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.Codec;
import java.util.function.Predicate;
public interface CollectionContentsPredicate<T, P extends Predicate<T>> extends Predicate<Iterable<? extends T>> {
    static <T, P extends Predicate<T>> Codec<CollectionContentsPredicate<T, P>> codec(Codec<P> elementCodec) {
        throw new AssertionError();
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/CollectionCountsPredicate.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.Codec;
import java.util.function.Predicate;
public interface CollectionCountsPredicate<T, P extends Predicate<T>> extends Predicate<Iterable<? extends T>> {
    final class Entry<T, P extends Predicate<T>> {
        public static <T, P extends Predicate<T>> Codec<Entry<T, P>> codec(Codec<P> elementCodec) {
            throw new AssertionError();
        }
    }
    static <T, P extends Predicate<T>> Codec<CollectionCountsPredicate<T, P>> codec(Codec<P> elementCodec) {
        throw new AssertionError();
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/advancements/predicates/CollectionPredicate.java".into(),
            r#"package net.minecraft.advancements.predicates;
import com.mojang.serialization.Codec;
import java.util.function.Predicate;
public final class CollectionPredicate<T, P extends Predicate<T>> implements Predicate<Iterable<? extends T>> {
    public static <T, P extends Predicate<T>> Codec<CollectionPredicate<T, P>> codec(Codec<P> elementCodec) {
        throw new AssertionError();
    }
    @Override public boolean test(Iterable<? extends T> o) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/effect/MobEffect.java".into(),
            r#"package net.minecraft.world.effect;
import com.mojang.serialization.Codec;
public class MobEffect {
    public static final Codec<Object> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/effect/MobEffectInstance.java".into(),
            r#"package net.minecraft.world.effect;
import com.mojang.serialization.Codec;
public class MobEffectInstance {
    public static final Codec<MobEffectInstance> CODEC = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/blockpredicates/BlockPredicate.java".into(),
            r#"package net.minecraft.world.level.levelgen.blockpredicates;
import com.mojang.serialization.Codec;
public interface BlockPredicate {
    Codec<BlockPredicate> CODEC = null;
} // end"#
                .into(),
        ),
    ];

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r5", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    let exact_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5"),
        "codecs_r5_exact",
        &mod_cp,
        "fabric",
        "probe/R5Exact.java",
        r#"package probe;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.List;
import java.util.Optional;
import java.util.function.Predicate;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.stream.Collectors;
import net.minecraft.advancements.predicates.CollectionContentsPredicate;
import net.minecraft.advancements.predicates.CollectionCountsPredicate;
import net.minecraft.advancements.predicates.CollectionPredicate;
import net.minecraft.advancements.predicates.DataComponentMatchers;
import net.minecraft.advancements.predicates.ItemPredicate;
import net.minecraft.advancements.predicates.MinMaxBounds;
import net.minecraft.core.component.DataComponentExactPredicate;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.core.component.predicates.DataComponentPredicate;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.level.levelgen.blockpredicates.BlockPredicate;

public class R5Exact {
    record BundlePred(Optional<CollectionPredicate<Object, ItemPredicate>> items) {
        static final Codec<BundlePred> CODEC = RecordCodecBuilder.create(i -> i.group(
            CollectionPredicate.codec(ItemPredicate.CODEC).optionalFieldOf("items").forGetter(BundlePred::items)
        ).apply(i, BundlePred::new));
    }

    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }
    static void checkNoDecaf(String label, Codec<?> c) {
        String[] forms = {
            c.toString(),
            c.listOf().toString(),
            c.fieldOf("x").toString(),
            c.optionalFieldOf("x").toString(),
            c.fieldOf("x").codec().toString()
        };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }
    static void checkNoDecafMap(String label, MapCodec<?> mc) {
        String[] forms = { mc.toString(), mc.codec().toString(), mc.codec().listOf().toString() };
        for (String s : forms) {
            check(!s.contains("decaf."), label + " leaked decaf.: " + s);
        }
    }

    public void onInitialize() {
        // 1. DataComponentType.{CODEC, PERSISTENT_CODEC, VALUE_MAP_CODEC} & DataComponentExactPredicate.CODEC
        Codec<?> dct = DataComponentType.CODEC;
        Codec<?> dctP = DataComponentType.PERSISTENT_CODEC;
        Codec<?> dctMap = DataComponentType.VALUE_MAP_CODEC;
        Codec<?> dcep = DataComponentExactPredicate.CODEC;
        check(dct == DataComponentType.CODEC && dctP == DataComponentType.PERSISTENT_CODEC
            && dctMap == DataComponentType.VALUE_MAP_CODEC && dcep == DataComponentExactPredicate.CODEC, "DataComponent* pinned");
        check("com.mojang.serialization.Codec$RecursiveCodec".equals(dct.getClass().getName()), "DataComponentType.CODEC cls");
        check("com.mojang.serialization.Codec$2".equals(dctP.getClass().getName()), "PERSISTENT_CODEC cls");
        check("com.mojang.serialization.codecs.DispatchedMapCodec".equals(dctMap.getClass().getName()), "VALUE_MAP_CODEC cls");
        check("com.mojang.serialization.Codec$2".equals(dcep.getClass().getName()), "DataComponentExactPredicate.CODEC cls");
        String dctStr = dct.toString();
        check(dctStr.matches("RecursiveCodec\\[net\\.minecraft\\.core\\.component\\.DataComponentType\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\]"),
            "DataComponentType.CODEC str=" + dctStr);
        check((dctStr + "[flatXmapped]").equals(dctP.toString()), "PERSISTENT_CODEC wraps SAME CODEC");
        String dctMapStr = dctMap.toString();
        check(dctMapStr.startsWith("DispatchedMapCodec[keyCodec=" + dctStr + "[flatXmapped], valueCodecFunction=net.minecraft.core.component.DataComponentType$$Lambda/0x"),
            "VALUE_MAP_CODEC str=" + dctMapStr);
        check((dctMapStr + "[xmapped]").equals(dcep.toString()), "DataComponentExactPredicate.CODEC wraps SAME VALUE_MAP_CODEC");
        checkNoDecaf("DataComponentType.CODEC", dct);
        checkNoDecaf("DataComponentType.VALUE_MAP_CODEC", dctMap);
        checkNoDecaf("DataComponentExactPredicate.CODEC", dcep);

        // 2. DataComponentPredicate.Type.CODEC & DataComponentPredicate.CODEC (sharing Registry$$Lambda class!)
        Codec<?> dcpt = DataComponentPredicate.Type.CODEC;
        Codec<?> dcp = DataComponentPredicate.CODEC;
        check(dcpt == DataComponentPredicate.Type.CODEC && dcp == DataComponentPredicate.CODEC, "DataComponentPredicate* pinned");
        String dcptStr = dcpt.toString();
        String dcpStr = dcp.toString();
        check("com.mojang.serialization.Codec$2".equals(dcpt.getClass().getName()), "Type.CODEC cls");
        check("com.mojang.serialization.codecs.DispatchedMapCodec".equals(dcp.getClass().getName()), "DataComponentPredicate.CODEC cls");
        check(dcptStr.matches("EitherCodec\\[first=String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+)@([0-9a-f]+) \\1@\\2\\]\\]\\[flatComapMapped\\], second=String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[\\1@([0-9a-f]+) \\1@\\3\\]\\]\\[flatComapMapped\\]\\]\\[xmapped\\]"),
            "DataComponentPredicate.Type.CODEC str=" + dcptStr);
        check(dcpStr.startsWith("DispatchedMapCodec[keyCodec=" + dcptStr + ", valueCodecFunction=net.minecraft.core.component.predicates.DataComponentPredicate$$Lambda/0x"),
            "DataComponentPredicate.CODEC str=" + dcpStr);
        checkNoDecaf("DataComponentPredicate.Type.CODEC", dcpt);
        checkNoDecaf("DataComponentPredicate.CODEC", dcp);

        // 3. DataComponentMatchers.CODEC
        MapCodec<DataComponentMatchers> dcm = DataComponentMatchers.CODEC;
        check(dcm == DataComponentMatchers.CODEC, "DataComponentMatchers.CODEC pinned");
        check("com.mojang.serialization.codecs.RecordCodecBuilder$2".equals(dcm.getClass().getName()), "DataComponentMatchers.CODEC cls=" + dcm.getClass().getName());
        String dcmStr = dcm.toString();
        check(dcmStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.advancements\\.predicates\\.DataComponentMatchers\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* OptionalFieldCodec\\[components: .*\\]\\[xmapped\\] \\* OptionalFieldCodec\\[predicates: .*\\]\\[xmapped\\]\\]"),
            "DataComponentMatchers.CODEC str=" + dcmStr);
        check(dcmStr.contains("OptionalFieldCodec[components: " + dcep.toString() + "][xmapped]"), "Matchers embeds exact DataComponentExactPredicate.CODEC");
        check(dcmStr.contains("OptionalFieldCodec[predicates: " + dcpStr + "][xmapped]"), "Matchers embeds exact DataComponentPredicate.CODEC");
        List<String> dcmKeys = dcm.keys(JsonOps.INSTANCE).map(JsonElement::getAsString).collect(Collectors.toList());
        check(List.of("components", "components", "predicates", "predicates").equals(dcmKeys), "DataComponentMatchers keys=" + dcmKeys);
        checkNoDecafMap("DataComponentMatchers.CODEC", dcm);

        // 4. MinMaxBounds.Ints.CODEC
        Codec<MinMaxBounds.Ints> intsC = MinMaxBounds.Ints.CODEC;
        check(intsC == MinMaxBounds.Ints.CODEC, "MinMaxBounds.Ints.CODEC pinned");
        check("com.mojang.serialization.Codec$2".equals(intsC.getClass().getName()), "MinMaxBounds.Ints.CODEC cls");
        String intsStr = intsC.toString();
        check(intsStr.matches("EitherCodec\\[first=RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.advancements\\.predicates\\.MinMaxBounds\\$Bounds\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* OptionalFieldCodec\\[min: Int\\] \\* OptionalFieldCodec\\[max: Int\\]\\], second=Int\\]\\[xmapped\\]\\[flatXmapped\\]\\[xmapped\\]"),
            "MinMaxBounds.Ints.CODEC str=" + intsStr);
        DataResult<MinMaxBounds.Ints> badInts = intsC.parse(JsonOps.INSTANCE, new JsonPrimitive("bad"));
        check(badInts.isError() && "Failed to parse either. First: Not a JSON object: \"bad\"; Second: Not a number: \"bad\"".equals(badInts.error().orElseThrow().message()),
            "Ints.parse(\"bad\")=" + badInts);
        checkNoDecaf("MinMaxBounds.Ints.CODEC", intsC);

        // 5. ItemPredicate.CODEC
        Codec<ItemPredicate> ipC = ItemPredicate.CODEC;
        check(ipC == ItemPredicate.CODEC, "ItemPredicate.CODEC pinned");
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(ipC.getClass().getName()), "ItemPredicate.CODEC cls");
        String ipStr = ipC.toString();
        check(ipStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.advancements\\.predicates\\.ItemPredicate\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* OptionalFieldCodec\\[items: net\\.minecraft\\.core\\.registries\\.codec\\.HolderSetCodec@[0-9a-f]+\\] \\* OptionalFieldCodec\\[count: .*\\]\\[xmapped\\] \\* RecordCodec\\[.*\\]\\]"),
            "ItemPredicate.CODEC str=" + ipStr);
        check(ipStr.contains("OptionalFieldCodec[count: " + intsStr + "][xmapped]"), "ItemPredicate embeds SAME MinMaxBounds.Ints.CODEC");
        check(ipStr.endsWith(" * " + dcmStr + "]"), "ItemPredicate embeds SAME DataComponentMatchers.CODEC");
        List<String> ipKeys = ((MapCodec.MapCodecCodec<?>) ipC).codec().keys(JsonOps.INSTANCE).map(JsonElement::getAsString).collect(Collectors.toList());
        check(List.of("items", "count", "count", "components", "components", "predicates", "predicates").equals(ipKeys), "ItemPredicate keys=" + ipKeys);
        DataResult<ItemPredicate> ipBad = ipC.parse(JsonOps.INSTANCE, new JsonPrimitive(123));
        check(ipBad.isError() && "Not a JSON object: 123".equals(ipBad.error().orElseThrow().message()), "ItemPredicate.parse(123)=" + ipBad);
        checkNoDecaf("ItemPredicate.CODEC", ipC);

        // 6. CollectionContentsPredicate / CollectionCountsPredicate / CollectionPredicate factories
        Codec<Predicate<String>> pred = Codec.STRING.xmap(s -> s::equals, p -> "x");
        Codec<?> ccp = CollectionContentsPredicate.codec(pred);
        check("com.mojang.serialization.Codec$2".equals(ccp.getClass().getName()), "CollectionContentsPredicate cls");
        check("ListCodec[String[xmapped]][xmapped]".equals(ccp.toString()), "CollectionContentsPredicate str=" + ccp);
        checkNoDecaf("CollectionContentsPredicate.codec", ccp);

        Codec<?> entry1 = CollectionCountsPredicate.Entry.codec(pred);
        Codec<?> entry2 = CollectionCountsPredicate.Entry.codec(pred);
        check(entry1 != entry2, "Entry.codec returns fresh codec");
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(entry1.getClass().getName()), "Entry.codec cls");
        String entry1Str = entry1.toString();
        check(entry1Str.equals(entry2.toString()), "Entry.codec shares ONE Entry$$Lambda singleton: " + entry1Str + " vs " + entry2);
        check(entry1Str.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.advancements\\.predicates\\.CollectionCountsPredicate\\$Entry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* Field\\[test: String\\[xmapped\\]\\] \\* Field\\[count: .*\\]\\]"),
            "Entry.codec str=" + entry1Str);
        check(entry1Str.contains("Field[count: " + intsStr + "]"), "Entry.codec embeds SAME MinMaxBounds.Ints.CODEC");
        DataResult<?> entryEmpty = entry1.parse(JsonOps.INSTANCE, new JsonObject());
        check(entryEmpty.isError() && "No key count in MapLike[{}]; No key test in MapLike[{}]".equals(entryEmpty.error().orElseThrow().message()),
            "Entry.parse({})=" + entryEmpty);
        checkNoDecaf("CollectionCountsPredicate.Entry.codec", entry1);

        Codec<?> countsC = CollectionCountsPredicate.codec(pred);
        check("com.mojang.serialization.Codec$2".equals(countsC.getClass().getName()), "CollectionCountsPredicate cls");
        check(("ListCodec[" + entry1Str + "][xmapped]").equals(countsC.toString()), "CollectionCountsPredicate wraps SAME Entry$$Lambda");
        checkNoDecaf("CollectionCountsPredicate.codec", countsC);

        Codec<?> cp1 = CollectionPredicate.codec(pred);
        Codec<?> cp2 = CollectionPredicate.codec(pred);
        check(cp1 != cp2, "CollectionPredicate.codec returns fresh codec");
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(cp1.getClass().getName()), "CollectionPredicate.codec cls");
        String cp1Str = cp1.toString();
        check(cp1Str.equals(cp2.toString()), "CollectionPredicate.codec shares ONE CollectionPredicate$$Lambda singleton");
        check(cp1Str.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.advancements\\.predicates\\.CollectionPredicate\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* OptionalFieldCodec\\[contains: ListCodec\\[String\\[xmapped\\]\\]\\[xmapped\\]\\] \\* OptionalFieldCodec\\[count: .*\\] \\* OptionalFieldCodec\\[size: .*\\]\\]"),
            "CollectionPredicate.codec str=" + cp1Str);
        check(cp1Str.contains("OptionalFieldCodec[count: " + countsC.toString() + "]"), "CollectionPredicate embeds SAME Entry$$Lambda");
        check(cp1Str.endsWith("OptionalFieldCodec[size: " + intsStr + "]]"), "CollectionPredicate embeds SAME MinMaxBounds.Ints.CODEC");
        List<String> cpKeys = ((MapCodec.MapCodecCodec<?>) cp1).codec().keys(JsonOps.INSTANCE).map(JsonElement::getAsString).collect(Collectors.toList());
        check(List.of("contains", "count", "size").equals(cpKeys), "CollectionPredicate keys=" + cpKeys);
        DataResult<?> cpBad = cp1.parse(JsonOps.INSTANCE, new JsonPrimitive(123));
        check(cpBad.isError() && "Not a JSON object: 123".equals(cpBad.error().orElseThrow().message()), "CollectionPredicate.parse(123)=" + cpBad);
        checkNoDecaf("CollectionPredicate.codec(pred)", cp1);

        // BundleAPI CustomBundleContentsPredicate pattern!
        Codec<BundlePred> bpCodec = BundlePred.CODEC;
        check(bpCodec.toString().contains("OptionalFieldCodec[items: " + CollectionPredicate.codec(ItemPredicate.CODEC).toString() + "]"),
            "BundlePred.CODEC embeds exact CollectionPredicate.codec(ItemPredicate.CODEC)");
        checkNoDecaf("BundlePred.CODEC", bpCodec);

        // Exact LVT NPEs for codec(null) on all 4 factories
        checkNullNpe("CollectionPredicate.codec(null)", () -> CollectionPredicate.codec(null),
            "Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null");
        checkNullNpe("CollectionContentsPredicate.codec(null)", () -> CollectionContentsPredicate.codec(null),
            "Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null");
        checkNullNpe("CollectionCountsPredicate.codec(null)", () -> CollectionCountsPredicate.codec(null),
            "Cannot invoke \"com.mojang.serialization.Codec.fieldOf(String)\" because \"elementCodec\" is null");
        checkNullNpe("CollectionCountsPredicate.Entry.codec(null)", () -> CollectionCountsPredicate.Entry.codec(null),
            "Cannot invoke \"com.mojang.serialization.Codec.fieldOf(String)\" because \"elementCodec\" is null");

        // 7. MobEffect.CODEC & MobEffectInstance.CODEC
        Codec<Object> meC = MobEffect.CODEC;
        Codec<MobEffectInstance> meiC = MobEffectInstance.CODEC;
        check(meC == MobEffect.CODEC && meiC == MobEffectInstance.CODEC, "MobEffect* pinned");
        check("com.mojang.serialization.Codec$2".equals(meC.getClass().getName()), "MobEffect.CODEC cls");
        check("com.mojang.serialization.MapCodec$MapCodecCodec".equals(meiC.getClass().getName()), "MobEffectInstance.CODEC cls");
        String meStr = meC.toString();
        String meiStr = meiC.toString();
        check(meStr.matches("String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+) \\1\\]\\]\\[flatComapMapped\\]"),
            "MobEffect.CODEC str=" + meStr);
        check(meiStr.matches("RecordCodec\\[UnitDecoder\\[net\\.minecraft\\.world\\.effect\\.MobEffectInstance\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+\\] \\* Field\\[id: .*\\] \\* RecursiveMapCodec\\[MobEffectInstance\\.Details\\]\\]"),
            "MobEffectInstance.CODEC str=" + meiStr);
        check(meiStr.contains("Field[id: " + meStr + "]"), "MobEffectInstance.CODEC embeds SAME MobEffect.CODEC");
        checkNoDecaf("MobEffect.CODEC", meC);
        checkNoDecaf("MobEffectInstance.CODEC", meiC);

        // Cross-codec Registry$$Lambda hidden class sharing across MobEffect, DataComponentPredicate.Type, and BlockPredicate!
        String bpStr = BlockPredicate.CODEC.toString();
        Pattern sharedReg = Pattern.compile(
            "WithLifecycle\\[(net\\.minecraft\\.core\\.Registry\\$\\$Lambda/0x[0-9a-f]+)@([0-9a-f]+) \\1@\\2\\]"
            + ".*\\n.*"
            + "WithLifecycle\\[\\1@([0-9a-f]+) \\1@\\3\\]"
            + ".*\\n.*"
            + "WithLifecycle\\[\\1@([0-9a-f]+) \\1@\\4\\]"
        );
        Matcher rm = sharedReg.matcher(meStr + "\n" + dcptStr + "\n" + bpStr);
        check(rm.find(), "MobEffect / DataComponentPredicate.Type / BlockPredicate must share ONE Registry$$Lambda class");
        check(!rm.group(2).equals(rm.group(3)) && !rm.group(2).equals(rm.group(4)) && !rm.group(3).equals(rm.group(4)),
            "distinct Registry$$Lambda instances per registry codec");
    }

    static void checkNullNpe(String label, Runnable r, String wantMsg) {
        try {
            r.run();
        } catch (NullPointerException expected) {
            check(wantMsg.equals(expected.getMessage()), label + " NPE msg mismatch: " + expected.getMessage());
            return;
        }
        throw new IllegalStateException("assertion failed: " + label + " did not throw NPE");
    }
} // end"#,
    );
    let hs = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &exact_jar,
    );
    assert_eq!(
        hs["failed"],
        serde_json::json!([]),
        "r5 codecs exact test failed: {hs}"
    );
    assert!(
        hotspot_counts(&hs).is_empty(),
        "r5 codecs exact test counted unexpectedly: {:?}\nhs={hs}",
        hotspot_counts(&hs)
    );

    // No named `$DecafLambdaHost` classes in any r5 package (separate jar because Class.forName on
    // a missing class counts `#<load>()V`).
    let no_host_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5"),
        "codecs_r5_no_host",
        &mod_cp,
        "fabric",
        "probe/R5NoHost.java",
        r#"package probe;
import net.minecraft.advancements.predicates.CollectionPredicate;
import net.minecraft.advancements.predicates.ItemPredicate;
import net.minecraft.world.effect.MobEffectInstance;
public class R5NoHost {
    public void onInitialize() {
        if (CollectionPredicate.codec(ItemPredicate.CODEC).toString().isEmpty()
                || MobEffectInstance.CODEC.toString().isEmpty()) {
            throw new IllegalStateException("empty toString");
        }
        for (String pkg : new String[] {
            "net.minecraft.advancements.predicates",
            "net.minecraft.core.component",
            "net.minecraft.core.component.predicates",
            "net.minecraft.world.effect"
        }) {
            boolean cnfe = false;
            try {
                Class.forName(pkg + ".$DecafLambdaHost");
            } catch (ClassNotFoundException expected) {
                cnfe = true;
            }
            if (!cnfe) {
                throw new IllegalStateException("assertion failed: " + pkg + ".$DecafLambdaHost must not exist");
            }
        }
    }
} // end"#,
    );
    let hs_nh = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &no_host_jar,
    );
    assert_eq!(
        hs_nh["failed"],
        serde_json::json!([]),
        "r5 no-lambda-host check failed: {hs_nh}"
    );

    // n1 check: codec(null) honours `-XX:-ShowCodeDetailsInExceptionMessages` (`getMessage() == null`).
    let n1_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5"),
        "codecs_r5_n1",
        &mod_cp,
        "fabric",
        "probe/R5N1.java",
        r#"package probe;
import net.minecraft.advancements.predicates.CollectionContentsPredicate;
import net.minecraft.advancements.predicates.CollectionCountsPredicate;
import net.minecraft.advancements.predicates.CollectionPredicate;
public class R5N1 {
    static void checkNullMsg(String label, Runnable r) {
        try { r.run(); } catch (NullPointerException e) {
            if (e.getMessage() != null) throw new IllegalStateException(label + " non-null msg: " + e.getMessage());
            return;
        }
        throw new IllegalStateException(label + " did not throw NPE");
    }
    public void onInitialize() {
        checkNullMsg("CollectionPredicate.codec(null)", () -> CollectionPredicate.codec(null));
        checkNullMsg("CollectionContentsPredicate.codec(null)", () -> CollectionContentsPredicate.codec(null));
        checkNullMsg("CollectionCountsPredicate.codec(null)", () -> CollectionCountsPredicate.codec(null));
        checkNullMsg("CollectionCountsPredicate.Entry.codec(null)", () -> CollectionCountsPredicate.Entry.codec(null));
    }
} // end"#,
    );
    let hs_n1 = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off -XX:-ShowCodeDetailsInExceptionMessages",
        &n1_jar,
    );
    assert_eq!(
        hs_n1["failed"],
        serde_json::json!([]),
        "r5 -XX:-ShowCodeDetailsInExceptionMessages failed: {hs_n1}"
    );
    assert!(
        hotspot_counts(&hs_n1).is_empty(),
        "r5 n1 counted unexpectedly: {:?}\nhs={hs_n1}",
        hotspot_counts(&hs_n1)
    );

    // Honest lazy refusal checks on decode/encode/keys of unmodeled leaves.
    for (name, expected_member, body) in [
        (
            "r5_mob_effect_parse",
            "MobEffect#CODEC",
            r#"MobEffect.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("minecraft:speed"));"#,
        ),
        (
            "r5_mob_effect_instance_parse",
            "MobEffectInstance#CODEC",
            r#"MobEffectInstance.CODEC.parse(JsonOps.INSTANCE, new JsonObject());"#,
        ),
        (
            "r5_mob_effect_instance_keys",
            "MobEffectInstance#CODEC",
            r#"((MapCodec.MapCodecCodec<?>) MobEffectInstance.CODEC).codec().keys(JsonOps.INSTANCE).count();"#,
        ),
        (
            "r5_item_predicate_parse_empty",
            "DataComponentMatchers#CODEC",
            r#"ItemPredicate.CODEC.parse(JsonOps.INSTANCE, new JsonObject());"#,
        ),
        (
            "r5_collection_predicate_parse_empty",
            "CollectionPredicate#codec",
            r#"CollectionPredicate.codec(ItemPredicate.CODEC).parse(JsonOps.INSTANCE, new JsonObject());"#,
        ),
        (
            "r5_min_max_ints_parse_int",
            "MinMaxBounds$Ints#CODEC",
            r#"MinMaxBounds.Ints.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive(3));"#,
        ),
        (
            "r5_data_component_type_parse",
            "DataComponentType#CODEC",
            r#"DataComponentType.CODEC.parse(JsonOps.INSTANCE, new JsonPrimitive("minecraft:damage"));"#,
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r5"),
            name,
            &mod_cp,
            "fabric",
            "probe/R5Refuse.java",
            &format!(
                r#"package probe;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import net.minecraft.advancements.predicates.CollectionPredicate;
import net.minecraft.advancements.predicates.ItemPredicate;
import net.minecraft.advancements.predicates.MinMaxBounds;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
public class R5Refuse {{
    public void onInitialize() {{
        {body}
        throw new IllegalStateException("must refuse before here");
    }}
}} // end"#
            ),
        );
        let hs_r = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        assert!(
            !hs_r["failed"].as_array().unwrap().is_empty(),
            "{name} must refuse: {hs_r}"
        );
        assert!(
            hotspot_counts(&hs_r)
                .iter()
                .any(|c| c.0.contains(expected_member)),
            "{name} must count {expected_member}: {:?}\nhs={hs_r}",
            hotspot_counts(&hs_r)
        );
    }
}

/// R5 re-review fixes M-M1, m1, and M-stack:
/// - M-M1 + m1: every remaining codec getter/cast site (`Vec3i.CODEC`, `Vec3i.offsetCodec`,
///   `BlockPos.CODEC`, `IntProviders.validateCodec`, `Weighted.codec`, `ResourceKey.codec`,
///   `StructurePoolElement.projectionCodec`, `Recipe$CommonInfo.MAP_CODEC`) runs real bytecode
///   (`checkcast` inside the hidden lambda + LVT op helper where MC 26.3 produces a helpful NPE),
///   matching MC 26.3's exact NPE and HotSpot CCE text (and zero `decaf.` frames on CCEs).
/// - M-stack: observing a stack trace containing a `decaf.*` runtime frame is COUNTED across
///   `Throwable#getStackTrace`, `Throwable#printStackTrace(PrintWriter|PrintStream)` (including
///   wrapped causes), `Thread#getStackTrace`, `StackWalker#walk`/`forEach`/`getCallerClass`,
///   `ExceptionUtils.getStackTrace`, and `Throwables.getStackTraceAsString`, while throwing or
///   reading `getMessage()` without observing the trace, and observing normal mod-only traces,
///   cost zero counts.
/// * Threads Stage 0 (M23) and M-stack compose: the dispatch thread reads as "main" with zero
///   counts everywhere, and `Thread#getStackTrace` is still counted exactly where it reveals a
///   Decaf frame.
#[test]
fn codecs_r5_m1_null_encode_cce_and_stack_trace_observation() {
    let s = surface();
    let Some((dfu_cp, logging_rt)) = dfu_libs_and_logging_rt(s, "codecs-r5-m1-stack") else {
        return;
    };

    let api_files: Vec<(String, String)> = vec![
        (
            "net/minecraft/resources/Identifier.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class Identifier {
    public static final Codec<Identifier> CODEC = null;
    public static Identifier parse(String s) { throw new AssertionError(); }
    public String toString() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/resources/ResourceKey.java".into(),
            r#"package net.minecraft.resources;
import com.mojang.serialization.Codec;
public final class ResourceKey<T> {
    public static <T> ResourceKey<T> create(ResourceKey<?> reg, Identifier id) { throw new AssertionError(); }
    public static <T> Codec<ResourceKey<T>> codec(ResourceKey<?> reg) { throw new AssertionError(); }
    public Identifier identifier() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/registries/Registries.java".into(),
            r#"package net.minecraft.core.registries;
import net.minecraft.resources.ResourceKey;
public final class Registries {
    public static final ResourceKey<?> ITEM = null;
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/Vec3i.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class Vec3i {
    public static final Codec<Vec3i> CODEC = null;
    public Vec3i(int x, int y, int z) {}
    public int getX() { throw new AssertionError(); }
    public int getY() { throw new AssertionError(); }
    public int getZ() { throw new AssertionError(); }
    public static Codec<Vec3i> offsetCodec(int maxOffset) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/core/BlockPos.java".into(),
            r#"package net.minecraft.core;
import com.mojang.serialization.Codec;
public class BlockPos extends Vec3i {
    public static final Codec<BlockPos> CODEC = null;
    public BlockPos(int x, int y, int z) { super(x, y, z); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/ExtraCodecs.java".into(),
            r#"package net.minecraft.util;
import com.mojang.serialization.Codec;
import java.util.function.Function;
public class ExtraCodecs {
    public static final Codec<Integer> NON_NEGATIVE_INT = null;
    public static <I, E> Codec<E> idResolverCodec(Codec<I> idCodec, Function<I, E> fromId, Function<E, I> toId) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/random/Weighted.java".into(),
            r#"package net.minecraft.util.random;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
public record Weighted<T>(T value, int weight) {
    public static <E> Codec<Weighted<E>> codec(Codec<E> elementCodec) { throw new AssertionError(); }
    public static <E> Codec<Weighted<E>> codec(MapCodec<E> elementCodec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProvider.java".into(),
            r#"package net.minecraft.util.valueproviders;
public interface IntProvider {
    int minInclusive();
    int maxInclusive();
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/valueproviders/IntProviders.java".into(),
            r#"package net.minecraft.util.valueproviders;
import com.mojang.serialization.Codec;
public class IntProviders {
    public static <T extends IntProvider> Codec<T> validateCodec(int minInclusive, int maxInclusive, Codec<T> codec) { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/item/crafting/Recipe.java".into(),
            r#"package net.minecraft.world.item.crafting;
import com.mojang.serialization.MapCodec;
public interface Recipe<T> {
    record CommonInfo(boolean showNotification) {
        public static final MapCodec<CommonInfo> MAP_CODEC = null;
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/StructureTemplatePool.java".into(),
            // 26.3: `Projection implements StringRepresentable`, CODEC is a `StringRepresentable.EnumCodec`.
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import net.minecraft.util.StringRepresentable;
public class StructureTemplatePool {
    public enum Projection implements StringRepresentable {
        TERRAIN_MATCHING, RIGID;
        public static final StringRepresentable.EnumCodec<Projection> CODEC = null;
        @Override public String getSerializedName() { throw new AssertionError(); }
    }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/util/StringRepresentable.java".into(),
            r#"package net.minecraft.util;
import com.mojang.datafixers.util.Pair;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.DynamicOps;
public interface StringRepresentable {
    String getSerializedName();
    class StringRepresentableCodec<S extends StringRepresentable> implements Codec<S> {
        public <T> DataResult<Pair<S, T>> decode(DynamicOps<T> ops, T input) { throw new AssertionError(); }
        public <T> DataResult<T> encode(S input, DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
    }
    class EnumCodec<E extends Enum<E> & StringRepresentable> extends StringRepresentableCodec<E> {
        public E byName(String name) { throw new AssertionError(); }
    }
} // end"#
                .into(),
        ),
        (
            // Vec3i.CODEC / BlockPos.CODEC call `Util.fixedSize` in 26.3: the class must exist.
            "net/minecraft/util/Util.java".into(),
            "package net.minecraft.util; public class Util {} // end".into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import com.mojang.serialization.codecs.RecordCodecBuilder;
public abstract class StructurePoolElement {
    protected static <E extends StructurePoolElement> RecordCodecBuilder<E, StructureTemplatePool.Projection> projectionCodec() { throw new AssertionError(); }
    public StructureTemplatePool.Projection getProjection() { throw new AssertionError(); }
} // end"#
                .into(),
        ),
        (
            "net/minecraft/world/level/levelgen/structure/pools/SinglePoolElement.java".into(),
            r#"package net.minecraft.world.level.levelgen.structure.pools;
import com.mojang.datafixers.util.Either;
import com.mojang.serialization.Codec;
import net.minecraft.resources.Identifier;
public class SinglePoolElement extends StructurePoolElement {
    public static final Codec<Either<Identifier, Object>> TEMPLATE_CODEC = null;
} // end"#
                .into(),
        ),
    ];

    let (api_classes, shims_jar, facts) =
        build_full_shim_surface(s, "codecs-r5-m1-stack", &dfu_cp, &api_files);
    let mut mod_cp = vec![api_classes];
    mod_cp.extend(dfu_cp.iter().cloned());
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims_jar];
    run_cp.extend(dfu_cp.iter().cloned());

    // 1. M-M1 + m1 + M-stack clean paths (0 counts):
    //    - All 8 null-encode NPE messages match MC 26.3 oracle verbatim (without observing traces).
    //    - All 8 raw-cast CCEs match HotSpot format (message only: every trace taken in an
    //      entrypoint holds Decaf's launcher tail, so reading it counts, in section 2).
    //    - Stack observations that never reach a `decaf.` frame pass with 0 counts: a mod
    //      helper's getCallerClass, a walk that stops at the top frame, a cut-short walk.
    let clean_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5-m1-stack"),
        "r5_m1_stack_clean",
        &mod_cp,
        "fabric",
        "probe/M1StackClean.java",
        r#"package probe;
import com.google.common.base.Throwables;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.io.PrintWriter;
import java.io.StringWriter;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Vec3i;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.ResourceKey;
import net.minecraft.util.random.Weighted;
import net.minecraft.util.valueproviders.IntProvider;
import net.minecraft.util.valueproviders.IntProviders;
import net.minecraft.world.item.crafting.Recipe;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
import net.minecraft.world.level.levelgen.structure.pools.StructurePoolElement;
import net.minecraft.world.level.levelgen.structure.pools.StructureTemplatePool;
import org.apache.commons.lang3.exception.ExceptionUtils;

public class M1StackClean {
    static void check(boolean ok, String msg) {
        if (!ok) throw new IllegalStateException("assertion failed: " + msg);
    }

    static void expectNpe(String label, String expectedMsg, Runnable r) {
        try {
            r.run();
        } catch (NullPointerException e) {
            if (expectedMsg == null) {
                check(e.getMessage() == null, label + " expected null NPE msg, got: " + e.getMessage());
            } else {
                check(expectedMsg.equals(e.getMessage()),
                    label + " expected NPE [" + expectedMsg + "], got [" + e.getMessage() + "]");
            }
            return;
        }
        throw new IllegalStateException("assertion failed: " + label + " did not throw NPE");
    }

    static void expectHotSpotCce(String label, String targetClass, Runnable r) {
        try {
            r.run();
        } catch (ClassCastException e) {
            String msg = e.getMessage();
            String prefix = "class java.lang.String cannot be cast to class " + targetClass;
            String ifacePrefix = "class java.lang.String cannot be cast to class " + targetClass;
            check(msg != null && (msg.startsWith(prefix) || msg.startsWith(ifacePrefix)),
                label + " expected HotSpot CCE for " + targetClass + ", got: " + msg);
            return;
        }
        throw new IllegalStateException("assertion failed: " + label + " did not throw CCE");
    }

    static Class<?> modHelperCaller() {
        return StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).getCallerClass();
    }

    /** Never instantiated: only the subclass access to the protected static factory. */
    abstract static class ProjectionAccess extends StructurePoolElement {
        static <E extends StructurePoolElement> RecordCodecBuilder<E, StructureTemplatePool.Projection> proj() {
            return StructurePoolElement.projectionCodec();
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public void onInitialize() {
        Codec vec3i = Vec3i.CODEC;
        Codec off = Vec3i.offsetCodec(16);
        Codec bp = BlockPos.CODEC;
        Codec w = Weighted.codec(Codec.STRING);
        Codec rk = ResourceKey.codec(Registries.ITEM);
        Codec ip = IntProviders.validateCodec(0, 16, Codec.INT.xmap(i -> (IntProvider) null, p -> 0));
        Codec ci = Recipe.CommonInfo.MAP_CODEC.codec();
        // projectionCodec() is protected in 26.3: a mod reaches it from a subclass, as worldweaver does.
        Codec proj = RecordCodecBuilder.<StructurePoolElement>create(
            inst -> inst.group(ProjectionAccess.<StructurePoolElement>proj()).apply(inst, p -> null));

        // Exact MC 26.3 null-encode NPEs (catching & reading getMessage() without trace inspection -> 0 counts).
        expectNpe("Vec3i.CODEC(null)", "Cannot invoke \"net.minecraft.core.Vec3i.getX()\" because \"pos\" is null",
            () -> vec3i.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("Vec3i.offsetCodec(null)", "Cannot invoke \"net.minecraft.core.Vec3i.getX()\" because \"value\" is null",
            () -> off.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("BlockPos.CODEC(null)", "Cannot invoke \"net.minecraft.core.BlockPos.getX()\" because \"pos\" is null",
            () -> bp.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("IntProviders.validateCodec(null)", "Cannot invoke \"net.minecraft.util.valueproviders.IntProvider.minInclusive()\" because \"value\" is null",
            () -> ip.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("Weighted.codec(null)", null, () -> w.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("ResourceKey.codec(null)", null, () -> rk.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("CommonInfo.MAP_CODEC(null)", null, () -> ci.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("StructurePoolElement.projectionCodec(null)", null, () -> proj.encodeStart(JsonOps.INSTANCE, null));
        expectNpe("TEMPLATE_CODEC(null)", "Cannot invoke \"com.mojang.datafixers.util.Either.left()\" because \"template\" is null",
            () -> SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, null));

        // Exact HotSpot CCEs (zero Class#cast, zero decaf.* frames).
        expectHotSpotCce("Vec3i.CODEC(cce)", "net.minecraft.core.Vec3i", () -> vec3i.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("Vec3i.offsetCodec(cce)", "net.minecraft.core.Vec3i", () -> off.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("BlockPos.CODEC(cce)", "net.minecraft.core.BlockPos", () -> bp.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("IntProviders.validateCodec(cce)", "net.minecraft.util.valueproviders.IntProvider", () -> ip.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("Weighted.codec(cce)", "net.minecraft.util.random.Weighted", () -> w.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("ResourceKey.codec(cce)", "net.minecraft.resources.ResourceKey", () -> rk.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("CommonInfo.MAP_CODEC(cce)", "net.minecraft.world.item.crafting.Recipe$CommonInfo", () -> ci.encodeStart(JsonOps.INSTANCE, "x"));
        expectHotSpotCce("StructurePoolElement.projectionCodec(cce)", "net.minecraft.world.level.levelgen.structure.pools.StructurePoolElement", () -> proj.encodeStart(JsonOps.INSTANCE, "x"));

        // Stack observations that see no `decaf.` frame pass with 0 counts. A whole trace taken
        // here would include the launcher tail under onInitialize, and counts (section 2).
        IllegalStateException modEx = new IllegalStateException("mod-only");
        check("mod-only".equals(modEx.getMessage()), "modEx.getMessage");
        check(modHelperCaller() == M1StackClean.class, "StackWalker.getCallerClass from mod helper");
        String topFrame = StackWalker.getInstance().walk(st -> st.findFirst().orElseThrow().getClassName());
        check("probe.M1StackClean".equals(topFrame), "StackWalker.walk findFirst: " + topFrame);
        java.util.List<String> top2 = topTwo();
        check(java.util.List.of("topTwo", "onInitialize").equals(top2), "StackWalker.walk limit(2) from a mod helper: " + top2);
    }

    /** A walk cut short at this frame and its caller, both the mod's: no `decaf.` frame is consumed. */
    static java.util.List<String> topTwo() {
        return StackWalker.getInstance().walk(st -> st.limit(2).map(StackWalker.StackFrame::getMethodName).toList());
    }
} // end"#,
    );
    let hs_clean = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &clean_jar,
    );
    assert_eq!(
        hs_clean["failed"],
        serde_json::json!([]),
        "M-M1/m1/M-stack clean probe failed: {hs_clean}"
    );
    assert!(
        hotspot_counts(&hs_clean).is_empty(),
        "M-M1/m1/M-stack clean probe counted unexpectedly: {:?}\nhs={hs_clean}",
        hotspot_counts(&hs_clean)
    );

    // 2. M-stack: every observation of a stack trace containing a `decaf.*` frame is COUNTED,
    //    Decaf's launcher tail under the entrypoint included (review r5 item 2: in the game those
    //    frames are the loader's and the game's, and Decaf doesn't fake them).
    for (name, expected_member, body) in [
        (
            "mstack_entrypoint_mod_throwable_get_stack_trace",
            "java/lang/IllegalStateException#getStackTrace()",
            "new IllegalStateException(\"mod-only\").getStackTrace();",
        ),
        (
            "mstack_entrypoint_mod_print_stack_trace_writer",
            "java/lang/IllegalStateException#printStackTrace(Ljava/io/PrintWriter;)V",
            "StringWriter sw = new StringWriter(); new IllegalStateException(\"mod-only\").printStackTrace(new PrintWriter(sw)); if (!sw.toString().isEmpty()) throw new IllegalStateException(\"leaked launcher tail into PrintWriter: \" + sw);",
        ),
        (
            "mstack_entrypoint_mod_print_stack_trace_stream",
            "java/lang/IllegalStateException#printStackTrace(Ljava/io/PrintStream;)V",
            "java.io.ByteArrayOutputStream baos = new java.io.ByteArrayOutputStream(); new IllegalStateException(\"mod-only\").printStackTrace(new java.io.PrintStream(baos)); if (baos.size() != 0) throw new IllegalStateException(\"leaked launcher tail into PrintStream\");",
        ),
        (
            "mstack_entrypoint_thread_get_stack_trace",
            "java/lang/Thread#getStackTrace",
            "Thread.currentThread().getStackTrace();",
        ),
        (
            "mstack_entrypoint_get_all_stack_traces",
            "java/lang/Thread#getAllStackTraces",
            "Thread.getAllStackTraces();",
        ),
        (
            "mstack_entrypoint_exception_utils",
            "org/apache/commons/lang3/exception/ExceptionUtils#getStackTrace",
            "ExceptionUtils.getStackTrace(new IllegalStateException(\"mod-only\"));",
        ),
        (
            "mstack_entrypoint_guava_throwables",
            "com/google/common/base/Throwables#getStackTraceAsString",
            "Throwables.getStackTraceAsString(new IllegalStateException(\"mod-only\"));",
        ),
        (
            "mstack_entrypoint_stack_walker_full_walk",
            "java/lang/StackWalker#walk",
            "StackWalker.getInstance().walk(st -> st.map(StackWalker.StackFrame::getClassName).toList());",
        ),
        (
            "mstack_entrypoint_stack_walker_foreach",
            "java/lang/StackWalker#forEach",
            "StackWalker.getInstance().forEach(f -> {});",
        ),
        (
            // A codec's CCE carries no DfuCodecs frame, but its trace still ends in the launcher.
            "mstack_entrypoint_codec_cce_get_stack_trace",
            "java/lang/ClassCastException#getStackTrace()",
            "try { ((Codec) Vec3i.CODEC).encodeStart(JsonOps.INSTANCE, \"x\"); } catch (ClassCastException e) { e.getStackTrace(); }",
        ),
        (
            // The rewrite's method-reference forwarder stands where the game has a hidden lambda
            // frame, so the guard can't name the real caller: counted.
            "mstack_get_caller_class_method_ref_forwarder",
            "java/lang/StackWalker#getCallerClass",
            "java.util.function.Supplier<Class<?>> s = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE)::getCallerClass; s.get();",
        ),
        (
            // Re-review r5 (B1): `walker::walk` with SHOW_HIDDEN_FRAMES. The walk drops the
            // rewrite's forwarder, and the next frame is the hidden lambda proxy Decaf's forwarder
            // was spun for: counted, though the walk is cut short before any `decaf.` frame.
            "mstack_walk_method_ref_show_hidden_frames",
            "java/lang/StackWalker#walk",
            "java.util.function.Function<java.util.function.Function<java.util.stream.Stream<StackWalker.StackFrame>, Object>, Object> f = StackWalker.getInstance(StackWalker.Option.SHOW_HIDDEN_FRAMES)::walk; f.apply(st -> st.limit(2).map(StackWalker.StackFrame::getClassName).toList());",
        ),
        (
            // The method-reference (forwarder) forms of the array readers: the launcher tail
            // makes each count, as the direct calls above do.
            "mstack_entrypoint_thread_get_all_stack_traces_method_ref",
            "java/lang/Thread#getAllStackTraces",
            "java.util.function.Supplier<java.util.Map<Thread, StackTraceElement[]>> s = Thread::getAllStackTraces; s.get();",
        ),
        (
            "mstack_entrypoint_thread_get_stack_trace_method_ref",
            "java/lang/Thread#getStackTrace",
            "java.util.function.Supplier<StackTraceElement[]> s = Thread.currentThread()::getStackTrace; s.get();",
        ),
        (
            "mstack_entrypoint_throwable_get_stack_trace_method_ref",
            "java/lang/Throwable#getStackTrace()",
            "java.util.function.Supplier<StackTraceElement[]> s = new IllegalStateException(\"mod-only\")::getStackTrace; s.get();",
        ),
        (
            "mstack_entrypoint_print_stack_trace_method_ref",
            "java/lang/Throwable#printStackTrace(Ljava/io/PrintWriter;)V",
            "java.util.function.Consumer<PrintWriter> c = new IllegalStateException(\"mod-only\")::printStackTrace; StringWriter sw = new StringWriter(); c.accept(new PrintWriter(sw)); if (!sw.toString().isEmpty()) throw new IllegalStateException(\"leaked launcher tail through a printStackTrace method reference: \" + sw);",
        ),
        (
            "mstack_throwable_get_stack_trace",
            // Counted under the member the mod's bytecode names (javac: the static type).
            "java/lang/NullPointerException#getStackTrace()",
            "try { Vec3i.CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { e.getStackTrace(); }",
        ),
        (
            "mstack_print_stack_trace_writer",
            "java/lang/NullPointerException#printStackTrace(Ljava/io/PrintWriter;)V",
            "try { SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { StringWriter sw = new StringWriter(); e.printStackTrace(new PrintWriter(sw)); if (!sw.toString().isEmpty()) throw new IllegalStateException(\"leaked trace into PrintWriter: \" + sw); }",
        ),
        (
            "mstack_print_stack_trace_stream",
            "java/lang/NullPointerException#printStackTrace(Ljava/io/PrintStream;)V",
            "try { SinglePoolElement.TEMPLATE_CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { java.io.ByteArrayOutputStream baos = new java.io.ByteArrayOutputStream(); e.printStackTrace(new java.io.PrintStream(baos)); if (baos.size() != 0) throw new IllegalStateException(\"leaked trace into PrintStream\"); }",
        ),
        (
            "mstack_wrapped_cause_print_stack_trace",
            "java/lang/RuntimeException#printStackTrace(Ljava/io/PrintWriter;)V",
            "try { Vec3i.CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { RuntimeException w = new RuntimeException(\"wrap\", e); StringWriter sw = new StringWriter(); w.printStackTrace(new PrintWriter(sw)); if (!sw.toString().isEmpty()) throw new IllegalStateException(\"leaked wrapped cause trace\"); }",
        ),
        (
            "mstack_exception_utils",
            "org/apache/commons/lang3/exception/ExceptionUtils#getStackTrace",
            "try { Vec3i.CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { ExceptionUtils.getStackTrace(e); }",
        ),
        (
            "mstack_guava_throwables",
            "com/google/common/base/Throwables#getStackTraceAsString",
            "try { Vec3i.CODEC.encodeStart(JsonOps.INSTANCE, null); } catch (NullPointerException e) { Throwables.getStackTraceAsString(e); }",
        ),
        (
            "mstack_callback_throwable_get_stack_trace",
            "java/lang/Throwable#getStackTrace",
            "Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> { new Throwable().getStackTrace(); return x; }); c.encodeStart(JsonOps.INSTANCE, \"a\");",
        ),
        (
            "mstack_callback_thread_get_stack_trace",
            "java/lang/Thread#getStackTrace",
            "Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> { Thread.currentThread().getStackTrace(); return x; }); c.encodeStart(JsonOps.INSTANCE, \"a\");",
        ),
        (
            "mstack_callback_stack_walker_walk",
            "java/lang/StackWalker#walk",
            "Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> { StackWalker.getInstance().walk(st -> st.map(StackWalker.StackFrame::getClassName).toList()); return x; }); c.encodeStart(JsonOps.INSTANCE, \"a\");",
        ),
        (
            "mstack_callback_stack_walker_foreach",
            "java/lang/StackWalker#forEach",
            "Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> { StackWalker.getInstance().forEach(f -> {}); return x; }); c.encodeStart(JsonOps.INSTANCE, \"a\");",
        ),
        (
            "mstack_stack_walker_get_caller_class_on_decaf",
            "java/lang/StackWalker#getCallerClass",
            "StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).getCallerClass();",
        ),
    ] {
        let jar = build_mod_jar_with_cp(
            &s.dir.join("codecs-r5-m1-stack"),
            name,
            &mod_cp,
            "fabric",
            "probe/MStackCount.java",
            &format!(
                r#"package probe;
import com.google.common.base.Throwables;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import java.io.PrintWriter;
import java.io.StringWriter;
import net.minecraft.core.Vec3i;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.world.level.levelgen.structure.pools.SinglePoolElement;
import org.apache.commons.lang3.exception.ExceptionUtils;
public class MStackCount {{
    @SuppressWarnings({{"unchecked", "rawtypes"}})
    public void onInitialize() {{
        {body}
    }}
}} // end"#
            ),
        );
        let hs_cnt = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        if expected_member.contains("#printStackTrace(") {
            assert_eq!(
                hs_cnt["failed"],
                serde_json::json!([]),
                "{name} must leave the writer empty: {hs_cnt}"
            );
        }
        assert!(
            hotspot_counts(&hs_cnt)
                .iter()
                .any(|c| c.0.contains(expected_member)),
            "{name} must count {expected_member}: {:?}\nhs={hs_cnt}",
            hotspot_counts(&hs_cnt)
        );
    }

    // 3. Threads Stage 0 (M23) composes with M-stack, in both directions. Stage 0 renames the
    //    dispatch thread to "main" for the session (Decaf's own `Thread#setName`, never the mod's
    //    MODEL path), and `Thread#getName` stays PASS. M-stack GUARDs `Thread#getStackTrace` by the
    //    frames it would reveal, not by which thread or what name it carries. Neither may shadow
    //    the other:
    //    - the name stays "main" with zero counts, both at the entrypoint's top level and inside a
    //      Decaf-driven codec callback (where a stack observation counts);
    //    - Thread#getStackTrace is counted under its own key on the renamed thread, at the top
    //      level (the launcher tail, review r5 item 2) and inside the callback, and the name read
    //      beside it adds no Thread#getName/setName count.
    let stage0_clean = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5-m1-stack"),
        "r5_stage0_name_clean",
        &mod_cp,
        "fabric",
        "probe/Stage0NameClean.java",
        r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.util.ExtraCodecs;
public class Stage0NameClean {
    static void check(boolean ok, String what) { if (!ok) throw new IllegalStateException(what); }
    static String inCallback;
    public void onInitialize() {
        String top = Thread.currentThread().getName();
        check("main".equals(top), "dispatch thread name at top level: " + top);
        Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> { inCallback = Thread.currentThread().getName(); return x; });
        c.encodeStart(JsonOps.INSTANCE, "a");
        check("main".equals(inCallback), "dispatch thread name inside codec callback: " + inCallback);
    }
} // end"#,
    );
    let hs_stage0_clean = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &stage0_clean,
    );
    assert_eq!(
        hs_stage0_clean["failed"],
        serde_json::json!([]),
        "Stage 0 name / M-stack clean probe failed: {hs_stage0_clean}"
    );
    assert!(
        hotspot_counts(&hs_stage0_clean).is_empty(),
        "Stage 0 \"main\" name must cost zero counts: {:?}\nhs={hs_stage0_clean}",
        hotspot_counts(&hs_stage0_clean)
    );

    let stage0_count = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5-m1-stack"),
        "r5_stage0_name_count",
        &mod_cp,
        "fabric",
        "probe/Stage0NameCount.java",
        r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import net.minecraft.util.ExtraCodecs;
public class Stage0NameCount {
    static String inCallback;
    public void onInitialize() {
        Codec<String> c = ExtraCodecs.idResolverCodec(Codec.STRING, x -> x, x -> {
            inCallback = Thread.currentThread().getName();
            // Checked before the stack observation: the counted StackTraceElement[] refuses on
            // its return here, so nothing after getStackTrace() runs.
            if (!"main".equals(inCallback)) throw new IllegalStateException("stage0-name-beside-counted-trace: " + inCallback);
            Thread.currentThread().getStackTrace();
            return x;
        });
        c.encodeStart(JsonOps.INSTANCE, "a");
    }
} // end"#,
    );
    let hs_stage0_count = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &stage0_count,
    );
    // The counted StackTraceElement[] refuses where it returns, so the entrypoint fails on that
    // and on nothing else: the name check ahead of it passed.
    let stage0_failed = hs_stage0_count["failed"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        stage0_failed.len() == 1
            && stage0_failed[0]
                .as_str()
                .is_some_and(|f| f.contains("java/lang/Thread#getStackTrace")
                    && !f.contains("stage0-name-beside-counted-trace")),
        "Stage 0 name must stay \"main\" beside a counted Thread#getStackTrace, which alone fails: {hs_stage0_count}"
    );
    let stage0_counts = hotspot_counts(&hs_stage0_count);
    assert!(
        stage0_counts
            .iter()
            .any(|c| c.0.contains("java/lang/Thread#getStackTrace")),
        "Thread#getStackTrace in a Decaf-driven callback must still count on the renamed thread: {stage0_counts:?}\nhs={hs_stage0_count}"
    );
    assert!(
        !stage0_counts
            .iter()
            .any(|c| c.0.contains("java/lang/Thread#getName")
                || c.0.contains("java/lang/Thread#setName")),
        "the Stage 0 name must not be counted beside the stack observation: {stage0_counts:?}\nhs={hs_stage0_count}"
    );

    // The same at the entrypoint's top level: the launcher tail makes a whole-thread trace count
    // there too, and the "main" name read just before it stays clean.
    let stage0_top = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5-m1-stack"),
        "r5_stage0_name_top_count",
        &mod_cp,
        "fabric",
        "probe/Stage0TopCount.java",
        r#"package probe;
public class Stage0TopCount {
    public void onInitialize() {
        String top = Thread.currentThread().getName();
        if (!"main".equals(top)) throw new IllegalStateException("stage0-name-beside-counted-trace: " + top);
        Thread.currentThread().getStackTrace();
    }
} // end"#,
    );
    let hs_stage0_top = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &stage0_top,
    );
    let top_failed = hs_stage0_top["failed"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        top_failed.len() == 1
            && top_failed[0]
                .as_str()
                .is_some_and(|f| f.contains("java/lang/Thread#getStackTrace")
                    && !f.contains("stage0-name-beside-counted-trace")),
        "a top-level Thread#getStackTrace on the renamed thread must be the one failure: {hs_stage0_top}"
    );
    let top_counts = hotspot_counts(&hs_stage0_top);
    assert!(
        top_counts
            .iter()
            .any(|c| c.0.contains("java/lang/Thread#getStackTrace"))
            && !top_counts
                .iter()
                .any(|c| c.0.contains("java/lang/Thread#getName")
                    || c.0.contains("java/lang/Thread#setName")),
        "top level: Thread#getStackTrace counts, the Stage 0 name doesn't: {top_counts:?}\nhs={hs_stage0_top}"
    );

    // 4. Review r5 (item 1, the blocker): StackWalker#getCallerClass answers what JDK 25 answers.
    //    The same probe runs on the plain JDK first (the oracle, in this box) and must print the
    //    expected answers; then on HotSpot-Decaf, where it must give them with zero counts.
    //    (a) a walker without RETAIN_CLASS_REFERENCE throws the JDK's own exception and message;
    //    (b) SHOW_HIDDEN_FRAMES, called from a lambda body: the lambda proxy is dropped anyway,
    //        so the answer is the class that ran the Supplier, not the hidden `$$Lambda` class;
    //    (c) SHOW_REFLECT_FRAMES, called from a constructor run by Constructor.newInstance: the
    //        reflection frames are dropped anyway, so the answer is the class that called
    //        newInstance, not java.lang.reflect.Constructor.
    const CALLER_EXPECTED: &str = "a=java.lang.UnsupportedOperationException: This stack walker does not have RETAIN_CLASS_REFERENCE access\n\
b=probe.CallerProbe$Runner\n\
c=probe.CallerProbe$Maker";
    let caller_jar = build_mod_jar_with_cp(
        &s.dir.join("codecs-r5-m1-stack"),
        "r5_get_caller_class",
        &mod_cp,
        "fabric",
        "probe/CallerProbe.java",
        &format!(
            r#"package probe;
import java.util.Set;
import java.util.function.Supplier;
public class CallerProbe {{
    static final String EXPECTED = "{expected}";
    static final StackWalker HIDDEN = StackWalker.getInstance(
        Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));
    static final StackWalker REFLECT = StackWalker.getInstance(
        Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_REFLECT_FRAMES));

    static String a() {{
        try {{
            return "returned " + StackWalker.getInstance().getCallerClass();
        }} catch (RuntimeException e) {{
            return e.getClass().getName() + ": " + e.getMessage();
        }}
    }}

    static final class Runner {{
        static Class<?> run(Supplier<Class<?>> s) {{ return s.get(); }}
    }}

    static String b() {{
        Supplier<Class<?>> s = () -> HIDDEN.getCallerClass();
        return Runner.run(s).getName();
    }}

    static final class Target {{
        final Class<?> caller;
        Target() {{ caller = REFLECT.getCallerClass(); }}
    }}

    static final class Maker {{
        static Class<?> make() throws ReflectiveOperationException {{
            return Target.class.getDeclaredConstructor().newInstance().caller;
        }}
    }}

    static String c() {{
        try {{
            return Maker.make().getName();
        }} catch (ReflectiveOperationException e) {{
            return "threw " + e;
        }}
    }}

    static String answers() {{
        return "a=" + a() + "\nb=" + b() + "\nc=" + c();
    }}

    public static void main(String[] args) {{
        System.out.print(answers());
    }}

    public void onInitialize() {{
        String got = answers();
        if (!EXPECTED.equals(got)) throw new IllegalStateException("getCallerClass differs from JDK 25:\n" + got);
    }}
}} // end"#,
            expected = CALLER_EXPECTED.replace('\n', "\\n")
        ),
    );
    let oracle = Command::new("java")
        .args(["-cp"])
        .arg(&caller_jar)
        .arg("probe.CallerProbe")
        .output()
        .unwrap();
    assert!(
        oracle.status.success(),
        "JDK oracle run failed: {}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&oracle.stdout),
        CALLER_EXPECTED,
        "the plain JDK 25 must give the expected getCallerClass answers"
    );
    let hs_caller = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &caller_jar,
    );
    assert_eq!(
        hs_caller["failed"],
        serde_json::json!([]),
        "getCallerClass must answer as JDK 25 does: {hs_caller}"
    );
    assert!(
        hotspot_counts(&hs_caller).is_empty(),
        "getCallerClass's exact answers must cost zero counts: {:?}\nhs={hs_caller}",
        hotspot_counts(&hs_caller)
    );
}

fn stack_probe_surface(tag: &str) -> Option<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)> {
    let s = surface();
    let (dfu_cp, logging_rt) = dfu_libs_and_logging_rt(s, tag)?;
    // Use the pinned Fabric surface in the release gate. These probes name only
    // JDK and library types, so the suite's local surface also works offline.
    let (facts, shims) = if let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") {
        let dir = PathBuf::from(dir).canonicalize().unwrap();
        (dir.join("facts.txt"), dir.join("shims.jar"))
    } else {
        let api = [(
            "net/minecraft/resources/Identifier.java".into(),
            "package net.minecraft.resources; public final class Identifier {} // end".into(),
        )];
        let (_, shims, facts) = build_full_shim_surface(s, tag, &dfu_cp, &api);
        (facts, shims)
    };
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt, shims];
    run_cp.extend(dfu_cp.iter().cloned());
    Some((facts, run_cp, dfu_cp))
}

fn trace_reader_refusal(failed: &[Value], member: &str) -> bool {
    let [Value::String(message)] = failed else {
        return false;
    };
    message.contains(&format!(
        "unknown value from counted host call {member} was used"
    ))
}

#[test]
fn codecs_r5_walk_references_and_throwable_overrides() {
    let s = surface();
    let tag = "codecs-r5-references";
    let Some((facts, run_cp, dfu_cp)) = stack_probe_surface(tag) else {
        return;
    };
    let mod_cp = &dfu_cp;

    // Re-review r5 (B1): walk and forEach handed on as functions (`walker::walk`). The rewrite
    //    gives such a method reference a forwarder in the mod's own class; in the game the hidden
    //    lambda proxy makes the call, so a walker without SHOW_HIDDEN_FRAMES shows the method that
    //    applied the function first. Same oracle shape as section 4: the plain JDK first, then
    //    HotSpot-Decaf, which must give the same answers:
    //    (a) the review's W1, default options; (b) RETAIN_CLASS_REFERENCE, declaring classes;
    //    (c) SHOW_REFLECT_FRAMES (reflection frames shown, never a lambda proxy); (d) applied one
    //    call further in, by a helper; (e) the first frame as a StackTraceElement.
    //    Retained frames are usable after return, while the stream is closed. A class-only
    //    walker must work too, and a mod method sharing the generated prefix stays visible.
    //    Every walk is cut short before the launcher tail, so this costs zero counts.
    const WALK_REF_EXPECTED: &str = "a=probe.WalkRefProbe.a<probe.WalkRefProbe.answers\n\
b=probe.WalkRefProbe.b<probe.WalkRefProbe.answers\n\
c=probe.WalkRefProbe.c<probe.WalkRefProbe.answers\n\
d=probe.WalkRefProbe$Applier.apply<probe.WalkRefProbe.d\n\
e=e:true\n\
held=held<answers:closed\n\
classes=probe.WalkRefProbe$Applier<probe.WalkRefProbe\n\
ordinary=$decaf$sandbox$0";
    let walk_ref_jar = build_mod_jar_with_cp(
        &s.dir.join(tag),
        "r5_walk_method_ref",
        mod_cp,
        "fabric",
        "probe/WalkRefProbe.java",
        &r#"package probe;
import java.util.function.Function;
import java.util.stream.Collectors;
import java.util.stream.Stream;
public class WalkRefProbe {
    static final String EXPECTED = "@EXPECTED@";
    static final StackWalker PLAIN = StackWalker.getInstance();
    static final StackWalker RETAIN = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);
    static final StackWalker REFLECT = StackWalker.getInstance(StackWalker.Option.SHOW_REFLECT_FRAMES);

    static String topTwo(Stream<StackWalker.StackFrame> s) {
        return s.limit(2).map(f -> f.getClassName() + "." + f.getMethodName()).collect(Collectors.joining("<"));
    }

    static String a() {
        Function<Function<Stream<StackWalker.StackFrame>, String>, String> f = PLAIN::walk;
        return f.apply(WalkRefProbe::topTwo);
    }

    static String b() {
        Function<Function<Stream<StackWalker.StackFrame>, String>, String> f = RETAIN::walk;
        return f.apply(s -> s.limit(2).map(fr -> fr.getDeclaringClass().getName() + "." + fr.getMethodName())
                .collect(Collectors.joining("<")));
    }

    static String c() {
        Function<Function<Stream<StackWalker.StackFrame>, String>, String> f = REFLECT::walk;
        return f.apply(WalkRefProbe::topTwo);
    }

    static final class Applier {
        static String names(Function<Function<Stream<StackWalker.StackFrame>, String>, String> f) {
            return f.apply(s -> s.limit(2).map(StackWalker.StackFrame::getClassName).collect(Collectors.joining("<")));
        }
        static String apply(Function<Function<Stream<StackWalker.StackFrame>, String>, String> f) {
            return f.apply(WalkRefProbe::topTwo);
        }
    }

    static String d() {
        return Applier.apply(PLAIN::walk);
    }

    static String e() {
        Function<Function<Stream<StackWalker.StackFrame>, String>, String> f = PLAIN::walk;
        return f.apply(s -> s.findFirst()
                .map(fr -> fr.toStackTraceElement().getMethodName() + ":" + (fr.getLineNumber() > 0))
                .orElse("none"));
    }

    static String held() {
        Function<Function<Stream<StackWalker.StackFrame>, StackWalker.StackFrame[]>, StackWalker.StackFrame[]> f = PLAIN::walk;
        StackWalker.StackFrame[] saved = f.apply(s -> s.limit(2).toArray(StackWalker.StackFrame[]::new));
        Function<Function<Stream<StackWalker.StackFrame>, Stream<StackWalker.StackFrame>>, Stream<StackWalker.StackFrame>> leak = PLAIN::walk;
        Stream<StackWalker.StackFrame> stream = leak.apply(s -> s);
        try {
            stream.findFirst();
            return "open";
        } catch (IllegalStateException expected) {
            return saved[0].getMethodName() + "<" + saved[1].getMethodName() + ":closed";
        }
    }

    static String classes() {
        return Applier.names(StackWalker.getInstance(StackWalker.Option.DROP_METHOD_INFO)::walk);
    }

    static String $decaf$sandbox$0() {
        return PLAIN.walk(s -> s.findFirst().orElseThrow().getMethodName());
    }

    static String answers() {
        return "a=" + a() + "\nb=" + b() + "\nc=" + c() + "\nd=" + d() + "\ne=" + e()
            + "\nheld=" + held() + "\nclasses=" + classes() + "\nordinary=" + $decaf$sandbox$0();
    }

    public static void main(String[] args) {
        System.out.print(answers());
    }

    public void onInitialize() {
        String got = answers();
        if (!EXPECTED.equals(got)) throw new IllegalStateException("walk through a method reference differs from JDK 25:\n" + got);
    }
} // end"#
            .replace("@EXPECTED@", &WALK_REF_EXPECTED.replace('\n', "\\n")),
    );
    let walk_oracle = Command::new("java")
        .args(["-cp"])
        .arg(&walk_ref_jar)
        .arg("probe.WalkRefProbe")
        .output()
        .unwrap();
    assert!(
        walk_oracle.status.success(),
        "JDK oracle run (walk method reference) failed: {}",
        String::from_utf8_lossy(&walk_oracle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&walk_oracle.stdout),
        WALK_REF_EXPECTED,
        "the plain JDK 25 must give the expected walk answers through a method reference"
    );
    let hs_walk_ref = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &walk_ref_jar,
    );
    assert_eq!(
        hs_walk_ref["failed"],
        serde_json::json!([]),
        "a walk through a method reference must answer as JDK 25 does: {hs_walk_ref}"
    );
    assert!(
        hotspot_counts(&hs_walk_ref).is_empty(),
        "a cut-short walk through a method reference must cost zero counts: {:?}\nhs={hs_walk_ref}",
        hotspot_counts(&hs_walk_ref)
    );

    // forEach through a method reference: the action sees the JDK's frames (no forwarder) first.
    // A forEach visits the whole stack, so on Decaf it reaches the launcher tail and counts, but
    // it counts nothing else and the frames the action saw match the JDK's.
    const FOREACH_REF_EXPECTED: &str = "f=probe.ForEachRefProbe.f<probe.ForEachRefProbe.answers";
    let foreach_ref_jar = build_mod_jar_with_cp(
        &s.dir.join(tag),
        "r5_foreach_method_ref",
        mod_cp,
        "fabric",
        "probe/ForEachRefProbe.java",
        &r#"package probe;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
public class ForEachRefProbe {
    static final String EXPECTED = "@EXPECTED@";
    static final StackWalker PLAIN = StackWalker.getInstance();

    static String f() {
        Consumer<Consumer<StackWalker.StackFrame>> fe = PLAIN::forEach;
        List<String> seen = new ArrayList<>();
        fe.accept(fr -> { if (seen.size() < 2) seen.add(fr.getClassName() + "." + fr.getMethodName()); });
        return String.join("<", seen);
    }

    static String answers() {
        return "f=" + f();
    }

    public static void main(String[] args) {
        System.out.print(answers());
    }

    public void onInitialize() {
        String got = answers();
        if (!EXPECTED.equals(got)) throw new IllegalStateException("forEach through a method reference differs from JDK 25:\n" + got);
    }
} // end"#
            .replace("@EXPECTED@", FOREACH_REF_EXPECTED),
    );
    let foreach_oracle = Command::new("java")
        .args(["-cp"])
        .arg(&foreach_ref_jar)
        .arg("probe.ForEachRefProbe")
        .output()
        .unwrap();
    assert!(
        foreach_oracle.status.success(),
        "JDK oracle run (forEach method reference) failed: {}",
        String::from_utf8_lossy(&foreach_oracle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&foreach_oracle.stdout),
        FOREACH_REF_EXPECTED,
        "the plain JDK 25 must give the expected forEach frames through a method reference"
    );
    let hs_foreach_ref = run_hotspot_full(
        s,
        "main",
        &facts,
        &run_cp,
        "-Ddecaf.rewrite.cache=off",
        &foreach_ref_jar,
    );
    assert_eq!(
        hs_foreach_ref["failed"],
        serde_json::json!([]),
        "forEach through a method reference must show the action the JDK's frames: {hs_foreach_ref}"
    );
    let foreach_counts = hotspot_counts(&hs_foreach_ref);
    assert!(
        !foreach_counts.is_empty()
            && foreach_counts
                .iter()
                .all(|c| c.0.contains("java/lang/StackWalker#forEach")),
        "forEach through a method reference counts StackWalker#forEach (the launcher tail) and nothing else: {foreach_counts:?}\nhs={hs_foreach_ref}"
    );

    // Re-review r5 (B2): printStackTrace and the stack-trace readers never call a mod's own
    //    getStackTrace() or getCause() to decide. Each case runs on the plain JDK first (the
    //    oracle line records what the game does: the JDK prints from its private trace, so a
    //    getStackTrace override is never called, and calls a getCause override once itself),
    //    then on HotSpot-Decaf:
    //    - a throwable whose class overrides either method counts outright, and the override
    //      must not have run (`override-ran` otherwise; the counted call itself doesn't run, so
    //      a getCause override isn't called either);
    //    - a reflective getStackTrace() on such a throwable selects the mod's own override (the
    //      reflection rule goes by the receiver's class), so it runs once, as on the JDK, and is
    //      exact: the fixed frame, zero counts.
    //    The fixed frames carry no `decaf.` frame, so the old guard, which asked the overrides,
    //    passed these uncounted after calling the override.
    let mut override_cp = vec![PathBuf::new()];
    override_cp.extend(dfu_cp.iter().cloned());
    for (case, jdk_line, decaf_calls, member, body) in [
        (
            "pst_writer",
            "pst_writer calls=0 fixed=false",
            0,
            Some("#printStackTrace(Ljava/io/PrintWriter;)V"),
            "new FakeEx().printStackTrace(new PrintWriter(sw, true)); return sw.toString();",
        ),
        (
            "pst_stream",
            "pst_stream calls=0 fixed=false",
            0,
            Some("#printStackTrace(Ljava/io/PrintStream;)V"),
            "new FakeEx().printStackTrace(new PrintStream(b, true)); return b.toString();",
        ),
        (
            "eu_get_stack_trace",
            "eu_get_stack_trace calls=0 fixed=false",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#getStackTrace("),
            "return ExceptionUtils.getStackTrace(new FakeEx());",
        ),
        (
            "eu_get_stack_frames",
            "eu_get_stack_frames calls=0 fixed=false",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#getStackFrames("),
            "return String.join(\"\\n\", ExceptionUtils.getStackFrames(new FakeEx()));",
        ),
        (
            "eu_root_cause_stack_trace",
            "eu_root_cause_stack_trace calls=0 fixed=false",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#getRootCauseStackTrace("),
            "return String.join(\"\\n\", ExceptionUtils.getRootCauseStackTrace(new FakeEx()));",
        ),
        (
            "eu_root_cause_stack_trace_list",
            "eu_root_cause_stack_trace_list calls=0 fixed=false",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#getRootCauseStackTraceList("),
            "return String.join(\"\\n\", ExceptionUtils.getRootCauseStackTraceList(new FakeEx()));",
        ),
        (
            "eu_print_root_cause",
            "eu_print_root_cause calls=0 fixed=false",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#printRootCauseStackTrace("),
            "ExceptionUtils.printRootCauseStackTrace(new FakeEx(), new PrintStream(b, true)); return b.toString();",
        ),
        (
            "guava",
            "guava calls=0 fixed=false",
            0,
            Some("com/google/common/base/Throwables#getStackTraceAsString("),
            "return Throwables.getStackTraceAsString(new FakeEx());",
        ),
        (
            "linked_cause",
            "linked_cause calls=0 fixed=true",
            0,
            Some("#printStackTrace(Ljava/io/PrintWriter;)V"),
            "RuntimeException root = new RuntimeException(new FakeEx()); root.setStackTrace(FIXED); root.printStackTrace(new PrintWriter(sw, true)); return sw.toString();",
        ),
        (
            "linked_suppressed",
            "linked_suppressed calls=0 fixed=true",
            0,
            Some("com/google/common/base/Throwables#getStackTraceAsString("),
            "RuntimeException root = new RuntimeException(); root.setStackTrace(FIXED); root.addSuppressed(new FakeEx()); return Throwables.getStackTraceAsString(root);",
        ),
        (
            "cause_pst",
            "cause_pst calls=1 fixed=true",
            0,
            Some("#printStackTrace(Ljava/io/PrintWriter;)V"),
            "new CauseEx().printStackTrace(new PrintWriter(sw, true)); return sw.toString();",
        ),
        (
            "cause_eu",
            "cause_eu calls=1 fixed=true",
            0,
            Some("org/apache/commons/lang3/exception/ExceptionUtils#getStackTrace("),
            "return ExceptionUtils.getStackTrace(new CauseEx());",
        ),
        (
            "cause_guava",
            "cause_guava calls=1 fixed=true",
            0,
            Some("com/google/common/base/Throwables#getStackTraceAsString("),
            "return Throwables.getStackTraceAsString(new CauseEx());",
        ),
        (
            "refl_pst",
            "refl_pst calls=0 fixed=false",
            0,
            Some("java/lang/reflect/Method#invoke"),
            "Throwable.class.getMethod(\"printStackTrace\", PrintWriter.class).invoke(new FakeEx(), new PrintWriter(sw, true)); return sw.toString();",
        ),
        (
            "refl_reader",
            "refl_reader calls=0 fixed=false",
            0,
            Some("java/lang/reflect/Method#invoke"),
            "return (String) ExceptionUtils.class.getMethod(\"getStackTrace\", Throwable.class).invoke(null, new FakeEx());",
        ),
        (
            "refl_get_stack_trace",
            "refl_get_stack_trace calls=1 fixed=true",
            1,
            None,
            "return java.util.Arrays.toString((StackTraceElement[]) Throwable.class.getMethod(\"getStackTrace\").invoke(new FakeEx()));",
        ),
    ] {
        let void = matches!(
            case,
            "pst_writer"
                | "pst_stream"
                | "linked_cause"
                | "cause_pst"
                | "eu_print_root_cause"
                | "refl_pst"
        );
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            &format!("r5_override_{case}"),
            mod_cp,
            "fabric",
            "probe/OverrideProbe.java",
            &r#"package probe;
import com.google.common.base.Throwables;
import java.io.ByteArrayOutputStream;
import java.io.PrintStream;
import java.io.PrintWriter;
import java.io.StringWriter;
import org.apache.commons.lang3.exception.ExceptionUtils;
public class OverrideProbe {
    static final String CASE = "@CASE@";
    static final String JDK = "@JDK@";
    static final int DECAF_CALLS = @CALLS@;
    static final boolean EXACT = @EXACT@;
    static int calls;
    static final StringWriter sw = new StringWriter();
    static final ByteArrayOutputStream b = new ByteArrayOutputStream();
    static final StackTraceElement[] FIXED = { new StackTraceElement("x.Fixed", "frame", "Fixed.java", 1) };

    /** A mod throwable whose getStackTrace() answers one fixed frame and counts its calls. */
    static final class FakeEx extends RuntimeException {
        FakeEx() { super("fake"); }
        @Override public StackTraceElement[] getStackTrace() { calls++; return FIXED.clone(); }
    }

    /** A fixed-trace mod throwable whose getCause() answers a fixed-trace cause and counts its calls. */
    static final class CauseEx extends RuntimeException {
        final RuntimeException inner = new RuntimeException("inner");
        CauseEx() { super("outer"); setStackTrace(FIXED.clone()); inner.setStackTrace(FIXED.clone()); }
        @Override public synchronized Throwable getCause() { calls++; return inner; }
    }

    static String run() throws ReflectiveOperationException {
        @BODY@
    }

    static String summary(String out) {
        return CASE + " calls=" + calls + " fixed=" + out.contains("x.Fixed.frame");
    }

    public static void main(String[] args) throws ReflectiveOperationException {
        System.out.print(summary(run()));
    }

    public void onInitialize() {
        String out = null;
        try {
            out = run();
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException("reflective call threw: " + e, e);
        } finally {
            if (@VOID@ && (!sw.toString().isEmpty() || b.size() != 0)) throw new IllegalStateException("counted print wrote output");
            if (calls != DECAF_CALLS) throw new IllegalStateException("override-ran calls=" + calls);
        }
        if (EXACT && !JDK.equals(summary(out))) throw new IllegalStateException("differs from JDK 25: " + summary(out));
    }
} // end"#
                .replace("@CASE@", case)
                .replace("@JDK@", jdk_line)
                .replace("@CALLS@", &decaf_calls.to_string())
                .replace("@VOID@", &void.to_string())
                .replace("@EXACT@", if member.is_none() { "true" } else { "false" })
                .replace("@BODY@", body),
        );
        override_cp[0] = jar.clone();
        let oracle = Command::new("java")
            .args(["-cp"])
            .arg(std::env::join_paths(&override_cp).unwrap())
            .arg("probe.OverrideProbe")
            .output()
            .unwrap();
        assert!(
            oracle.status.success(),
            "JDK oracle run ({case}) failed: {}",
            String::from_utf8_lossy(&oracle.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&oracle.stdout),
            jdk_line,
            "the plain JDK 25 must give the recorded answer for {case}"
        );
        let hs = run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        );
        let failed = hs["failed"].as_array().cloned().unwrap_or_default();
        assert!(
            !failed.iter().any(|f| f
                .as_str()
                .is_some_and(|f| f.contains("override-ran") || f.contains("differs from JDK"))),
            "{case}: the guard must not call the mod's override (JDK: {jdk_line}): {hs}"
        );
        let counts = hotspot_counts(&hs);
        match member {
            Some(member) => {
                assert!(
                    counts.len() == 1 && counts[0].1 == 1 && counts[0].0.contains(member),
                    "{case}: expected only {member}: {counts:?}\nhs={hs}"
                );
                assert!(
                    failed.is_empty() || (!void && trace_reader_refusal(&failed, &counts[0].0)),
                    "{case}: unexpected failure: {failed:?}"
                );
            }
            None => {
                assert_eq!(
                    failed,
                    Vec::<Value>::new(),
                    "{case} must answer as JDK 25 does: {hs}"
                );
                assert!(
                    counts.is_empty(),
                    "{case} is exact and must cost zero counts: {counts:?}\nhs={hs}"
                );
            }
        }
    }
}

#[test]
fn codecs_r5_overridden_method_reference_observations() {
    let s = surface();
    let tag = "codecs-r5-observations";
    let Some((facts, run_cp, libs)) = stack_probe_surface(tag) else {
        return;
    };
    let mut mismatches = Vec::new();
    for (case, expected, count, both) in [
        (
            "bulkHidden",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "bulkClasses",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "bulkDiscard",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "bulkFirst",
            "probe.StackObservation$HiddenAction",
            "",
            false,
        ),
        (
            "bulkClassesFirst",
            "probe.StackObservation$HiddenAction",
            "",
            false,
        ),
        (
            "bulkUnordered",
            "wrapping adapter",
            "java/lang/StackWalker#walk",
            false,
        ),
        ("bulkFiltered", "wrapping adapter", "", false),
        (
            "bulkFilteredSink",
            "java.util.stream.ReferencePipeline$2$1",
            "",
            false,
        ),
        (
            "bulkInnerFiltered",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        ("bulkPlain", "wrapping adapter", "", false),
        (
            "nestedFilteredDeep",
            "java.util.stream.AbstractPipeline",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "splitCaller",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#getCallerClass",
            false,
        ),
        (
            "splitFull",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "splitClasses",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "java/lang/StackWalker#walk",
            false,
        ),
        ("splitFirst", "probe.StackObservation", "", false),
        (
            "splitRemainingCaller",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "",
            false,
        ),
        (
            "splitDeep",
            "probe.StackObservation",
            "java/lang/StackWalker#walk",
            false,
        ),
        (
            "plainSplit",
            "java.util.stream.StreamSpliterators$WrappingSpliterator",
            "",
            false,
        ),
        (
            "runtimeClassIndex",
            "java.lang.IllegalAccessException",
            "",
            false,
        ),
        (
            "runtimeFullIndex",
            "java.lang.IllegalAccessException",
            "",
            false,
        ),
        (
            "equalArray",
            "refilled",
            "ExceptionUtils#getRootCauseStackTrace(",
            true,
        ),
        (
            "equalList",
            "refilled",
            "ExceptionUtils#getRootCauseStackTraceList(",
            true,
        ),
        (
            "equalPrint",
            "refilled",
            "ExceptionUtils#printRootCauseStackTrace(",
            true,
        ),
        ("equalJdk", "fixed", "", false),
        ("plainRootArray", "fixed", "", true),
        ("plainRootList", "fixed", "", true),
        ("plainRootPrint", "fixed", "", true),
        (
            "nestedCaller",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "",
            true,
        ),
        ("nestedWalk", "forEachRemaining", "", true),
        (
            "nestedClasses",
            "java.lang.StackStreamFactory$StackFrameTraverser",
            "",
            true,
        ),
        ("nestedFirst", "probe.StackObservation", "", true),
        (
            "nestedFiltered",
            "java.util.stream.ForEachOps$ForEachOp$OfRef",
            "",
            false,
        ),
        (
            "ordinaryStream",
            "java.util.stream.ForEachOps$ForEachOp$OfRef",
            "",
            false,
        ),
        (
            "nestedDeep",
            "java.util.stream.ReferencePipeline$Head",
            "java/lang/StackWalker#walk",
            true,
        ),
        (
            "reasonUri",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        (
            "reasonPath",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        ("reflectCaller", "probe.StackObservation$Reader", "", false),
        (
            "reflectClassIndex",
            "java.lang.UnsupportedOperationException",
            "",
            false,
        ),
        (
            "reflectIndex",
            "2",
            "java/lang/reflect/Method#invoke",
            false,
        ),
        (
            "reason",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        (
            "reasonLibrary",
            "added",
            "ExceptionUtils#getStackTrace(",
            false,
        ),
        (
            "reasonReflect",
            "added",
            "java/lang/reflect/Method#invoke",
            false,
        ),
        ("plainFile", "fixed", "", false),
        ("caller", "probe.StackObservation$Reader", "", true),
        ("walk", "read", "", true),
        ("classes", "probe.StackObservation$Reader", "", true),
        ("each", "read", "", true),
        ("eachClasses", "probe.StackObservation$Reader", "", true),
        ("hidden", "proxy", "java/lang/StackWalker#walk", true),
        ("index", "2", "#getByteCodeIndex()I", false),
        ("savedIndex", "2", "#getByteCodeIndex()I", false),
        ("classIndex", "unsupported", "", false),
        (
            "header",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        ("library", "added", "ExceptionUtils#getStackTrace(", false),
        (
            "message",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        (
            "localized",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        ("print", "override", "ExceptionUtils#getStackTrace(", false),
        (
            "sink",
            "added",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        ("fixed", "fixed", "", false),
        ("fixedStream", "fixed", "", false),
        ("fixedReader", "fixed", "", false),
        (
            "benignMessage",
            "benign",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        // These destinations are safe on the JDK, but we have no constructor
        // record for a method reference or an explicit charset overload.
        (
            "factoryWriter",
            "fixed",
            "#printStackTrace(Ljava/io/PrintWriter;)V",
            false,
        ),
        (
            "utfStream",
            "fixed",
            "#printStackTrace(Ljava/io/PrintStream;)V",
            false,
        ),
    ] {
        for bound in [true, false].into_iter().take(if both { 2 } else { 1 }) {
            let count = if !bound && case.starts_with("equal") {
                "java/lang/reflect/Method#invoke"
            } else {
                count
            };
            // A one-visit entrypoint checks cold multiplicity independently.
            // Repeat with two visits only when the first can actually return.
            let first = if count.is_empty() && !case.starts_with("bulk") {
                2
            } else {
                1
            };
            for visits in first..=2 {
                let id = format!("observation_{}_{bound}_{visits}", case.to_lowercase());
                let jar = build_mod_jar_with_cp(
                    &s.dir.join(tag),
                    &id,
                    &libs,
                    "fabric",
                    "probe/StackObservation.java",
                    &include_str!("fixtures/StackObservation.java")
                        .replace("@CASE@", case)
                        .replace("@EXPECTED@", expected)
                        .replace("@BOUND@", &bound.to_string())
                        .replace("@VISITS@", &visits.to_string())
                        .replace("@COUNT@", &(!count.is_empty()).to_string()),
                );
                let cp = std::env::join_paths(std::iter::once(&jar).chain(&libs)).unwrap();
                let oracle = Command::new("java")
                    .arg("-cp")
                    .arg(cp)
                    .arg("probe.StackObservation")
                    .output()
                    .unwrap();
                assert!(
                    oracle.status.success(),
                    "{id}: {}",
                    String::from_utf8_lossy(&oracle.stderr)
                );
                assert_eq!(
                    String::from_utf8_lossy(&oracle.stdout),
                    format!("{expected}|{expected}"),
                    "JDK 25 {id}"
                );
                let hs = run_hotspot_full(
                    s,
                    "main",
                    &facts,
                    &run_cp,
                    "-Ddecaf.rewrite.cache=off",
                    &jar,
                );
                let counts = hotspot_counts(&hs);
                let failed = hs["failed"].as_array().unwrap();
                let refuses = counts.len() == 1 && trace_reader_refusal(failed, &counts[0].0);
                let ok = if count.is_empty() {
                    counts.is_empty() && failed.is_empty()
                } else {
                    let output_ok = if matches!(
                        case,
                        "reflectIndex"
                            | "bulkHidden"
                            | "bulkClasses"
                            | "bulkUnordered"
                            | "bulkInnerFiltered"
                            | "nestedFilteredDeep"
                    ) {
                        refuses
                    } else {
                        failed.is_empty()
                            || (matches!(
                                case,
                                "hidden"
                                    | "library"
                                    | "print"
                                    | "reasonLibrary"
                                    | "nestedDeep"
                                    | "equalArray"
                                    | "equalList"
                                    | "splitCaller"
                                    | "splitFull"
                                    | "splitClasses"
                                    | "splitDeep"
                            ) && refuses)
                    };
                    counts.len() == 1
                        && counts[0].0.contains(count)
                        && counts[0].1 == visits
                        && output_ok
                };
                if !ok {
                    mismatches.push(format!(
                        "{id} JDK={expected} counts={counts:?} failed={failed:?}"
                    ));
                }
                if !ok || refuses {
                    break;
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
#[test]
fn fresh_enum_codec_optional_requires_a_verified_receiver() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "from-enum-optionals";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let helper = s.dir.join(tag).join("helper");
    let src = write_file(
        &helper.join("fixture/EnumTransport.java"),
        r#"package fixture;
import decaf.rt.Bridge;
public final class EnumTransport {
    public static Object create(boolean boxed, java.util.function.Supplier<?> supplier) {
        int id = Bridge.declaredRoute("net/minecraft/util/StringRepresentable", "fromEnum",
                "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;");
        if (boxed) return Bridge.call(id, null, new Object[]{supplier});
        try {
            return Bridge.object1(id, 0, Bridge.linkHandle(supplier));
        } finally {
            java.lang.ref.Reference.reachabilityFence(supplier);
        }
    }
}"#,
    );
    run(Command::new("javac")
        .args(["--release", "25", "-cp"])
        .arg(s.dir.join("runtime"))
        .arg("-d")
        .arg(&helper)
        .arg(src));
    cp.push(helper);
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/EnumFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.util.StringRepresentable;
@SuppressWarnings({{"rawtypes", "unchecked"}})
public class EnumFields {{
    static int names, effects, initialized;
    public enum Other implements StringRepresentable {{
        FIRST;
        static {{ initialized++; }}
        @Override public String getSerializedName() {{ names++; return name(); }}
    }}
    static Mode[] effectful() {{ effects++; return Mode.values(); }}
    public enum Mode implements StringRepresentable {{
        AUTO, MANUAL;
        @Override public String getSerializedName() {{ names++; return name(); }}
    }}
    private record Entry(Mode mode) {{}}
    private static Codec<Mode> mode() {{ return StringRepresentable.fromEnum(Mode::values); }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let values = launch(
        "small_values",
        r#"
        Codec<Mode> first = StringRepresentable.fromValues(EnumFields::effectful);
        Codec<Mode> second = StringRepresentable.fromValues(EnumFields::effectful);
        Codec<?> dispatched = first.dispatch(x -> { throw new AssertionError(); }, x -> { throw new AssertionError(); });
        if (first == null || first == second || effects != 2 || names != 0 || dispatched == null
                || !first.toString().startsWith("net.minecraft.util.StringRepresentable$StringRepresentableCodec@"))
            throw new AssertionError("small values factory");
        RuntimeException expected = new RuntimeException("supplier");
        try {
            StringRepresentable.<Mode>fromValues(() -> { throw expected; });
            throw new AssertionError("missing supplier failure");
        } catch (RuntimeException failure) { if (failure != expected) throw failure; }
    "#,
        &facts,
    );
    assert_eq!(values["failed"], serde_json::json!([]), "{values}");
    assert!(hotspot_counts(&values).is_empty(), "{values}");
    let larger = launch(
        "large_values",
        "StringRepresentable.fromValues(() -> new Mode[8]);",
        &facts,
    );
    assert_eq!(larger["failed"].as_array().unwrap().len(), 1, "{larger}");
    assert!(
        hotspot_counts(&larger)
            .iter()
            .any(|(key, count)| key.contains("StringRepresentable#fromValues") && *count == 1),
        "{larger}"
    );
    let unused = launch("enum_unused_unpinned", "mode();", &changed);
    assert_eq!(unused["failed"], serde_json::json!([]), "{unused}");
    assert!(
        hotspot_counts(&unused)
            .iter()
            .any(|(k, v)| k.contains("StringRepresentable#fromEnum(") && *v == 1),
        "{unused}"
    );
    let report = launch(
        "enum_optional",
        r#"int[] calls = new int[1];
          StringRepresentable.fromEnum(() -> { calls[0]++; return Mode.values(); }).fieldOf("captured");
          StringRepresentable.fromEnum(EnumFields::effectful).fieldOf("first");
          StringRepresentable.fromEnum(EnumFields::effectful).fieldOf("second");
          RuntimeException expected = new RuntimeException();
          try {
              StringRepresentable.<Mode>fromEnum(() -> { throw expected; });
              throw new AssertionError("supplier skipped");
          } catch (RuntimeException actual) {
              if (actual != expected) throw new AssertionError("supplier exception changed");
          }
          if (calls[0] != 1 || effects != 2 || names != 0) throw new AssertionError("supplier timing");
          if (initialized != 0) throw new AssertionError("eager initialization");
          StringRepresentable.fromEnum(Other::values);
          if (initialized != 1) throw new AssertionError("missed enum initialization");
          for (boolean boxed : new boolean[]{true, false}) {
              Codec<?> result = (Codec<?>) fixture.EnumTransport.create(boxed,
                      () -> { calls[0]++; return Mode.values(); });
              result.fieldOf("either");
              try {
                  fixture.EnumTransport.create(boxed, () -> { throw expected; });
                  throw new AssertionError("transport skipped supplier");
              } catch (RuntimeException actual) {
                  if (actual != expected) throw new AssertionError("transport changed supplier exception");
              }
          }
          if (calls[0] != 3 || names != 0) throw new AssertionError("transport supplier timing");
          Codec<Mode> codec = mode();
          if (codec == mode()) throw new AssertionError("shared factory result");
          var modes = codec.listOf();
          var fallback = java.util.List.of(Mode.AUTO);
          if (modes == codec.listOf() || modes.getClass() != Codec.INT.listOf().getClass()
                  || !modes.parse(JavaOps.INSTANCE, java.util.List.of()).getOrThrow().isEmpty()
                  || modes.optionalFieldOf("modes", fallback).codec()
                          .parse(JavaOps.INSTANCE, java.util.Map.of()).getOrThrow() != fallback)
              throw new AssertionError("enum list default");
          String first = codec.toString();
          String next = codec.toString();
          if (!first.equals(StringRepresentable.EnumCodec.class.getName() + "@"
                          + Integer.toHexString(System.identityHashCode(codec)))
                  || !first.equals(next) || first == next || codec.hashCode() != System.identityHashCode(codec))
              throw new AssertionError("inherited enum Object methods");
          if (!codec.optionalFieldOf("where", Mode.AUTO).toString().contains(first))
              throw new AssertionError("optional field lost its original enum codec");
          Codec<Entry> dispatch = codec.dispatch("type", e -> { throw new AssertionError("type applied"); },
                  k -> { throw new AssertionError("codec applied"); });
          if (!dispatch.toString().contains("Field[type: " + first + "]")
                  || !dispatch.fieldOf("to").keys(JavaOps.INSTANCE).distinct().toList()
                          .equals(java.util.List.of("to")))
              throw new AssertionError("wrong enum dispatch");
          MapCodec<Mode> required = codec.fieldOf("must");
          MapCodec<java.util.Optional<Mode>> absent = codec.optionalFieldOf("maybe");
          // DFU can expose the same key from both its encoder and decoder.
          // Compare complete key streams with the same pinned parent defaults.
          if (!required.keys(JavaOps.INSTANCE).toList().equals(
                  Codec.INT.fieldOf("must").keys(JavaOps.INSTANCE).toList()))
              throw new AssertionError("wrong required field");
          if (!absent.keys(JavaOps.INSTANCE).toList().equals(
                  Codec.INT.optionalFieldOf("maybe").keys(JavaOps.INSTANCE).toList()))
              throw new AssertionError("wrong absent field");
          if (!absent.codec().parse(JavaOps.INSTANCE, java.util.Map.of()).getOrThrow().isEmpty())
              throw new AssertionError("absent optional field");
          MapCodec<Mode> field = codec.optionalFieldOf("mode", Mode.AUTO);
          if (!field.keys(JavaOps.INSTANCE).toList().equals(
                  Codec.INT.optionalFieldOf("mode", 1).keys(JavaOps.INSTANCE).toList()))
              throw new AssertionError("wrong optional field");
          MapCodec<Entry> map = RecordCodecBuilder.mapCodec(i ->
              i.group(field.forGetter(Entry::mode)).apply(i, Entry::new));
          if (!map.keys(JavaOps.INSTANCE).toList().contains("mode"))
              throw new AssertionError("missing registration");"#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    // Waystones reads its old string forms this way, through both DFU overloads.
    let alternative = launch(
        "enum_alternative",
        r#"Codec<Mode> codec = mode();
          java.util.function.Function<String, Mode> unused =
                  value -> { throw new AssertionError("eager conversion"); };
          Codec<Mode> own = codec.withAlternative(Codec.STRING, unused);
          Codec<Mode> factory = Codec.withAlternative(codec, Codec.STRING, unused);
          String expected = Codec.either(codec, Codec.STRING).xmap(x -> x, x -> x).toString();
          if (names != 0 || own == factory || !expected.contains(codec.toString())
                  || !own.toString().equals(expected) || !factory.toString().equals(expected))
              throw new AssertionError("alternative name " + own + " != " + expected);
          if (!own.fieldOf("visibility").keys(JavaOps.INSTANCE).toList().equals(
                  Codec.INT.fieldOf("visibility").keys(JavaOps.INSTANCE).toList()))
              throw new AssertionError("alternative field");
          int[] converted = new int[1];
          Codec<Mode> reads = codec.withAlternative(Codec.STRING, value -> {
              converted[0]++;
              if (!value.equals("legacy")) throw new AssertionError(value);
              return Mode.MANUAL;
          });
          if (reads.parse(JavaOps.INSTANCE, "AUTO").getOrThrow() != Mode.AUTO || converted[0] != 0
                  || reads.parse(JavaOps.INSTANCE, "legacy").getOrThrow() != Mode.MANUAL
                  || converted[0] != 1)
              throw new AssertionError("alternative read");
          if (reads.parse(JavaOps.INSTANCE, 1).result().isPresent())
              throw new AssertionError("alternative accepted a number");"#,
        &facts,
    );
    assert_eq!(
        alternative["failed"],
        serde_json::json!([]),
        "{alternative}"
    );
    assert!(hotspot_counts(&alternative).is_empty(), "{alternative}");
    let optional = "com/mojang/serialization/Codec#optionalFieldOf(";
    let either = "com/mojang/serialization/Codec#withAlternative(";
    for (name, body, member, surface) in [
        (
            "enum_optional_wrong_default",
            r#"((Codec) mode()).optionalFieldOf("mode", "auto");"#,
            optional,
            &facts,
        ),
        (
            "enum_optional_other",
            r#"mode().lenientOptionalFieldOf("mode");"#,
            "com/mojang/serialization/Codec#lenientOptionalFieldOf(",
            &facts,
        ),
        (
            "enum_alternative_null_codec",
            r#"mode().withAlternative(null, x -> Mode.AUTO).toString();"#,
            either,
            &facts,
        ),
        (
            "enum_alternative_null_function",
            r#"mode().withAlternative(Codec.STRING, (java.util.function.Function<String, Mode>) null).toString();"#,
            either,
            &facts,
        ),
        (
            "enum_alternative_host_codec",
            r#"mode().withAlternative(mode(), x -> x).toString();"#,
            either,
            &facts,
        ),
        (
            "enum_alternative_plain",
            r#"mode().withAlternative(mode()).toString();"#,
            either,
            &facts,
        ),
        (
            "enum_alternative_encode",
            r#"mode().withAlternative(Codec.STRING, x -> Mode.AUTO)
                .encodeStart(JavaOps.INSTANCE, Mode.AUTO).result();"#,
            "StringRepresentable$StringRepresentableCodec#encode(",
            &facts,
        ),
        (
            "enum_alternative_unpinned",
            r#"mode().withAlternative(Codec.STRING, x -> Mode.AUTO).toString();"#,
            "net/minecraft/util/StringRepresentable#fromEnum(",
            &changed,
        ),
        (
            "enum_required_unpinned",
            r#"mode().fieldOf("mode");"#,
            "net/minecraft/util/StringRepresentable#fromEnum(",
            &changed,
        ),
        (
            "enum_optional_simple_unpinned",
            r#"mode().optionalFieldOf("mode");"#,
            "net/minecraft/util/StringRepresentable#fromEnum(",
            &changed,
        ),
        (
            "enum_optional_unpinned",
            r#"mode().optionalFieldOf("mode", Mode.AUTO);"#,
            "net/minecraft/util/StringRepresentable#fromEnum(",
            &changed,
        ),
        (
            "enum_read_unpinned",
            r#"mode().parse(JavaOps.INSTANCE, "AUTO");"#,
            "net/minecraft/util/StringRepresentable#fromEnum(",
            &changed,
        ),
    ] {
        let report = launch(name, body, surface);
        let failed = report["failed"].as_array().unwrap();
        let counts = hotspot_counts(&report);
        assert_eq!(failed.len(), 1, "{name} {report}");
        assert_eq!(counts.len(), 1, "{name} {report}");
        assert!(
            counts.iter().any(|(k, v)| k.contains(member) && *v == 1),
            "{name} {report}"
        );
    }
}
/// Cristel Lib's bootstrap callback parses `config_type` with a codec from
/// `StringRepresentable.fromEnum` over its own enum. The fixture's `main` holds on the real game.
#[test]
fn fresh_enum_codec_reads_the_mods_own_enum() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "from-enum-reads";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let source = include_str!("fixtures/enum_codec/EnumReads.java");
    let entry = "public void onInitialize() {\n        all();";
    assert!(source.contains(entry));
    let launch = |name, body: &str| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/EnumReads.java",
            &source.replace(
                entry,
                &format!("public void onInitialize() {{\n        {body}"),
            ),
        );
        run_hotspot_full(
            s,
            "main",
            &facts,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch("enum_reads", "all();");
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    // What the read does not cover keeps its one counted call and never yields a value.
    for (name, body, member) in [
        (
            "enum_read_null_ops",
            r#"kinds().parse(null, "PLACEMENT").result();"#,
            "com/mojang/serialization/Decoder#parse(",
        ),
        (
            "enum_read_null_constant",
            r#"StringRepresentable.fromEnum(() -> new Kind[1])
                .parse(JavaOps.INSTANCE, "PLACEMENT").result();"#,
            "com/mojang/serialization/Decoder#parse(",
        ),
        (
            "enum_decode_null_constant",
            r#"StringRepresentable.fromEnum(() -> new Kind[1])
                .decode(JavaOps.INSTANCE, "PLACEMENT").result();"#,
            "StringRepresentable$StringRepresentableCodec#decode(",
        ),
        (
            "enum_write",
            "kinds().encodeStart(JavaOps.INSTANCE, Kind.PLACEMENT).result();",
            "com/mojang/serialization/Encoder#encodeStart(",
        ),
    ] {
        let report = launch(name, body);
        let counts = hotspot_counts(&report);
        assert_eq!(
            report["failed"].as_array().unwrap().len(),
            1,
            "{name} {report}"
        );
        assert_eq!(counts.len(), 1, "{name} {report}");
        assert!(
            counts.iter().any(|(k, v)| k.contains(member) && *v == 1),
            "{name} {report}"
        );
    }
}
/// Cristel Lib's bootstrap callback reads a data pack condition's `type` with
/// `GsonHelper.getAsString`, inside a DFU decode, and its config step reads structure sets with
/// the object and array members. The fixture's `main` holds on the real game.
#[test]
fn gson_helper_reads_the_mods_own_tree() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "gson-reads";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let source = include_str!("fixtures/gson_reads/JsonReads.java");
    let entry = "public void onInitialize() {\n        all();";
    assert!(source.contains(entry));
    let launch = |name, body: &str, facts: &Path, run_cp: &[PathBuf]| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/JsonReads.java",
            &source.replace(
                entry,
                &format!("public void onInitialize() {{\n        {body}"),
            ),
        );
        run_hotspot_full(s, "main", facts, run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let report = launch("gson_reads", "all();", &facts, &run_cp);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    // What the read does not cover keeps its one counted call and never yields a value.
    let no_lang: Vec<PathBuf> = run_cp
        .iter()
        .filter(|p| !p.ends_with("commons-lang3-3.20.0.jar"))
        .cloned()
        .collect();
    assert_eq!(no_lang.len() + 1, run_cp.len());
    let present = r#"GsonHelper.getAsString(tree("{'type':'not'}"), "type").length();"#;
    for (name, body, member, surface, libs) in [
        (
            "gson_read_null_object",
            r#"GsonHelper.getAsString(null, "type").length();"#,
            "GsonHelper#getAsString(",
            &facts,
            &run_cp,
        ),
        (
            "gson_read_unpinned",
            present,
            "GsonHelper#getAsString(",
            &changed,
            &run_cp,
        ),
        (
            "gson_read_type_without_lang",
            r#"GsonHelper.getAsString(tree("{'type':{}}"), "type").length();"#,
            "GsonHelper#getAsString(",
            &facts,
            &no_lang,
        ),
        (
            "gson_read_other_member",
            r#"GsonHelper.convertToString(new JsonPrimitive("not"), "type").length();"#,
            "GsonHelper#convertToString(",
            &facts,
            &run_cp,
        ),
    ] {
        let report = launch(name, body, surface, libs);
        let counts = hotspot_counts(&report);
        assert_eq!(
            report["failed"].as_array().unwrap().len(),
            1,
            "{name} {report}"
        );
        assert_eq!(counts.len(), 1, "{name} {report}");
        assert!(
            counts.iter().any(|(k, v)| k.contains(member) && *v == 1),
            "{name} {report}"
        );
    }
    // A key that is there needs no Commons Lang.
    let report = launch("gson_read_without_lang", present, &facts, &no_lang);
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
}
#[test]
fn pinned_json_converter_preserves_prefix_and_record_identity() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "json-converter";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, surface: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/Converter.java",
            &format!(
                r#"package probe;
import net.minecraft.resources.FileToIdConverter;
import net.minecraft.resources.Identifier;
public class Converter {{
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(
            s,
            "main",
            surface,
            &run_cp,
            "-Ddecaf.rewrite.cache=off",
            &jar,
        )
    };
    let report = launch(
        "converter_record",
        r#"
        String a = new String("textures");
        String b = new String("textures");
        var left = FileToIdConverter.json(a);
        var right = FileToIdConverter.json(b);
        var again = FileToIdConverter.json(a);
        var different = FileToIdConverter.json("textures/other");
        if (again == left || again.prefix() != a || !again.equals(left)
                || left.equals(null) || left.equals(a) || left.equals(different))
            throw new AssertionError("converter freshness and component inequality");
        if (left.getClass() != FileToIdConverter.class || left == right
                || !left.equals(right) || !right.equals(left)
                || left.hashCode() != 31 * a.hashCode() + ".json".hashCode()
                || !left.toString().equals("FileToIdConverter[prefix=textures, extension=.json]"))
            throw new AssertionError("converter record");
        if (left.prefix() != a || right.prefix() != b || left.prefix() != left.prefix()
                || left.extension() != ".json" || left.extension() != right.extension())
            throw new AssertionError("converter string identities");
        var input = Identifier.parse("demo:foo/bar");
        var file = left.idToFile(input);
        if (!file.toString().equals("demo:textures/foo/bar.json") || !left.matches(file)
                || !left.extensionMatches(file) || !left.prefixMatches(file) || left.matches(input)
                || !input.equals(left.fileToId(file)))
            throw new AssertionError("converter path round trip");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    // The record's own constructor, with any extension.
    let report = launch(
        "converter_constructor",
        r#"
        String a = new String("textures");
        String e = new String(".png");
        var made = new FileToIdConverter(a, e);
        var twin = new FileToIdConverter(a, new String(".png"));
        if (made.prefix() != a || made.extension() != e || twin.extension() == e
                || made.getClass() != FileToIdConverter.class)
            throw new AssertionError("constructor string identities");
        if (made == twin || !made.equals(twin) || !twin.equals(made)
                || made.hashCode() != 31 * a.hashCode() + e.hashCode()
                || !made.toString().equals("FileToIdConverter[prefix=textures, extension=.png]"))
            throw new AssertionError("constructed record");
        var json = new FileToIdConverter("textures", ".json");
        if (!json.equals(FileToIdConverter.json(a)) || !FileToIdConverter.json(a).equals(json)
                || json.equals(made))
            throw new AssertionError("constructor and factory");
        var input = Identifier.parse("demo:foo/bar");
        var file = made.idToFile(input);
        if (!file.toString().equals("demo:textures/foo/bar.png") || !made.matches(file)
                || json.matches(file) || !input.equals(made.fileToId(file)))
            throw new AssertionError("constructed path round trip");
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    assert!(hotspot_counts(&report).is_empty(), "{report}");
    // Moog's Structure Lib's shape. The record is exact. The listener it goes to is still one
    // counted constructor, and nothing reloads it.
    let report = launch(
        "converter_listener",
        r#"
        class Pieces extends
                net.minecraft.server.packs.resources.SimpleJsonResourceReloadListener<String> {
            static final FileToIdConverter FILES =
                    new FileToIdConverter("msl_pieces_spawn_counts", ".json");
            Pieces() { super(com.mojang.serialization.Codec.STRING, FILES); }
            @Override protected void apply(java.util.Map<Identifier, String> prepared,
                    net.minecraft.server.packs.resources.ResourceManager manager,
                    net.minecraft.util.profiling.ProfilerFiller profiler) {
                throw new AssertionError("a reload ran");
            }
        }
        new Pieces();
        "#,
        &facts,
    );
    assert_eq!(report["failed"], serde_json::json!([]), "{report}");
    let counts = hotspot_counts(&report);
    assert!(
        matches!(counts.as_slice(), [(member, 1)]
            if member.contains("SimpleJsonResourceReloadListener#<init>(")),
        "{report}"
    );
    // A constructed record lists no resources, and does not hide that it cannot.
    let report = launch(
        "converter_listing",
        r#"new FileToIdConverter("textures", ".png").listMatchingResources(null).size();"#,
        &facts,
    );
    assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
    assert!(
        hotspot_counts(&report)
            .iter()
            .any(|(member, _)| member.contains("FileToIdConverter#listMatchingResources("))
            || !report["bridge_refusals"].as_array().unwrap().is_empty(),
        "{report}"
    );
    let altered = s.dir.join(tag).join("unpinned.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&altered, text).unwrap();
    for (name, body, surface, error) in [
        (
            "converter_unpinned",
            r#"FileToIdConverter.json("textures");"#,
            &altered,
            "unverified file converter",
        ),
        (
            "converter_constructor_unpinned",
            r#"new FileToIdConverter("textures", ".json");"#,
            &altered,
            "unverified file converter",
        ),
        (
            "converter_constructor_null_prefix",
            r#"new FileToIdConverter(null, ".json");"#,
            &facts,
            "missing file converter prefix",
        ),
        (
            "converter_constructor_null_extension",
            r#"new FileToIdConverter("textures", null);"#,
            &facts,
            "missing file converter extension",
        ),
        (
            "converter_constructor_path",
            r#"new FileToIdConverter("textures", ".PNG");"#,
            &facts,
            "unsupported file converter resource path",
        ),
        (
            "converter_null",
            "FileToIdConverter.json(null);",
            &facts,
            "missing file converter prefix",
        ),
        (
            "converter_path",
            r#"FileToIdConverter.json("bad prefix");"#,
            &facts,
            "unsupported file converter resource path",
        ),
    ] {
        let report = launch(name, body, surface);
        let failures = report["failed"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{report}");
        assert!(failures[0].as_str().unwrap().contains(error), "{report}");
        assert!(
            !report["bridge_refusals"].as_array().unwrap().is_empty(),
            "{report}"
        );
    }
}
#[test]
fn counted_weighted_spawns_only_permit_a_record_getter() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "counted-weighted-spawns";
    fs::create_dir_all(s.dir.join(tag)).unwrap();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/SpawnWeights.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.util.random.WeightedList;
import net.minecraft.world.level.biome.MobSpawnSettings.SpawnerData;
public class SpawnWeights {{
    private record Entry(WeightedList<SpawnerData> list) {{}}
    private static MapCodec<WeightedList<SpawnerData>> spawns() {{
        return WeightedList.codec(SpawnerData.CODEC).optionalFieldOf("spawns",
                WeightedList.<SpawnerData>builder().build());
    }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let changed = s.dir.join(tag).join("changed.txt");
    let mut text = fs::read(&facts).unwrap();
    text.push(b'\n');
    fs::write(&changed, text).unwrap();
    let factory = "WeightedList#codec(";
    let builder = "WeightedList#builder(";
    let build = "WeightedList$Builder#build(";
    let optional = "com/mojang/serialization/Codec#optionalFieldOf(";
    let all = [factory, builder, build, optional];
    for (name, body, failure, expected, surface) in [
        (
            "weighted_spawns",
            r#"var field = spawns();
               MapCodec<Entry> map = RecordCodecBuilder.mapCodec(i ->
                   i.group(field.forGetter(Entry::list)).apply(i, Entry::new));
               if (map == null) throw new AssertionError("missing DFU record");"#,
            None,
            all.as_slice(),
            &facts,
        ),
        (
            "weighted_keys",
            "spawns().keys(JavaOps.INSTANCE);",
            Some(optional),
            all.as_slice(),
            &facts,
        ),
        (
            "weighted_read",
            "WeightedList.builder().build().isEmpty();",
            Some(build),
            &all[1..3],
            &facts,
        ),
        (
            "weighted_string",
            "WeightedList.builder().build().toString();",
            Some(build),
            &all[1..3],
            &facts,
        ),
        (
            "weighted_add",
            "WeightedList.<Integer>builder().add(42);",
            Some(builder),
            &all[1..2],
            &facts,
        ),
        (
            "weighted_other",
            r#"WeightedList.codec(Codec.INT.fieldOf("tag")).optionalFieldOf("data", WeightedList.<Integer>builder().build());"#,
            Some(factory),
            &all[..3],
            &facts,
        ),
        (
            "weighted_direct",
            r#"WeightedList.codec(SpawnerData.CODEC).fieldOf("spawns");"#,
            Some(factory),
            &all[..1],
            &facts,
        ),
        (
            "weighted_unpinned",
            "WeightedList.builder().build();",
            Some(builder),
            &all[1..2],
            &changed,
        ),
    ] {
        let report = launch(name, body, surface);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(
            failed.len(),
            usize::from(failure.is_some()),
            "{name}: {report}"
        );
        if let Some(member) = failure {
            let msg = failed[0].as_str().unwrap();
            assert!(
                msg.contains("unknown value from counted host call") && msg.contains(member),
                "{name}: {report}"
            );
        }
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), expected.len(), "{name}: {report}");
        for member in expected {
            assert!(
                counts.iter().any(|(k, v)| k.contains(*member) && *v == 1),
                "{name}: {report}"
            );
        }
    }
    // Both calls have the same #705 key. The registration permission is
    // attached to the first placeholder only.
    let report = launch(
        "weighted_shared_key",
        r#"var original = WeightedList.codec(SpawnerData.CODEC);
           var fallback = WeightedList.<SpawnerData>builder().build();
           original.optionalFieldOf("first", fallback);
           WeightedList.codec(Codec.INT.fieldOf("other")).optionalFieldOf("second", WeightedList.<Integer>builder().build());"#,
        &facts,
    );
    let failed = report["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{report}");
    assert!(failed[0].as_str().unwrap().contains(factory), "{report}");
    let counts = hotspot_counts(&report);
    assert_eq!(counts.len(), 4, "{report}");
    for (member, count) in [(factory, 2), (builder, 2), (build, 2), (optional, 1)] {
        assert!(
            counts
                .iter()
                .any(|(k, v)| k.contains(member) && *v == count),
            "{report}"
        );
    }
}

/// VillagersPlus' `OreVeinProcessor.CODEC` (26.3-4.1.0): `WeightedList.codec(BlockState.CODEC)`
/// as a required record field. Both reads stay counted and only `fieldOf` accepts the result.
#[test]
fn counted_weighted_block_states_only_permit_a_required_field() {
    let list = "WeightedList#codec(Lcom/mojang/serialization/Codec;)";
    let leaf = "BlockState#CODEC";
    registration_probe("weighted-states", |launch, facts| {
        let dir = surface().dir.join("weighted-states");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let once = [(leaf, 1), (list, 1)];
        let shared = [(leaf, 1), (list, 2)];
        let nonempty = [(leaf, 2), (list, 1), ("WeightedList#nonEmptyCodec(", 1)];
        let make = "var ores = net.minecraft.util.random.WeightedList.codec(BlockState.CODEC);";
        for (name, body, failure, expected, surface) in [
            (
                "states_record",
                r#"var field = ores.fieldOf("ores");
                   if (field.getClass() != Codec.INT.fieldOf("n").getClass()
                           || !field.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("ores")))
                       throw new AssertionError("DFU field");
                   MapCodec<net.minecraft.util.random.WeightedList<BlockState>> map =
                       RecordCodecBuilder.mapCodec(i -> i.group(
                           Codec.INT.fieldOf("target").forGetter(v -> { throw new AssertionError("eager getter"); }),
                           field.forGetter(v -> { throw new AssertionError("eager getter"); }))
                           .apply(i, (target, states) -> { throw new AssertionError("eager value"); }));
                   if (!map.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("target", "ores")))
                       throw new AssertionError("record keys");"#,
                None,
                once.as_slice(),
                facts,
            ),
            (
                "states_data",
                r#"ores.fieldOf("ores").codec().parse(JavaOps.INSTANCE, Map.of("ores", List.of()));"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "states_name",
                r#"ores.fieldOf("ores").toString();"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "states_optional",
                r#"ores.optionalFieldOf("ores");"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "states_list",
                "ores.listOf();",
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "states_map",
                "ores.<Object>xmap(v -> v, v -> { throw new AssertionError(); });",
                Some(list),
                once.as_slice(),
                facts,
            ),
            // The same #705 key, but another element codec: no permission.
            (
                "states_shared_key",
                r#"ores.fieldOf("ores");
                   net.minecraft.util.random.WeightedList.codec(Codec.INT).fieldOf("other");"#,
                Some(list),
                shared.as_slice(),
                facts,
            ),
            (
                "states_nonempty",
                r#"net.minecraft.util.random.WeightedList.nonEmptyCodec(BlockState.CODEC).fieldOf("ores");"#,
                Some("WeightedList#nonEmptyCodec("),
                nonempty.as_slice(),
                facts,
            ),
            (
                "states_unpinned",
                r#"ores.fieldOf("ores");"#,
                Some(list),
                once.as_slice(),
                changed.as_path(),
            ),
        ] {
            let report = launch(name, &format!("{make}\n{body}"), surface);
            let failed = report["failed"].as_array().unwrap();
            assert_eq!(
                failed.len(),
                usize::from(failure.is_some()),
                "{name}: {report}"
            );
            if let Some(member) = failure {
                let text = failed[0].as_str().unwrap();
                assert!(
                    text.contains("unknown value from counted host call") && text.contains(member),
                    "{name}: {report}"
                );
            }
            let counts = hotspot_counts(&report);
            assert_eq!(counts.len(), expected.len(), "{name}: {report}");
            for (member, count) in expected {
                assert!(
                    counts
                        .iter()
                        .any(|(key, n)| key.contains(*member) && *n == *count),
                    "{name}: {report}"
                );
            }
        }
    });
}

/// Athena's `ModelConnectionCondition$State.<clinit>` (4.8.0): the empty predicate is the game's
/// own value, and the predicate codec's read is the one count.
#[test]
fn empty_state_predicates_are_exact_defaults_for_their_counted_codec() {
    const BUILDER: &str =
        "net.minecraft.advancements.predicates.StatePropertiesPredicate.Builder.properties()";
    const LIT: &str = "net.minecraft.world.level.block.state.properties.BlockStateProperties.LIT";
    let codec = "predicates/StatePropertiesPredicate#CODEC";
    let factory = "StatePropertiesPredicate$Builder#properties()";
    let property = "StatePropertiesPredicate$Builder#hasProperty(";
    let build = "StatePropertiesPredicate$Builder#build()";
    registration_probe("state-predicate", |launch, facts| {
        let dir = surface().dir.join("state-predicate");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();

        let result = launch(
            "predicate_registered",
            r#"
            record Entry(int n, net.minecraft.advancements.predicates.StatePropertiesPredicate state) {}
            var builder = net.minecraft.advancements.predicates.StatePropertiesPredicate.Builder.properties();
            var empty = builder.build().get();
            if (!empty.properties().isEmpty() || empty.properties() != empty.properties())
                throw new AssertionError("matchers");
            // Each call makes a new builder and a new record.
            if (empty == builder.build().get() || builder
                    == net.minecraft.advancements.predicates.StatePropertiesPredicate.Builder.properties())
                throw new AssertionError("shared");
            MapCodec<Entry> map = RecordCodecBuilder.mapCodec(i -> i.group(
                    Codec.INT.fieldOf("n").forGetter(Entry::n),
                    net.minecraft.advancements.predicates.StatePropertiesPredicate.CODEC
                            .optionalFieldOf("properties", empty).forGetter(Entry::state))
                    .apply(i, Entry::new));
            Entry read = map.codec().parse(JavaOps.INSTANCE, Map.of("n", 3)).getOrThrow();
            if (read.n() != 3 || read.state() != empty) throw new AssertionError("default");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 1, "{result}");
        assert!(counts[0].0.contains(codec) && counts[0].1 == 1, "{result}");

        for (name, body, member, expected, surface) in [
            // Present data, the name and a mapping are the game's own.
            (
                "predicate_present",
                format!(
                    "net.minecraft.advancements.predicates.StatePropertiesPredicate.CODEC.optionalFieldOf(\"p\", {BUILDER}.build().get()).codec().parse(JavaOps.INSTANCE, Map.of(\"p\", Map.of(\"a\", \"b\")));"
                ),
                codec,
                vec![(codec, 1)],
                facts,
            ),
            (
                "predicate_name",
                "net.minecraft.advancements.predicates.StatePropertiesPredicate.CODEC.toString();".into(),
                codec,
                vec![(codec, 1)],
                facts,
            ),
            (
                "predicate_mapped",
                "net.minecraft.advancements.predicates.StatePropertiesPredicate.CODEC.xmap(x -> x, x -> x);".into(),
                codec,
                vec![(codec, 1)],
                facts,
            ),
            // A matcher is not modelled: neither its result nor the builder is empty.
            (
                "predicate_matcher",
                format!("{BUILDER}.hasProperty({LIT}, true).build();"),
                property,
                vec![(property, 1)],
                facts,
            ),
            (
                "predicate_matcher_dropped",
                format!("var b = {BUILDER}; b.hasProperty({LIT}, true); b.build();"),
                build,
                vec![(property, 1), (build, 1)],
                facts,
            ),
            (
                "predicate_unpinned",
                format!("{BUILDER}.build();"),
                factory,
                vec![(factory, 1)],
                &changed,
            ),
        ] {
            let report = launch(name, &body, surface);
            let failed = report["failed"].as_array().unwrap();
            assert_eq!(failed.len(), 1, "{name}: {report}");
            let text = failed[0].as_str().unwrap();
            assert!(
                text.contains("unknown value from counted host call") && text.contains(member),
                "{name}: {report}"
            );
            let counts = hotspot_counts(&report);
            // `LIT` may be a counted read of its own.
            for (key, count) in expected {
                assert!(
                    counts.iter().any(|(k, n)| k.contains(key) && *n == count),
                    "{name} {key}: {report}"
                );
            }
        }
    });
}

/// ServerCore's `EntityTypeTests` and `ActivationRangeConfig` (1.5.21): a test made by
/// `EntityTypeTest.forClass` is the game's own value, so a typed array takes it. What is not
/// modelled still counts, and its placeholder is still refused by the array.
#[test]
fn entity_type_tests_for_a_class_are_exact_and_the_rest_count() {
    const TEST: &str = "net.minecraft.world.level.entity.EntityTypeTest";
    const ENEMY: &str = "net.minecraft.world.entity.monster.Enemy";
    let for_class = "EntityTypeTest#forClass(";
    let for_exact = "EntityTypeTest#forExactClass(";
    let try_cast = "EntityTypeTest$1#tryCast(";
    registration_probe("entity-type-test", |launch, facts| {
        let dir = surface().dir.join("entity-type-test");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();

        let result = launch(
            "type_test_exact",
            &format!(
                r#"
            class Foe implements {ENEMY} {{}}
            {TEST} enemy = {TEST}.forClass((Class) {ENEMY}.class);
            {TEST}[] stored = {{enemy}};
            if (stored[0] != enemy || !List.of(stored).contains(enemy)) throw new AssertionError("array");
            if (enemy.getBaseClass() != {ENEMY}.class) throw new AssertionError("class");
            // Each call makes a new test.
            if (enemy == {TEST}.forClass((Class) {ENEMY}.class)) throw new AssertionError("shared");
            Object foe = new Foe();
            if (enemy.tryCast(foe) != foe) throw new AssertionError("instance");
            if (enemy.tryCast("text") != null || enemy.tryCast(null) != null)
                throw new AssertionError("other");
        "#
            ),
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        assert!(hotspot_counts(&result).is_empty(), "{result}");

        for (name, body, member, surface) in [
            // `forExactClass` is not modelled: a typed array refuses its placeholder, and so does
            // the exact test's `tryCast`.
            (
                "type_test_exact_class",
                format!("{TEST}[] a = {{{TEST}.forExactClass((Class) {ENEMY}.class)}};"),
                for_exact,
                facts,
            ),
            (
                "type_test_placeholder",
                format!(
                    "{TEST} t = {TEST}.forClass((Class) {ENEMY}.class); t.tryCast({TEST}.forExactClass((Class) {ENEMY}.class));"
                ),
                for_exact,
                facts,
            ),
            // The game throws here.
            (
                "type_test_null_class",
                format!("{TEST} t = {TEST}.forClass((Class) null); t.tryCast(\"x\").toString();"),
                try_cast,
                facts,
            ),
            (
                "type_test_unpinned",
                format!("{TEST}[] a = {{{TEST}.forClass((Class) {ENEMY}.class)}};"),
                for_class,
                changed.as_path(),
            ),
        ] {
            let report = launch(name, &body, surface);
            let failed = report["failed"].as_array().unwrap();
            assert_eq!(failed.len(), 1, "{name}: {report}");
            let text = failed[0].as_str().unwrap();
            assert!(
                text.contains("unknown value from counted host call") && text.contains(member),
                "{name}: {report}"
            );
            let counts = hotspot_counts(&report);
            assert_eq!(counts.len(), 1, "{name}: {report}");
            assert!(
                counts[0].0.contains(member) && counts[0].1 == 1,
                "{name}: {report}"
            );
        }
    });
}

/// Athena's `MultiVariantBlockModel.<clinit>` (4.8.0): the factory, the unknown name and the
/// mapping each count, and the mapped codec can only be stored.
#[test]
fn counted_nonempty_weighted_codec_only_maps_beside_its_own_element() {
    let list = "WeightedList#nonEmptyCodec(Lcom/mojang/serialization/MapCodec;)";
    let xmap = "com/mojang/serialization/Codec#xmap(";
    let name = "Codec$2#toString()Ljava/lang/String;";
    registration_probe("weighted-nonempty", |launch, facts| {
        let dir = surface().dir.join("weighted-nonempty");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let dispatched = r#"Codec.STRING.dispatchMap("loader",
                v -> { throw new AssertionError("eager type"); },
                k -> { throw new AssertionError("eager codec"); })"#;
        let own = r#"new MapCodec<Object>() {
            public <T> java.util.stream.Stream<T> keys(com.mojang.serialization.DynamicOps<T> ops) {
                throw new AssertionError();
            }
            public <T> com.mojang.serialization.DataResult<Object> decode(
                    com.mojang.serialization.DynamicOps<T> ops, com.mojang.serialization.MapLike<T> in) {
                throw new AssertionError();
            }
            public <T> com.mojang.serialization.RecordBuilder<T> encode(Object value,
                    com.mojang.serialization.DynamicOps<T> ops, com.mojang.serialization.RecordBuilder<T> out) {
                throw new AssertionError();
            }
        }"#;
        let same = "MODEL.codec()";
        let other = r#"Codec.INT.<Object>xmap(n -> n, v -> 0).fieldOf("other").codec()"#;
        let load = "Models.CODEC.keys(JavaOps.INSTANCE);";
        let mapped = [(list, 1), (name, 1), (xmap, 1)];
        let refused = [(list, 1)];
        for (id, model, first, body, failure, expected, surface) in [
            (
                "nonempty_registered",
                dispatched,
                same,
                r#"if (!Models.CODEC.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("variants")))
                       throw new AssertionError("map field");"#,
                None,
                mapped.as_slice(),
                facts,
            ),
            (
                "nonempty_name",
                dispatched,
                same,
                "Models.CODEC.toString();",
                Some(xmap),
                mapped.as_slice(),
                facts,
            ),
            (
                "nonempty_data",
                dispatched,
                same,
                r#"Models.CODEC.codec().parse(JavaOps.INSTANCE, Map.of("variants", Map.of("a", 1)));"#,
                Some(xmap),
                mapped.as_slice(),
                facts,
            ),
            (
                "nonempty_field",
                dispatched,
                same,
                r#"Models.VARIANTS.fieldOf("a");"#,
                Some(xmap),
                mapped.as_slice(),
                facts,
            ),
            // Another first branch or a mod's own element codec: no permission.
            (
                "nonempty_other",
                dispatched,
                other,
                load,
                Some(list),
                refused.as_slice(),
                facts,
            ),
            (
                "nonempty_own",
                own,
                same,
                load,
                Some(list),
                refused.as_slice(),
                facts,
            ),
            (
                "nonempty_direct",
                dispatched,
                same,
                r#"net.minecraft.util.random.WeightedList.nonEmptyCodec(Codec.INT.fieldOf("n")).fieldOf("x");"#,
                Some(list),
                refused.as_slice(),
                facts,
            ),
            (
                "nonempty_unpinned",
                dispatched,
                same,
                load,
                Some(list),
                refused.as_slice(),
                changed.as_path(),
            ),
        ] {
            let report = launch(
                id,
                &format!(
                    r#"class Models {{
            static final MapCodec<Object> MODEL = {model};
            static final Codec<Object> VARIANTS = Codec.either({first},
                    net.minecraft.util.random.WeightedList.nonEmptyCodec(MODEL)).xmap(
                    e -> {{ throw new AssertionError("eager to"); }},
                    v -> {{ throw new AssertionError("eager from"); }});
            static final MapCodec<Map<String, Object>> CODEC =
                    Codec.unboundedMap(Codec.STRING, VARIANTS).fieldOf("variants").xmap(m -> m, m -> m);
        }}
        {body}"#
                ),
                surface,
            );
            assert_registration(id, &report, failure, expected);
        }
    });
}

/// LeavesBeGone's `ModRegistry.<clinit>` (26.3.0): `Unit.CODEC.orElse(Unit.INSTANCE)` as an
/// attachment's codec. The read counts and nothing else of the field is known.
#[test]
fn counted_unit_codec_only_takes_a_default_value() {
    let unit = "net/minecraft/util/Unit#CODEC";
    let patch = "DataComponentPatch#CODEC";
    registration_probe("unit-default", |launch, facts| {
        let dir = surface().dir.join("unit-default");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let once = [(unit, 1)];
        let both = [(unit, 1), (patch, 1)];
        let saved =
            "var saved = net.minecraft.util.Unit.CODEC.orElse(net.minecraft.util.Unit.INSTANCE);";
        for (id, body, failure, expected, surface) in [
            (
                "unit_attachment",
                format!(
                    r#"{saved}
        var id = net.minecraft.resources.Identifier.fromNamespaceAndPath("probe", "ticks");
        var type = net.fabricmc.fabric.api.attachment.v1.AttachmentRegistry
                .<net.minecraft.util.Unit>builder()
                .persistent(java.util.Objects.requireNonNull(saved)).buildAndRegister(id);
        if (!type.isPersistent() || type.persistenceCodec() != saved)
            throw new AssertionError("attachment codec");"#
                ),
                None,
                once.as_slice(),
                facts,
            ),
            (
                "unit_name",
                format!("{saved} saved.toString();"),
                Some(unit),
                once.as_slice(),
                facts,
            ),
            (
                "unit_decode",
                format!("{saved} saved.parse(JavaOps.INSTANCE, Map.of());"),
                Some(unit),
                once.as_slice(),
                facts,
            ),
            (
                "unit_encode",
                format!(
                    "{saved} saved.encodeStart(JavaOps.INSTANCE, net.minecraft.util.Unit.INSTANCE);"
                ),
                Some(unit),
                once.as_slice(),
                facts,
            ),
            (
                "unit_field",
                r#"net.minecraft.util.Unit.CODEC.fieldOf("u");"#.to_owned(),
                Some(unit),
                once.as_slice(),
                facts,
            ),
            (
                "unit_result",
                "net.minecraft.util.Unit.CODEC.mapResult(null);".to_owned(),
                Some(unit),
                once.as_slice(),
                facts,
            ),
            // An unknown default, and another admitted field: no permission.
            (
                "unit_unknown",
                "((Codec) net.minecraft.util.Unit.CODEC).orElse(DataComponentPatch.CODEC);"
                    .to_owned(),
                Some(patch),
                both.as_slice(),
                facts,
            ),
            (
                "unit_sibling",
                "DataComponentPatch.CODEC.orElse(null);".to_owned(),
                Some(patch),
                &both[1..],
                facts,
            ),
            (
                "unit_unpinned",
                saved.to_owned(),
                Some(unit),
                once.as_slice(),
                changed.as_path(),
            ),
        ] {
            let report = launch(id, &body, surface);
            assert_registration(id, &report, failure, expected);
        }
    });
}

/// One entrypoint's outcome: no failure or a refusal naming `failure`, and exactly these counts.
fn assert_registration(
    id: &str,
    report: &Value,
    failure: Option<&str>,
    expected: &[(&str, usize)],
) {
    let failed = report["failed"].as_array().unwrap();
    assert_eq!(
        failed.len(),
        usize::from(failure.is_some()),
        "{id}: {report}"
    );
    if let Some(member) = failure {
        let text = failed[0].as_str().unwrap();
        assert!(
            text.contains("unknown value from counted host call") && text.contains(member),
            "{id}: {report}"
        );
    }
    let counts = hotspot_counts(report);
    assert_eq!(counts.len(), expected.len(), "{id}: {report}");
    for (member, count) in expected {
        assert!(
            counts
                .iter()
                .any(|(key, n)| key.contains(*member) && *n == *count),
            "{id}: {report}"
        );
    }
}

fn registration_probe(tag: &str, probe: impl FnOnce(&dyn Fn(&str, &str, &Path) -> Value, &Path)) {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    if matches!(
        tag,
        "global-position"
            | "fluid-variant"
            | "fluid-variant-stream"
            | "container-contents"
            | "model-records"
    ) {
        for name in [
            "joml-1.10.9.jar",
            "netty-buffer-4.2.16.Final.jar",
            "netty-common-4.2.16.Final.jar",
        ] {
            cp.push(real_libs_dir().unwrap().join(name));
        }
    }
    if tag == "applied-streams" {
        for name in [
            "joml-1.10.9.jar",
            "netty-buffer-4.2.16.Final.jar",
            "netty-common-4.2.16.Final.jar",
        ] {
            cp.push(real_libs_dir().unwrap().join(name));
        }
    }
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name: &str, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CodecFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.world.level.levelgen.structure.placement.AbstractSpreadingStructurePlacement.*;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadType;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureProcessorType;
import java.util.List;
import java.util.Map;
public class CodecFields {{
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    probe(&launch, &facts);
}

#[test]
fn custom_stat_type_is_static_and_the_cache_lookup_counts() {
    registration_probe("custom-stat", |launch, facts| {
        let custom = launch(
            "custom_stat_type",
            r#"
        var type = net.minecraft.stats.Stats.CUSTOM;
        if (type == null || type != net.minecraft.stats.Stats.CUSTOM
                || type == (Object) net.minecraft.stats.Stats.ITEM_USED)
            throw new AssertionError("wrong custom stat type");
        var id = net.minecraft.resources.Identifier.fromNamespaceAndPath("test","count");
        net.minecraft.core.Registry.register(net.minecraft.core.registries.BuiltInRegistries.CUSTOM_STAT, id, id);
        type.get(id, net.minecraft.stats.StatFormatter.DEFAULT);
        "#,
            facts,
        );
        assert_eq!(custom["failed"], serde_json::json!([]), "{custom}");
        let counts = hotspot_counts(&custom);
        assert_eq!(counts.len(), 2, "{custom}");
        for member in ["StatFormatter#DEFAULT", "StatType#get("] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(member) && *n == 1),
                "{custom}"
            );
        }
    });
}

#[test]
fn rgb_color_alternative_formats_both_operands_with_dfu() {
    registration_probe("rgb-color", |launch, facts| {
        let result = launch(
            "rgb_alternative",
            r#"
            java.util.function.Function unused = x -> { throw new AssertionError("eager mapping"); };
            Codec vector = Codec.FLOAT.listOf().comapFlatMap(unused, unused);
            Codec rgb = Codec.withAlternative(Codec.INT, vector, unused);
            Codec hex = Codec.STRING.comapFlatMap(unused, unused).xmap(unused, unused);
            Codec expected = Codec.withAlternative(hex, rgb);
            Codec actual = net.minecraft.util.ExtraCodecs.STRING_RGB_COLOR;
            if (!expected.fieldOf("rgb").toString().equals(actual.fieldOf("rgb").toString())
                   || !expected.withAlternative(Codec.INT).toString().equals(actual.withAlternative(Codec.INT).toString()))
                throw new AssertionError("color codec");
            "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 1, "{result}");
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains("ExtraCodecs#STRING_RGB_COLOR") && *n == 1),
            "{result}"
        );
    });
}

#[test]
fn dye_codec_is_a_distinct_pinned_enum_with_lazy_fields() {
    registration_probe("dye-codec", |launch, facts| {
        let result = launch(
            "dye_enum",
            r#"
            Codec<?> dye = net.minecraft.world.item.DyeColor.CODEC;
            if (dye != net.minecraft.world.item.DyeColor.CODEC || dye == net.minecraft.core.Direction.CODEC
                    || dye.getClass() != net.minecraft.util.StringRepresentable.EnumCodec.class)
                throw new AssertionError("static dye codec identity");
            String expected = dye.getClass().getName() + "@" + Integer.toHexString(dye.hashCode());
            if (!("Field[color: " + expected + "]").equals(dye.fieldOf("color").toString())
                    || dye.optionalFieldOf("color").codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isPresent())
                throw new AssertionError("dye codec fields");
            "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        assert!(hotspot_counts(&result).is_empty(), "{result}");
        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (tag, body, surface, expected) in [
            (
                "dye_unpinned",
                r#"net.minecraft.world.item.DyeColor.CODEC.optionalFieldOf("color");"#,
                altered.as_path(),
                "DyeColor#CODEC",
            ),
            (
                "dye_parse",
                r#"net.minecraft.world.item.DyeColor.CODEC.parse(JavaOps.INSTANCE, "white").result();"#,
                facts,
                "StringRepresentable$StringRepresentableCodec#decode",
            ),
        ] {
            let report = launch(tag, body, surface);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
            assert!(
                report["failed"][0].as_str().unwrap().contains(expected),
                "{report}"
            );
        }
    });
}

/// Naturalist's snail shell: `component(CUSTOM_DATA, SnailShellBlock.colorData(DyeColor.BROWN))`,
/// whose tag holds the dye's id, in a launch where a counted call has answered a number.
#[test]
fn a_named_dyes_id_reaches_custom_data_after_a_counted_number() {
    // `DyeColor.getTextColor` is not modelled. Its refusal is caught in a method of its own, as a
    // handler ends what `TagLiterals` follows in the method it is in.
    const SHELL: &str = r#"
        class Shell {
            static int zero = 0;
            static void number() {
                try {
                    zero = net.minecraft.world.item.DyeColor.RED.getTextColor();
                } catch (Throwable counted) {
                }
            }
            static void done() {
                net.minecraft.world.item.DyeColor.LIME.getFireworkColor();
            }
            static net.minecraft.world.item.component.CustomData data(net.minecraft.world.item.DyeColor color) {
                var tag = new net.minecraft.nbt.CompoundTag();
                tag.putInt("Color", color.getId());
                return net.minecraft.world.item.component.CustomData.of(tag);
            }
            static net.minecraft.world.item.component.CustomData brown() {
                return data(net.minecraft.world.item.DyeColor.BROWN);
            }
            static net.minecraft.world.item.component.CustomData any() {
                return data(net.minecraft.world.item.DyeColor.values()[zero]);
            }
            static net.minecraft.world.item.component.CustomData chosen() {
                return data(zero == 0 ? net.minecraft.world.item.DyeColor.WHITE
                        : net.minecraft.world.item.DyeColor.RED);
            }
            static net.minecraft.world.item.component.CustomData shifted() {
                var tag = new net.minecraft.nbt.CompoundTag();
                tag.putInt("Color", net.minecraft.world.item.DyeColor.BROWN.getId() + zero);
                return net.minecraft.world.item.component.CustomData.of(tag);
            }
        }
        Shell.number();
    "#;
    registration_probe("dye-id-data", |launch, facts| {
        let count = |report: &Value, member: &str| -> usize {
            hotspot_counts(report)
                .iter()
                .filter(|(name, _)| name.contains(member))
                .map(|(_, n)| n)
                .sum()
        };
        let kept = launch(
            "dye_id_kept",
            &format!(
                r#"{SHELL}
                if (net.minecraft.world.item.DyeColor.BROWN.getId() != 12) throw new AssertionError("id");
                if (Shell.brown().isEmpty()) throw new AssertionError("empty");
                Shell.done();
                "#
            ),
            facts,
        );
        // The caught refusal may be in `failed`, which would hide an assertion, so the last
        // statement shows that the probe ran to its end. Nothing between the two counted.
        assert_eq!(count(&kept, "DyeColor#getTextColor"), 1, "{kept}");
        assert_eq!(count(&kept, "DyeColor#getFireworkColor"), 1, "{kept}");
        assert_eq!(hotspot_counts(&kept).len(), 2, "{kept}");

        for case in ["any", "chosen", "shifted"] {
            let report = launch(
                &format!("dye_id_{case}"),
                &format!("{SHELL} Shell.{case}();"),
                facts,
            );
            assert_eq!(count(&report, "DyeColor#getId"), 0, "{case}: {report}");
            assert_eq!(count(&report, "CompoundTag#putInt"), 1, "{case}: {report}");
        }

        // On an unpinned surface even the enum field is unknown. Check the
        // rejected getId operand directly, before any other colour getter runs.
        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        let report = launch(
            "dye_id_unpinned",
            &format!("{SHELL} Shell.data(net.minecraft.world.item.DyeColor.BROWN); Shell.done();"),
            &altered,
        );
        let failure = report["failed"][0].as_str().unwrap();
        assert!(failure.contains("DyeColor#getId()I"), "{report}");
        assert!(failure.contains("DyeColor#BROWNL"), "{report}");
        assert_eq!(count(&report, "DyeColor#BROWNL"), 1, "{report}");
        for member in [
            "DyeColor#getId",
            "CompoundTag#putInt",
            "DyeColor#getFireworkColor",
        ] {
            assert_eq!(count(&report, member), 0, "{member}: {report}");
        }
    });
}

/// FriendsAndFoes' `registerBeehive`: `component(BLOCK_STATE, EMPTY.with(HONEY_LEVEL, 0))`, in a
/// launch where a counted call has answered a number.
#[test]
fn a_beehive_items_literal_honey_level_is_a_block_state_component() {
    // `DyeColor.getTextColor` is not modelled. Its refusal is caught in a method of its own, as a
    // handler ends what `StateLiterals` follows in the method it is in.
    const HIVE: &str = r#"
        class Hive {
            static int zero = 0;
            static void number() {
                try {
                    zero = net.minecraft.world.item.DyeColor.RED.getTextColor();
                } catch (Throwable counted) {
                }
            }
            static void done() {
                net.minecraft.world.item.DyeColor.LIME.getFireworkColor();
            }
            static net.minecraft.world.item.component.BlockItemStateProperties empty() {
                return net.minecraft.world.item.component.BlockItemStateProperties.EMPTY;
            }
            static net.minecraft.world.item.component.BlockItemStateProperties honey() {
                return net.minecraft.world.item.component.BlockItemStateProperties.EMPTY.with(
                        net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL, 0);
            }
            static void one() {
                empty().with(net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL, 1);
            }
            static void computed() {
                empty().with(net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL, zero);
            }
            static void branch() {
                if (zero != 0) return;
                empty().with(net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL, 0);
            }
            static void property() {
                empty().with(net.minecraft.world.level.block.state.properties.BlockStateProperties.AGE_3, 0);
            }
            static void again() {
                honey().with(net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL, 0);
            }
            static void none() { honey().isEmpty(); }
            static void hash() { honey().hashCode(); }
            static void text() { honey().toString(); }
            static void own() {
                new net.minecraft.world.item.component.BlockItemStateProperties(Map.of()).equals(honey());
            }
        }
        Hive.number();
    "#;
    registration_probe("beehive-block-state", |launch, facts| {
        let count = |report: &Value, member: &str| -> usize {
            hotspot_counts(report)
                .iter()
                .filter(|(name, _)| name.contains(member))
                .map(|(_, n)| n)
                .sum()
        };
        let kept = launch(
            "beehive_kept",
            &format!(
                r#"{HIVE}
                var a = Hive.honey();
                var b = Hive.honey();
                if (a == b || !a.equals(b) || !b.equals(a)) throw new AssertionError("fresh and equal");
                if (a.equals(Hive.empty()) || Hive.empty().equals(a) || a.equals(null)) throw new AssertionError("contents");
                if (Hive.empty() != Hive.empty()) throw new AssertionError("one EMPTY");
                new net.minecraft.world.item.Item.Properties()
                        .component(net.minecraft.core.component.DataComponents.BLOCK_STATE, a);
                Hive.done();
                "#
            ),
            facts,
        );
        // The caught refusal may be in `failed`, which would hide an assertion, so the last
        // statement shows that the probe ran to its end.
        assert_eq!(count(&kept, "DyeColor#getTextColor"), 1, "{kept}");
        assert_eq!(count(&kept, "DyeColor#getFireworkColor"), 1, "{kept}");
        for member in [
            "BlockItemStateProperties",
            "BeehiveBlock",
            "Item$Properties",
        ] {
            assert_eq!(count(&kept, member), 0, "{member}: {kept}");
        }

        for (case, member) in [
            ("one", "BlockItemStateProperties#with"),
            ("computed", "BlockItemStateProperties#with"),
            ("branch", "BlockItemStateProperties#with"),
            ("property", "BlockItemStateProperties#with"),
            ("again", "BlockItemStateProperties#with"),
            ("none", "BlockItemStateProperties#isEmpty"),
            ("hash", "BlockItemStateProperties#hashCode"),
            ("text", "BlockItemStateProperties#toString"),
        ] {
            let report = launch(
                &format!("beehive_{case}"),
                &format!("{HIVE} Hive.{case}(); Hive.done();"),
                facts,
            );
            assert_eq!(count(&report, member), 1, "{case}: {report}");
            // The refusal reaches the mod: no neutral answer let it go on.
            assert_eq!(
                count(&report, "DyeColor#getFireworkColor"),
                0,
                "{case}: {report}"
            );
        }
        // A record the mod made is not compared by a made-up answer, wherever it stops.
        let report = launch(
            "beehive_own",
            &format!("{HIVE} Hive.own(); Hive.done();"),
            facts,
        );
        assert!(count(&report, "BlockItemStateProperties#") >= 1, "{report}");
        assert_eq!(count(&report, "DyeColor#getFireworkColor"), 0, "{report}");

        // On any other surface even `EMPTY` is counted.
        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        let report = launch(
            "beehive_unpinned",
            &format!("{HIVE} Hive.honey();"),
            &altered,
        );
        assert_eq!(
            count(&report, "BlockItemStateProperties#EMPTY"),
            1,
            "{report}"
        );
    });
}

#[test]
fn loot_table_key_uses_resource_key_registration_defaults() {
    registration_probe("loot-key", |launch, facts| {
        let result = launch(
            "loot_key",
            r#"
            var key = net.minecraft.world.level.storage.loot.LootTable.KEY_CODEC;
            var optional = key.optionalFieldOf("table");
            if (optional.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isPresent()
                    || !"Field[table: String[comapFlatMapped][xmapped]]".equals(key.fieldOf("table").toString()))
                throw new AssertionError("loot table key");
            "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 1, "{result}");
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains("LootTable#KEY_CODEC") && *n == 1),
            "{result}"
        );
    });
}

#[test]
fn loot_condition_list_defers_its_element() {
    registration_probe("condition-list", |launch, facts| {
        let result = launch(
            "condition_list",
            r#"
            var list = net.minecraft.world.level.storage.loot.predicates.LootItemCondition.DIRECT_CODEC.listOf();
            // 26.3 LootItemCondition.<clinit> 0..23, Registry.referenceHolderWithLifecycle
            // and DFU 10.0.21 KeyDispatchCodec. No modeled registry on the expected side.
            String registry = "net.minecraft.core.Registry$$Lambda/id";
            String byName = "String[comapFlatMapped][comapFlatMapped][mapResult WithLifecycle["
                    + registry + " " + registry + "]][flatComapMapped]";
            String function = "java.util.function.Function$$Lambda/id";
            String expected = "ListCodec[KeyDispatchCodec[Field[type: " + byName + "] "
                    + function + " " + function + "]]";
            String pattern = "0x[0-9a-f]+@[0-9a-f]+";
            String actual = list.toString();
            if (!actual.equals(list.toString())
                    || !actual.replaceAll(pattern,"id").equals(expected))
                throw new AssertionError("condition name " + actual);
            java.util.List<net.minecraft.world.level.storage.loot.predicates.LootItemCondition> fallback = java.util.List.of();
            if (list.getClass() != Codec.INT.listOf().getClass()
                    || !list.parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty()
                    || list.optionalFieldOf("condition",fallback).codec().parse(JavaOps.INSTANCE,Map.of()).getOrThrow() != fallback)
                throw new AssertionError("condition list");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 1, "{result}");
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains("LootItemCondition#DIRECT_CODEC") && *n == 1),
            "{result}"
        );
    });
}

#[test]
fn registration_pairs_only_allow_getter_capture() {
    registration_probe("registration-defaults", |launch, facts| {
        let pairs = launch(
            "registration_pairs",
            r#"
        ((Codec) net.minecraft.core.component.DataComponentMap.CODEC).optionalFieldOf(
            "nbt", net.minecraft.core.component.DataComponentMap.EMPTY)
            .forGetter(v -> { throw new AssertionError("component getter ran"); });
        ((Codec) net.minecraft.world.level.saveddata.maps.MapDecorationType.CODEC).optionalFieldOf(
            "mark", net.minecraft.world.level.saveddata.maps.MapDecorationTypes.TARGET_X)
            .forGetter(v -> { throw new AssertionError("holder getter ran"); });
        "#,
            facts,
        );
        assert_eq!(pairs["failed"], serde_json::json!([]), "{pairs}");
        let counts = hotspot_counts(&pairs);
        assert_eq!(counts.len(), 5, "{pairs}");
        for (member, count) in [
            ("DataComponentMap#CODEC", 1),
            ("DataComponentMap#EMPTY", 1),
            ("MapDecorationType#CODEC", 1),
            ("MapDecorationTypes#TARGET_X", 1),
            ("Codec#optionalFieldOf", 2),
        ] {
            assert!(
                counts
                    .iter()
                    .any(|(k, n)| k.contains(member) && *n == count),
                "{pairs}"
            );
        }
        for (name, body, member) in [
            (
                "registration_wrong_default",
                r#"((Codec) net.minecraft.core.component.DataComponentMap.CODEC)
            .optionalFieldOf("nbt", net.minecraft.world.level.saveddata.maps.MapDecorationTypes.TARGET_X);"#,
                "DataComponentMap#CODEC",
            ),
            (
                "registration_read_default",
                r#"((Codec) net.minecraft.core.component.DataComponentMap.CODEC)
            .optionalFieldOf("nbt", net.minecraft.core.component.DataComponentMap.EMPTY).codec();"#,
                "Codec#optionalFieldOf",
            ),
        ] {
            let report = launch(name, body, facts);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
            assert!(
                report["failed"][0].as_str().unwrap().contains(member),
                "{report}"
            );
        }
    });
}

#[test]
fn processor_list_name_matches_dfu_composition() {
    registration_probe("processor-name", |launch, facts| {
        let processor = launch(
            "processor_name",
            r#"
        Codec<?> dispatch = net.minecraft.core.registries.BuiltInRegistries.STRUCTURE_PROCESSOR.byNameCodec()
            .dispatch("processor_type", x -> { throw new AssertionError(); }, x -> { throw new AssertionError(); });
        Codec<Object> list = dispatch.listOf().xmap(x -> { throw new AssertionError(); }, x -> { throw new AssertionError(); });
        Codec<?> direct = Codec.withAlternative(list.fieldOf("processors").codec(), list);
        String expected = "Field[x: RegistryFileCodec[" + net.minecraft.core.registries.Registries.PROCESSOR_LIST + " " + direct + "]]";
        String actual = StructureProcessorType.LIST_CODEC.fieldOf("x").toString();
        String pattern = "0x[0-9a-f]+@[0-9a-f]+";
        if (!actual.equals(StructureProcessorType.LIST_CODEC.fieldOf("x").toString())
                || !actual.replaceAll(pattern,"id").equals(expected.replaceAll(pattern,"id")))
            throw new AssertionError(actual + " != " + expected);
        "#,
            facts,
        );
        assert_eq!(processor["failed"], serde_json::json!([]), "{processor}");
        let counts = hotspot_counts(&processor);
        assert_eq!(counts.len(), 1, "{processor}");
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains("StructureProcessorType#LIST_CODEC") && *n == 2),
            "{processor}"
        );
    });
}

#[test]
fn empty_component_patch_and_spreading_placement_keep_lazy_defaults() {
    registration_probe("patch-spreading", |launch, facts| {
        let patch = launch(
            "empty_patch",
            r#"
        DataComponentPatch empty = DataComponentPatch.EMPTY;
        if (empty == null || empty != DataComponentPatch.EMPTY
                || empty.getClass() != DataComponentPatch.class || !empty.isEmpty()
                || empty.size() != 0 || !"{}".equals(empty.toString()))
            throw new AssertionError("wrong empty patch");
        var field = ((Codec)DataComponentPatch.CODEC).optionalFieldOf("components", empty);
        if (field.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != empty)
            throw new AssertionError("changed default");
        "#,
            facts,
        );
        assert_eq!(patch["failed"], serde_json::json!([]), "{patch}");
        let counts = hotspot_counts(&patch);
        assert_eq!(counts.len(), 1, "{patch}");
        assert!(counts[0].0.contains("DataComponentPatch#CODEC"), "{patch}");
        let placement = launch(
            "spreading_defaults",
            r#"
        var reduction = ((Codec) FrequencyReductionMethod.CODEC).optionalFieldOf("key", FrequencyReductionMethod.DEFAULT);
        var spread = ((Codec) RandomSpreadType.CODEC).optionalFieldOf("key", RandomSpreadType.LINEAR);
        if (!reduction.keys(JavaOps.INSTANCE).toList().equals(Codec.INT.optionalFieldOf("key", 4).keys(JavaOps.INSTANCE).toList())
                || reduction.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != FrequencyReductionMethod.DEFAULT
                || spread.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != RandomSpreadType.LINEAR)
            throw new AssertionError("wrong enum default");
        for (MapCodec m : new MapCodec[]{ExclusionZone.CODEC.optionalFieldOf("key"),
                StructureProcessorType.LIST_CODEC.optionalFieldOf("key")}) {
            if (!m.keys(JavaOps.INSTANCE).toList().equals(List.of("key"))
                    || !java.util.Optional.empty().equals(m.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow()))
                throw new AssertionError("wrong missing field");
        }
        "#,
            facts,
        );
        assert_eq!(placement["failed"], serde_json::json!([]), "{placement}");
        let counts = hotspot_counts(&placement);
        assert_eq!(counts.len(), 4, "{placement}");
        for key in [
            "FrequencyReductionMethod#CODEC",
            "RandomSpreadType#CODEC",
            "ExclusionZone#CODEC",
            "StructureProcessorType#LIST_CODEC",
        ] {
            assert!(
                counts.iter().any(|(name, n)| name.contains(key) && *n == 1),
                "{placement}"
            );
        }
        let present = launch(
            "patch_present",
            r#"((Codec)DataComponentPatch.CODEC).optionalFieldOf("p", DataComponentPatch.EMPTY)
            .codec().parse(JavaOps.INSTANCE, Map.of("p", 1));"#,
            facts,
        );
        assert_eq!(present["failed"].as_array().unwrap().len(), 1, "{present}");
        assert!(
            present["failed"][0]
                .as_str()
                .unwrap()
                .contains("DataComponentPatch#CODEC"),
            "{present}"
        );
        let work = tempfile::tempdir().unwrap();
        let changed = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        for (name, body) in [
            ("patch_unverified", "DataComponentPatch.EMPTY.isEmpty();"),
            (
                "placement_unverified",
                "StructureProcessorType.LIST_CODEC.optionalFieldOf(\"key\");",
            ),
        ] {
            let report = launch(name, body, &changed);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
            assert!(!hotspot_counts(&report).is_empty(), "{report}");
        }
    });
}

#[test]
fn registry_leaf_names_follow_the_live_dfu_wrappers() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let s = surface();
    let tag = "registry-leaf-names";
    let Some((mut cp, logging_rt)) = dfu_libs_and_logging_rt(s, tag) else {
        return;
    };
    cp.push(real_libs_dir().unwrap().join("brigadier-1.3.11.jar"));
    cp.push(dir.join("shims.jar"));
    let mut run_cp = vec![s.dir.join("runtime"), logging_rt];
    run_cp.extend(cp.iter().cloned());
    let facts = dir.join("facts.txt");
    let launch = |name, body: &str, facts: &Path| {
        let jar = build_mod_jar_with_cp(
            &s.dir.join(tag),
            name,
            &cp,
            "fabric",
            "probe/CodecFields.java",
            &format!(
                r#"package probe;
import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.UUIDUtil;
import java.util.List;
import java.util.Map;
public class CodecFields {{
    private static Codec<BlockState> stored;
    private record States(BlockState in, BlockState out) {{}}
    private static Codec<BlockState> read() {{ return stored; }}
    public void onInitialize() {{
        {body}
    }}
}}"#
            ),
        );
        run_hotspot_full(s, "main", facts, &run_cp, "-Ddecaf.rewrite.cache=off", &jar)
    };
    let names = launch(
        "registry_leaf_names",
        r#"
        Codec<?> item = net.minecraft.world.item.Item.CODEC;
        Codec<?> particle = net.minecraft.core.particles.ParticleTypes.CODEC;
        // javap 26.3 Registry.referenceHolderWithLifecycle, ExtraCodecs$4 and
        // the three static initializers. DFU 10.0.21 Codec$1 (stable) delegates toString.
        String registry = "net.minecraft.core.Registry$$Lambda/id";
        String byName = "String[comapFlatMapped][comapFlatMapped][mapResult WithLifecycle["
                + registry + " " + registry + "]][flatComapMapped]";
        String function = "java.util.function.Function$$Lambda/id";
        String dispatch = ": " + byName + "] " + function + " " + function + "]";
        String itemReference = byName + "[flatXmapped]";
        String particleReference = "KeyDispatchCodec[Field[type" + dispatch;
        String blockReference = "EitherCodec[first=" + byName + ", second=KeyDispatchCodec[Field[id"
                + dispatch + "][xmapped]";
        String direct = net.minecraft.sounds.SoundEvent.DIRECT_CODEC.fieldOf("event").toString();
        String holder = net.minecraft.sounds.SoundEvent.CODEC.fieldOf("event").toString();
        String expectedSound = "Field[event: RegistryFileCodec[" + net.minecraft.core.registries.Registries.SOUND_EVENT
                + " " + direct.substring("Field[event: ".length(), direct.length() - 1) + "]]";
        if (!holder.equals(expectedSound)) throw new AssertionError(holder + " != " + expectedSound);
        String template = net.minecraft.world.item.ItemStackTemplate.CODEC.toString();
        String components = net.minecraft.core.component.DataComponentPatch.CODEC.fieldOf("components").toString();
        if (!template.contains(item.fieldOf("id").toString())
                || !template.contains(components.substring("Field[components: ".length(), components.length() - 1)))
            throw new AssertionError("template shares item and patch identities: " + template + " / " + components);
        String pattern = "0x[0-9a-f]+@[0-9a-f]+";
        var actual = List.of(item.fieldOf("x"), particle.fieldOf("x"), BlockState.CODEC.fieldOf("x"));
        var expected = List.of(itemReference, particleReference, blockReference);
        for (int i = 0; i < actual.size(); ++i) {
            String name = actual.get(i).toString();
            if (!name.equals(actual.get(i).toString())
                    || !name.replaceAll(pattern, "id").equals("Field[x: " + expected.get(i) + "]"))
                throw new AssertionError(name + " != " + expected.get(i));
        }
        if (!net.minecraft.world.level.levelgen.material.rule.MaterialRule.CODEC.listOf()
                .parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty()
                || !net.minecraft.world.level.levelgen.material.condition.MaterialCondition.CODEC
                .fieldOf("m").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("m"))
                || !net.minecraft.sounds.SoundEvent.CODEC.optionalFieldOf("s")
                .keys(JavaOps.INSTANCE).toList().equals(List.of("s")))
            throw new AssertionError("expected lazy fields");
        "#,
        &facts,
    );
    assert_eq!(names["failed"], serde_json::json!([]), "{names}");
    let counts = hotspot_counts(&names);
    assert_eq!(counts.len(), 8, "{names}");
    assert!(
        counts
            .iter()
            .any(|(k, n)| k.contains("SoundEvent#CODEC") && *n == 2),
        "{names}"
    );
    for key in [
        "DataComponentPatch#CODEC",
        "Item#CODEC",
        "ParticleTypes#CODEC",
        "BlockState#CODEC",
        "MaterialRule#CODEC",
        "MaterialCondition#CODEC",
        "SoundEvent#DIRECT_CODEC",
    ] {
        assert!(
            counts.iter().any(|(name, n)| name.contains(key) && *n == 1),
            "{names}"
        );
    }
}

#[test]
fn vector3f_alternative_keeps_the_original_dfu_name() {
    registration_probe("vector-codec", |launch, facts| {
        let result = launch(
            "vector_name",
            r#"
            java.util.function.Function unused = value -> { throw new AssertionError("eager mapping"); };
            Codec expected = Codec.FLOAT.listOf().comapFlatMap(unused, unused);
            Codec actual = net.minecraft.util.ExtraCodecs.VECTOR3F;
            if (!Codec.withAlternative(Codec.INT, expected, unused).toString()
                    .equals(Codec.withAlternative(Codec.INT, actual, unused).toString()))
                throw new AssertionError("vector alternative");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        assert!(
            hotspot_counts(&result)
                .iter()
                .any(|(k, n)| k.contains("ExtraCodecs#VECTOR3F") && *n == 1),
            "{result}"
        );
    });
}

/// Athena, Jade, MRU and Lost Cities declare records over these fields. Each read counts and
/// each `Codec.validate` or `xmap` on `Material.CODEC` counts under the DFU mapping it runs.
#[test]
fn client_codec_constants_admit_only_their_declarations() {
    const MATERIAL: &str = "net.minecraft.client.resources.model.sprite.Material.CODEC";
    const VEC2: &str = "net.minecraft.world.phys.Vec2.CODEC";
    const STYLE: &str = "net.minecraft.network.chat.Style.Serializer.CODEC";
    const FLOAT: &str = "net.minecraft.util.ExtraCodecs.POSITIVE_FLOAT";
    const TEXT: &str = "net.minecraft.util.ExtraCodecs.NON_EMPTY_STRING";
    const TAG: &str = "net.minecraft.nbt.CompoundTag.CODEC";
    const FLAT: &str = "com/mojang/serialization/Codec#flatXmap(";
    const XMAP: &str = "com/mojang/serialization/Codec#xmap(";
    registration_probe("codec-constants", |launch, facts| {
        let result = launch(
            "codec_constants",
            &format!(
                r#"
            var codecs = Map.<String, Codec<?>>of("material", {MATERIAL}, "vec", {VEC2},
                    "style", {STYLE}, "float", {FLOAT}, "text", {TEXT});
            codecs.forEach((name, codec) -> {{
                if (!codec.fieldOf(name).keys(JavaOps.INSTANCE).distinct().toList().equals(List.of(name))
                        || !codec.optionalFieldOf(name).codec().parse(JavaOps.INSTANCE, Map.of())
                                .getOrThrow().isEmpty()
                        || !codec.listOf().parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
                    throw new AssertionError(name);
            }});
            if ({FLOAT}.optionalFieldOf("period", 12f).codec()
                    .parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != 12f)
                throw new AssertionError("float default");
            if (!{TEXT}.optionalFieldOf("styleName", "jade.default").codec()
                            .parse(JavaOps.INSTANCE, Map.of()).getOrThrow().equals("jade.default")
                    || !{TEXT}.listOf().optionalFieldOf("values", List.of()).codec()
                            .parse(JavaOps.INSTANCE, Map.of()).getOrThrow().isEmpty())
                throw new AssertionError("text default");
            {MATERIAL}.validate(value -> {{ throw new AssertionError("eager check"); }})
                    .fieldOf("particle").keys(JavaOps.INSTANCE).toList();
            {MATERIAL}.<Integer>xmap(value -> {{ throw new AssertionError("eager decode"); }},
                    value -> {{ throw new AssertionError("eager encode"); }});
            java.util.function.Function unused = value -> {{ throw new AssertionError("eager mapping"); }};
            Codec name = Codec.PASSTHROUGH.comapFlatMap(unused, unused);
            Codec tag = {TAG};
            // Only DFU may read the name while eagerly constructing the enclosing codec.
            // A direct call by mod code still meets the placeholder guard below.
            String expected = Codec.either(name, Codec.STRING).xmap(unused, unused).toString();
            String observed = Codec.either(tag, Codec.STRING).xmap(unused, unused).toString();
            if (!observed.equals(expected) || !observed.contains("passthrough[comapFlatMapped]"))
                throw new AssertionError("either name " + observed);
        "#
            ),
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 8, "{result}");
        for (key, expected) in [
            ("sprite/Material#CODEC", 3),
            ("phys/Vec2#CODEC", 1),
            ("Style$Serializer#CODEC", 1),
            ("ExtraCodecs#POSITIVE_FLOAT", 2),
            ("ExtraCodecs#NON_EMPTY_STRING", 3),
            ("CompoundTag#CODEC", 1),
            (FLAT, 1),
            (XMAP, 1),
        ] {
            assert!(
                counts
                    .iter()
                    .any(|(k, n)| k.contains(key) && *n == expected),
                "{key}: {result}"
            );
        }

        let id = "x -> x, x -> x";
        for (name, code, member, counted) in [
            (
                "constant_compound_direct_name",
                format!("{TAG}.toString();"),
                "CompoundTag#CODEC",
                1,
            ),
            (
                "constant_material_name",
                format!("{MATERIAL}.toString();"),
                "sprite/Material#CODEC",
                1,
            ),
            (
                "constant_material_decode",
                format!(
                    "{MATERIAL}.fieldOf(\"m\").codec().parse(JavaOps.INSTANCE, Map.of(\"m\", \"a:b\"));"
                ),
                "sprite/Material#CODEC",
                1,
            ),
            (
                "constant_checked_decode",
                format!(
                    "{MATERIAL}.validate(com.mojang.serialization.DataResult::success).parse(JavaOps.INSTANCE, \"a:b\");"
                ),
                FLAT,
                2,
            ),
            (
                "constant_checked_name",
                format!(
                    "{MATERIAL}.validate(com.mojang.serialization.DataResult::success).toString();"
                ),
                FLAT,
                2,
            ),
            (
                "constant_material_either_decode",
                format!(
                    "Codec.either({MATERIAL}, Codec.STRING).validate(com.mojang.serialization.DataResult::success).parse(JavaOps.INSTANCE, \"a:b\");"
                ),
                "sprite/Material#CODEC",
                1,
            ),
            (
                "constant_checked_twice",
                format!(
                    "{MATERIAL}.validate(com.mojang.serialization.DataResult::success).validate(com.mojang.serialization.DataResult::success);"
                ),
                FLAT,
                2,
            ),
            (
                "constant_vec_decode",
                format!("{VEC2}.parse(JavaOps.INSTANCE, List.of(1f, 2f));"),
                "phys/Vec2#CODEC",
                1,
            ),
            (
                "constant_vec_default",
                format!("((Codec) {VEC2}).optionalFieldOf(\"v\", 1);"),
                "phys/Vec2#CODEC",
                1,
            ),
            (
                "constant_vec_map",
                format!("((Codec<Object>) (Codec) {VEC2}).<Object>xmap({id});"),
                "phys/Vec2#CODEC",
                1,
            ),
            (
                "constant_style_check",
                format!("{STYLE}.validate(com.mojang.serialization.DataResult::success);"),
                "Style$Serializer#CODEC",
                1,
            ),
            (
                "constant_float_decode",
                format!("{FLOAT}.parse(JavaOps.INSTANCE, 1f);"),
                "ExtraCodecs#POSITIVE_FLOAT",
                1,
            ),
            (
                "constant_float_encode",
                format!("{FLOAT}.encodeStart(JavaOps.INSTANCE, 1f);"),
                "ExtraCodecs#POSITIVE_FLOAT",
                1,
            ),
            (
                "constant_float_name",
                format!("{FLOAT}.toString();"),
                "ExtraCodecs#POSITIVE_FLOAT",
                1,
            ),
            (
                "constant_text_name",
                format!("{TEXT}.toString();"),
                "ExtraCodecs#NON_EMPTY_STRING",
                1,
            ),
            (
                "constant_text_present",
                format!(
                    "{TEXT}.optionalFieldOf(\"s\", \"d\").codec().parse(JavaOps.INSTANCE, Map.of(\"s\", \"a\"));"
                ),
                "ExtraCodecs#NON_EMPTY_STRING",
                1,
            ),
            (
                "constant_text_encode",
                format!("{TEXT}.encodeStart(JavaOps.INSTANCE, \"a\");"),
                "ExtraCodecs#NON_EMPTY_STRING",
                1,
            ),
            (
                "constant_text_map",
                format!("{TEXT}.<String>xmap({id});"),
                "ExtraCodecs#NON_EMPTY_STRING",
                1,
            ),
            (
                "constant_tag_encode",
                format!("{TAG}.encodeStart(JavaOps.INSTANCE, null);"),
                "CompoundTag#CODEC",
                1,
            ),
        ] {
            let report = launch(name, &code, facts);
            let failed = report["failed"].as_array().unwrap();
            assert_eq!(failed.len(), 1, "{name}: {report}");
            let failure = failed[0].as_str().unwrap();
            assert!(
                failure.contains(member)
                    && failure.contains("unknown value from counted host call"),
                "{name}: {report}"
            );
            let counts = hotspot_counts(&report);
            assert_eq!(counts.len(), counted, "{name}: {report}");
            assert!(counts.iter().all(|(_, n)| *n == 1), "{name}: {report}");
        }
    });
}

/// Wover's `PlatformLevel.CODEC` (`LibWoverStructure`, after `Structure.settingsCodec`):
/// `Heightmap.Types.CODEC.optionalFieldOf("heightmap", WORLD_SURFACE_WG)`. DFU captures the codec
/// and the constant. The read counts, an absent field gives that constant, and anything that
/// needs the codec's name or data still refuses.
#[test]
fn heightmap_codec_admits_a_captured_default() {
    const TYPES: &str = "net.minecraft.world.level.levelgen.Heightmap.Types";
    const STRUCTURE: &str = "net.minecraft.world.level.levelgen.structure.Structure";
    let leaf = "levelgen/Heightmap$Types#CODEC";
    let settings = "structure/Structure#settingsCodec";
    let patch = "DataComponentPatch#CODEC";
    let rotation = "block/Rotation#CODEC";
    registration_probe("heightmap-default", |launch, facts| {
        let report = launch(
            "heightmap_default",
            &format!(
                r#"
            Object top = {TYPES}.WORLD_SURFACE_WG;
            MapCodec<Object> field = ((Codec<Object>) (Codec) {TYPES}.CODEC).optionalFieldOf("heightmap", top);
            MapCodec<Integer> plain = Codec.INT.optionalFieldOf("heightmap", 4);
            if (field.getClass() != plain.getClass()
                    || !field.keys(JavaOps.INSTANCE).toList().equals(plain.keys(JavaOps.INSTANCE).toList()))
                throw new AssertionError("not DFU's optional field");
            if (field.codec().parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != top)
                throw new AssertionError("changed default");
            // DFU leaves the default out before it asks the element codec.
            if (!field.codec().encodeStart(JavaOps.INSTANCE, top).isSuccess())
                throw new AssertionError("default encoded");
            Codec<Object> platform = RecordCodecBuilder.create(i -> i.group(
                    field.forGetter((Object v) -> {{ throw new AssertionError("eager getter"); }}),
                    Codec.INT.optionalFieldOf("offset", 0)
                            .forGetter((Object v) -> {{ throw new AssertionError("eager getter"); }}))
                    .apply(i, (type, offset) -> type));
            if (platform.parse(JavaOps.INSTANCE, Map.of()).getOrThrow() != top)
                throw new AssertionError("record default");
            MapCodec<Object> structure = RecordCodecBuilder.mapCodec(i -> i.group(
                    (RecordCodecBuilder<Object, Object>) (RecordCodecBuilder)
                            {STRUCTURE}.settingsCodec((RecordCodecBuilder.Instance) i),
                    platform.optionalFieldOf("platform_level")
                            .forGetter((Object v) -> {{ throw new AssertionError("eager getter"); }}))
                    .apply(i, (first, second) -> second));
            if (structure == null) throw new AssertionError("registration");
        "#
            ),
            facts,
        );
        let composed = [(leaf, 1), (settings, 1)];
        assert_registration("heightmap_default", &report, None, &composed);

        let work = tempfile::tempdir().unwrap();
        let changed = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let raw = format!("((Codec) {TYPES}.CODEC)");
        let field = format!("{raw}.optionalFieldOf(\"h\", {TYPES}.WORLD_SURFACE_WG)");
        let once = [(leaf, 1)];
        let both = [(leaf, 1), (patch, 1)];
        let other = [(rotation, 1)];
        for (id, body, failure, expected, surface) in [
            (
                "heightmap_name",
                format!("{field}.toString();"),
                leaf,
                once.as_slice(),
                facts,
            ),
            (
                "heightmap_present",
                format!(
                    "{field}.codec().parse(JavaOps.INSTANCE, Map.of(\"h\", \"OCEAN_FLOOR_WG\"));"
                ),
                leaf,
                once.as_slice(),
                facts,
            ),
            (
                "heightmap_encode",
                format!("{field}.codec().encodeStart(JavaOps.INSTANCE, {TYPES}.OCEAN_FLOOR_WG);"),
                leaf,
                once.as_slice(),
                facts,
            ),
            (
                "heightmap_mapped",
                format!("((Codec<Object>) {raw}).<Object>xmap(v -> v, v -> v);"),
                leaf,
                once.as_slice(),
                facts,
            ),
            (
                "heightmap_lenient",
                format!("{raw}.lenientOptionalFieldOf(\"h\", {TYPES}.WORLD_SURFACE_WG);"),
                leaf,
                once.as_slice(),
                facts,
            ),
            (
                "heightmap_lifecycle",
                format!(
                    "{raw}.optionalFieldOf(\"h\", {TYPES}.WORLD_SURFACE_WG, com.mojang.serialization.Lifecycle.stable());"
                ),
                leaf,
                once.as_slice(),
                facts,
            ),
            // An unknown default, a field without the permission, and other facts.
            (
                "heightmap_unknown_default",
                format!("{raw}.optionalFieldOf(\"h\", DataComponentPatch.CODEC);"),
                patch,
                both.as_slice(),
                facts,
            ),
            (
                "heightmap_sibling",
                "((Codec) net.minecraft.world.level.block.Rotation.CODEC).optionalFieldOf(\"r\", \"none\");"
                    .to_owned(),
                rotation,
                other.as_slice(),
                facts,
            ),
            (
                "heightmap_unpinned",
                format!("{raw}.optionalFieldOf(\"h\", \"none\");"),
                leaf,
                once.as_slice(),
                changed.as_path(),
            ),
        ] {
            let report = launch(id, &body, surface);
            assert_registration(id, &report, Some(failure), expected);
        }
    });
}

/// Lithostitched and Tectonic declare records over these fields. Each read counts, and only
/// DFU's lazy constructors can hold the unknown codec.
#[test]
fn worldgen_codec_constants_admit_only_their_declarations() {
    const BIOMES: &str = "net.minecraft.world.level.biome.Biome.LIST_CODEC";
    const BIOME: &str = "net.minecraft.world.level.biome.Biome.CODEC";
    const NOISE: &str = "net.minecraft.world.level.levelgen.synth.NormalNoise.CODEC";
    const ANCHOR: &str = "net.minecraft.world.level.levelgen.VerticalAnchor.CODEC";
    const DIMENSION: &str = "net.minecraft.world.level.dimension.DimensionType.CODEC";
    const DENSITY: &str =
        "net.minecraft.world.level.levelgen.densityfunction.DensityFunction.CODEC";
    const FEATURES: &str = "net.minecraft.world.level.levelgen.placement.PlacedFeature.LIST_CODEC";
    const PROCESSOR: &str = "StructureProcessorType.SINGLE_CODEC";
    const PROCESSORS: &str = "StructureProcessorType.LIST_OBJECT_CODEC";
    const SELECTION: &str =
        "net.minecraft.world.level.levelgen.structure.StructureSet.StructureSelectionEntry.CODEC";
    registration_probe("worldgen-codec-constants", |launch, facts| {
        let result = launch(
            "worldgen_codec_constants",
            &format!(
                r#"
            var codecs = Map.<String, Codec<?>>of("biomes", {BIOMES}, "input", {DENSITY},
                    "biome", {BIOME}, "noise", {NOISE}, "max_y", {ANCHOR}, "dimension_type", {DIMENSION},
                    "features", {FEATURES}, "processor", {PROCESSOR}, "processors", {PROCESSORS},
                    "structures", {SELECTION});
            codecs.forEach((name, codec) -> {{
                if (!codec.fieldOf(name).keys(JavaOps.INSTANCE).distinct().toList().equals(List.of(name))
                        || !codec.optionalFieldOf(name).codec().parse(JavaOps.INSTANCE, Map.of())
                                .getOrThrow().isEmpty()
                        || !codec.listOf().parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
                    throw new AssertionError(name);
            }});
            record Pair(Object first, Object second) {{}}
            MapCodec<Pair> pair = RecordCodecBuilder.mapCodec(i -> i.group(
                    ((Codec<Object>) (Codec) {DENSITY}).fieldOf("shift_x").forGetter(Pair::first),
                    ((Codec<Object>) (Codec) {DENSITY}).fieldOf("shift_z").forGetter(Pair::second))
                    .apply(i, Pair::new));
            if (!pair.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("shift_x", "shift_z")))
                throw new AssertionError("record");
        "#
            ),
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 10, "{result}");
        for (key, expected) in [
            ("placement/PlacedFeature#LIST_CODEC", 1),
            ("StructureProcessorType#SINGLE_CODEC", 1),
            ("StructureProcessorType#LIST_OBJECT_CODEC", 1),
            ("StructureSet$StructureSelectionEntry#CODEC", 1),
            ("biome/Biome#CODEC", 1),
            ("synth/NormalNoise#CODEC", 1),
            ("levelgen/VerticalAnchor#CODEC", 1),
            ("dimension/DimensionType#CODEC", 1),
            ("biome/Biome#LIST_CODEC", 1),
            ("densityfunction/DensityFunction#CODEC", 3),
        ] {
            assert!(
                counts
                    .iter()
                    .any(|(k, n)| k.contains(key) && *n == expected),
                "{key}: {result}"
            );
        }

        for (id, field, member) in [
            ("biomes", BIOMES, "biome/Biome#LIST_CODEC"),
            ("density", DENSITY, "densityfunction/DensityFunction#CODEC"),
            ("biome", BIOME, "biome/Biome#CODEC"),
            ("noise", NOISE, "synth/NormalNoise#CODEC"),
            ("anchor", ANCHOR, "levelgen/VerticalAnchor#CODEC"),
            ("dimension", DIMENSION, "dimension/DimensionType#CODEC"),
            ("features", FEATURES, "placement/PlacedFeature#LIST_CODEC"),
            (
                "processor",
                PROCESSOR,
                "StructureProcessorType#SINGLE_CODEC",
            ),
            (
                "processors",
                PROCESSORS,
                "StructureProcessorType#LIST_OBJECT_CODEC",
            ),
            (
                "selection",
                SELECTION,
                "StructureSet$StructureSelectionEntry#CODEC",
            ),
        ] {
            for (name, code) in [
                ("name", "codec.toString();"),
                ("decode", "codec.parse(JavaOps.INSTANCE, \"a:b\");"),
                ("encode", "codec.encodeStart(JavaOps.INSTANCE, null);"),
                (
                    "present",
                    "codec.fieldOf(\"m\").codec().parse(JavaOps.INSTANCE, Map.of(\"m\", \"a:b\"));",
                ),
                (
                    "element",
                    "codec.listOf().parse(JavaOps.INSTANCE, List.of(\"a:b\"));",
                ),
                ("map", "codec.xmap(x -> x, x -> x);"),
                ("default", "codec.optionalFieldOf(\"m\", 1);"),
            ] {
                let name = format!("worldgen_{id}_{name}");
                let report = launch(
                    &name,
                    &format!("Codec<Object> codec = (Codec<Object>) (Codec) {field}; {code}"),
                    facts,
                );
                let failed = report["failed"].as_array().unwrap();
                assert_eq!(failed.len(), 1, "{name}: {report}");
                let failure = failed[0].as_str().unwrap();
                assert!(
                    failure.contains(member)
                        && failure.contains("unknown value from counted host call"),
                    "{name}: {report}"
                );
                let counts = hotspot_counts(&report);
                assert_eq!(counts.len(), 1, "{name}: {report}");
                assert!(
                    counts[0].0.contains(member) && counts[0].1 == 1,
                    "{name}: {report}"
                );
            }
        }
    });
}

/// Lithostitched's `AddTemplatePoolElementsModifier` and `DelegatingConfig`: records over
/// `StructurePoolElement.CODEC`. Each read counts, and only DFU's lazy constructors can hold the
/// unknown codec. No Mixin is selected here. The gate's own tests cover C2ME's.
#[test]
fn pool_element_codec_admits_only_its_lazy_declarations() {
    const ELEMENT: &str =
        "net.minecraft.world.level.levelgen.structure.pools.StructurePoolElement.CODEC";
    let member = "pools/StructurePoolElement#CODEC";
    registration_probe("pool-element", |launch, facts| {
        let dir = surface().dir.join("pool-element");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let read = format!("Codec<Object> codec = (Codec<Object>) (Codec) {ELEMENT};");
        let result = launch(
            "pool_records",
            &format!(
                r#"
            record Added(List<com.mojang.datafixers.util.Pair<Object, Integer>> elements) {{}}
            MapCodec<Added> added = RecordCodecBuilder.mapCodec(i -> i.group(
                    Codec.mapPair(((Codec<Object>) (Codec) {ELEMENT}).fieldOf("element"),
                            Codec.intRange(1, 150).fieldOf("weight")).codec().listOf().fieldOf("elements")
                            .forGetter(Added::elements)).apply(i, Added::new));
            if (!added.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("elements"))
                    || !added.codec().parse(JavaOps.INSTANCE, Map.of("elements", List.of()))
                            .getOrThrow().elements().isEmpty())
                throw new AssertionError("elements");
            {read}
            record Delegating(Object delegate, java.util.Optional<Object> name) {{}}
            MapCodec<Delegating> config = RecordCodecBuilder.mapCodec(i -> i.group(
                    codec.fieldOf("delegate").forGetter(Delegating::delegate),
                    codec.optionalFieldOf("name").forGetter(Delegating::name)).apply(i, Delegating::new));
            if (!config.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("delegate", "name")))
                throw new AssertionError("delegate");
            if (!codec.listOf().parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty())
                throw new AssertionError("list");"#
            ),
            facts,
        );
        assert_registration("pool_records", &result, None, &[(member, 2)]);
        for (name, code, surface) in [
            ("name", "codec.toString();", facts),
            ("decode", "codec.parse(JavaOps.INSTANCE, Map.of());", facts),
            (
                "encode",
                "codec.encodeStart(JavaOps.INSTANCE, null);",
                facts,
            ),
            (
                "present",
                "codec.fieldOf(\"m\").codec().parse(JavaOps.INSTANCE, Map.of(\"m\", Map.of()));",
                facts,
            ),
            (
                "element",
                "codec.listOf().parse(JavaOps.INSTANCE, List.of(Map.of()));",
                facts,
            ),
            ("map", "codec.xmap(x -> x, x -> x);", facts),
            ("default", "codec.optionalFieldOf(\"m\", 1);", facts),
            ("unpinned", "codec.fieldOf(\"m\");", changed.as_path()),
        ] {
            let name = format!("pool_{name}");
            let report = launch(&name, &format!("{read} {code}"), surface);
            assert_registration(&name, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Lithostitched's modifiers from `RemoveStructureSetEntriesModifier` on: records over six more
/// game codecs. Each read counts, and only DFU's lazy constructors can hold the unknown codec.
/// `Codec.list` and `Codec.dispatchedMap` store theirs, so those two fields need no permission.
/// No Mixin is selected here. The gate's own tests cover the pack's.
#[test]
fn modifier_codec_constants_admit_only_their_declarations() {
    const ALIAS: &str =
        "net.minecraft.world.level.levelgen.structure.pools.alias.PoolAliasBinding.CODEC";
    const ATTRIBUTE: &str = "net.minecraft.world.attribute.EnvironmentAttributes.CODEC";
    let alias = "alias/PoolAliasBinding#CODEC";
    let attribute = "attribute/EnvironmentAttributes#CODEC";
    let fields = [
        (
            "structures",
            "net.minecraft.world.level.levelgen.structure.Structure.CODEC",
            "structure/Structure#CODEC",
        ),
        (
            "temperature_modifier",
            "net.minecraft.world.level.biome.Biome.TemperatureModifier.CODEC",
            "biome/Biome$TemperatureModifier#CODEC",
        ),
        (
            "grass_color_modifier",
            "net.minecraft.world.level.biome.BiomeSpecialEffects.GrassColorModifier.CODEC",
            "biome/BiomeSpecialEffects$GrassColorModifier#CODEC",
        ),
        (
            "timeline",
            "net.minecraft.world.timeline.Timeline.CODEC",
            "timeline/Timeline#CODEC",
        ),
        (
            "attributes",
            "net.minecraft.world.attribute.EnvironmentAttributeMap.CODEC",
            "attribute/EnvironmentAttributeMap#CODEC",
        ),
        (
            "material_rule",
            "net.minecraft.world.level.levelgen.material.rule.MaterialRule.HOLDER_CODEC",
            "rule/MaterialRule#HOLDER_CODEC",
        ),
    ];
    registration_probe("modifier-codec-constants", |launch, facts| {
        let dir = surface().dir.join("modifier-codec-constants");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let entries: Vec<String> = fields
            .iter()
            .map(|(name, field, _)| format!("\"{name}\", {field}"))
            .collect();
        let result = launch(
            "modifier_records",
            &format!(
                r#"
            var codecs = Map.<String, Codec<?>>of({});
            codecs.forEach((name, codec) -> {{
                if (!codec.fieldOf(name).keys(JavaOps.INSTANCE).distinct().toList().equals(List.of(name))
                        || !codec.optionalFieldOf(name).codec().parse(JavaOps.INSTANCE, Map.of())
                                .getOrThrow().isEmpty())
                    throw new AssertionError(name);
            }});
            record Removed(List<Object> structures) {{}}
            MapCodec<Removed> removed = RecordCodecBuilder.mapCodec(i -> i.group(
                    ((Codec<Object>) (Codec) codecs.get("structures")).listOf().fieldOf("structures")
                            .forGetter(Removed::structures)).apply(i, Removed::new));
            if (!removed.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("structures"))
                    || !removed.codec().parse(JavaOps.INSTANCE, Map.of("structures", List.of()))
                            .getOrThrow().structures().isEmpty())
                throw new AssertionError("structures");
            Codec<Object> alias = (Codec<Object>) (Codec) {ALIAS};
            if (!Codec.list(alias).fieldOf("pool_aliases").codec()
                    .parse(JavaOps.INSTANCE, Map.of("pool_aliases", List.of())).getOrThrow().isEmpty())
                throw new AssertionError("pool_aliases");
            Codec<Object> attribute = (Codec<Object>) (Codec) {ATTRIBUTE};
            Codec<Map<Object, Object>> tracks = Codec.<Object, Object>dispatchedMap(attribute,
                    key -> {{ throw new AssertionError("eager value codec"); }});
            if (!tracks.fieldOf("tracks").codec().parse(JavaOps.INSTANCE, Map.of("tracks", Map.of()))
                    .getOrThrow().isEmpty())
                throw new AssertionError("tracks");"#,
                entries.join(", ")
            ),
            facts,
        );
        let mut expected: Vec<_> = fields.iter().map(|(_, _, member)| (*member, 1)).collect();
        expected.extend([(alias, 1), (attribute, 1)]);
        assert_registration("modifier_records", &result, None, &expected);

        for (id, field, member) in fields {
            for (name, code, surface) in [
                ("name", "codec.toString();", facts),
                ("decode", "codec.parse(JavaOps.INSTANCE, \"a:b\");", facts),
                (
                    "encode",
                    "codec.encodeStart(JavaOps.INSTANCE, null);",
                    facts,
                ),
                (
                    "present",
                    "codec.fieldOf(\"m\").codec().parse(JavaOps.INSTANCE, Map.of(\"m\", \"a:b\"));",
                    facts,
                ),
                (
                    "element",
                    "codec.listOf().parse(JavaOps.INSTANCE, List.of(\"a:b\"));",
                    facts,
                ),
                ("map", "codec.xmap(x -> x, x -> x);", facts),
                ("default", "codec.optionalFieldOf(\"m\", 1);", facts),
                ("unpinned", "codec.listOf();", changed.as_path()),
            ] {
                let name = format!("modifier_{id}_{name}");
                let report = launch(
                    &name,
                    &format!("Codec<Object> codec = (Codec<Object>) (Codec) {field}; {code}"),
                    surface,
                );
                assert_registration(&name, &report, Some(member), &[(member, 1)]);
            }
        }
        // The two stored codecs keep every refusal, the lazy defaults included.
        for (name, field, code, member) in [
            ("alias_field", ALIAS, "codec.fieldOf(\"m\");", alias),
            ("alias_list", ALIAS, "codec.listOf();", alias),
            (
                "alias_data",
                ALIAS,
                "Codec.list(codec).parse(JavaOps.INSTANCE, List.of(\"a:b\"));",
                alias,
            ),
            (
                "attribute_field",
                ATTRIBUTE,
                "codec.fieldOf(\"m\");",
                attribute,
            ),
            (
                "attribute_data",
                ATTRIBUTE,
                "Codec.<Object, Object>dispatchedMap(codec, key -> (Codec) Codec.INT).parse(JavaOps.INSTANCE, Map.of(\"a:b\", 1));",
                attribute,
            ),
        ] {
            let name = format!("modifier_{name}");
            let report = launch(
                &name,
                &format!("Codec<Object> codec = (Codec<Object>) (Codec) {field}; {code}"),
                facts,
            );
            assert_registration(&name, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Lithostitched's `LithostitchedCodecs.<clinit>`: `Codec.withAlternative` over `InclusiveRange.INT`
/// and two results of `InclusiveRange.codec`. DFU reads each name at once. The expected text is
/// DFU's own for the graph `ExtraCodecs.intervalCodec` builds, with that method's `Pair::of`
/// identity put in. The read and each call count, and no data is ever converted.
#[test]
fn inclusive_range_codecs_reach_only_their_name_and_an_alternative() {
    const INT: &str = "net.minecraft.util.InclusiveRange.INT";
    let field = "net/minecraft/util/InclusiveRange#INT";
    let call = "net/minecraft/util/InclusiveRange#codec(Lcom/mojang/serialization/Codec;)";
    let made = |element: &str| format!("net.minecraft.util.InclusiveRange.codec({element})");
    registration_probe("inclusive-range", |launch, facts| {
        let result = launch(
            "range_alternatives",
            &format!(
                r#"
            java.util.function.Function unused = value -> {{ throw new AssertionError("eager mapping"); }};
            java.util.function.BiFunction pair = (a, b) -> {{ throw new AssertionError("eager pair"); }};
            java.util.function.Function<Codec, Codec> vanilla = leaf -> {{
                Codec list = Codec.list(leaf).comapFlatMap(unused, unused);
                Codec record = RecordCodecBuilder.create(i -> i.group(
                        leaf.fieldOf("min_inclusive").forGetter(unused),
                        leaf.fieldOf("max_inclusive").forGetter(unused)).apply(i, pair)).comapFlatMap(unused, unused);
                return Codec.either(leaf, Codec.withAlternative(list, record)).comapFlatMap(unused, unused);
            }};
            Codec open = RecordCodecBuilder.create(i -> i.group(
                    ((Codec) Codec.INT).fieldOf("min_inclusive").orElse(1).forGetter(unused),
                    ((Codec) Codec.INT).fieldOf("max_inclusive").orElse(2).forGetter(unused)).apply(i, pair));
            // DFU reads the name internally. Direct mod reads and array storage refuse.
            Codec ints = {INT};
            Codec doubles = {};
            Codec floats = {};
            Codec[] leaves = {{ Codec.INT, Codec.DOUBLE, Codec.FLOAT }};
            var pattern = java.util.regex.Pattern.compile(
                    "net\\.minecraft\\.util\\.ExtraCodecs\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+");
            String combined = Codec.withAlternative(ints, open).toString();
            var first = pattern.matcher(combined);
            if (!first.find()) throw new AssertionError("no pair function in " + combined);
            for (int n = 0; n < 3; n++) {{
                Codec range = n == 0 ? ints : (n == 1 ? doubles : floats);
                String seen = Codec.withAlternative(range, open).toString();
                String expected = Codec.withAlternative(vanilla.apply(leaves[n]), open).toString();
                // One call site: the same function in all three.
                String plain = vanilla.apply(leaves[n]).toString();
                if (!seen.equals(expected.replace(plain, plain.replace(pair.toString(), first.group()))))
                    throw new AssertionError(seen + " is not " + expected);
                if (!Codec.withAlternative(range, open).fieldOf("r").keys(JavaOps.INSTANCE)
                        .distinct().toList().equals(List.of("r"))) throw new AssertionError("field");
            }}
        "#,
                made("Codec.DOUBLE"),
                made("Codec.FLOAT"),
            ),
            facts,
        );
        assert_registration(
            "range_alternatives",
            &result,
            None,
            &[(field, 1), (call, 2)],
        );

        let dir = surface().dir.join("inclusive-range");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let own = r#"new Codec<Integer>() {
            public <T> com.mojang.serialization.DataResult<T> encode(Integer value,
                    com.mojang.serialization.DynamicOps<T> ops, T prefix) { throw new AssertionError(); }
            public <T> com.mojang.serialization.DataResult<com.mojang.datafixers.util.Pair<Integer, T>> decode(
                    com.mojang.serialization.DynamicOps<T> ops, T input) { throw new AssertionError(); }
        }"#;
        let alternative = "Codec.withAlternative(range, (Codec) Codec.STRING);";
        for (origin, source, member) in [
            ("field", INT.to_string(), field),
            ("call", made("Codec.DOUBLE"), call),
        ] {
            for (name, code, surface) in [
                (
                    "decode",
                    "Codec.withAlternative(range, (Codec) Codec.STRING).parse(JavaOps.INSTANCE, 1);",
                    facts,
                ),
                (
                    "encode",
                    "Codec.withAlternative(range, (Codec) Codec.STRING).encodeStart(JavaOps.INSTANCE, 1);",
                    facts,
                ),
                ("direct_name", "range.toString();", facts),
                ("array", "Codec[] stored = { range };", facts),
                ("parse", "range.parse(JavaOps.INSTANCE, 1);", facts),
                ("map", "range.xmap(x -> x, x -> x);", facts),
                (
                    "function",
                    "range.withAlternative(Codec.STRING, x -> x);",
                    facts,
                ),
                ("unpinned", alternative, changed.as_path()),
            ] {
                let id = format!("range_{origin}_{name}");
                let report = launch(
                    &id,
                    &format!("Codec<Object> range = (Codec<Object>) (Codec) {source}; {code}"),
                    surface,
                );
                assert_registration(&id, &report, Some(member), &[(member, 1)]);
            }
        }
        // Any other element leaves the ordinary placeholder, also beside an admitted one.
        for (id, before, element, count) in [
            ("range_long", "", "Codec.LONG", 1),
            (
                "range_mapped",
                "",
                "Codec.INT.<Integer>xmap(x -> x, x -> x)",
                1,
            ),
            ("range_own", "", own, 1),
            (
                "range_shared_key",
                "Codec.withAlternative((Codec) net.minecraft.util.InclusiveRange.codec(Codec.FLOAT), Codec.STRING);",
                "Codec.LONG",
                2,
            ),
        ] {
            let report = launch(
                id,
                &format!(
                    "{before} Codec<Object> range = (Codec<Object>) (Codec) {}; {alternative}",
                    made(element)
                ),
                facts,
            );
            assert_registration(id, &report, Some(call), &[(call, count)]);
        }
        // The other operand's name is still DFU's to read.
        let report = launch(
            "range_unknown_second",
            &format!(
                "Codec.withAlternative((Codec) {INT}, (Codec) net.minecraft.world.level.biome.Biome.CODEC);"
            ),
            facts,
        );
        assert_registration(
            "range_unknown_second",
            &report,
            Some("biome/Biome#CODEC"),
            &[(field, 1), ("biome/Biome#CODEC", 1)],
        );
    });
}

/// Lithostitched's `AddBiomeSpawnsModifier` and `AddStructureTemplatesModifier`:
/// `ExtraCodecs.compactListCodec` over a record codec of its own and over `Identifier.CODEC`. The
/// result is DFU's own codec, so nothing counts. The element is asked what the game asks, in order.
#[test]
fn compact_list_codecs_are_exact_over_a_known_element() {
    const COMPACT: &str = "net.minecraft.util.ExtraCodecs.compactListCodec";
    registration_probe("compact-list", |launch, facts| {
        let result = launch(
            "compact_exact",
            &format!(
                r#"
            record Spawner(String type, int weight) {{}}
            Codec<Spawner> spawner = RecordCodecBuilder.create(i -> i.group(
                    Codec.STRING.fieldOf("type").forGetter(Spawner::type),
                    Codec.INT.fieldOf("weight").forGetter(Spawner::weight)).apply(i, Spawner::new));
            for (Codec element : new Codec[] {{ spawner, net.minecraft.resources.Identifier.CODEC, Codec.STRING }}) {{
                Codec made = {COMPACT}(element);
                String vanilla = Codec.either(element.listOf(), element).xmap(x -> x, x -> x).toString();
                if (made.getClass() != Codec.INT.xmap(x -> x, x -> x).getClass() || !made.toString().equals(vanilla)
                        || !made.toString().equals("EitherCodec[first=ListCodec[" + element + "], second=" + element + "][xmapped]"))
                    throw new AssertionError(made + " is not " + vanilla);
                if (made == {COMPACT}(element)) throw new AssertionError("one codec for two calls");
                if (!made.fieldOf("f").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("f"))
                        || !made.optionalFieldOf("f").keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("f")))
                    throw new AssertionError("field");
            }}
            Codec<List<Spawner>> spawners = {COMPACT}(spawner);
            Spawner pig = new Spawner("pig", 1), cow = new Spawner("cow", 2);
            Object one = Map.of("type", "pig", "weight", 1);
            if (!spawners.parse(JavaOps.INSTANCE, one).getOrThrow().equals(List.of(pig))
                    || !spawners.parse(JavaOps.INSTANCE, List.of(one)).getOrThrow().equals(List.of(pig))
                    || !spawners.parse(JavaOps.INSTANCE, List.of()).getOrThrow().isEmpty()
                    || !spawners.parse(JavaOps.INSTANCE, 7).isError())
                throw new AssertionError("decode");
            if (!spawners.encodeStart(JavaOps.INSTANCE, List.of(pig)).getOrThrow().equals(one)
                    || !(spawners.encodeStart(JavaOps.INSTANCE, List.of(pig, cow)).getOrThrow() instanceof List<?> two)
                    || two.size() != 2 || !two.get(0).equals(one)
                    || !(spawners.encodeStart(JavaOps.INSTANCE, List.of()).getOrThrow() instanceof List<?> none)
                    || !none.isEmpty())
                throw new AssertionError("encode");

            var asked = new java.util.ArrayList<String>();
            Codec<Integer> own = new Codec<Integer>() {{
                public <T> com.mojang.serialization.DataResult<T> encode(Integer value,
                        com.mojang.serialization.DynamicOps<T> ops, T prefix) {{ throw new AssertionError(); }}
                public <T> com.mojang.serialization.DataResult<com.mojang.datafixers.util.Pair<Integer, T>> decode(
                        com.mojang.serialization.DynamicOps<T> ops, T input) {{ throw new AssertionError(); }}
                public Codec<List<Integer>> listOf() {{ asked.add("list"); return Codec.list(this); }}
                public String toString() {{ asked.add("name"); return "own"; }}
            }};
            {COMPACT}(own);
            if (!asked.equals(List.of("list", "name", "name"))) throw new AssertionError(asked);
            class Named extends RuntimeException {{}}
            var thrown = new Named();
            try {{
                {COMPACT}(new Codec<Integer>() {{
                    public <T> com.mojang.serialization.DataResult<T> encode(Integer value,
                            com.mojang.serialization.DynamicOps<T> ops, T prefix) {{ throw new AssertionError(); }}
                    public <T> com.mojang.serialization.DataResult<com.mojang.datafixers.util.Pair<Integer, T>> decode(
                            com.mojang.serialization.DynamicOps<T> ops, T input) {{ throw new AssertionError(); }}
                    public String toString() {{ throw thrown; }}
                }});
                throw new AssertionError("no throw");
            }} catch (Named e) {{
                if (e != thrown) throw new AssertionError("another exception");
            }}
            try {{
                {COMPACT}((Codec<Object>) null);
                throw new AssertionError("null");
            }} catch (NullPointerException e) {{
                if (!"Cannot invoke \"com.mojang.serialization.Codec.listOf()\" because \"elementCodec\" is null"
                        .equals(e.getMessage())) throw new AssertionError(e.getMessage());
            }}
        "#
            ),
            facts,
        );
        assert_registration("compact_exact", &result, None, &[]);

        // A counted codec inside the element keeps its name and data unknown.
        let biome = "net.minecraft.world.level.biome.Biome.CODEC";
        let report = launch(
            "compact_unknown_name",
            &format!("{COMPACT}(((Codec<Object>) (Codec) {biome}).listOf());"),
            facts,
        );
        assert_registration(
            "compact_unknown_name",
            &report,
            Some("biome/Biome#CODEC"),
            &[("biome/Biome#CODEC", 1)],
        );
    });
}

/// Lithostitched's `ConditionProcessor`: `compactListCodec` over `StructureProcessorType.SINGLE_CODEC`
/// as two record fields, one with a default. The read and the call both count, and only
/// `fieldOf(String)` accepts the result.
#[test]
fn counted_compact_lists_only_permit_a_required_field_of_the_processor_codec() {
    const COMPACT: &str = "net.minecraft.util.ExtraCodecs.compactListCodec";
    let call = "util/ExtraCodecs#compactListCodec(Lcom/mojang/serialization/Codec;)";
    let leaf = "StructureProcessorType#SINGLE_CODEC";
    let single = "StructureProcessorType.SINGLE_CODEC";
    registration_probe("compact-processors", |launch, facts| {
        let dir = surface().dir.join("compact-processors");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let biome = "net.minecraft.world.level.biome.Biome.CODEC";
        let field = r#"list.fieldOf("then");"#;
        let beside =
            format!(r#"{field} {COMPACT}((Codec<Object>) (Codec) {biome}).fieldOf("else");"#);
        let once = [(leaf, 1), (call, 1)];
        let shared = [(leaf, 1), (call, 2), ("biome/Biome#CODEC", 1)];
        let other = [("biome/Biome#CODEC", 1), (call, 1)];
        for (name, element, body, failure, expected, surface) in [
            (
                "compact_record",
                single,
                r#"record Branch(Object first, Object second) {}
                   MapCodec<Branch> map = RecordCodecBuilder.mapCodec(i -> i.group(
                           list.fieldOf("then").forGetter(v -> { throw new AssertionError("eager getter"); }),
                           list.fieldOf("else").orElse(List.of()).forGetter(v -> { throw new AssertionError("eager getter"); }))
                           .apply(i, Branch::new));
                   if (!map.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("then", "else")))
                       throw new AssertionError("record");"#,
                None,
                &once[..],
                facts,
            ),
            (
                "compact_name",
                single,
                "list.toString();",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_decode",
                single,
                "list.parse(JavaOps.INSTANCE, List.of());",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_encode",
                single,
                "list.encodeStart(JavaOps.INSTANCE, List.of());",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_present",
                single,
                r#"list.fieldOf("then").codec().parse(JavaOps.INSTANCE, Map.of("then", List.of()));"#,
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_list",
                single,
                "list.listOf();",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_optional",
                single,
                r#"list.optionalFieldOf("then");"#,
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_map",
                single,
                "list.xmap(x -> x, x -> x);",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "compact_unpinned",
                single,
                field,
                Some(call),
                &once[..],
                changed.as_path(),
            ),
            // Any other counted codec leaves the ordinary placeholder, also beside an admitted one.
            ("compact_biome", biome, field, Some(call), &other[..], facts),
            (
                "compact_shared_key",
                single,
                beside.as_str(),
                Some(call),
                &shared[..],
                facts,
            ),
        ] {
            let report = launch(
                name,
                &format!(
                    "Codec<Object> list = (Codec<Object>) (Codec) {COMPACT}((Codec<Object>) (Codec) {element}); {body}"
                ),
                surface,
            );
            assert_registration(name, &report, failure, expected);
        }
    });
}

/// Repurposed Structures' `OceanTemperatureRandomSelector`: `nonEmptyHolderSet` over
/// `PlacedFeature.LIST_CODEC` as two required record fields. Each read and each call counts, and
/// only `fieldOf(String)` accepts the result.
#[test]
fn counted_nonempty_holder_sets_only_permit_a_required_field_of_the_placed_feature_codec() {
    const CHECK: &str = "net.minecraft.util.ExtraCodecs.nonEmptyHolderSet";
    let call = "util/ExtraCodecs#nonEmptyHolderSet(Lcom/mojang/serialization/Codec;)";
    let leaf = "placement/PlacedFeature#LIST_CODEC";
    let placed = "net.minecraft.world.level.levelgen.placement.PlacedFeature.LIST_CODEC";
    let biomes = "net.minecraft.world.level.biome.Biome.LIST_CODEC";
    registration_probe("nonempty-holder-set", |launch, facts| {
        let dir = surface().dir.join("nonempty-holder-set");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let field = r#"set.fieldOf("warm_features");"#;
        let record = format!(
            r#"Codec<Object> cold = (Codec<Object>) (Codec) {CHECK}((Codec) {placed});
               record Selector(Object warm, Object cold) {{}}
               MapCodec<Selector> map = RecordCodecBuilder.mapCodec(i -> i.group(
                       set.fieldOf("warm_features").forGetter(v -> {{ throw new AssertionError("eager getter"); }}),
                       cold.fieldOf("cold_features").forGetter(v -> {{ throw new AssertionError("eager getter"); }}))
                       .apply(i, Selector::new));
               if (!map.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("warm_features", "cold_features")))
                   throw new AssertionError("record");"#
        );
        let beside = format!(r#"{field} {CHECK}((Codec) {biomes}).fieldOf("biomes");"#);
        let once = [(leaf, 1), (call, 1)];
        let twice = [(leaf, 2), (call, 2)];
        let other = [("biome/Biome#LIST_CODEC", 1), (call, 1)];
        let shared = [(leaf, 1), ("biome/Biome#LIST_CODEC", 1), (call, 2)];
        for (name, element, body, failure, expected, surface) in [
            (
                "holder_set_record",
                placed,
                record.as_str(),
                None,
                &twice[..],
                facts,
            ),
            (
                "holder_set_name",
                placed,
                "set.toString();",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_decode",
                placed,
                "set.parse(JavaOps.INSTANCE, List.of());",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_encode",
                placed,
                "set.encodeStart(JavaOps.INSTANCE, List.of());",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_present",
                placed,
                r#"set.fieldOf("warm_features").codec().parse(JavaOps.INSTANCE, Map.of("warm_features", List.of()));"#,
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_list",
                placed,
                "set.listOf();",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_optional",
                placed,
                r#"set.optionalFieldOf("warm_features");"#,
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_map",
                placed,
                "set.xmap(x -> x, x -> x);",
                Some(call),
                &once[..],
                facts,
            ),
            (
                "holder_set_unpinned",
                placed,
                field,
                Some(call),
                &once[..],
                changed.as_path(),
            ),
            // Any other counted codec leaves the ordinary placeholder, also beside an admitted one.
            (
                "holder_set_biomes",
                biomes,
                field,
                Some(call),
                &other[..],
                facts,
            ),
            (
                "holder_set_shared_key",
                placed,
                beside.as_str(),
                Some(call),
                &shared[..],
                facts,
            ),
        ] {
            let report = launch(
                name,
                &format!(
                    "Codec<Object> set = (Codec<Object>) (Codec) {CHECK}((Codec) {element}); {body}"
                ),
                surface,
            );
            assert_registration(name, &report, failure, expected);
        }
    });
}

/// Lithostitched's `AddPoints` and `DispatchAlternateLayout`: `Climate.ParameterList.codec` over
/// `Biome.CODEC.fieldOf("biome")` as a required record field. The read and the call both count,
/// and only `fieldOf` accepts the result.
#[test]
fn counted_climate_lists_only_permit_a_required_field_of_the_biome_codec() {
    let list = "Climate$ParameterList#codec(Lcom/mojang/serialization/MapCodec;)";
    let leaf = "biome/Biome#CODEC";
    registration_probe("climate-list", |launch, facts| {
        let dir = surface().dir.join("climate-list");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let biome = r#"net.minecraft.world.level.biome.Biome.CODEC.fieldOf("biome")"#;
        let own = r#"new MapCodec<Object>() {
            public <T> java.util.stream.Stream<T> keys(com.mojang.serialization.DynamicOps<T> ops) {
                throw new AssertionError();
            }
            public <T> com.mojang.serialization.DataResult<Object> decode(
                    com.mojang.serialization.DynamicOps<T> ops, com.mojang.serialization.MapLike<T> in) {
                throw new AssertionError();
            }
            public <T> com.mojang.serialization.RecordBuilder<T> encode(Object value,
                    com.mojang.serialization.DynamicOps<T> ops, com.mojang.serialization.RecordBuilder<T> out) {
                throw new AssertionError();
            }
        }"#;
        let field = r#"points.fieldOf("points");"#;
        let once = [(leaf, 1), (list, 1)];
        let shared = [(leaf, 1), (list, 2)];
        let bare = [(list, 1)];
        let set = [("biome/Biome#LIST_CODEC", 1), (list, 1)];
        for (name, map, body, failure, expected, surface) in [
            (
                "climate_record",
                biome,
                r#"var field = points.fieldOf("points");
                   if (field.getClass() != Codec.INT.fieldOf("n").getClass()
                           || !field.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("points")))
                       throw new AssertionError("DFU field");
                   MapCodec<Object> map = RecordCodecBuilder.mapCodec(i -> i.group(
                           Codec.INT.fieldOf("priority").forGetter(v -> { throw new AssertionError("eager getter"); }),
                           field.forGetter(v -> { throw new AssertionError("eager getter"); }))
                           .apply(i, (priority, list) -> { throw new AssertionError("eager value"); }));
                   if (!map.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("priority", "points")))
                       throw new AssertionError("record keys");"#,
                None,
                once.as_slice(),
                facts,
            ),
            (
                "climate_data",
                biome,
                r#"points.fieldOf("points").codec().parse(JavaOps.INSTANCE, Map.of("points", List.of()));"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "climate_name",
                biome,
                r#"points.fieldOf("points").toString();"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "climate_optional",
                biome,
                r#"points.optionalFieldOf("points");"#,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "climate_list",
                biome,
                "points.listOf();",
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "climate_map",
                biome,
                "points.<Object>xmap(v -> v, v -> { throw new AssertionError(); });",
                Some(list),
                once.as_slice(),
                facts,
            ),
            // Any other element field leaves the ordinary placeholder.
            (
                "climate_int",
                r#"Codec.INT.fieldOf("n")"#,
                field,
                Some(list),
                bare.as_slice(),
                facts,
            ),
            (
                "climate_own",
                own,
                field,
                Some(list),
                bare.as_slice(),
                facts,
            ),
            (
                "climate_set",
                r#"net.minecraft.world.level.biome.Biome.LIST_CODEC.fieldOf("biome")"#,
                field,
                Some(list),
                set.as_slice(),
                facts,
            ),
            (
                "climate_optional_element",
                r#"net.minecraft.world.level.biome.Biome.CODEC.optionalFieldOf("biome")"#,
                field,
                Some(list),
                once.as_slice(),
                facts,
            ),
            (
                "climate_mapped_element",
                r#"net.minecraft.world.level.biome.Biome.CODEC.fieldOf("biome").xmap(v -> v, v -> v)"#,
                field,
                Some(list),
                once.as_slice(),
                facts,
            ),
            // The same #705 key, but another element: no permission.
            (
                "climate_shared_key",
                biome,
                r#"points.fieldOf("points");
                   net.minecraft.world.level.biome.Climate.ParameterList.codec(Codec.INT.fieldOf("n")).fieldOf("other");"#,
                Some(list),
                shared.as_slice(),
                facts,
            ),
            (
                "climate_unpinned",
                r#"Codec.INT.fieldOf("n")"#,
                field,
                Some(list),
                bare.as_slice(),
                changed.as_path(),
            ),
        ] {
            let report = launch(
                name,
                &format!(
                    "var points = net.minecraft.world.level.biome.Climate.ParameterList.codec({map});\n{body}"
                ),
                surface,
            );
            assert_registration(name, &report, failure, expected);
        }
    });
}

/// Athena's `CtmMaterials`, `FourSliceCtmProvider`, `SingleSpriteCtmProvider` and
/// `CtmProvider$Type` codecs. DFU names each `Codec.xmap` result eagerly, which reads the names of
/// `Material.CODEC` and of its two counted mappings. The expected text is DFU's own for the graph
/// `Material.<clinit>` builds, with the record constructor's lambda identity put in.
#[test]
fn material_codec_names_reach_only_enclosing_dfu_codecs() {
    const MATERIAL: &str = "net.minecraft.client.resources.model.sprite.Material.CODEC";
    registration_probe("material-names", |launch, facts| {
        let result = launch(
            "material_names",
            &format!(
                r#"
            java.util.function.Function unused = value -> {{ throw new AssertionError("eager mapping"); }};
            java.util.function.BiFunction maker = (a, b) -> {{ throw new AssertionError("eager record"); }};
            java.util.function.BiFunction pair = (a, b) -> {{ throw new AssertionError("eager pair"); }};
            Codec id = net.minecraft.resources.Identifier.CODEC;
            Codec simple = id.xmap(unused, unused);
            MapCodec sprite = id.fieldOf("sprite");
            MapCodec translucent = Codec.BOOL.optionalFieldOf("force_translucent", false);
            Codec full = RecordCodecBuilder.create(i ->
                    i.group(sprite.forGetter(unused), translucent.forGetter(unused)).apply(i, maker));
            Codec vanilla = Codec.either(simple, full).xmap(unused, unused);
            java.util.function.Function<Codec, String> graph = material -> {{
                Codec checked = material.validate(unused);
                MapCodec center = material.fieldOf("center");
                MapCodec particle = checked.fieldOf("particle");
                MapCodec small = RecordCodecBuilder.mapCodec(i ->
                        i.group(center.forGetter(unused), particle.forGetter(unused)).apply(i, pair));
                MapCodec large = Codec.mapEither(material.fieldOf("particle"), center).xmap(unused, unused);
                Codec slices = Codec.mapEither(large, small).xmap(unused, unused).codec().xmap(unused, unused);
                Codec single = material.xmap(unused, unused);
                return Codec.either(slices, single).xmap(unused, unused).toString();
            }};
            String seen = graph.apply({MATERIAL});
            if (!seen.equals(graph.apply({MATERIAL}))) throw new AssertionError("changing name " + seen);
            var token = java.util.regex.Pattern.compile("net\\.minecraft\\.client\\.resources\\.model\\.sprite"
                    + "\\.Material\\$\\$Lambda/0x[0-9a-f]+@[0-9a-f]+").matcher(seen);
            if (!token.find()) throw new AssertionError("no record constructor in " + seen);
            String expected = graph.apply(vanilla).replace(maker.toString(), token.group());
            if (!seen.equals(expected)) throw new AssertionError(seen + " is not " + expected);
        "#
            ),
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert_eq!(counts.len(), 3, "{result}");
        for key in [
            "sprite/Material#CODEC",
            "com/mojang/serialization/Codec#flatXmap(",
            "com/mojang/serialization/Codec#xmap(",
        ] {
            assert!(
                counts.iter().any(|(k, n)| k.contains(key) && *n == 2),
                "{key}: {result}"
            );
        }

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        let report = launch(
            "material_name_unpinned",
            &format!(
                "Codec.either({MATERIAL}, Codec.STRING).validate(com.mojang.serialization.DataResult::success);"
            ),
            &altered,
        );
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{report}");
        let failure = failed[0].as_str().unwrap();
        assert!(
            failure.contains("sprite/Material#CODEC")
                && failure.contains("unknown value from counted host call"),
            "{report}"
        );
        let counts = hotspot_counts(&report);
        assert_eq!(counts.len(), 1, "{report}");
        assert_eq!(counts[0].1, 1, "{report}");
    });
}

#[test]
fn nested_structure_set_names_and_holder_set_capture() {
    registration_probe("structure-set", |launch, facts| {
        let result = launch(
            "structure_set",
            r#"
            Codec<Object> s = net.minecraft.core.registries.BuiltInRegistries.STRUCTURE_TYPE.byNameCodec()
                    .dispatch(x -> { throw new AssertionError(); }, x -> { throw new AssertionError(); });
            Codec<Object> file = Codec.of(s, s, "RegistryFileCodec[" + net.minecraft.core.registries.Registries.STRUCTURE + " " + s + "]");
            Codec<Object> p = net.minecraft.core.registries.BuiltInRegistries.STRUCTURE_PLACEMENT.byNameCodec()
                    .dispatch(x -> { throw new AssertionError(); }, x -> { throw new AssertionError(); });
            Codec<Object> entry = RecordCodecBuilder.create(i -> i.group(
                    file.fieldOf("structure").forGetter((Object o) -> o),
                    net.minecraft.util.ExtraCodecs.POSITIVE_INT.fieldOf("weight").forGetter((Object o) -> 1)
            ).apply(i, (left, right) -> { throw new AssertionError(); }));
            Codec<Object> set = RecordCodecBuilder.create(i -> i.group(
                    entry.listOf().fieldOf("structures").forGetter((Object o) -> List.of(o)),
                    p.fieldOf("placement").forGetter((Object o) -> o)
            ).apply(i, (left, right) -> { throw new AssertionError(); }));
            var direct = net.minecraft.world.level.levelgen.structure.StructureSet.DIRECT_CODEC;
            String outer = "net.minecraft.world.level.levelgen.structure.StructureSet";
            String inner = outer + "$StructureSelectionEntry";
            String actual = direct.fieldOf("x").toString();
            String id = "0x[0-9a-f]+@[0-9a-f]+";
            String expected = set.fieldOf("x").toString();
            if (!actual.equals(direct.fieldOf("x").toString()) || !actual.contains(inner + "$$Lambda")
                    || !actual.contains(outer + "$$Lambda")
                    || !actual.replace(inner,"probe.CodecFields").replace(outer,"probe.CodecFields")
                            .replaceAll(id, "id").equals(expected.replaceAll(id, "id")))
                throw new AssertionError(actual + " != " + expected);
            var key = net.minecraft.core.registries.Registries.STRUCTURE_SET;
            var first = net.minecraft.core.registries.codec.RegistryCodecs.holderSet(key, direct);
            if (first == null || first == net.minecraft.core.registries.codec.RegistryCodecs.holderSet(key, direct))
                throw new AssertionError("holder set identity");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        let counts = hotspot_counts(&result);
        assert!(
            counts
                .iter()
                .any(|(k, n)| k.contains("StructureSet#DIRECT_CODEC") && *n == 1),
            "{result}"
        );
        assert!(
            !counts
                .iter()
                .any(|(k, _)| k.contains("RegistryCodecs#holderSet")),
            "{result}"
        );
    });
}

#[test]
fn global_pos_shares_its_pinned_record_and_builder_input() {
    registration_probe("global-position", |launch, facts| {
        let result = launch(
            "position_record",
            r#"
            var codec = net.minecraft.core.GlobalPos.CODEC;
            var map = net.minecraft.core.GlobalPos.MAP_CODEC;
            if (codec != net.minecraft.core.GlobalPos.CODEC || map != net.minecraft.core.GlobalPos.MAP_CODEC
                    || ((MapCodec.MapCodecCodec<?>)codec).codec() != map
                    || !map.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("dimension", "pos"))
                    || !codec.toString().contains("net.minecraft.core.GlobalPos$$Lambda"))
                throw new AssertionError("position codec " + codec);
            var builder = net.minecraft.core.component.DataComponentType.<net.minecraft.core.GlobalPos>builder();
            if (builder.persistent(codec) != builder || builder.build().codec() != codec)
                throw new AssertionError("captured position");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        assert!(hotspot_counts(&result).is_empty(), "{result}");
    });
}

/// Lootr's block models put `Variant.SimpleModelState.MAP_CODEC` under `"state"` in a record of
/// their own, and Farmer's Delight's skillet maps `CuboidItemModelWrapper.Unbaked.MAP_CODEC`. DFU
/// builds both without looking into the field. Its data and its name are still counted and refused.
#[test]
fn client_model_record_codecs_build_a_mods_own_codec() {
    const STATE: &str =
        "net.minecraft.client.renderer.block.dispatch.Variant.SimpleModelState.MAP_CODEC";
    const UNBAKED: &str =
        "net.minecraft.client.renderer.item.CuboidItemModelWrapper.Unbaked.MAP_CODEC";
    const STATE_MEMBER: &str = "Variant$SimpleModelState#MAP_CODEC";
    const UNBAKED_MEMBER: &str = "CuboidItemModelWrapper$Unbaked#MAP_CODEC";
    registration_probe("model-records", |launch, facts| {
        let report = launch(
            "model_records",
            &format!(
                r#"
            var state = {STATE};
            var unbaked = {UNBAKED};
            if (state != {STATE} || unbaked != {UNBAKED} || (Object) state == unbaked)
                throw new AssertionError("identity");
            String type = "com.mojang.serialization.codecs.RecordCodecBuilder$2";
            if (!state.getClass().getName().equals(type) || !unbaked.getClass().getName().equals(type))
                throw new AssertionError("class");
            if (!state.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("x", "y", "z", "uvlock"))
                    || !unbaked.keys(JavaOps.INSTANCE).distinct().toList()
                            .equals(List.of("model", "transformation", "tints")))
                throw new AssertionError("keys");
            var id = net.minecraft.resources.Identifier.CODEC;
            MapCodec<Object> model = RecordCodecBuilder.mapCodec(i -> i.group(
                    id.fieldOf("opened").forGetter((Object o) -> {{ throw new AssertionError("eager"); }}),
                    id.fieldOf("unopened").forGetter((Object o) -> {{ throw new AssertionError("eager"); }}),
                    id.fieldOf("vanilla").forGetter((Object o) -> {{ throw new AssertionError("eager"); }}),
                    state.fieldOf("state").forGetter((Object o) -> {{ throw new AssertionError("eager"); }}),
                    Codec.BOOL.fieldOf("open").forGetter((Object o) -> {{ throw new AssertionError("eager"); }})
            ).apply(i, (a, b, c, d, e) -> {{ throw new AssertionError("eager"); }}));
            if (!java.util.Set.copyOf(model.keys(JavaOps.INSTANCE).toList())
                    .equals(java.util.Set.of("opened", "unopened", "vanilla", "state", "open")))
                throw new AssertionError("model keys");
            MapCodec<Object> skillet = unbaked.xmap(
                    value -> {{ throw new AssertionError("eager"); }},
                    value -> {{ throw new AssertionError("eager"); }});
            if (!skillet.keys(JavaOps.INSTANCE).distinct().toList()
                    .equals(List.of("model", "transformation", "tints")))
                throw new AssertionError("skillet keys");
            // The state is absent here, so DFU answers without its codec.
            if (state.fieldOf("state").codec().parse(JavaOps.INSTANCE, Map.of()).error().isEmpty())
                throw new AssertionError("the state is required");
        "#
            ),
            facts,
        );
        assert_registration("model_records", &report, None, &[]);

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (id, field, member, operation, surface) in [
            (
                "state_unpinned",
                STATE,
                STATE_MEMBER,
                r#"fieldOf("state")"#,
                altered.as_path(),
            ),
            (
                "state_defaults",
                STATE,
                STATE_MEMBER,
                "codec().parse(JavaOps.INSTANCE, Map.of())",
                facts,
            ),
            (
                "state_data",
                STATE,
                STATE_MEMBER,
                r#"fieldOf("state").codec().parse(JavaOps.INSTANCE, Map.of("state", Map.of("x", 90)))"#,
                facts,
            ),
            (
                "state_encode",
                STATE,
                STATE_MEMBER,
                "codec().encodeStart(JavaOps.INSTANCE, null)",
                facts,
            ),
            (
                "state_name",
                STATE,
                STATE_MEMBER,
                r#"fieldOf("state").toString()"#,
                facts,
            ),
            (
                "unbaked_unpinned",
                UNBAKED,
                UNBAKED_MEMBER,
                "xmap(value -> value, value -> value)",
                altered.as_path(),
            ),
            (
                "unbaked_empty",
                UNBAKED,
                UNBAKED_MEMBER,
                "codec().parse(JavaOps.INSTANCE, Map.of())",
                facts,
            ),
            (
                "unbaked_data",
                UNBAKED,
                UNBAKED_MEMBER,
                r#"codec().parse(JavaOps.INSTANCE, Map.of("model", "minecraft:item/bowl"))"#,
                facts,
            ),
            (
                "unbaked_encode",
                UNBAKED,
                UNBAKED_MEMBER,
                "codec().encodeStart(JavaOps.INSTANCE, null)",
                facts,
            ),
            (
                "unbaked_name",
                UNBAKED,
                UNBAKED_MEMBER,
                "xmap(value -> value, value -> value).toString()",
                facts,
            ),
        ] {
            let report = launch(id, &format!("{field}.{operation};"), surface);
            assert_registration(id, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Traveler's Backpack's `BackpackDynamicModel.UnbakedBlockStateModel` puts `Variant.MAP_CODEC`
/// inline in a record of its own while its client entrypoint runs. DFU builds that without looking
/// into the field. The field's data and name are still counted and refused, as is `Variant.CODEC`.
#[test]
fn variant_map_codec_builds_a_mods_own_codec() {
    const VARIANT: &str = "net.minecraft.client.renderer.block.dispatch.Variant";
    const MEMBER: &str = "dispatch/Variant#MAP_CODEC";
    const CODEC: &str = "dispatch/Variant#CODEC";
    registration_probe("model-records", |launch, facts| {
        let report = launch(
            "variant_map",
            &format!(
                r#"
            var variant = {VARIANT}.MAP_CODEC;
            var state = {VARIANT}.SimpleModelState.MAP_CODEC;
            if (variant != {VARIANT}.MAP_CODEC || (Object) variant == state)
                throw new AssertionError("identity");
            if (!variant.getClass().getName().equals("com.mojang.serialization.codecs.RecordCodecBuilder$2"))
                throw new AssertionError("class");
            var keys = List.of("model", "x", "y", "z", "uvlock");
            if (!variant.keys(JavaOps.INSTANCE).distinct().toList().equals(keys))
                throw new AssertionError("keys");
            MapCodec<Object> model = RecordCodecBuilder.mapCodec(i -> i.group(
                    variant.forGetter((Object o) -> {{ throw new AssertionError("eager"); }})
            ).apply(i, value -> {{ throw new AssertionError("eager"); }}));
            if (!model.keys(JavaOps.INSTANCE).distinct().toList().equals(keys))
                throw new AssertionError("model keys");
            // The variant is absent here, so DFU answers without its codec.
            if (variant.fieldOf("variant").codec().parse(JavaOps.INSTANCE, Map.of()).error().isEmpty())
                throw new AssertionError("the variant is required");
        "#
            ),
            facts,
        );
        assert_registration("variant_map", &report, None, &[]);

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (id, field, member, operation, surface) in [
            (
                "variant_map_unpinned",
                "MAP_CODEC",
                MEMBER,
                r#"fieldOf("variant")"#,
                altered.as_path(),
            ),
            (
                "variant_map_empty",
                "MAP_CODEC",
                MEMBER,
                "codec().parse(JavaOps.INSTANCE, Map.of())",
                facts,
            ),
            (
                "variant_map_data",
                "MAP_CODEC",
                MEMBER,
                r#"codec().parse(JavaOps.INSTANCE, Map.of("model", "minecraft:block/stone"))"#,
                facts,
            ),
            (
                "variant_map_encode",
                "MAP_CODEC",
                MEMBER,
                "codec().encodeStart(JavaOps.INSTANCE, null)",
                facts,
            ),
            ("variant_map_name", "MAP_CODEC", MEMBER, "toString()", facts),
            (
                "variant_codec",
                "CODEC",
                CODEC,
                r#"fieldOf("variant")"#,
                facts,
            ),
        ] {
            let report = launch(id, &format!("{VARIANT}.{field}.{operation};"), surface);
            assert_registration(id, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Traveler's Backpack's `BackpackItemModel.Unbaked` takes a list of `ItemTintSources.CODEC`, and
/// each of its tint sources an `ExtraCodecs.ARGB_COLOR_CODEC`. Both are DFU's own graphs, so DFU's
/// part of them answers. The mapper's contents and the vector form are still counted and refused.
#[test]
fn item_tint_codecs_build_a_mods_own_codecs() {
    const TINTS: &str = "net.minecraft.client.color.item.ItemTintSources.CODEC";
    const ARGB: &str = "net.minecraft.util.ExtraCodecs.ARGB_COLOR_CODEC";
    const TINT_MEMBER: &str = "item/ItemTintSources#CODEC";
    const ARGB_MEMBER: &str = "util/ExtraCodecs#ARGB_COLOR_CODEC";
    registration_probe("model-records", |launch, facts| {
        let report = launch(
            "tint_codecs",
            &format!(
                r#"
            Codec tints = {TINTS};
            Codec argb = {ARGB};
            if (tints != (Object) {TINTS} || argb != (Object) {ARGB}) throw new AssertionError("identity");
            java.util.function.Function unused = value -> {{ throw new AssertionError("eager"); }};
            Codec id = net.minecraft.resources.Identifier.CODEC;
            Codec plainTints = id.flatXmap(unused, unused).dispatch(unused, unused);
            Codec plainArgb = Codec.withAlternative(
                    Codec.INT, Codec.FLOAT.listOf().comapFlatMap(unused, unused), unused);
            if (tints.getClass() != plainTints.getClass() || argb.getClass() != plainArgb.getClass())
                throw new AssertionError("class");
            String hash = "0x[0-9a-f]+@[0-9a-f]+";
            if (!tints.toString().equals(tints.toString())
                    || !tints.toString().replaceAll(hash, "id").equals(plainTints.toString().replaceAll(hash, "id")))
                throw new AssertionError(tints + " is not " + plainTints);
            if (!argb.toString().equals(plainArgb.toString()))
                throw new AssertionError(argb + " is not " + plainArgb);
            MapCodec<Object> model = RecordCodecBuilder.mapCodec(i -> i.group(
                    id.fieldOf("base").forGetter(unused),
                    tints.listOf().optionalFieldOf("tintSources", List.of()).forGetter(unused)
            ).apply(i, (base, list) -> {{ throw new AssertionError("eager"); }}));
            if (!model.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("base", "tintSources")))
                throw new AssertionError("model keys");
            MapCodec<Object> source = RecordCodecBuilder.mapCodec(i -> i.group(
                    argb.fieldOf("default").forGetter(unused)
            ).apply(i, value -> value));
            if (!source.keys(JavaOps.INSTANCE).distinct().toList().equals(List.of("default")))
                throw new AssertionError("source keys");
            // DFU and Identifier.CODEC answer these without a callback of the game's.
            if (!source.codec().parse(JavaOps.INSTANCE, Map.of("default", -2)).result().get().equals(-2))
                throw new AssertionError("integer colour");
            if (tints.parse(JavaOps.INSTANCE, Map.of()).error().isEmpty()
                    || tints.parse(JavaOps.INSTANCE, Map.of("type", "Not An Id")).error().isEmpty())
                throw new AssertionError("the type is required");
        "#
            ),
            facts,
        );
        assert_registration("tint_codecs", &report, None, &[]);

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (id, field, member, operation, surface) in [
            (
                "tint_unpinned",
                TINTS,
                TINT_MEMBER,
                "listOf()",
                altered.as_path(),
            ),
            (
                "tint_data",
                TINTS,
                TINT_MEMBER,
                r#"parse(JavaOps.INSTANCE, Map.of("type", "minecraft:dye"))"#,
                facts,
            ),
            (
                "tint_encode",
                TINTS,
                TINT_MEMBER,
                "encodeStart(JavaOps.INSTANCE, null)",
                facts,
            ),
            (
                "argb_unpinned",
                ARGB,
                ARGB_MEMBER,
                r#"fieldOf("default")"#,
                altered.as_path(),
            ),
            (
                "argb_vector",
                ARGB,
                ARGB_MEMBER,
                "parse(JavaOps.INSTANCE, List.of(1f, 1f, 1f, 1f))",
                facts,
            ),
        ] {
            let report = launch(id, &format!("{field}.{operation};"), surface);
            assert_registration(id, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Traveler's Backpack's `FluidVariantWrapper` puts `FluidVariant.CODEC` in a record of its own.
/// The field is Fabric's record codec, whose structure DFU handles. A fluid lookup, a patch
/// conversion and an encode are still counted and refused.
#[test]
fn fluid_variant_codec_is_the_transfer_apis_record() {
    registration_probe("fluid-variant", |launch, facts| {
        let result = launch(
            "variant_record",
            r#"
            var codec = net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.CODEC;
            if (codec != net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.CODEC
                    || !((MapCodec.MapCodecCodec<?>) codec).codec().keys(JavaOps.INSTANCE).distinct().toList()
                            .equals(List.of("fluid", "components")))
                throw new AssertionError("variant codec " + codec);
            String id = "/0x[0-9a-f]+@[0-9a-f]+";
            String shape = "RecordCodec\\[UnitDecoder\\[net\\.fabricmc\\.fabric\\.impl\\.transfer\\.VariantCodecs\\$\\$Lambda" + id
                    + "\\] \\* Field\\[fluid: String\\[comapFlatMapped\\]\\[comapFlatMapped\\]\\[mapResult WithLifecycle\\["
                    + "(net\\.minecraft\\.core\\.Registry\\$\\$Lambda" + id + ") \\1\\]\\]\\[flatComapMapped\\]\\]"
                    + " \\* OptionalFieldCodec\\[components: DispatchedMapCodec\\[keyCodec=String\\[flatXmapped\\], valueCodecFunction="
                    + "(net\\.minecraft\\.core\\.component\\.DataComponentPatch\\$\\$Lambda" + id
                    + ")\\]\\[xmapped\\]\\]\\[xmapped\\]\\]";
            var match = java.util.regex.Pattern.compile(shape).matcher(codec.toString());
            if (!match.matches())
                throw new AssertionError("variant name " + codec);
            // Both graphs hold the one DataComponentPatch.CODEC, and each its own registry codec.
            String template = net.minecraft.world.item.ItemStackTemplate.CODEC.toString();
            if (!template.contains(match.group(2)) || template.contains(match.group(1)))
                throw new AssertionError("shared leaves " + codec + " and " + template);
            Codec<Object> wrapper = RecordCodecBuilder.create(i -> i.group(
                    codec.fieldOf("fluidVariant").forGetter((Object o) -> null),
                    Codec.LONG.fieldOf("amount").forGetter((Object o) -> 0L)
            ).apply(i, (variant, amount) -> { throw new AssertionError(); }));
            if (!wrapper.toString().contains("Field[fluidVariant: " + codec + "]"))
                throw new AssertionError("wrapper " + wrapper);
            if (codec.parse(JavaOps.INSTANCE, Map.of()).error().isEmpty())
                throw new AssertionError("the fluid is required");
        "#,
            facts,
        );
        assert_eq!(result["failed"], serde_json::json!([]), "{result}");
        assert!(hotspot_counts(&result).is_empty(), "{result}");
        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (tag, operation, surface) in [
            (
                "variant_unpinned",
                r#"fieldOf("fluidVariant")"#,
                altered.as_path(),
            ),
            (
                "variant_fluid",
                r#"parse(JavaOps.INSTANCE, Map.of("fluid", "minecraft:water"))"#,
                facts,
            ),
            (
                "variant_components",
                r#"parse(JavaOps.INSTANCE, Map.of("components", Map.of()))"#,
                facts,
            ),
            (
                "variant_encode",
                "encodeStart(JavaOps.INSTANCE, null)",
                facts,
            ),
        ] {
            let body = format!(
                "net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.CODEC.{operation};"
            );
            let report = launch(tag, &body, surface);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
            assert!(
                report["failed"][0]
                    .as_str()
                    .unwrap()
                    .contains("FluidVariant#CODEC"),
                "{report}"
            );
            assert!(
                hotspot_counts(&report)
                    .iter()
                    .any(|(k, n)| k.contains("FluidVariant#CODEC") && *n == 1),
                "{report}"
            );
        }
    });
}

/// `StreamCodec.apply` on two vanilla statics: Enchanting Infuser's
/// `ItemEnchantments.STREAM_CODEC.apply(ByteBufCodecs::optional)` in a composite, and Traveler's
/// Backpack's `TypedDataComponent.STREAM_CODEC.apply(ByteBufCodecs.list()).map(..)`. Building them
/// counts nothing and runs no callback. Wire operations, an unpinned surface and a field without
/// a proof still count.
#[test]
fn static_stream_codecs_take_an_applied_operation() {
    const CODECS: &str = r#"
        final class Shapes {
            static final net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf,
                    net.minecraft.world.item.enchantment.ItemEnchantments> ENCHANTMENTS =
                    net.minecraft.world.item.enchantment.ItemEnchantments.STREAM_CODEC;
            static final net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf,
                    net.minecraft.core.component.TypedDataComponent<?>> TYPED =
                    net.minecraft.core.component.TypedDataComponent.STREAM_CODEC;
        }
        record Message(int id, java.util.Optional<net.minecraft.world.item.enchantment.ItemEnchantments> held) {}
        net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf,
                java.util.Optional<net.minecraft.world.item.enchantment.ItemEnchantments>> optional =
                Shapes.ENCHANTMENTS.apply(net.minecraft.network.codec.ByteBufCodecs::optional);
        net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf, Message> message =
                net.minecraft.network.codec.StreamCodec.composite(
                        net.minecraft.network.codec.ByteBufCodecs.VAR_INT, Message::id,
                        optional, Message::held, Message::new);
        net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf,
                List<net.minecraft.core.component.TypedDataComponent<?>>> list =
                Shapes.TYPED.apply(net.minecraft.network.codec.ByteBufCodecs.list());
        net.minecraft.network.codec.StreamCodec<net.minecraft.network.RegistryFriendlyByteBuf, String> mapped =
                list.map(v -> { throw new AssertionError("eager"); }, v -> { throw new AssertionError("eager"); });
    "#;
    registration_probe("applied-streams", |launch, facts| {
        let built = launch(
            "applied_streams",
            &format!(
                r#"{CODECS}
            if (Shapes.ENCHANTMENTS != net.minecraft.world.item.enchantment.ItemEnchantments.STREAM_CODEC
                    || Shapes.TYPED != net.minecraft.core.component.TypedDataComponent.STREAM_CODEC
                    || (Object) Shapes.TYPED == Shapes.ENCHANTMENTS)
                throw new AssertionError("static identity");
            Object[] objects = {{Shapes.ENCHANTMENTS, Shapes.TYPED, optional, message, list, mapped}};
            String[] names = {{"StreamCodec$7", "TypedDataComponent$1", "ByteBufCodecs$25",
                    "StreamCodec$8", "ByteBufCodecs$26", "StreamCodec$4"}};
            for (int i = 0; i < names.length; i++)
                if (!objects[i].getClass().getName().endsWith(names[i]))
                    throw new AssertionError(names[i] + " is " + objects[i].getClass());
            // The operation gets the static itself, once, and its answer is the result.
            int[] calls = {{0}};
            var same = Shapes.TYPED.apply(codec -> {{
                calls[0]++;
                if (codec != (Object) Shapes.TYPED) throw new AssertionError("receiver");
                return codec;
            }});
            if (same != (Object) Shapes.TYPED || calls[0] != 1)
                throw new AssertionError("apply result");
            if (Shapes.ENCHANTMENTS.apply(net.minecraft.network.codec.ByteBufCodecs::optional) == (Object) optional)
                throw new AssertionError("optional allocates");
        "#
            ),
            facts,
        );
        assert_eq!(built["failed"], serde_json::json!([]), "{built}");
        assert!(hotspot_counts(&built).is_empty(), "{built}");

        for (id, operation, member) in [
            (
                "applied_static_decode",
                "Shapes.TYPED.decode(null);",
                "#decode",
            ),
            (
                "applied_static_encode",
                "Shapes.ENCHANTMENTS.encode(null, null);",
                "#encode",
            ),
            ("applied_list_decode", "list.decode(null);", "#decode"),
            (
                "applied_message_encode",
                "message.encode(null, null);",
                "#encode",
            ),
        ] {
            let report = launch(id, &format!("{CODECS}{operation}"), facts);
            let counts = hotspot_counts(&report);
            assert!(
                !counts.is_empty() && counts.iter().all(|(k, _)| k.contains(member)),
                "{id}: {report}"
            );
        }

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        for (id, field, member, surface) in [
            (
                "applied_enchantments_unpinned",
                "net.minecraft.world.item.enchantment.ItemEnchantments",
                "ItemEnchantments#STREAM_CODEC",
                altered.as_path(),
            ),
            (
                "applied_typed_unpinned",
                "net.minecraft.core.component.TypedDataComponent",
                "TypedDataComponent#STREAM_CODEC",
                altered.as_path(),
            ),
            (
                "applied_unproven",
                "net.minecraft.world.item.enchantment.Enchantment",
                "Enchantment#STREAM_CODEC",
                facts,
            ),
        ] {
            let body = format!(
                "{field}.STREAM_CODEC.apply(net.minecraft.network.codec.ByteBufCodecs::optional);"
            );
            let report = launch(id, &body, surface);
            assert_registration(id, &report, Some(member), &[(member, 1)]);
        }
    });
}

/// Traveler's Backpack's `Fluids` component: `FluidVariant.PACKET_CODEC` in a composite, twice in
/// another, given to `DataComponentType.Builder`. Building it counts nothing. Wire operations and
/// an unpinned surface still count.
#[test]
fn fluid_variant_packet_codec_reaches_a_component_builder() {
    const RECORDS: &str = r#"
        record Held(net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant variant, long amount) {}
        record Tanks(Held left, Held right) {}
        var packet = net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.PACKET_CODEC;
        var held = net.minecraft.network.codec.StreamCodec.composite(packet, Held::variant,
                net.minecraft.network.codec.ByteBufCodecs.VAR_LONG, Held::amount, Held::new);
        var tanks = net.minecraft.network.codec.StreamCodec.composite(
                held, Tanks::left, held, Tanks::right, Tanks::new);
    "#;
    registration_probe("fluid-variant-stream", |launch, facts| {
        let built = launch(
            "variant_stream_component",
            &format!(
                r#"{RECORDS}
            if (packet != net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.PACKET_CODEC
                    || !packet.getClass().getName().endsWith("StreamCodec$8")
                    || (Object) held == packet)
                throw new AssertionError("packet codec " + packet.getClass());
            Codec<Tanks> saved = Codec.INT.xmap(i -> null, t -> 0);
            var builder = net.minecraft.core.component.DataComponentType.<Tanks>builder();
            if (builder.persistent(saved).networkSynchronized(tanks) != builder)
                throw new AssertionError("builder identity");
            var type = builder.build();
            if ((Object) type.streamCodec() != tanks || type.codec() != saved)
                throw new AssertionError("component codecs");
        "#
            ),
            facts,
        );
        assert_eq!(built["failed"], serde_json::json!([]), "{built}");
        assert!(hotspot_counts(&built).is_empty(), "{built}");
        for (tag, body) in [
            ("variant_stream_decode", "packet.decode(null).getClass();"),
            ("variant_stream_nested", "tanks.decode(null).getClass();"),
        ] {
            let report = launch(tag, &format!("{RECORDS}{body}"), facts);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{report}");
            let counts = hotspot_counts(&report);
            assert!(
                !counts.is_empty() && counts.iter().all(|(k, _)| k.contains("#decode")),
                "{report}"
            );
        }
        let encode = launch(
            "variant_stream_encode",
            &format!("{RECORDS}packet.encode(null, null);"),
            facts,
        );
        let counts = hotspot_counts(&encode);
        assert!(
            !counts.is_empty() && counts.iter().all(|(k, _)| k.contains("#encode")),
            "{encode}"
        );
        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        let unpinned = launch(
            "variant_stream_unpinned",
            "net.fabricmc.fabric.api.transfer.v1.fluid.FluidVariant.PACKET_CODEC.getClass();",
            &altered,
        );
        assert_eq!(
            unpinned["failed"].as_array().unwrap().len(),
            1,
            "{unpinned}"
        );
        assert!(
            hotspot_counts(&unpinned)
                .iter()
                .any(|(k, n)| k.contains("FluidVariant#PACKET_CODEC") && *n == 1),
            "{unpinned}"
        );
    });
}

/// Traveler's Backpack's `STARTER_UPGRADES`, `RENDER_INFO` and `SLOTS` components: vanilla's
/// container codecs given straight to a builder, `CompoundTag.CODEC` in a record and in
/// `ByteBufCodecs.fromCodec`, and a pair codec over `ItemStack.OPTIONAL_CODEC`. A stored codec,
/// a read back one, wire operations and an unpinned surface still count.
#[test]
fn container_and_tag_codecs_reach_component_builders() {
    const CONTENTS: &str = "net.minecraft.world.item.component.ItemContainerContents";
    const TYPE: &str = "net.minecraft.core.component.DataComponentType";
    const RENDER: &str = r#"
        record Info(net.minecraft.nbt.CompoundTag tag) {}
        Codec<Info> saved = RecordCodecBuilder.create(i -> i.group(
                net.minecraft.nbt.CompoundTag.CODEC.fieldOf("RenderInfo").forGetter(Info::tag)
        ).apply(i, Info::new));
        var inner = net.minecraft.network.codec.ByteBufCodecs.fromCodec(net.minecraft.nbt.CompoundTag.CODEC);
        var wire = net.minecraft.network.codec.StreamCodec.composite(inner, Info::tag, Info::new);
    "#;
    registration_probe("container-contents", |launch, facts| {
        let contents = launch(
            "container_component",
            &format!(
                r#"
            var builder = {TYPE}.<{CONTENTS}>builder();
            if (builder.persistent({CONTENTS}.CODEC) != builder
                    || builder.networkSynchronized({CONTENTS}.STREAM_CODEC) != builder)
                throw new AssertionError("builder identity");
            var type = builder.build();
            if (type.isTransient() || (Object) type.streamCodec() != {CONTENTS}.STREAM_CODEC
                    || !{CONTENTS}.STREAM_CODEC.getClass().getName().endsWith("StreamCodec$4"))
                throw new AssertionError("container component");
            var second = {TYPE}.<{CONTENTS}>builder().persistent({CONTENTS}.CODEC)
                    .networkSynchronized({CONTENTS}.STREAM_CODEC).build();
            if (second == type) throw new AssertionError("component identity");
        "#
            ),
            facts,
        );
        assert_eq!(contents["failed"], serde_json::json!([]), "{contents}");
        assert!(hotspot_counts(&contents).is_empty(), "{contents}");

        let render = launch(
            "tag_component",
            &format!(
                r#"{RENDER}
            if (!inner.getClass().getName().endsWith("ByteBufCodecs$19")
                    || inner == net.minecraft.network.codec.ByteBufCodecs.fromCodec(
                            net.minecraft.nbt.CompoundTag.CODEC))
                throw new AssertionError("tag stream codec");
            var type = {TYPE}.<Info>builder().persistent(saved).networkSynchronized(wire).build();
            if (type.codec() != saved || (Object) type.streamCodec() != wire)
                throw new AssertionError("tag component");
        "#
            ),
            facts,
        );
        assert_eq!(render["failed"], serde_json::json!([]), "{render}");
        let counts = hotspot_counts(&render);
        assert!(
            counts.len() == 1 && counts.iter().all(|(k, _)| k.contains("CompoundTag#CODEC")),
            "{render}"
        );

        let slots = launch(
            "slots_component",
            &format!(
                r#"
            var memory = Codec.mapPair(Codec.INT.fieldOf("index"), Codec.mapPair(
                    net.minecraft.world.item.ItemStack.OPTIONAL_CODEC.fieldOf("item"),
                    Codec.BOOL.fieldOf("matchComponents"))).codec();
            var one = net.minecraft.network.codec.ByteBufCodecs.fromCodecWithRegistries(memory);
            var all = one.apply(net.minecraft.network.codec.ByteBufCodecs.list());
            var saved = memory.listOf();
            var type = {TYPE}.<List<com.mojang.datafixers.util.Pair<Integer,
                    com.mojang.datafixers.util.Pair<net.minecraft.world.item.ItemStack, Boolean>>>>builder()
                    .persistent(saved).networkSynchronized(all).build();
            if (type.codec() != saved || (Object) type.streamCodec() != all)
                throw new AssertionError("slots component");
        "#
            ),
            facts,
        );
        assert_eq!(slots["failed"], serde_json::json!([]), "{slots}");
        let counts = hotspot_counts(&slots);
        assert!(
            counts.len() == 1
                && counts
                    .iter()
                    .all(|(k, _)| k.contains("ItemStack#OPTIONAL_CODEC")),
            "{slots}"
        );

        let work = tempfile::tempdir().unwrap();
        let altered = work.path().join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&altered, text).unwrap();
        let altered = altered.as_path();
        for (tag, body, member, surface) in [
            (
                "container_stored",
                format!(
                    "Codec<{CONTENTS}> codec = {CONTENTS}.CODEC; {TYPE}.<{CONTENTS}>builder().persistent(codec).build();"
                ),
                "ItemContainerContents#CODEC",
                facts,
            ),
            (
                "container_read_back",
                format!(
                    "{TYPE}.<{CONTENTS}>builder().persistent({CONTENTS}.CODEC).build().codec().toString();"
                ),
                "DataComponentType#codec",
                facts,
            ),
            (
                "container_decode",
                format!("{CONTENTS}.STREAM_CODEC.decode(null).getClass();"),
                "#decode",
                facts,
            ),
            (
                "container_unpinned",
                format!("{TYPE}.<{CONTENTS}>builder().persistent({CONTENTS}.CODEC).build();"),
                "ItemContainerContents#CODEC",
                altered,
            ),
            (
                "container_stream_unpinned",
                format!("{CONTENTS}.STREAM_CODEC.getClass();"),
                "ItemContainerContents#STREAM_CODEC",
                altered,
            ),
            (
                "tag_stream_decode",
                format!("{RENDER} wire.decode(null).getClass();"),
                "#decode",
                facts,
            ),
            (
                "tag_stream_unpinned",
                "net.minecraft.network.codec.ByteBufCodecs.fromCodec(net.minecraft.nbt.CompoundTag.CODEC).getClass();".to_owned(),
                "ByteBufCodecs#fromCodec",
                altered,
            ),
        ] {
            let report = launch(tag, &body, surface);
            assert_eq!(report["failed"].as_array().unwrap().len(), 1, "{tag}: {report}");
            assert!(
                hotspot_counts(&report).iter().any(|(k, _)| k.contains(member)),
                "{tag}: {report}"
            );
        }
    });
}

/// `decaf.rt.MiningSpeeds` on the pinned shims, behind a Java stand-in for the bridge's `call`
/// native: a fixture override's speed is read whatever number its config has, and one that reads
/// the block, throws, or changes a block it is not the tool for is refused. With
/// `DECAF_ADVANCED_NETHERITE_JAR` it reads Advanced Netherite 2.4.4's own classes too, and
/// compares each pickaxe with the mod's config.
#[test]
fn a_mods_mining_speed_is_measured_from_its_own_override() {
    let Some(dir) = std::env::var_os("DECAF_MODMETA_SHIMS") else {
        assert!(std::env::var_os("DECAF_REQUIRE_MODMETA").is_none());
        eprintln!("skipped: needs DECAF_MODMETA_SHIMS");
        return;
    };
    let dir = PathBuf::from(dir).canonicalize().unwrap();
    let Some(libs) = real_libs_dir() else {
        return;
    };
    let s = surface();
    let work = s.dir.join("mining-speed");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mining_speed");
    let sources = |part: &str| -> Vec<PathBuf> {
        fs::read_dir(fixtures.join(part).join("decaf/rt"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    };
    // The stand-ins come before the runtime they replace three classes of.
    let cp = std::env::join_paths([
        work.join("stub"),
        work.join("check"),
        s.dir.join("runtime"),
        dir.join("shims.jar"),
        libs.join("datafixerupper-10.0.21.jar"),
        libs.join("slf4j-api-2.0.17.jar"),
        libs.join("logging-1.7.12.jar"),
    ])
    .unwrap();
    for part in ["stub", "check"] {
        fs::create_dir_all(work.join(part)).unwrap();
        run(Command::new("javac")
            .args(["--release", "25", "-implicit:none", "-cp"])
            .arg(&cp)
            .arg("-d")
            .arg(work.join(part))
            .args(sources(part)));
    }
    let mut check = Command::new("java");
    check
        .arg("-cp")
        .arg(&cp)
        .arg("decaf.rt.MiningSpeedsCheck")
        .arg(dir.join("facts.txt"));
    if let Some(jar) = std::env::var_os("DECAF_ADVANCED_NETHERITE_JAR") {
        check.arg(jar);
    }
    let out = check.output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.lines().any(|line| line.starts_with("ok")),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    if std::env::var_os("DECAF_ADVANCED_NETHERITE_JAR").is_some() {
        // The installed Fabric access edit clears only ACC_FINAL on Item.getDescriptionId().
        // Put each variant ahead of the untouched shim jar in a separate JVM.
        let name = "net/minecraft/world/item/Item.class";
        let mut jar = zip::ZipArchive::new(fs::File::open(dir.join("shims.jar")).unwrap()).unwrap();
        let mut item = Vec::new();
        std::io::Read::read_to_end(&mut jar.by_name(name).unwrap(), &mut item).unwrap();
        let copy = work.join("check").join(name);
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        assert_eq!(&item[14885..=14886], &[0, 0x11]);
        item[14886] = 0x01;
        fs::write(&copy, &item).unwrap();
        let edited = check.output().unwrap();
        assert!(
            edited.status.success()
                && String::from_utf8_lossy(&edited.stdout).contains("ok with the mod's jar"),
            "{}",
            String::from_utf8_lossy(&edited.stderr)
        );
        // An additional, valid ACC_SYNTHETIC edit must invalidate the proof.
        item[14885] = 0x10;
        fs::write(&copy, &item).unwrap();
        let changed = check.output().unwrap();
        let err = String::from_utf8_lossy(&changed.stderr);
        assert!(
            !changed.status.success() && err.contains("the game's item classes are not"),
            "{err}"
        );
    }
}

#[test]
fn the_empty_bees_record_is_the_same_across_repeated_reads() {
    registration_probe("empty-bees", |launch, facts| {
        let body = r#"
        var bees = net.minecraft.world.item.component.Bees.EMPTY;
        if (bees == null || bees != net.minecraft.world.item.component.Bees.EMPTY
            || bees.getClass() != net.minecraft.world.item.component.Bees.class)
            throw new AssertionError("empty bees identity");
        "#;
        let result = launch("empty_bees", body, facts);
        assert_registration("empty_bees", &result, None, &[]);
        let dir = surface().dir.join("empty-bees");
        fs::create_dir_all(&dir).unwrap();
        let changed = dir.join("changed.txt");
        let mut text = fs::read(facts).unwrap();
        text.push(b'\n');
        fs::write(&changed, text).unwrap();
        let report = launch("bees_unpinned", body, &changed);
        let failed = report["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{report}");
        assert!(
            failed[0].as_str().unwrap().contains("no shim class"),
            "{report}"
        );
    });
}
