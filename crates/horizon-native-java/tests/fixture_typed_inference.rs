//! A source-built Fabric jar registers an item and a block the ordinary way,
//! with no `META-INF/horizon-native.json`.  The host sees the property-builder
//! calls the stub classes receive, so `Registry.register` can infer a bounded
//! [`horizon_native_java::RegistryDeclaration`] for a value it would otherwise
//! record as opaque.
//!
//! The stubs are compiled onto a separate classpath and deliberately *not*
//! packaged in the jar, mirroring a real install where the game is a host
//! surface: every builder call crosses `Host` and is observable on `StdHost`.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{Host, MethodRef, NativeJar, RegistryDeclaration, StdHost, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use zip::write::SimpleFileOptions;

const ITEM_PROPERTIES: &str = "net/minecraft/world/item/Item$Properties";
const ITEM: &str = "net/minecraft/world/item/Item";
const REGISTER: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;\
                       Ljava/lang/Object;)Ljava/lang/Object;";

/// A Java source tree for [`build_jar`]: relative path => source text.
macro_rules! sources {
    ($($path:literal => $body:expr),* $(,)?) => {{
        let mut map: BTreeMap<&str, &str> = BTreeMap::new();
        $(map.insert($path, $body);)*
        map
    }};
}

fn javac() -> PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn files_under(root: &Path) -> Vec<PathBuf> {
    fs::read_dir(root)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

fn scratch_root(name: &str) -> scratch::Scratch {
    scratch::Scratch::new(&format!("typed-inference-{name}"))
}

fn run_on_large_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name("typed-inference".into())
        .stack_size(8 << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

fn write_sources(root: &Path, tree: &BTreeMap<&str, &str>) -> Vec<PathBuf> {
    tree.iter()
        .map(|(relative, body)| {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, body).unwrap();
            path
        })
        .collect()
}

fn compile(out: &Path, classpath: Option<&Path>, sources: &[PathBuf], label: &str) {
    fs::create_dir_all(out).unwrap();
    let mut command = Command::new(javac());
    command.arg("--release").arg("17").arg("-d").arg(out);
    if let Some(classpath) = classpath {
        command.arg("-cp").arg(classpath);
    }
    let status = command.args(sources).status().unwrap();
    assert!(status.success(), "javac failed for {label}");
}

/// Compile API stubs onto a classpath, compile the mod against them, and
/// package only the mod's own class files plus its loader metadata.
fn build_jar(
    name: &str,
    stubs: &BTreeMap<&str, &str>,
    sources: &BTreeMap<&str, &str>,
    metadata: &[u8],
    native: Option<&[u8]>,
) -> (scratch::Scratch, PathBuf) {
    let root = scratch_root(name);
    let stub_classes = root.join("stub-classes");
    let classes = root.join("classes");
    let stub_paths = write_sources(&root.join("stub-src"), stubs);
    compile(&stub_classes, None, &stub_paths, name);
    let paths = write_sources(&root.join("src"), sources);
    compile(&classes, Some(&stub_classes), &paths, name);

    let jar_path = root.join(format!("{name}.jar"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).unwrap());
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(metadata).unwrap();
    if let Some(native) = native {
        zip.start_file("META-INF/horizon-native.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(native).unwrap();
    }
    for class in files_under(&classes) {
        let entry = class
            .strip_prefix(&classes)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        zip.start_file(entry, SimpleFileOptions::default()).unwrap();
        zip.write_all(&fs::read(class).unwrap()).unwrap();
    }
    zip.finish().unwrap();
    (root, jar_path)
}

/// The game surface a small Fabric content mod compiles against: the two
/// property builders, the classes they build, the registry and its handles.
fn game_stubs() -> BTreeMap<&'static str, &'static str> {
    sources! {
        "net/fabricmc/api/ModInitializer.java" =>
            "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
        "net/minecraft/resources/Identifier.java" => r#"package net.minecraft.resources;
public final class Identifier {
    private Identifier() { }
    public static Identifier fromNamespaceAndPath(String namespace, String path) { return null; }
    public static Identifier withDefaultNamespace(String path) { return null; }
}"#,
        // Round 14 BL4: MC 26.3 `Item.<init>`/`BlockBehaviour.<init>` throw NPE ".. id not set"
        // unless the builder's `setId` stored a key, so every builder here is keyed.
        "net/minecraft/resources/ResourceKey.java" => r#"package net.minecraft.resources;
import net.minecraft.core.Registry;
public final class ResourceKey<T> {
    private ResourceKey() { }
    public static <T> ResourceKey<T> create(ResourceKey<? extends Registry<T>> registry, Identifier id) { return null; }
    public static <T> ResourceKey<Registry<T>> createRegistryKey(Identifier id) { return null; }
}"#,
        "net/minecraft/world/item/Rarity.java" => r#"package net.minecraft.world.item;
    public enum Rarity { COMMON, UNCOMMON, RARE, EPIC }"#,
        "net/minecraft/world/item/Item.java" => r#"package net.minecraft.world.item;
public class Item {
    public Item(Properties properties) { }
    public static class Properties {
        public Properties() { }
        public Properties setId(net.minecraft.resources.ResourceKey<Item> id) { return this; }
        public Properties stacksTo(int count) { return this; }
        public Properties durability(int maxDamage) { return this; }
        public Properties rarity(Rarity rarity) { return this; }
        public Properties fireResistant() { return this; }
        public Properties craftingRemainingItem(Item item) { return this; }
    }
}"#,
        "net/minecraft/world/level/block/state/BlockBehaviour.java" => r#"package net.minecraft.world.level.block.state;
public class BlockBehaviour {
    public static class Properties {
        public Properties() { }
        public static Properties of() { return new Properties(); }
        public Properties setId(net.minecraft.resources.ResourceKey<?> id) { return this; }
        public Properties strength(float destroyTime) { return this; }
        public Properties strength(float destroyTime, float explosionResistance) { return this; }
        public Properties friction(float friction) { return this; }
        public Properties speedFactor(float factor) { return this; }
        public Properties jumpFactor(float factor) { return this; }
        public Properties randomTicks() { return this; }
        public Properties noOcclusion() { return this; }
        public Properties requiresCorrectToolForDrops() { return this; }
        public Properties instabreak() { return this; }
    }
}"#,
        "net/minecraft/world/level/block/Block.java" => r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class Block {
    public Block(BlockBehaviour.Properties properties) { }
}"#,
        "net/minecraft/core/Registry.java" => r#"package net.minecraft.core;
import net.minecraft.resources.Identifier;
public interface Registry<T> {
    static <V, T extends V> T register(Registry<V> registry, Identifier id, T value) {
        return value;
    }
}"#,
        "net/minecraft/core/registries/Registries.java" => r#"package net.minecraft.core.registries;
import net.minecraft.core.Registry;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
public final class Registries {
    public static final Registry<Item> ITEM = null;
    public static final Registry<Block> BLOCK = null;
    public static final Registry<Object> SOUND_EVENT = null;
}"#,
    }
}

/// The mod: an item built from a chained `Item.Properties`, a block built from
/// a chained `BlockBehaviour.Properties`, and one registration in a registry
/// the host has no template for.
fn typed_mod() -> BTreeMap<&'static str, &'static str> {
    sources! {
        "demo/TypedInferenceMod.java" => r#"
package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Rarity;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

public final class TypedInferenceMod implements ModInitializer {
    @Override
    public void onInitialize() {
        // 32 durability, rare. `durability` writes `MAX_STACK_SIZE` 1 after
        // `stacksTo(16)` (26.3 `Item$Properties.durability`), so the wand stacks
        // to 1. Only max_stack_size and rarity have a content-loader key, so
        // durability stays in the host record.
        Item wand = new Item(new Item.Properties().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("item")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "item"))).stacksTo(16).durability(32).rarity(Rarity.RARE));
        Registry.register(Registries.ITEM, Identifier.fromNamespaceAndPath("fixture", "wand"), wand);

        Block lamp = new Block(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))
                .strength(2.0F, 6.0F).requiresCorrectToolForDrops());
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "lamp"), lamp);

        // No template vocabulary for a sound event: the row must stay opaque.
        Registry.register(Registries.SOUND_EVENT,
                Identifier.fromNamespaceAndPath("fixture", "chime"),
                new Item(new Item.Properties().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("item")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "item")))));
    }
}
"#,
    }
}

