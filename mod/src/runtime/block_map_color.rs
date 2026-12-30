//! The constant map color a block's `BlockBehaviour$Properties` was given, as the `MapColor` id
//! Sunrise's block declaration takes (`BlockProperties.map_color`, 0 to 61).
//!
//! MC 26.3 (javap): `mapColor(MapColor)` stores `state -> color` (`lambda$mapColor$1` is
//! `aload_0; areturn`), and `BlockState`'s constructor applies the function once and keeps the
//! answer, which `getMapColor(BlockGetter, BlockPos)` reads. One captured `MapColor` is therefore
//! the color of every state of the block, whatever the position.
//!
//! Everything else stays undelivered: `mapColor(Function)`, `mapColor(DyeColor)` (its function
//! reads the dye), a counted read's placeholder, a color a copy may have brought, and every color
//! on a NeoForge surface, where the block class may override `IBlockExtension.getMapColor`.
//! So does a color the launch's Mixins may change on its way from the builder to the state
//! ([`StdHost::map_color_state_kept`]), and one whose builder field was written directly.
//!
//! The registration keeps its [`OMISSION`] count in every case: the runtime only records the
//! color. An embedder that declares it to a game reports what it declared beside that count.
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::runtime::builder_settings::{facet, uncarried};
use crate::runtime::{
    BLOCK_CLASS, BLOCK_PROPERTIES_CLASS, BLOCK_PROPERTIES_DESC, Host, HostKind, MethodRef,
    RegistryDeclaration, RegistryEntry, StdHost, Value, bootstrap_constants, builder_row_mut,
    expect_ref,
};

/// The [`RegistryDeclaration::Block`] property holding the id.
pub(crate) const PROPERTY: &str = "map_color";

/// The key each inferred block whose builder was given a map color is counted under.
pub const OMISSION: &str = uncarried::BLOCK_KEYS[0].1;

/// The last id `BlockProperties.map_color` takes, 26.3's `GLOW_LICHEN`.
const LAST_ID: u8 = 61;

/// The id `setter` gives every state, when its argument proves one.
fn constant(setter: &MethodRef, args: &[Value]) -> Option<u8> {
    let [Value::Host(handle)] = args else {
        return None;
    };
    let params = setter
        .descriptor
        .strip_prefix('(')?
        .strip_suffix(BLOCK_PROPERTIES_DESC)?
        .strip_suffix(')')?;
    if params != "Lnet/minecraft/world/level/material/MapColor;"
        || handle.kind() != HostKind::MapColor
        || !handle.canonical()
    {
        return None;
    }
    let (id, _) = bootstrap_constants::map_color(handle.key())?;
    u8::try_from(id).ok().filter(|id| *id <= LAST_ID)
}

impl StdHost {
    /// Note what the builder method `setter` left as the map color of the tracked block builder
    /// `marker`: a `mapColor` call replaces an earlier color, with an unknown one unless
    /// [`constant`] proves it. Any other method changes nothing here.
    pub(crate) fn note_block_map_color(
        &mut self,
        marker: &str,
        setter: &MethodRef,
        args: &[Value],
    ) {
        if setter.owner != BLOCK_PROPERTIES_CLASS || setter.name != "mapColor" {
            return;
        }
        let color = constant(setter, args).filter(|_| !self.is_neoforge_game_classes());
        // A call that changes nothing leaves the record shared.
        if self
            .block_property_builders
            .get(marker)
            .is_some_and(|row| row.map_color() != color)
            && let Some(row) = builder_row_mut(&mut self.block_property_builders, marker)
        {
            row.set_map_color(color);
        }
    }
}

const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
const STATE_BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
const STATE: &str = "net/minecraft/world/level/block/state/BlockState";
const STATE_HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
const BLOCK_CTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
const STATE_CTOR: &str = "(Lnet/minecraft/world/level/block/Block;[Lnet/minecraft/world/level/block/state/properties/Property;[Ljava/lang/Comparable;)V";
const HOLDER_CTOR: &str = "(Ljava/lang/Object;[Lnet/minecraft/world/level/block/state/properties/Property;[Ljava/lang/Comparable;)V";
const GET_MAP_COLOR: &str = "(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/material/MapColor;";
const COLOR_FUNCTION: &str = "Ljava/util/function/Function;";

