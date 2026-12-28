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
//! ([`StdHost::block_setting_kept`]), and one whose builder field was written directly.
//!
//! Such a registration is counted under [`OMISSION`]. A color the declaration states is not: the
//! content file and the mod's block declaration both carry it, and Sunrise draws the block with it
//! on maps (`block_gameplay.rs`). An embedder that has to withhold one reports that itself.
use std::collections::BTreeMap;

use crate::runtime::block_gameplay::Setting;
use crate::runtime::builder_settings::uncarried;
use crate::runtime::{
    BLOCK_PROPERTIES_DESC, HostKind, MethodRef, RegistryDeclaration, RegistryEntry, StdHost, Value,
    bootstrap_constants,
};

/// The [`RegistryDeclaration::Block`] property holding the id.
pub(crate) const PROPERTY: &str = "map_color";

/// The key each inferred block whose builder was given a map color is counted under.
pub const OMISSION: &str = uncarried::BLOCK_KEYS[0].1;

/// The last id `BlockProperties.map_color` takes, 26.3's `GLOW_LICHEN`.
pub(crate) const LAST_ID: u8 = 61;

/// The id `setter` gives every state, when its argument proves one.
pub(crate) fn constant(setter: &MethodRef, args: &[Value]) -> Option<u8> {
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

pub(crate) const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
pub(crate) const STATE_BASE: &str =
    "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
pub(crate) const STATE: &str = "net/minecraft/world/level/block/state/BlockState";
pub(crate) const STATE_HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
pub(crate) const BLOCK_CTOR: &str =
    "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
pub(crate) const STATE_CTOR: &str = "(Lnet/minecraft/world/level/block/Block;[Lnet/minecraft/world/level/block/state/properties/Property;[Ljava/lang/Comparable;)V";
pub(crate) const HOLDER_CTOR: &str = "(Ljava/lang/Object;[Lnet/minecraft/world/level/block/state/properties/Property;[Ljava/lang/Comparable;)V";
pub(crate) const GET_MAP_COLOR: &str = "(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/material/MapColor;";

impl StdHost {
    /// The map colors an embedder may declare, by block id. A selection that changed after the
    /// registrations leaves none proven.
    pub fn declared_map_colors(&self) -> BTreeMap<String, u8> {
        let colors = declared(self.registrations());
        if colors.is_empty() || self.block_setting_kept(Setting::MapColor) {
            colors
        } else {
            BTreeMap::new()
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
pub(crate) mod tests {
    use super::*;
    use crate::runtime::hotspot_api::{Access, HostContext, HostSession, Routes};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{
        BLOCK_CLASS, BLOCK_PROPERTIES_CLASS, ClassFile, GameMixins, Host, HostRef, NativeJar,
        Selection, expect_ref, host_ids, identifier_value,
    };
    use std::collections::BTreeSet;
    use std::sync::Arc;

    const MAP_COLOR: &str = "Lnet/minecraft/world/level/material/MapColor;";
    const FUNCTION: &str = "Ljava/util/function/Function;";
    const DYE: &str = "Lnet/minecraft/world/item/DyeColor;";
    const BLOCK: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour;";

    pub(crate) fn properties(name: &str, params: &str) -> MethodRef {
        MethodRef {
            owner: BLOCK_PROPERTIES_CLASS.into(),
            name: name.into(),
            descriptor: format!("({params}){BLOCK_PROPERTIES_DESC}"),
        }
    }

    pub(crate) fn color(name: &str) -> Value {
        Value::Host(HostRef::new(HostKind::MapColor, name))
    }

    pub(crate) fn builder(host: &mut StdHost) -> Value {
        host.invoke(&properties("of", ""), &[]).unwrap()
    }

    pub(crate) fn set(
        host: &mut StdHost,
        builder: &Value,
        name: &str,
        params: &str,
        args: &[Value],
    ) {
        host.invoke_instance(&properties(name, params), builder, args)
            .unwrap();
    }

    /// Builds `demo:<id>` from `builder`, an object of a class the host has not read.
    fn block(host: &mut StdHost, builder: &Value, id: &str, serial: usize) -> Value {
        block_of(host, builder, "demo/Block", id, serial)
    }

    /// Builds `demo:<id>` from `builder`, an object of `class`.
    pub(crate) fn block_of(
        host: &mut StdHost,
        builder: &Value,
        class: &str,
        id: &str,
        serial: usize,
    ) -> Value {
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
            format!("{class}#{serial}"),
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

    pub(crate) fn register(host: &mut StdHost, id: &str, block: &Value) {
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

    /// The constructor's snapshot decides and the last `mapColor` before it wins. A block that was
    /// given no color has `MapColor.NONE`, which its template does not. None of them is counted:
    /// the declaration states each color.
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
        assert_eq!(
            declared(host.registrations()),
            BTreeMap::from([
                ("demo:none".to_owned(), 0),
                ("demo:plain".to_owned(), 0),
                ("demo:wood".to_owned(), 13)
            ])
        );
        assert_eq!(host.unknown_host_call_count(), 0);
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
            assert_eq!(omissions(&host), usize::from(!again));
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
        assert_eq!(row.gameplay.map_color, None);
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

    /// Register [`wood_block`] and answer whether its color is declared. The block is typed, and
    /// its color request is counted once exactly when the declaration does not state it.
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
        assert_eq!(omissions(host), usize::from(!recorded));
        assert_eq!(!host.declared_map_colors().is_empty(), recorded);
        recorded
    }

    pub(crate) fn selection(
        classes: &BTreeMap<String, ClassFile>,
        rows: &[(&str, &str)],
    ) -> Selection {
        let rows: BTreeMap<String, BTreeSet<String>> = rows
            .iter()
            .map(|(mixin, target)| (format!("demo/{mixin}"), [(*target).to_owned()].into()))
            .collect();
        Selection::build(&rows, vec![], &|name| classes.get(name))
    }

    /// Each Mixin that may come between the builder's color and the state's withholds it, and the
    /// registration then counts it.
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
            let mut selection = Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            selection
        };
        let selected = |selection: Selection| GameMixins::Selected(selection.into());
        let mut cases = vec![
            (GameMixins::Absent, true),
            (GameMixins::Pending, false),
            (selected(Selection::default()), true),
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
            host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
            if before {
                host.note_late_selection();
            }
            register(&mut host, "guarded", &block);
            assert_eq!(declared(host.registrations()).is_empty(), before);
            assert_eq!(host.declared_map_colors().is_empty(), before);
            host.note_late_selection();
            assert!(host.declared_map_colors().is_empty());
            // Counted for the color only when it was not recorded; the selection counts itself.
            assert_eq!(omissions(&host), usize::from(before));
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
                host.block_property_builders[expect_ref(value).unwrap()]
                    .gameplay
                    .map_color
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