fn construct(
    host: &mut StdHost,
    owner: &str,
    marker: &str,
    name: &str,
    descriptor: &str,
    args: &[Value],
) -> Value {
    host.invoke_instance(
        &MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        },
        &Value::Ref(Some(marker.into())),
        args,
    )
    .unwrap()
}

/// The registry `BuiltInRegistries.<field>` answers (a host handle).
fn built_in_registry(field: &str) -> Value {
    let field = MethodRef {
        owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
        name: field.into(),
        descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
    };
    StdHost::new().get_static(&field).unwrap()
}

/// The `Identifier` `Identifier.parse(text)` answers (a host handle).
fn parsed_id(text: &str) -> Value {
    let parse = MethodRef {
        owner: "net/minecraft/resources/Identifier".into(),
        name: "parse".into(),
        descriptor: "(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;".into(),
    };
    StdHost::new()
        .invoke(&parse, &[Value::Ref(Some(text.into()))])
        .unwrap()
}

/// Round 14 BL4: `Item$Properties.setId(key)` on `marker` with a real host key, as every MC 26.3
/// item builder needs before `Item.<init>` (which throws "Item id not set" otherwise).
fn set_item_id(host: &mut StdHost, marker: &str, id: &str) {
    let registry = StdHost::new()
        .get_static(&MethodRef {
            owner: "net/minecraft/core/registries/Registries".into(),
            name: "ITEM".into(),
            descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
        })
        .unwrap();
    let key = StdHost::new()
        .invoke(
            &MethodRef {
                owner: "net/minecraft/resources/ResourceKey".into(),
                name: "create".into(),
                descriptor: "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;".into(),
            },
            &[registry, parsed_id(id)],
        )
        .unwrap();
    construct(
        host,
        ITEM_PROPERTIES,
        marker,
        "setId",
        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/item/Item$Properties;",
        &[key],
    );
}

#[test]
fn fabric_fixture_infers_typed_item_and_block_declarations() {
    let (root, jar_path) = build_jar(
        "typed-inference",
        &game_stubs(),
        &typed_mod(),
        br#"{"schemaVersion":1,"id":"fixture-typed","version":"1.0","entrypoints":{"main":"demo.TypedInferenceMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    assert!(
        jar.native_declarations.is_empty(),
        "no metadata declarations"
    );
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();

    let keys = host
        .registrations()
        .iter()
        .map(|entry| entry.key())
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            "minecraft:item/fixture:wand",
            "minecraft:block/fixture:lamp",
            "minecraft:sound_event/fixture:chime",
        ]
    );

    let wand = &host.registrations()[0];
    assert_eq!(
        wand.declaration,
        Some(RegistryDeclaration::Item {
            template: "minecraft:brick".into(),
            properties: BTreeMap::from([
                // Not 16: `durability(32)` came after `stacksTo(16)` (review16 R1).
                ("max_stack_size".into(), "1".into()),
                ("rarity".into(), "rare".into()),
            ]),
        })
    );
    // The full chain is kept: `durability` has no loader key, so it is not
    // exported and cannot fail the declaration for an unknown property.
    // The item the jar `new`ed: a handle keyed `class#n`.
    let Value::Host(wand_handle) = &wand.value else {
        panic!("item value is not an object: {:?}", wand.value);
    };
    let wand_marker = wand_handle.key();
    assert_eq!(
        host.item_properties(wand_marker),
        Some(BTreeMap::from([
            ("damage".into(), "0".into()),
            ("durability".into(), "32".into()),
            ("rarity".into(), "rare".into()),
            ("stacksTo".into(), "1".into()),
        ]))
    );

    let lamp = &host.registrations()[1];
    assert_eq!(
        lamp.declaration,
        Some(RegistryDeclaration::Block {
            template: "minecraft:stone".into(),
            properties: BTreeMap::from([
                ("explosion_resistance".into(), "6".into()),
                ("hardness".into(), "2".into()),
                ("requires_tool".into(), "true".into()),
            ]),
            item: true,
        })
    );
    let Value::Host(lamp_handle) = &lamp.value else {
        panic!("block value is not an object: {:?}", lamp.value);
    };
    let lamp_marker = lamp_handle.key();
    assert_eq!(
        host.block_properties(lamp_marker),
        Some(BTreeMap::from([
            ("destroyTime".into(), "2".into()),
            ("explosionResistance".into(), "6".into()),
            ("requiresCorrectToolForDrops".into(), "true".into()),
        ]))
    );

    // The host has no item or block template for a sound event, so the row it
    // saw a builder for still stays opaque rather than inventing content.
    assert_eq!(host.registrations()[2].declaration, None);

    let _ = fs::remove_dir_all(root);
}