/// Whether `field` is `Properties.mapColor`, with HotSpot's `:` before the descriptor or without.
/// The owner is not compared: a subclass or a Mixin names the field through its own class.
pub(crate) fn is_function_field(field: &MethodRef) -> bool {
    let descriptor = field.descriptor.as_str();
    field.name == "mapColor" && descriptor.strip_prefix(':').unwrap_or(descriptor) == COLOR_FUNCTION
}

impl StdHost {
    /// Whether every state of a block has the color its builder's record holds, as far as the
    /// launch's Mixins go.
    ///
    /// MC 26.3 (javap): `BlockBehaviour.<init>` stores the builder in `properties` (110).
    /// `BlockStateBase.<init>` reads it back (18), applies its `mapColor` once and stores the
    /// answer (89..107), and `getMapColor` returns that field. So no selected Mixin may have code
    /// in or in place of a constructor of these classes or the getter, nor open one of the three
    /// fields for a later store. Another handler on these classes, or a field initializer of a
    /// Mixin's own, changes nothing here.
    ///
    /// `false` while the selection is pending, incomplete or changed since it was read. What
    /// reflection in a handler's unfollowed code does stays unproven (`game_mixin_gate.rs`, R1).
    pub(crate) fn map_color_state_kept(&self) -> bool {
        let none = |_: &str| false;
        !self.is_neoforge_game_classes()
            && [
                (STATE_BASE, "<init>", STATE_CTOR),
                (STATE, "<init>", STATE_CTOR),
                (STATE_HOLDER, "<init>", HOLDER_CTOR),
                (STATE_BASE, "getMapColor", GET_MAP_COLOR),
                // A method merged into a subclass overrides the base's; one merged into the
                // superclass is refused as well.
                (STATE, "getMapColor", GET_MAP_COLOR),
                (STATE_HOLDER, "getMapColor", GET_MAP_COLOR),
                (BLOCK_CLASS, "<init>", BLOCK_CTOR),
                (BEHAVIOUR, "<init>", BLOCK_CTOR),
            ]
            .iter()
            .all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &none)
            })
            && [
                (
                    STATE_BASE,
                    "mapColor",
                    "Lnet/minecraft/world/level/material/MapColor;",
                ),
                (BEHAVIOUR, "properties", BLOCK_PROPERTIES_DESC),
                (BLOCK_PROPERTIES_CLASS, "mapColor", COLOR_FUNCTION),
            ]
            .iter()
            .all(|(owner, name, descriptor)| self.game_field_untouched(owner, name, descriptor))
    }

    /// The map colors an embedder may declare, by block id. A selection that changed after the
    /// registrations leaves none proven.
    pub fn declared_map_colors(&self) -> BTreeMap<String, u8> {
        let colors = declared(self.registrations());
        if colors.is_empty() || self.map_color_state_kept() {
            colors
        } else {
            BTreeMap::new()
        }
    }

    /// Forget the color of the builder `receiver` when `field` is its color function: the host
    /// does not read what was written. A later proven `mapColor` makes it known again. A block
    /// already built keeps the color its constructor copied.
    pub(crate) fn forget_written_map_color(&mut self, receiver: &Value, field: &MethodRef) {
        if is_function_field(field)
            && let Some(marker) = expect_ref(receiver)
            && self
                .block_property_builders
                .get(marker)
                .is_some_and(|row| row.map_color().is_some())
            && let Some(row) = builder_row_mut(&mut self.block_property_builders, marker)
        {
            row.mark_unknown(facet::MAP_COLOR);
        }
    }

    /// [`Self::forget_written_map_color`] for a write whose builder is not known. The records do
    /// not tell a builder from a block that is not registered yet, so both lose their color.
    pub(crate) fn forget_every_written_map_color(&mut self, field: &MethodRef) {
        if !is_function_field(field) {
            return;
        }
        for row in self.block_property_builders.values_mut() {
            if row.map_color().is_some() {
                Arc::make_mut(row).mark_unknown(facet::MAP_COLOR);
            }
        }
    }
}