#[test]
fn explicit_declaration_replaces_an_inferred_one() {
    let mut host = StdHost::new();
    construct(
        &mut host,
        ITEM_PROPERTIES,
        "net/minecraft/world/item/Item$Properties#0",
        "<init>",
        "()V",
        &[],
    );
    set_item_id(
        &mut host,
        "net/minecraft/world/item/Item$Properties#0",
        "ruby:wand",
    );
    construct(
        &mut host,
        ITEM_PROPERTIES,
        "net/minecraft/world/item/Item$Properties#0",
        "stacksTo",
        "(I)Lnet/minecraft/world/item/Item$Properties;",
        &[Value::Int(16)],
    );
    construct(
        &mut host,
        ITEM,
        "net/minecraft/world/item/Item#0",
        "<init>",
        "(Lnet/minecraft/world/item/Item$Properties;)V",
        &[Value::Ref(Some(
            "net/minecraft/world/item/Item$Properties#0".into(),
        ))],
    );
    let register = MethodRef {
        owner: "net/minecraft/core/Registry".into(),
        name: "register".into(),
        descriptor: REGISTER.into(),
    };
    host.invoke(
        &register,
        &[
            built_in_registry("ITEM"),
            parsed_id("ruby:wand"),
            Value::Ref(Some("net/minecraft/world/item/Item#0".into())),
        ],
    )
    .unwrap();
    assert_eq!(
        host.registrations()[0].declaration,
        Some(RegistryDeclaration::Item {
            template: "minecraft:brick".into(),
            properties: BTreeMap::from([("max_stack_size".into(), "16".into())]),
        })
    );

    // An explicit adapter (metadata or a loader row) stays authoritative over
    // what the host inferred from the builder chain.
    let explicit = RegistryDeclaration::Item {
        template: "minecraft:brick".into(),
        properties: BTreeMap::new(),
    };
    host.attach_registration_declaration("minecraft:item", "ruby:wand", explicit.clone())
        .unwrap();
    assert_eq!(host.registrations()[0].declaration, Some(explicit.clone()));

    // An opaque registration keeps the all-or-nothing path: the first explicit
    // declaration lands, a second one cannot silently replace it.
    host.invoke(
        &register,
        &[
            built_in_registry("ITEM"),
            parsed_id("ruby:plain"),
            Value::Ref(Some("@indy:plain-item".into())),
        ],
    )
    .unwrap();
    host.attach_registration_declaration("minecraft:item", "ruby:plain", explicit.clone())
        .unwrap();
    let error = host
        .attach_registration_declaration("minecraft:item", "ruby:plain", explicit)
        .unwrap_err();
    assert!(
        error.contains("already has a declaration"),
        "unexpected error: {error}"
    );
}

#[test]
fn inference_records_a_plain_item_with_no_properties() {
    let mut host = StdHost::new();
    let properties = "net/minecraft/world/item/Item$Properties#0";
    construct(&mut host, ITEM_PROPERTIES, properties, "<init>", "()V", &[]);
    set_item_id(&mut host, properties, "ruby:plain");
    construct(
        &mut host,
        ITEM,
        "net/minecraft/world/item/Item#0",
        "<init>",
        "(Lnet/minecraft/world/item/Item$Properties;)V",
        &[Value::Ref(Some(properties.into()))],
    );
    host.invoke(
        &MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: "register".into(),
            descriptor: REGISTER.into(),
        },
        &[
            built_in_registry("ITEM"),
            parsed_id("ruby:plain"),
            Value::Ref(Some("net/minecraft/world/item/Item#0".into())),
        ],
    )
    .unwrap();

    // A builder with no settings is still a declaration: the mod said "an
    // item", and its empty chain is not the same as an opaque marker.
    assert_eq!(
        host.registrations()[0].declaration,
        Some(RegistryDeclaration::Item {
            template: "minecraft:brick".into(),
            properties: BTreeMap::new(),
        })
    );
    // A second builder keeps its own chain, and a marker no `new` site or
    // factory named stays unknown.
    let second = "net/minecraft/world/item/Item$Properties#1";
    construct(&mut host, ITEM_PROPERTIES, second, "<init>", "()V", &[]);
    construct(
        &mut host,
        ITEM_PROPERTIES,
        second,
        "stacksTo",
        "(I)Lnet/minecraft/world/item/Item$Properties;",
        &[Value::Int(1)],
    );
    assert_eq!(host.item_properties(properties), Some(BTreeMap::new()));
    assert_eq!(
        host.item_properties(second),
        Some(BTreeMap::from([("stacksTo".into(), "1".into())]))
    );
    assert_eq!(
        host.item_properties("net/minecraft/world/item/Item$Properties#9"),
        None
    );
}

#[test]
fn metadata_declaration_keeps_that_row_opaque_to_inference() {
    let (root, jar_path) = build_jar(
        "typed-inference-metadata",
        &game_stubs(),
        &typed_mod(),
        br#"{"schemaVersion":1,"id":"fixture-typed","version":"1.0","entrypoints":{"main":"demo.TypedInferenceMod"}}"#,
        Some(
            br#"{"schemaVersion":1,"id":"fixture-typed","registrations":[{"registry":"minecraft:item","id":"fixture:wand","kind":"item","template":"minecraft:stick"}]}"#,
        ),
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    assert_eq!(jar.native_declarations.len(), 1);
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();

    let row = |host: &StdHost, id: &str| {
        host.registrations()
            .iter()
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("{id} was not recorded"))
            .declaration
            .clone()
    };
    // The jar's own metadata is the explicit adapter for `fixture:wand`, so
    // the host leaves it opaque and the metadata merge stays authoritative.
    assert_eq!(row(&host, "fixture:wand"), None);
    // The block has no metadata row, so inference still supplies one.
    assert!(matches!(
        row(&host, "fixture:lamp"),
        Some(RegistryDeclaration::Block { .. })
    ));

    let _ = fs::remove_dir_all(root);
}

/// A vanilla `CraftingTableBlock` the jar `new`s is declared with the crafting table's template, so
/// the game gives it the 3x3 grid. A jar's own subclass (Runes' crafting altar) reaches the same
/// constructor through `super(...)`, but its own `useWithoutItem` opens its own menu: it keeps the
/// inferred template rather than borrowing the vanilla grid.
#[test]
fn only_a_vanilla_crafting_table_gets_the_crafting_table_template() {
    run_on_large_stack(only_a_vanilla_crafting_table_gets_the_crafting_table_template_body);
}

fn only_a_vanilla_crafting_table_gets_the_crafting_table_template_body() {
    let mut stubs = game_stubs();
    stubs.insert(
        "net/minecraft/world/level/block/CraftingTableBlock.java",
        r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class CraftingTableBlock extends Block {
    public CraftingTableBlock(BlockBehaviour.Properties properties) { super(properties); }
}"#,
    );
    let mod_sources = sources! {
        "demo/Altar.java" => r#"package demo;
import net.minecraft.world.level.block.CraftingTableBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Altar extends CraftingTableBlock {
    public Altar(BlockBehaviour.Properties properties) { super(properties); }
}"#,
        "demo/TableMod.java" => r#"package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.CraftingTableBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class TableMod implements ModInitializer {
    @Override
    public void onInitialize() {
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "table"),
                new CraftingTableBlock(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block"))).strength(2.5F)));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "altar"),
                new Altar(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block"))).strength(2.0F)));
    }
}"#,
    };
    let (root, jar_path) = build_jar(
        "typed-inference-crafting-table",
        &stubs,
        &mod_sources,
        br#"{"schemaVersion":1,"id":"fixture-table","version":"1.0","entrypoints":{"main":"demo.TableMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let template = |index: usize| match &host.registrations()[index].declaration {
        Some(RegistryDeclaration::Block { template, .. }) => template.clone(),
        other => panic!("row {index} is not a typed block: {other:?}"),
    };
    assert_eq!(template(0), "minecraft:crafting_table");
    assert_eq!(template(1), "minecraft:stone");
    let _ = fs::remove_dir_all(root);
}

/// A jar block's `createBlockStateDefinition` runs when its `super(...)` reaches any vanilla
/// block constructor, as `Block.<init>` calls it in the JVM. The properties it adds become the
/// declaration's state properties, with the values of the real 26.3 `BlockStateProperties`
/// (captured in `src/vanilla_block_state_properties.rs`), and the default is every property's
/// first value (`stateDefinition.any()`), `true` for a `BooleanProperty`. The stubs' fields are
/// declared with their real types, so the `getstatic` descriptors are the ones a real jar uses.
#[test]
fn a_jar_blocks_state_definition_runs_through_any_vanilla_constructor() {
    run_on_large_stack(a_jar_blocks_state_definition_runs_through_any_vanilla_constructor_body);
}

fn a_jar_blocks_state_definition_runs_through_any_vanilla_constructor_body() {
    let mut stubs = game_stubs();
    stubs.insert(
        "net/minecraft/world/level/block/Block.java",
        r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
public class Block {
    public Block(BlockBehaviour.Properties properties) { }
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) { }
    protected BlockState defaultBlockState() { return new BlockState(); }
    protected void registerDefaultState(BlockState state) { }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/CraftingTableBlock.java",
        r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class CraftingTableBlock extends Block {
    public CraftingTableBlock(BlockBehaviour.Properties properties) { super(properties); }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/piston/PistonBaseBlock.java",
        r#"package net.minecraft.world.level.block.piston;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class PistonBaseBlock extends Block {
    public PistonBaseBlock(BlockBehaviour.Properties properties) { super(properties); }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/FurnaceBlock.java",
        r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public class FurnaceBlock extends Block {
    public FurnaceBlock(BlockBehaviour.Properties properties) { super(properties); }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/BlockState.java",
        r#"package net.minecraft.world.level.block.state;
import net.minecraft.world.level.block.state.properties.Property;
public class BlockState {
    public <T> BlockState setValue(Property<T> property, T value) { return this; }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/StateDefinition.java",
        r#"package net.minecraft.world.level.block.state;
import net.minecraft.world.level.block.state.properties.Property;
public class StateDefinition<O, S> {
    public static class Builder<O, S> {
        public Builder<O, S> add(Property<?>... properties) { return this; }
    }
}"#,
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/properties/Property.java",
        "package net.minecraft.world.level.block.state.properties; public abstract class Property<T> { }",
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/properties/EnumProperty.java",
        "package net.minecraft.world.level.block.state.properties; public final class EnumProperty<T> extends Property<T> { }",
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/properties/BooleanProperty.java",
        "package net.minecraft.world.level.block.state.properties; public final class BooleanProperty extends Property<Boolean> { }",
    );
    stubs.insert(
        "net/minecraft/world/level/block/state/properties/BlockStateProperties.java",
        r#"package net.minecraft.world.level.block.state.properties;
public class BlockStateProperties {
    public static final EnumProperty<Object> HORIZONTAL_FACING = null;
    public static final BooleanProperty LIT = null;
}"#,
    );
    let mod_sources = sources! {
        // Runes' shape: a vanilla `CraftingTableBlock` subclass that adds `facing`.
        "demo/Altar.java" => r#"package demo;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.CraftingTableBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public final class Altar extends CraftingTableBlock {
    public Altar(BlockBehaviour.Properties properties) { super(properties); }
    @Override
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(BlockStateProperties.HORIZONTAL_FACING);
    }
}"#,
        // An override a jar subclass inherits from its jar superclass.
        "demo/LampBase.java" => r#"package demo;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public class LampBase extends Block {
    public LampBase(BlockBehaviour.Properties properties) { super(properties); }
    @Override
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(BlockStateProperties.LIT);
    }
    { registerDefaultState(defaultBlockState().setValue(BlockStateProperties.LIT, Boolean.valueOf(false))); }
}"#,
        "demo/Lamp.java" => r#"package demo;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Lamp extends LampBase {
    public Lamp(BlockBehaviour.Properties properties) { super(properties); }
}"#,
        // No jar override, and 26.3's `CraftingTableBlock` inherits `Block`'s empty
        // `createBlockStateDefinition`: exactly no state property, nothing counted.
        "demo/Inherited.java" => r#"package demo;