/// The recorded color of each typed block of `entries`, by id. The first typed declaration of an
/// id decides, as it is the one the game is given. An embedder asks
/// [`StdHost::declared_map_colors`], which also checks the launch as it is now.
fn declared(entries: &[RegistryEntry]) -> BTreeMap<String, u8> {
    let mut colors = BTreeMap::new();
    for entry in entries {
        if let Some(RegistryDeclaration::Block { properties, .. }) = &entry.declaration {
            colors.entry(entry.id.clone()).or_insert_with(|| {
                properties
                    .get(PROPERTY)
                    .and_then(|id| id.parse::<u8>().ok())
                    .filter(|id| *id <= LAST_ID)
            });
        }
    }
    colors
        .into_iter()
        .filter_map(|(id, color)| Some((id, color?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::{Access, HostContext, HostSession, Routes};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{ClassFile, GameMixins, HostRef, NativeJar, Selection, host_ids, identifier_value};
    use std::collections::BTreeSet;

    const MAP_COLOR: &str = "Lnet/minecraft/world/level/material/MapColor;";
    const FUNCTION: &str = "Ljava/util/function/Function;";
    const DYE: &str = "Lnet/minecraft/world/item/DyeColor;";
    const BLOCK: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";

    fn properties(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: format!("({params}){BLOCK_PROPERTIES_DESC}"),
        }
    }

    fn color(name: &str) -> Value {
        Value::Host(HostRef::new(HostKind::MapColor, name))
    }

    fn builder(host: &mut StdHost) -> Value {
        host.invoke(&properties("of", ""), &[]).unwrap()
    }

    fn set(host: &mut StdHost, builder: &Value, name: &str, params: &str, args: &[Value]) {
        host.invoke_instance(&properties(name, params), builder, args)
            .unwrap();
    }

    /// Builds `demo:<id>` from `builder`.
    fn block(host: &mut StdHost, builder: &Value, id: &str, serial: usize) -> Value {
        let key = host_ids::resource_key_named("minecraft:block", &format!("demo:{id}"));
        set(
            host,
            builder,
            "setId",
            "Lnet/minecraft/resources/ResourceKey;",
            &[key],
        );
        let block = Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("demo/Block#{serial}"),
        ));
        let constructor = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: format!("({BLOCK_PROPERTIES_DESC})V"),
        };
        host.invoke_instance(&constructor, &block, std::slice::from_ref(builder))
            .unwrap();
        block
    }

    fn register(host: &mut StdHost, id: &str, block: &Value) {
        let registry = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "BLOCK".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        host.invoke(
            &MethodRef {
                owner: "net/minecraft/core/Registry".into(),
                name: "register".into(),
                descriptor: "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;".into(),
            },
            &[registry, identifier_value("demo", id), block.clone()],
        )
        .unwrap();
    }

    fn omissions(host: &StdHost) -> usize {
        host.unknown_host_calls()
            .into_iter()
            .find_map(|(key, count)| (key == OMISSION).then_some(count))
            .unwrap_or(0)
    }

    #[test]
    fn every_captured_color_is_an_id_the_declaration_takes() {
        let setter = properties("mapColor", MAP_COLOR);
        let ids = crate::runtime::vendored_map_colors_26_3_tsv::VENDORED_DATA
            .lines()
            .map(|row| constant(&setter, &[color(row.split('\t').next().unwrap())]).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids, (0..=LAST_ID).collect::<Vec<_>>());
        assert!(OMISSION.ends_with("the requested map color"));
    }

    /// The constructor's snapshot decides, the last `mapColor` before it wins, and the
    /// registration is counted exactly as it was before the color was recorded.
    #[test]
    fn a_registered_block_declares_the_color_it_was_built_with() {
        let mut host = StdHost::new();
        let shared = builder(&mut host);
        set(&mut host, &shared, "mapColor", MAP_COLOR, &[color("WOOD")]);
        let wood = block(&mut host, &shared, "wood", 1);
        set(&mut host, &shared, "mapColor", MAP_COLOR, &[color("ICE")]);
        set(&mut host, &shared, "mapColor", MAP_COLOR, &[color("NONE")]);
        let none = block(&mut host, &shared, "none", 2);
        let plain = builder(&mut host);
        let plain = block(&mut host, &plain, "plain", 3);
        assert_eq!(host.unknown_host_call_count(), 0);
        for (id, block) in [("wood", &wood), ("none", &none), ("plain", &plain)] {
            register(&mut host, id, block);
        }
        // `plain` never named a color: nothing is declared for it, and nothing counted.
        assert_eq!(
            declared(host.registrations()),
            BTreeMap::from([("demo:none".to_owned(), 0), ("demo:wood".to_owned(), 13)])
        );
        assert_eq!(omissions(&host), 2);
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    /// A function or dye after a constant replaces it with a color this module does not know.
    #[test]
    fn an_unproven_color_replaces_a_proven_one() {
        for (serial, (params, arg)) in [
            (
                FUNCTION,
                Value::Host(HostRef::new(HostKind::Callback, "demo/function")),
            ),
            (
                DYE,
                Value::Host(HostRef::new(
                    HostKind::JarObject,
                    "net/minecraft/world/item/DyeColor#01",
                )),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut host = StdHost::new();
            let builder = builder(&mut host);
            set(&mut host, &builder, "mapColor", MAP_COLOR, &[color("WOOD")]);
            set(&mut host, &builder, "mapColor", params, &[arg]);
            let block = block(&mut host, &builder, "unproven", serial + 1);
            register(&mut host, "unproven", &block);
            assert!(declared(host.registrations()).is_empty(), "{params}");
            assert_eq!(omissions(&host), 1, "{params}");
        }
    }

    /// An unmodelled setter may write the color. Restoring the facets a declaration needs does
    /// not bring the color back; another `mapColor` does.
    #[test]
    fn an_unknown_setter_forgets_the_color_until_it_is_set_again() {
        for again in [false, true] {
            let mut host = StdHost::new();
            let builder = builder(&mut host);
            set(&mut host, &builder, "mapColor", MAP_COLOR, &[color("WOOD")]);
            set(&mut host, &builder, "setFlammable", "", &[]);
            set(&mut host, &builder, "noCollision", "", &[]);
            set(&mut host, &builder, "strength", "F", &[Value::Float(1.0)]);
            set(&mut host, &builder, "friction", "F", &[Value::Float(0.6)]);
            set(&mut host, &builder, "requiresCorrectToolForDrops", "", &[]);
            if again {
                set(&mut host, &builder, "mapColor", MAP_COLOR, &[color("WOOD")]);
            }
            let block = block(&mut host, &builder, "restored", 1);
            register(&mut host, "restored", &block);
            let expected = again.then(|| ("demo:restored".to_owned(), 13));
            assert_eq!(
                declared(host.registrations()),
                expected.into_iter().collect::<BTreeMap<_, _>>()
            );
            assert_eq!(omissions(&host), 1);
        }
    }

    /// A copy's color is its source's live one, which the source's snapshot does not prove.
    #[test]
    fn a_copy_declares_no_color() {
        for (serial, factory) in ["ofFullCopy", "ofLegacyCopy"].into_iter().enumerate() {
            let mut host = StdHost::new();
            let source = builder(&mut host);
            set(&mut host, &source, "mapColor", MAP_COLOR, &[color("WOOD")]);
            let source = block(&mut host, &source, "source", 1);
            let copy = host
                .invoke(&properties(factory, BLOCK), std::slice::from_ref(&source))
                .unwrap();
            set(&mut host, &copy, "noCollision", "", &[]);
            set(&mut host, &copy, "strength", "F", &[Value::Float(1.0)]);
            set(&mut host, &copy, "friction", "F", &[Value::Float(0.6)]);
            set(&mut host, &copy, "requiresCorrectToolForDrops", "", &[]);
            let block = block(&mut host, &copy, "copy", serial + 2);
            register(&mut host, "copy", &block);
            assert!(declared(host.registrations()).is_empty(), "{factory}");
            assert_eq!(omissions(&host), 1, "{factory}");
        }
    }

    #[test]
    fn a_neoforge_surface_declares_no_color() {
        let mut host = StdHost::new();
        host.set_neoforge_game_classes_if_unset(true);
        let builder = builder(&mut host);
        set(&mut host, &builder, "mapColor", MAP_COLOR, &[color("WOOD")]);
        let row = &host.block_property_builders[crate::runtime::expect_ref(&builder).unwrap()];
        assert_eq!(row.map_color(), None);
        assert_eq!(row.uncarried(), uncarried::OPAQUE_MAP_COLOR);
    }

    #[test]
    fn the_first_typed_declaration_of_an_id_decides() {
        let entry = |id: &str, color: Option<&str>| RegistryEntry {
            registry: "minecraft:block".into(),
            id: id.into(),
            value: Value::Void,
            declaration: Some(RegistryDeclaration::Block {
                template: "minecraft:stone".into(),
                properties: color
                    .map(|color| (PROPERTY.to_owned(), color.to_owned()))
                    .into_iter()
                    .collect(),
                item: false,
            }),
        };
        assert_eq!(
            declared(&[
                entry("a:first", Some("13")),
                entry("a:first", Some("7")),
                entry("a:unset", None),
                entry("a:unset", Some("7")),
                entry("a:past", Some("62")),
            ]),
            BTreeMap::from([("a:first".to_owned(), 13)])
        );
    }

    /// `demo:guarded`, built with WOOD and not registered yet.
    fn wood_block(host: &mut StdHost) -> Value {
        let builder = builder(host);
        set(host, &builder, "mapColor", MAP_COLOR, &[color("WOOD")]);
        block(host, &builder, "guarded", 1)
    }

    /// Register [`wood_block`] and answer whether its color is declared. The block is typed and
    /// its color request counted once, alone, whatever the answer.
    fn declares_wood(host: &mut StdHost, block: &Value) -> bool {
        register(host, "guarded", block);
        let Some(RegistryDeclaration::Block { properties, .. }) =
            &host.registrations()[0].declaration
        else {
            panic!("no typed declaration");
        };
        let recorded = properties.get(PROPERTY).map(String::as_str);
        assert!(matches!(recorded, None | Some("13")), "{recorded:?}");
        let recorded = recorded.is_some();
        assert_eq!(omissions(host), 1);
        assert_eq!(host.unknown_host_call_count(), 1);
        assert_eq!(!host.declared_map_colors().is_empty(), recorded);
        recorded
    }

    fn selection(classes: &BTreeMap<String, ClassFile>, rows: &[(&str, &str)]) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = rows
            .iter()
            .map(|(mixin, target)| (format!("demo/{mixin}"), [(*target).to_owned()].into()))
            .collect();
        Selection::build(&rows, vec![], &|name| classes.get(name)).with_empty_field_stores()
    }

    /// Each Mixin that may come between the builder's color and the state's withholds it. The
    /// registration stays typed and counted as without the Mixin.
    #[test]
    fn a_mixin_on_the_state_copy_withholds_the_color() {
        const REDIRECT: &str = "@Redirect(method = \"<init>\", at = @At(value = \"INVOKE\", target = \"Ljava/util/function/Function;apply(Ljava/lang/Object;)Ljava/lang/Object;\")) \
             private Object h(java.util.function.Function<Object, Object> f, Object state) { return null; }";
        const VARIABLE: &str = "@ModifyVariable(method = \"<init>\", at = @At(\"STORE\")) \
             private BlockBehaviour.Properties h(BlockBehaviour.Properties p) { return null; }";
        const CANCEL: &str = "@Inject(method = \"getMapColor\", at = @At(\"HEAD\"), cancellable = true) \
             private void h(CallbackInfo ci) {}";
        const MERGED: &str = "public MapColor getMapColor(net.minecraft.world.level.BlockGetter level, \
             net.minecraft.core.BlockPos pos) { return null; }";
        const INIT: &str =
            "@Inject(method = \"<init>\", at = @At(\"TAIL\")) private void h(CallbackInfo ci) {}";
        const GAMEPLAY: &str = "@Unique private final Object cache = new Object(); \
             @Inject(method = \"getDestroySpeed\", at = @At(\"HEAD\"), cancellable = true) \
             private void h(CallbackInfo ci) {}";
        let cases = [
            ("Redirected", STATE_BASE, REDIRECT, false),
            ("Swapped", STATE_BASE, VARIABLE, false),
            ("BaseCancel", STATE_BASE, CANCEL, false),
            ("StateCancel", STATE, CANCEL, false),
            ("BaseMerged", STATE_BASE, MERGED, false),
            ("StateMerged", STATE, MERGED, false),
            ("HolderMerged", STATE_HOLDER, MERGED, false),
            ("StateInit", STATE, INIT, false),
            ("HolderInit", STATE_HOLDER, INIT, false),
            ("BlockInit", BLOCK_CLASS, INIT, false),
            ("BehaviourInit", BEHAVIOUR, INIT, false),
            (
                "OpenColor",
                STATE_BASE,
                "@Shadow @Final @Mutable private MapColor mapColor;",
                false,
            ),
            (
                "OpenProperties",
                BEHAVIOUR,
                "@Shadow @Final @Mutable protected BlockBehaviour.Properties properties;",
                false,
            ),
            (
                "ColorSetter",
                BLOCK_PROPERTIES_CLASS,
                "@Accessor(\"mapColor\") abstract void demo$color(java.util.function.Function<?, ?> f);",
                false,
            ),
            (
                "ColorGetter",
                BLOCK_PROPERTIES_CLASS,
                "@Accessor(\"mapColor\") abstract java.util.function.Function<?, ?> demo$color();",
                true,
            ),
            ("Gameplay", STATE_BASE, GAMEPLAY, true),
            ("BlockGameplay", BLOCK_CLASS, GAMEPLAY, true),
            ("BehaviourGameplay", BEHAVIOUR, GAMEPLAY, true),
        ];
        let mut sources: Vec<(String, String)> = [
            (
                "org/spongepowered/asm/mixin/Unique",
                "public @interface Unique {}",
            ),
            (
                "org/spongepowered/asm/mixin/injection/Redirect",
                "public @interface Redirect { String[] method() default {}; At at(); }",
            ),
            (
                "org/spongepowered/asm/mixin/injection/ModifyVariable",
                "public @interface ModifyVariable { String[] method() default {}; At at(); }",
            ),
            ("net/minecraft/core/BlockPos", "public class BlockPos {}"),
            (
                "net/minecraft/world/level/BlockGetter",
                "public interface BlockGetter {}",
            ),
            (
                "net/minecraft/world/level/material/MapColor",
                "public class MapColor {}",
            ),
            (
                BEHAVIOUR,
                "public class BlockBehaviour { public static class Properties {} }",
            ),
        ]
        .into_iter()
        .map(|(class, body)| {
            let package = class.rsplit_once('/').unwrap().0.replace('/', ".");
            (
                format!("{class}.java"),
                format!("package {package}; {body}"),
            )
        })
        .collect();
        for (name, target, body, _) in &cases {
            let target = target.replace('/', ".");
            sources.push((
                format!("demo/{name}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.gen.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     import net.minecraft.world.level.block.state.BlockBehaviour; \
                     import net.minecraft.world.level.material.MapColor; \
                     @Mixin(targets = \"{target}\") public abstract class {name} {{ {body} }}"
                ),
            ));
        }
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(classes) = javac("map-color-state", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        for (name, target, _, kept) in cases {
            for unknown_states in [false, true] {
                let mut host = StdHost::new();
                let block = wood_block(&mut host);
                if unknown_states {
                    // What `retain_plain_block` leaves of a block whose state graph is unproven.
                    let marker = expect_ref(&block).unwrap().clone();
                    host.unknown_block_state_definitions.insert(marker);
                }
                let selected = selection(&classes, &[(name, target)]);
                host.install_game_mixins(GameMixins::Selected(selected.into()));
                assert_eq!(declares_wood(&mut host, &block), kept, "{name}");
            }
        }
    }

    /// Only a selection known to be whole proves that nothing changes the copy.
    #[test]
    fn an_unsettled_selection_withholds_the_color() {
        let unread = |target: &str| selection(&BTreeMap::new(), &[("Unread", target)]);
        let incomplete = |target: &str| {
            let mut selection = Selection::default().with_empty_field_stores();
            selection.mark_incomplete(&[target.to_owned()].into());
            selection
        };
        let selected = |selection: Selection| GameMixins::Selected(selection.into());
        let mut cases = vec![
            (GameMixins::Absent, true),
            (GameMixins::Pending, false),
            (
                selected(Selection::default().with_empty_field_stores()),
                true,
            ),
            (selected(unread("net/minecraft/world/level/Level")), true),
            (
                selected(incomplete("net/minecraft/world/level/Level")),
                true,
            ),
        ];
        for target in [
            STATE_BASE,
            STATE,
            STATE_HOLDER,
            BLOCK_CLASS,
            BEHAVIOUR,
            BLOCK_PROPERTIES_CLASS,
        ] {
            cases.push((selected(unread(target)), false));
            cases.push((selected(incomplete(target)), false));
        }
        for (index, (mixins, kept)) in cases.into_iter().enumerate() {
            let mut host = StdHost::new();
            let block = wood_block(&mut host);
            host.install_game_mixins(mixins);
            assert_eq!(declares_wood(&mut host, &block), kept, "case {index}");
        }
        // The surface was settled as NeoForge's only after the builder took its color.
        let mut host = StdHost::new();
        let block = wood_block(&mut host);
        host.set_neoforge_game_classes_if_unset(true);
        assert!(!declares_wood(&mut host, &block));
    }

    /// A selection that changes after the registration takes the recorded color back, and one
    /// that changed before it lets none be recorded. The late selection itself counts once.
    #[test]
    fn a_late_selection_withholds_the_color() {
        for before in [false, true] {
            let mut host = StdHost::new();
            let block = wood_block(&mut host);
            host.install_game_mixins(GameMixins::Selected(
                Selection::default().with_empty_field_stores().into(),
            ));
            if before {
                host.note_late_selection();
            }
            register(&mut host, "guarded", &block);
            assert_eq!(declared(host.registrations()).is_empty(), before);
            assert_eq!(host.declared_map_colors().is_empty(), before);
            host.note_late_selection();
            assert!(host.declared_map_colors().is_empty());
            assert_eq!(omissions(&host), 1);
            assert_eq!(host.unknown_host_call_count(), 2);
        }
    }

    fn function_field(descriptor: &str) -> MethodRef {
        MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: "mapColor".into(),
            descriptor: descriptor.into(),
        }
    }

    /// The write HotSpot reports: only the written builder loses its color, and a block already
    /// built from it keeps its own. The bridge counts the write, the host adds nothing.
    #[test]
    fn a_reported_field_write_forgets_only_its_builder() {
        for descriptor in [FUNCTION.to_owned(), format!(":{FUNCTION}")] {
            let field = function_field(&descriptor);
            let mut host = StdHost::new();
            let written = builder(&mut host);
            let sibling = builder(&mut host);
            for b in [&written, &sibling] {
                set(&mut host, b, "mapColor", MAP_COLOR, &[color("WOOD")]);
            }
            let built = block(&mut host, &written, "built", 1);
            let row = |host: &StdHost, value: &Value| {
                host.block_property_builders[expect_ref(value).unwrap()].map_color()
            };
            for other in [
                MethodRef {
                    name: "soundType".into(),
                    ..field.clone()
                },
                function_field(MAP_COLOR),
            ] {
                assert!(!host.forget_written_builder_field(&written, &other, Some(true)));
                host.forget_unidentified_builder_field(&other);
            }
            assert_eq!(row(&host, &written), Some(13));
            assert!(!host.forget_written_builder_field(&written, &field, Some(true)));
            assert_eq!(row(&host, &written), None);
            assert_eq!(row(&host, &sibling), Some(13));
            assert_eq!(row(&host, &built), Some(13));
            // A copy-on-write row: the next color belongs to the builder alone.
            set(&mut host, &written, "mapColor", MAP_COLOR, &[color("ICE")]);
            assert!(row(&host, &written).is_some_and(|id| id != 13));
            assert_eq!(row(&host, &built), Some(13));
            // The receiver could not be identified.
            host.forget_unidentified_builder_field(&field);
            for value in [&written, &sibling, &built] {
                assert_eq!(row(&host, value), None);
            }
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    /// A `putfield` in the runtime: stored and uncounted as before, with the color forgotten.
    #[test]
    fn a_direct_field_write_forgets_the_color_until_it_is_set_again() {
        let function = || Value::Host(HostRef::new(HostKind::Callback, "demo/function"));
        for (value, again) in [
            (Value::Ref(None), false),
            (function(), false),
            (function(), true),
        ] {
            let mut session = HostSession::new(
                NativeJar::default(),
                StdHost::new(),
                Arc::new(Routes::default()),
            );
            let field = function_field(FUNCTION);
            let builder = {
                let mut ctx = session.enter();
                let builder = ctx
                    .call_member(Access::Static, properties("of", ""), None, &[])
                    .unwrap();
                let wood = |ctx: &mut HostContext<'_, '_>| {
                    let setter = properties("mapColor", MAP_COLOR);
                    ctx.call_member(Access::Virtual, setter, Some(&builder), &[color("WOOD")])
                        .unwrap();
                };
                wood(&mut ctx);
                let args = std::slice::from_ref(&value);
                ctx.call_member(Access::PutField, field.clone(), Some(&builder), args)
                    .unwrap();
                let read = ctx.call_member(Access::GetField, field, Some(&builder), &[]);
                assert_eq!(read.unwrap(), value);
                assert_eq!(ctx.host().unknown_host_call_count(), 0);
                if again {
                    wood(&mut ctx);
                }
                builder
            };
            let host = session.host_mut();
            let block = block(host, &builder, "guarded", 1);
            assert_eq!(declares_wood(host, &block), again);
        }
    }
}