import net.minecraft.world.level.block.CraftingTableBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Inherited extends CraftingTableBlock {
    public Inherited(BlockBehaviour.Properties properties) { super(properties); }
}"#,
        // No jar override, but 26.3's `FurnaceBlock` inherits `AbstractFurnaceBlock`'s definition
        // (FACING, LIT), which the runtime does not run: counted, and no state set is claimed.
        // A vanilla block class in a subpackage (`block/piston/`) that declares its own
        // definition (FACING, EXTENDED in 26.3): counted the same way.
        "demo/Pusher.java" => r#"package demo;
import net.minecraft.world.level.block.piston.PistonBaseBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Pusher extends PistonBaseBlock {
    public Pusher(BlockBehaviour.Properties properties) { super(properties); }
}"#,
        "demo/Smelter.java" => r#"package demo;
import net.minecraft.world.level.block.FurnaceBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Smelter extends FurnaceBlock {
    public Smelter(BlockBehaviour.Properties properties) { super(properties); }
}"#,
        "demo/StateMod.java" => r#"package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class StateMod implements ModInitializer {
    @Override
    public void onInitialize() {
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "altar"),
                new Altar(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block"))).strength(2.0F)));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "lamp"),
                new Lamp(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "inherited"),
                new Inherited(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "smelter"),
                new Smelter(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "pusher"),
                new Pusher(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))));
    }
}"#,
    };
    let (root, jar_path) = build_jar(
        "typed-inference-block-states",
        &stubs,
        &mod_sources,
        br#"{"schemaVersion":1,"id":"fixture-states","version":"1.0","entrypoints":{"main":"demo.StateMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let properties = |index: usize| match &host.registrations()[index].declaration {
        Some(RegistryDeclaration::Block { properties, .. }) => properties.clone(),
        other => panic!("row {index} is not a typed block: {other:?}"),
    };
    let altar = properties(0);
    assert_eq!(
        altar.get("state_property:facing").map(String::as_str),
        Some("enum|north,south,west,east")
    );
    assert_eq!(
        altar.get("default_state:facing").map(String::as_str),
        Some("north")
    );
    let lamp = properties(1);
    assert_eq!(
        lamp.get("state_property:lit").map(String::as_str),
        Some("boolean|true,false")
    );
    assert_eq!(
        lamp.get("default_state:lit").map(String::as_str),
        Some("false")
    );
    let inherited = properties(2);
    assert!(
        !inherited
            .keys()
            .any(|key| key.starts_with("state_property:"))
    );
    // `FurnaceBlock`'s own constructor is counted (vanilla subclass constructors other than the
    // crafting table's stay unmodelled), so its row stays opaque: no declaration, no state set.
    assert!(host.registrations()[3].declaration.is_none());
    let counted: Vec<String> = host
        .unknown_host_calls()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.contains("createBlockStateDefinition"))
        .collect();
    assert_eq!(
        counted,
        [
            "net/minecraft/world/level/block/FurnaceBlock#createBlockStateDefinition(Lnet/minecraft/world/level/block/state/StateDefinition$Builder;)V",
            "net/minecraft/world/level/block/piston/PistonBaseBlock#createBlockStateDefinition(Lnet/minecraft/world/level/block/state/StateDefinition$Builder;)V",
        ],
        "only the FurnaceBlock and PistonBaseBlock chains add properties the runtime does not run"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn state_definition_builder_duplicate_is_counted() {
    run_on_large_stack(|| {
        let mut stubs = game_stubs();
        stubs.insert(
            "net/minecraft/world/level/block/Block.java",
            r#"package net.minecraft.world.level.block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
public class Block {
    public Block(BlockBehaviour.Properties properties) { }
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) { }
}"#,
        );
        stubs.insert(
            "net/minecraft/world/level/block/state/BlockState.java",
            "package net.minecraft.world.level.block.state; public class BlockState { }",
        );
        stubs.insert(
            "net/minecraft/world/level/block/state/StateDefinition.java",
            r#"package net.minecraft.world.level.block.state;
import net.minecraft.world.level.block.state.properties.Property;
public class StateDefinition<O, S> {
    public static class Builder<O, S> {
        public Builder<O, S> add(Property<?>... properties) { return this; }
    }
}"#,
        );
        stubs.insert(
            "net/minecraft/world/level/block/state/properties/Property.java",
            "package net.minecraft.world.level.block.state.properties; public abstract class Property<T> { }",
        );
        stubs.insert(
            "net/minecraft/world/level/block/state/properties/BooleanProperty.java",
            "package net.minecraft.world.level.block.state.properties; public final class BooleanProperty extends Property<Boolean> { }",
        );
        stubs.insert(
            "net/minecraft/world/level/block/state/properties/BlockStateProperties.java",
            r#"package net.minecraft.world.level.block.state.properties;
public class BlockStateProperties { public static final BooleanProperty LIT = null; }"#,
        );
        let mod_sources = sources! {
            "demo/Bad.java" => r#"package demo;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public final class Bad extends Block {
    public Bad(BlockBehaviour.Properties properties) { super(properties); }
    @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(BlockStateProperties.LIT, BlockStateProperties.LIT);
    }
}"#,
            "demo/BadMod.java" => r#"package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class BadMod implements ModInitializer {
    @Override public void onInitialize() {
        try { new Bad(BlockBehaviour.Properties.of().setId(net.minecraft.resources.ResourceKey.create(net.minecraft.resources.ResourceKey.createRegistryKey(net.minecraft.resources.Identifier.withDefaultNamespace("block")), net.minecraft.resources.Identifier.fromNamespaceAndPath("fixture", "block")))); }
        catch (IllegalArgumentException error) { System.out.println(error.getMessage()); }
    }
}"#,
        };
        let (root, jar_path) = build_jar(
            "typed-inference-builder-validation",
            &stubs,
            &mod_sources,
            br#"{"schemaVersion":1,"id":"fixture-builder","version":"1.0","entrypoints":{"main":"demo.BadMod"}}"#,
            None,
        );
        let jar = NativeJar::from_path(&jar_path).unwrap();
        let entry = jar.discover_entrypoint("main").unwrap();
        let mut host = jar.seed_host(StdHost::new());
        jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
            .unwrap();
        // Java throws `IllegalArgumentException` whose message names the block's `toString`
        // mid-construction, which the host cannot spell: the duplicate is counted instead of an
        // exception with an invented message (so nothing is printed here).
        assert!(host.unknown_host_calls().iter().any(|(call, _)| call
            == "net/minecraft/world/level/block/state/StateDefinition$Builder#validateProperty duplicate lit"));
        let _ = fs::remove_dir_all(root);
    });
}

/// This process's resident set, in KiB (`/proc/self/status` `VmRSS`), for the cost line the
/// builder-row tests print. `None` where procfs is missing; nothing asserts on it.
fn rss_kib() -> Option<u64> {
    fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()
}

/// A content mod that builds 1,200 blocks and 1,200 items, each from its own keyed builder,
/// in one static call, then churns 3,000 unregistered items in another.
fn many_mod() -> BTreeMap<&'static str, &'static str> {
    sources! {
        "demo/ManyMod.java" => r#"
package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

public final class ManyMod implements ModInitializer {
    static final int COUNT = 1200;

    @Override
    public void onInitialize() {
        ResourceKey<Registry<Block>> blocks = ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("block"));
        ResourceKey<Registry<Item>> items = ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("item"));
        for (int i = 0; i < COUNT; i++) {
            Identifier id = Identifier.fromNamespaceAndPath("fixture", "thing_" + i);
            Registry.register(Registries.BLOCK, id,
                    new Block(BlockBehaviour.Properties.of().setId(ResourceKey.create(blocks, id)).strength(1.5F)));
            Registry.register(Registries.ITEM, id,
                    new Item(new Item.Properties().setId(ResourceKey.create(items, id)).stacksTo(16)));
        }
    }

    public static void churnItems() {
        ResourceKey<Registry<Item>> items = ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("item"));
        for (int i = 0; i < 3000; i++) {
            new Item(new Item.Properties()
                    .setId(ResourceKey.create(items, Identifier.fromNamespaceAndPath("fixture", "tmp")))
                    .stacksTo(8));
        }
    }
}
"#,
    }
}

/// Round 15 (review14 R15-1). The builder tables used to stop at 512 rows and only emptied when
/// a call returned, so one static init past ~254 blocks or items had every later constructor
/// counted. Rows are now tracked by object identity with no fixed capacity (only a documented
/// `MAX_PROPERTY_BUILDER_ROWS` backstop far above any mod) and released with their objects: all
/// 2,400 constructors here are answered with 0 counts, every registration is typed, and the
/// rows a second call's 3,000 unregistered items made are gone once it returns while the
/// registered items keep theirs. Restoring the 512 cap fails the count; making item rows roots
/// again (as before round 15) fails the row count after the churn. Round 16 keeps a builder's
/// `setId` key in its row rather than a row of its own, so an item pair is two collector entries
/// where it was four: the churn is 3,000 items (it was 1,500) to pass the same doubling trigger.
#[test]
fn r15_one_call_builds_1200_blocks_and_1200_items_all_answered() {
    run_on_large_stack(r15_one_call_builds_1200_blocks_and_1200_items_body);
}

fn r15_one_call_builds_1200_blocks_and_1200_items_body() {
    const COUNT: usize = 1200;
    let (root, jar_path) = build_jar(
        "many-builders",
        &game_stubs(),
        &many_mod(),
        br#"{"schemaVersion":1,"id":"fixture-many","version":"1.0","entrypoints":{"main":"demo.ManyMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    let rss_before = rss_kib();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let rss_after = rss_kib();

    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "every keyed constructor must be answered: {:?}",
        host.unknown_host_calls()
    );
    assert_eq!(host.registrations().len(), 2 * COUNT);
    for (index, entry) in host.registrations().iter().enumerate() {
        let expected = if index % 2 == 0 {
            RegistryDeclaration::Block {
                template: "minecraft:stone".into(),
                properties: BTreeMap::from([
                    ("explosion_resistance".into(), "1.5".into()),
                    ("hardness".into(), "1.5".into()),
                ]),
                item: true,
            }
        } else {
            RegistryDeclaration::Item {
                template: "minecraft:brick".into(),
                properties: BTreeMap::from([("max_stack_size".into(), "16".into())]),
            }
        };
        assert_eq!(
            entry.declaration.as_ref(),
            Some(&expected),
            "registration {index} ({}) is not typed",
            entry.key()
        );
    }
    // The call returned and the heap collected: the builders are gone, each registered block and
    // item keeps its own row and the key it was built with.
    let rows = host.property_builder_rows();
    assert_eq!(rows, (COUNT, COUNT, 2 * COUNT));
    eprintln!(
        "r15 builder rows after {COUNT} blocks + {COUNT} items in one call: {rows:?}; \
         RSS {rss_before:?} -> {rss_after:?} KiB"
    );

    // Unchanged row counts alone would also pass if the churn's items never got rows: a
    // collection must actually have run during the call (review16 R5).
    let collections = host.collection_count();
    jar.invoke_method_with_args("demo/ManyMod", "churnItems", "()V", None, &[], &mut host)
        .unwrap();
    assert!(
        host.collection_count() > collections,
        "the churn must trigger a collection ({collections} before, {} after)",
        host.collection_count()
    );
    assert_eq!(
        host.unknown_host_call_count(),
        0,
        "{:?}",
        host.unknown_host_calls()
    );
    assert_eq!(
        host.property_builder_rows(),
        rows,
        "3000 unregistered items' builder and item rows must be collected with them"
    );
    let last_item = &host.registrations()[2 * COUNT - 1];
    let Value::Host(handle) = &last_item.value else {
        panic!("item value is not an object: {:?}", last_item.value);
    };
    assert_eq!(
        host.item_properties(handle.key()),
        Some(BTreeMap::from([("stacksTo".into(), "16".into())]))
    );

    let _ = fs::remove_dir_all(root);
}

/// Round 15 (review14 R15-4), end to end on the interpreter: a jar mod that forgets `setId` on a
/// Block's and an Item's builder. MC 26.3's `BlockBehaviour.<init>` ("Block id not set") and
/// `Item.<init>` ("Item id not set") throw NPE there, so each constructor is counted, and the
/// registration gets no inferred declaration. Answering either constructor without the id
/// (reverting the round-13 BL4 gating) fails this. HotSpot: `decaf-hotspot`
/// `gamemodel_carriers::r15_bl4_forgotten_set_id_is_counted_on_hotspot_both_loaders`.
#[test]
fn r15_bl4_jar_mod_that_forgets_set_id_is_counted() {
    run_on_large_stack(r15_bl4_jar_mod_that_forgets_set_id_body);
}

fn r15_bl4_jar_mod_that_forgets_set_id_body() {
    let mod_source = sources! {
        "demo/ForgetfulMod.java" => r#"
package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

public final class ForgetfulMod implements ModInitializer {
    @Override
    public void onInitialize() {
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "no_id_block"),
                new Block(BlockBehaviour.Properties.of().strength(2.0F)));
        Registry.register(Registries.ITEM, Identifier.fromNamespaceAndPath("fixture", "no_id_item"),
                new Item(new Item.Properties().stacksTo(4)));
    }
}
"#,
    };
    let (root, jar_path) = build_jar(
        "forgetful",
        &game_stubs(),
        &mod_source,
        br#"{"schemaVersion":1,"id":"fixture-forgetful","version":"1.0","entrypoints":{"main":"demo.ForgetfulMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    let result = jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host);
    let mut counted = host.unknown_host_calls();
    counted.sort();
    assert_eq!(
        counted,
        vec![
            (
                "net/minecraft/world/item/Item#<init>(Lnet/minecraft/world/item/Item$Properties;)V"
                    .to_owned(),
                1
            ),
            (
                "net/minecraft/world/level/block/Block#<init>(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V"
                    .to_owned(),
                1
            ),
        ],
        "both constructors must be counted (result: {result:?})"
    );
    // Whatever the run did after the counted constructors, nothing was inferred from a builder
    // the real constructor would have thrown on.
    assert!(
        host.registrations()
            .iter()
            .all(|entry| entry.declaration.is_none()),
        "{:?}",
        host.registrations()
            .iter()
            .map(|entry| (entry.key(), entry.declaration.clone()))
            .collect::<Vec<_>>()
    );

    let _ = fs::remove_dir_all(root);
}

/// `Blocks`, `BlockItem` (with the members 26.3's has that a link depends on), and a mod that
/// registers block items the ways mods do: beside their block, before it, twice for one block,
/// for a vanilla block, and through its own subclasses.
fn block_item_mod() -> (
    BTreeMap<&'static str, &'static str>,
    BTreeMap<&'static str, &'static str>,
) {
    let mut stubs = game_stubs();
    stubs.extend(sources! {
        "net/minecraft/world/level/block/Blocks.java" => r#"package net.minecraft.world.level.block;
public final class Blocks {
    public static final Block STONE = null;
}"#,
        "net/minecraft/world/item/BlockItem.java" => r#"package net.minecraft.world.item;
import net.minecraft.world.level.block.Block;
public class BlockItem extends Item {
    public BlockItem(Block block, Item.Properties properties) { super(properties); }
    public Block getBlock() { return null; }
    public void registerBlocks(java.util.Map<Block, Item> map, Item item) { }
    protected boolean mustSurvive() { return true; }
}"#,
    });
    let sources = sources! {
        "demo/AdvancedItem.java" => r#"package demo;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
public class AdvancedItem extends BlockItem {
    public AdvancedItem(Block block, Item.Properties properties) { super(block, properties); }
    public void addTooltips(String text) { }
}"#,
        "demo/ElsewhereItem.java" => r#"package demo;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
public class ElsewhereItem extends AdvancedItem {
    public ElsewhereItem(Block block, Item.Properties properties) { super(block, properties); }
    @Override public Block getBlock() { return null; }
}"#,
        "demo/UnmappedItem.java" => r#"package demo;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
public class UnmappedItem extends BlockItem {
    public UnmappedItem(Block block, Item.Properties properties) { super(block, properties); }
    @Override public void registerBlocks(java.util.Map<Block, Item> map, Item item) { }
}"#,
        "demo/FloatingItem.java" => r#"package demo;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
public class FloatingItem extends BlockItem {
    public FloatingItem(Block block, Item.Properties properties) { super(block, properties); }
    @Override protected boolean mustSurvive() { return false; }
}"#,
        "demo/BlockItemMod.java" => r#"package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.Item;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockBehaviour;

public final class BlockItemMod implements ModInitializer {
    private static Block newBlock(String path) {
        return new Block(BlockBehaviour.Properties.of().setId(ResourceKey.create(
                ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("block")),
                Identifier.fromNamespaceAndPath("fixture", path))).strength(50.0F, 1200.0F));
    }
    private static Block block(String path) {
        Block block = newBlock(path);
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", path), block);
        return block;
    }
    private static Item.Properties item(String path) {
        return new Item.Properties().setId(ResourceKey.create(
                ResourceKey.createRegistryKey(Identifier.withDefaultNamespace("item")),
                Identifier.fromNamespaceAndPath("fixture", path)));
    }
    private static void item(String path, Item item) {
        Registry.register(Registries.ITEM, Identifier.fromNamespaceAndPath("fixture", path), item);
    }
    @Override
    public void onInitialize() {
        item("ore", new BlockItem(block("ore"), item("ore").stacksTo(16)));
        item("advanced", new AdvancedItem(block("advanced"), item("advanced")));

        Block late = newBlock("late");
        item("late", new BlockItem(late, item("late")));
        Registry.register(Registries.BLOCK, Identifier.fromNamespaceAndPath("fixture", "late"), late);

        Block twin = block("twin");
        item("twin", new BlockItem(twin, item("twin")));
        item("twin_again", new BlockItem(twin, item("twin_again")));

        block("bare");
        item("bare", new Item(item("bare")));
        block("alone");

        item("floating", new FloatingItem(block("floating"), item("floating")));
        item("vanilla", new BlockItem(Blocks.STONE, item("vanilla")));

        item("elsewhere", new ElsewhereItem(block("elsewhere"), item("elsewhere")));
        item("unmapped", new UnmappedItem(block("unmapped"), item("unmapped")));
        item("loose", new BlockItem(newBlock("loose"), item("loose")));
        item("nothing", new BlockItem(null, item("nothing")));
    }
}"#,
    };
    (stubs, sources)
}

/// A `BlockItem` registration's declaration names the block it was constructed with, whatever
/// the registration order, the item's id or its class, and the block names the last item
/// registered for it (`Item.BY_BLOCK`). An item whose block is not known stays a plain item, and
/// is counted.
#[test]
fn registered_block_items_name_the_block_they_place() {
    run_on_large_stack(registered_block_items_name_the_block_they_place_body);
}

fn registered_block_items_name_the_block_they_place_body() {
    let (stubs, sources) = block_item_mod();
    let (root, jar_path) = build_jar(
        "typed-inference-block-items",
        &stubs,
        &sources,
        br#"{"schemaVersion":1,"id":"fixture-block-items","version":"1.0","entrypoints":{"main":"demo.BlockItemMod"}}"#,
        None,
    );
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let omissions = |host: &StdHost| {
        host.unknown_host_calls()
            .into_iter()
            .filter_map(|(call, count)| {
                call.strip_prefix("net/minecraft/core/Registry#register minecraft:item: ")
                    .filter(|omission| omission.contains("BlockItem"))
                    .map(|omission| (omission.to_owned(), count))
            })
            .collect::<BTreeMap<_, _>>()
    };
    assert!(omissions(&host).is_empty(), "nothing is settled yet");

    jar.link_block_items(&mut host);
    let settled = BTreeMap::from([
        // `elsewhere`, `unmapped`, `loose` and `nothing`.
        (
            "the block the BlockItem places is not known".to_owned(),
            4_usize,
        ),
        (
            "the declaration cannot make the BlockItem a vanilla block's item".to_owned(),
            1,
        ),
        (
            "the declaration cannot carry the BlockItem's own placement methods".to_owned(),
            1,
        ),
    ]);
    assert_eq!(omissions(&host), settled);
    jar.link_block_items(&mut host);
    assert_eq!(omissions(&host), settled, "a second pass counts nothing");

    let mut blocks = BTreeMap::new();
    let mut items = BTreeMap::new();
    for declaration in horizon_native_java::content::declarations(host.registrations()) {
        let file = declaration.file_json();
        let text = |key: &str| {
            file.get(key)
                .and_then(|value| value.as_str().map(str::to_owned))
        };
        if declaration.is_block() {
            blocks.insert(
                declaration.path().to_owned(),
                (file["item"].as_bool().unwrap(), text("block_item")),
            );
        } else {
            assert_eq!(text("template").as_deref(), Some("minecraft:brick"));
            items.insert(declaration.path().to_owned(), text("block"));
        }
    }
    let id = |path: &str| Some(format!("fixture:{path}"));
    let expected_items = BTreeMap::from(
        [
            ("ore", id("ore")),
            ("advanced", id("advanced")),
            ("late", id("late")),
            ("twin", id("twin")),
            ("twin_again", id("twin")),
            ("bare", None),
            ("floating", id("floating")),
            ("vanilla", Some("minecraft:stone".to_owned())),
            ("elsewhere", None),
            ("unmapped", None),
            ("loose", None),
            ("nothing", None),
        ]
        .map(|(path, block)| (path.to_owned(), block)),
    );
    assert_eq!(items, expected_items);
    let expected_blocks = BTreeMap::from(
        [
            ("ore", (false, id("ore"))),
            ("advanced", (false, id("advanced"))),
            ("late", (false, id("late"))),
            ("twin", (false, id("twin_again"))),
            // A plain item of the block's id is not its item.
            ("bare", (false, None)),
            // No item was registered: the inferred flag is untouched.
            ("alone", (true, None)),
            ("floating", (false, id("floating"))),
            ("elsewhere", (false, None)),
            ("unmapped", (false, None)),
        ]
        .map(|(path, block)| (path.to_owned(), block)),
    );
    assert_eq!(blocks, expected_blocks);

    let _ = fs::remove_dir_all(root);
}
