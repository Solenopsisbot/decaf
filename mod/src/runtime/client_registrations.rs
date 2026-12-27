//! Client registration-only APIs.
//!
//! These calls populate registries that the real client consumes later. The
//! native probe records their order and identities, but never invokes a
//! renderer, model, screen, particle provider, or other game-state callback.

use std::collections::{BTreeMap, BTreeSet};

use crate::runtime::host_ref::{HostKind, HostRef};
use crate::runtime::model_layers;
use crate::runtime::{MethodRef, NativeError, Value};

const PARTICLE_REGISTRY: &str =
    "net/fabricmc/fabric/api/client/particle/v1/ParticleProviderRegistry";
const PARTICLE_TYPES: &str = "net/fabricmc/fabric/api/particle/v1/FabricParticleTypes";
const DEBUG_ENTRIES: &str = "net/minecraft/client/gui/components/debug/DebugScreenEntries";
pub(crate) const MENU_SCREENS: &str = "net/minecraft/client/gui/screens/MenuScreens";
const MODEL_LAYERS: &str = "net/fabricmc/fabric/api/client/rendering/v1/ModelLayerRegistry";
const ENTITY_RENDERERS: &str = "net/fabricmc/fabric/api/client/rendering/v1/EntityRendererRegistry";
const MODEL_LOADING: &str = "net/fabricmc/fabric/api/client/model/loading/v1/ModelLoadingPlugin";
const PREPARABLE_MODEL_LOADING: &str =
    "net/fabricmc/fabric/api/client/model/loading/v1/PreparableModelLoadingPlugin";
const MODEL_LOCATION: &str = "net/minecraft/client/model/geom/ModelLayerLocation";
const VANILLA_HUD: &str = "net/fabricmc/fabric/api/client/rendering/v1/hud/VanillaHudElements";
const DEBUG_PROFILE: &str = "net/minecraft/client/gui/components/debug/DebugScreenProfile";
const DEBUG_STATUS: &str = "net/minecraft/client/gui/components/debug/DebugScreenEntryStatus";
const MAP_CODEC: &str = "com/mojang/serialization/MapCodec";
const STREAM_CODEC: &str = "net/minecraft/network/codec/StreamCodec";
/// `RangeSelectItemModelProperties`, whose private `ID_MAPPER` names the numeric item model
/// properties an item definition's `range_dispatch` can use (26.3 client jar).
const RANGE_SELECT_PROPERTIES: &str =
    "net/minecraft/client/renderer/item/properties/numeric/RangeSelectItemModelProperties";
/// `SelectItemModelProperties`. Its mapper is answered only while
/// [`crate::runtime::StdHost::select_property_mapper_exact`] holds.
pub(crate) const SELECT_PROPERTIES: &str =
    "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperties";
/// The final record its mapper holds: one component, the `MapCodec` of a `select` model's switch.
pub(crate) const SELECT_PROPERTY_TYPE: &str =
    "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type";
/// `ConditionalItemModelProperties`, whose mapper names the boolean properties a `condition`
/// item model can test. Its mapper is answered only while
/// [`crate::runtime::StdHost::conditional_property_mapper_exact`] holds.
pub(crate) const CONDITIONAL_PROPERTIES: &str =
    "net/minecraft/client/renderer/item/properties/conditional/ConditionalItemModelProperties";
/// `ItemTintSources`, whose mapper names the tint sources an item model's `tints` can use. Its
/// mapper is answered only while [`crate::runtime::StdHost::item_tint_mapper_exact`] holds.
pub(crate) const ITEM_TINT_SOURCES: &str = "net/minecraft/client/color/item/ItemTintSources";
const SELECT_TYPE_CREATE_DESC: &str = "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/Codec;)Lnet/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type;";
const LATE_BOUND_ID_MAPPER: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
const ID_MAPPER_DESC: &str = "Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;";
const ID_MAPPER_PUT_DESC: &str =
    "(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;";

/// The 26.3 client's `static final ExtraCodecs.LateBoundIdMapper ID_MAPPER` fields whose
/// registrations are recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdMapper {
    /// `RangeSelectItemModelProperties`: numeric item model properties.
    RangeSelectProperty,
    /// `ItemModels`: item model types.
    ItemModel,
    /// `SpecialModelRenderers`: special model renderer types.
    SpecialModelRenderer,
    /// `SelectItemModelProperties`: the property types of a `select` item model.
    SelectProperty,
    /// `ConditionalItemModelProperties`: boolean item model properties.
    ConditionalProperty,
    /// `ItemTintSources`: the tint sources of an item model.
    ItemTint,
}

impl IdMapper {
    const ALL: [Self; 6] = [
        Self::RangeSelectProperty,
        Self::ItemModel,
        Self::SpecialModelRenderer,
        Self::SelectProperty,
        Self::ConditionalProperty,
        Self::ItemTint,
    ];

    /// The class that declares the field.
    fn owner(self) -> &'static str {
        match self {
            Self::RangeSelectProperty => RANGE_SELECT_PROPERTIES,
            Self::ItemModel => "net/minecraft/client/renderer/item/ItemModels",
            Self::SpecialModelRenderer => {
                "net/minecraft/client/renderer/special/SpecialModelRenderers"
            }
            Self::SelectProperty => SELECT_PROPERTIES,
            Self::ConditionalProperty => CONDITIONAL_PROPERTIES,
            Self::ItemTint => ITEM_TINT_SOURCES,
        }
    }

    /// The handle the field reads as: one object for the client's life
    /// (`game_object::CLIENT_SINGLETONS`).
    fn handle(self) -> &'static str {
        match self {
            Self::RangeSelectProperty => "client/range-select-id-mapper",
            Self::ItemModel => "client/item-model-id-mapper",
            Self::SpecialModelRenderer => "client/special-model-renderer-id-mapper",
            Self::SelectProperty => "client/select-item-property-id-mapper",
            Self::ConditionalProperty => "client/conditional-item-property-id-mapper",
            Self::ItemTint => "client/item-tint-source-id-mapper",
        }
    }

    fn of_handle(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mapper| mapper.handle() == key)
    }

    /// The registration's name in [`summary`].
    fn label(self) -> &'static str {
        match self {
            Self::RangeSelectProperty => "range_select_property",
            Self::ItemModel => "item_model_type",
            Self::SpecialModelRenderer => "special_model_renderer",
            Self::SelectProperty => "select_property",
            Self::ConditionalProperty => "conditional_property",
            Self::ItemTint => "item_tint_source",
        }
    }

    /// Whether 26.3's `bootstrap()` of the mapper's class binds `id`.
    fn binds(self, id: &str) -> bool {
        let paths: &[&str] = match self {
            Self::RangeSelectProperty => &[
                "custom_model_data",
                "bundle/fullness",
                "damage",
                "cooldown",
                "time",
                "compass",
                "crossbow/pull",
                "use_cycle",
                "use_duration",
                "count",
            ],
            Self::ItemModel => &[
                "empty",
                "model",
                "range_dispatch",
                "special",
                "composite",
                "bundle/selected_item",
                "select",
                "condition",
            ],
            Self::SpecialModelRenderer => &[
                "bell",
                "banner",
                "book",
                "conduit",
                "chest",
                "copper_golem_statue",
                "head",
                "player_head",
                "shulker_box",
                "shield",
                "trident",
                "decorated_pot",
                "end_cube",
            ],
            Self::SelectProperty => &[
                "custom_model_data",
                "main_hand",
                "charge_type",
                "trim_material",
                "block_state",
                "display_context",
                "local_time",
                "context_entity_type",
                "context_dimension",
                "component",
            ],
            Self::ConditionalProperty => &[
                "custom_model_data",
                "using_item",
                "broken",
                "damaged",
                "fishing_rod/cast",
                "has_component",
                "bundle/has_selected_item",
                "selected",
                "carried",
                "extended_view",
                "keybind_down",
                "view_entity",
                "component",
            ],
            Self::ItemTint => &[
                "custom_model_data",
                "constant",
                "dye",
                "grass",
                "firework",
                "potion",
                "team",
            ],
        };
        id.strip_prefix("minecraft:")
            .is_some_and(|path| paths.contains(&path))
    }
}

/// Whether a handle's key names a modelled `ID_MAPPER`, which a `static final` field holds for
/// the client's life.
pub(crate) fn is_id_mapper_handle(key: &str) -> bool {
    IdMapper::of_handle(key).is_some()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Registration {
    DebugEntry {
        id: String,
        entry: Value,
    },
    ParticleProvider {
        particle_type: Value,
        provider: Value,
    },
    MenuScreen {
        menu: Value,
        constructor: Value,
    },
    EntityRenderer {
        entity_type: Value,
        provider: Value,
    },
    ModelLayer {
        location: Value,
        provider: Value,
    },
    ModelLoadingPlugin {
        plugin: Value,
    },
    /// `<mapper>.ID_MAPPER.put(id, codec)`.
    IdMapper {
        mapper: IdMapper,
        id: String,
        codec: Value,
    },
}

pub(crate) fn menu_constructor(state: &State, menu: &Value) -> Option<Value> {
    // 26.3 MenuScreens.getConstructor(MenuType) offsets 0-12: SCREENS.get(type);
    // null never acts as a wildcard for another registered MenuType.
    if matches!(menu, Value::Ref(None)) {
        return None;
    }
    state
        .registrations
        .iter()
        .rev()
        .find_map(|registration| match registration {
            Registration::MenuScreen {
                menu: registered,
                constructor,
            } if registered == menu => Some(constructor.clone()),
            _ => None,
        })
}

/// 26.3 `MenuScreens.register` offsets 0-15: `SCREENS.put(type, constructor) != null`. The put
/// comes first, so a duplicate still replaces the constructor before the caller throws, and a
/// `null` constructor leaves the type without a screen (`getConstructor` answers `null`).
pub(crate) fn put_menu_screen(state: &mut State, menu: &Value, constructor: &Value) -> bool {
    let bound = !matches!(constructor, Value::Ref(None));
    if matches!(menu, Value::Ref(None)) {
        return std::mem::replace(&mut state.null_menu_screen, bound);
    }
    let previous = state.registrations.iter().position(|registration| {
        matches!(registration, Registration::MenuScreen { menu: registered, .. }
            if registered == menu)
    });
    let entry = Registration::MenuScreen {
        menu: menu.clone(),
        constructor: constructor.clone(),
    };
    match (previous, bound) {
        (Some(at), true) => state.registrations[at] = entry,
        (Some(at), false) => {
            state.registrations.remove(at);
        }
        (None, true) => state.registrations.push(entry),
        (None, false) => {}
    }
    previous.is_some()
}

#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    pub(crate) registrations: Vec<Registration>,
    next_particle_type: u64,
    particle_codecs: BTreeMap<String, (Value, Value)>,
    model_layers: BTreeSet<String>,
    armor_layers: BTreeSet<String>,
    model_locations: BTreeMap<String, (String, String)>,
    /// Whether `MenuScreens.SCREENS` maps `null` to a constructor. `HashMap` takes the key, so
    /// a second one is a duplicate, but it names no menu type and is no registration.
    null_menu_screen: bool,
    static_values: BTreeMap<String, Value>,
    /// The `SelectItemModelProperty.Type`s [`create_select_type`] made: key to origin. Not roots:
    /// a registered one is held by its registration.
    select_types: BTreeMap<String, u64>,
    pub(crate) model_data: model_layers::State,
}

impl State {
    /// Whether `handle` is an object [`create_select_type`] made here, not one that names the
    /// class or spells its key.
    pub(crate) fn owns_select_type(&self, handle: &HostRef) -> bool {
        !self.select_types.is_empty()
            && handle.kind() == HostKind::JarObject
            && self.select_types.get(handle.key()) == Some(&handle.origin())
    }

    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        fn push<'a>(out: &mut Vec<&'a str>, v: &'a Value) {
            crate::runtime::heap::visit_value_texts(v, |t| out.push(t));
        }
        for reg in &self.registrations {
            match reg {
                Registration::DebugEntry { entry, .. } => push(out, entry),
                Registration::ParticleProvider {
                    particle_type,
                    provider,
                } => {
                    push(out, particle_type);
                    push(out, provider);
                }
                Registration::MenuScreen { menu, constructor } => {
                    push(out, menu);
                    push(out, constructor);
                }
                Registration::EntityRenderer {
                    entity_type,
                    provider,
                } => {
                    push(out, entity_type);
                    push(out, provider);
                }
                Registration::ModelLayer { location, provider } => {
                    push(out, location);
                    push(out, provider);
                }
                Registration::ModelLoadingPlugin { plugin } => push(out, plugin),
                Registration::IdMapper { codec, .. } => push(out, codec),
            }
        }
        for (key, (a, b)) in &self.particle_codecs {
            out.push(key.as_str());
            push(out, a);
            push(out, b);
        }
        for (key, value) in &self.static_values {
            out.push(key.as_str());
            push(out, value);
        }
        self.model_data.root_texts(out);
    }
}

fn client_handle(text: impl Into<String>) -> Value {
    crate::runtime::game_object::client_value(format!("client/{}", text.into()))
}

fn value_key(value: &Value) -> String {
    crate::runtime::expect_ref(value)
        .cloned()
        .unwrap_or_else(|| format!("{value:?}"))
}

fn identifier(value: &Value) -> Option<String> {
    crate::runtime::host_ids::identifier_key(value).map(str::to_owned)
}

fn debug_profiles_map(name: &str) -> Value {
    Value::Host(HostRef::new(HostKind::DebugProfilesMap, name))
}

fn debug_profile(value: &Value) -> Option<&str> {
    crate::runtime::expect_ref(value)?
        .strip_prefix("enum/net/minecraft/client/gui/components/debug/DebugScreenProfile/")
}

fn debug_status(status: &str) -> Value {
    Value::Ref(Some(format!("enum/{DEBUG_STATUS}/{status}")))
}

const DEFAULT_PROFILE_IDS: &[&str] = &[
    "three_dimensional_crosshair",
    "game_version",
    "tps",
    "fps",
    "memory",
    "system_specs",
    "player_position",
    "player_section_position",
    "simple_performance_impactors",
];
const PERFORMANCE_PROFILE_IDS: &[&str] = &[
    "tps",
    "fps",
    "gpu_utilization",
    "memory",
    "simple_performance_impactors",
];

fn profile_ids(profile: &str) -> Option<&'static [&'static str]> {
    match profile {
        "DEFAULT" => Some(DEFAULT_PROFILE_IDS),
        "PERFORMANCE" => Some(PERFORMANCE_PROFILE_IDS),
        _ => None,
    }
}

fn profile_status(profile: &str, id: &str) -> Option<Value> {
    profile_ids(profile)?.contains(&id).then(|| {
        let status = if profile == "PERFORMANCE" && id == "fps" {
            "ALWAYS_ON"
        } else {
            "IN_OVERLAY"
        };
        debug_status(status)
    })
}

fn profile_map_call(
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != HostKind::DebugProfilesMap || r.owner != "java/util/Map" {
        return None;
    }
    let profile = handle.key().strip_prefix("profile/");
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("get", "(Ljava/lang/Object;)Ljava/lang/Object;") => {
            let key = args.first()?;
            if let Some(profile) = profile {
                let id = identifier(key)?;
                let path = id.strip_prefix("minecraft:").unwrap_or(&id);
                Some(Ok(profile_status(profile, path).unwrap_or(Value::Ref(None))))
            } else {
                Some(Ok(debug_profile(args.first()?)
                    .map_or(Value::Ref(None), |name| {
                        debug_profiles_map(&format!("profile/{name}"))
                    })))
            }
        }
        ("containsKey", "(Ljava/lang/Object;)Z") => {
            let key = args.first()?;
            let found = if let Some(profile) = profile {
                identifier(key)
                    .and_then(|id| {
                        profile_status(profile, id.strip_prefix("minecraft:").unwrap_or(&id))
                    })
                    .is_some()
            } else {
                debug_profile(key).is_some_and(|name| profile_ids(name).is_some())
            };
            Some(Ok(Value::Int(i32::from(found))))
        }
        ("size", "()I") => {
            Some(Ok(Value::Int(profile.map_or(2, |name| {
                profile_ids(name).map_or(0, <[&str]>::len) as i32
            }))))
        }
        ("isEmpty", "()Z") => Some(Ok(Value::Int(0))),
        ("getOrDefault", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") => {
            let key = args.first()?;
            let value = if let Some(profile) = profile {
                identifier(key)
                    .and_then(|id| {
                        profile_status(profile, id.strip_prefix("minecraft:").unwrap_or(&id))
                    })
                    .unwrap_or_else(|| args.get(1).cloned().unwrap_or(Value::Ref(None)))
            } else {
                debug_profile(key)
                    .filter(|name| profile_ids(name).is_some())
                    .map_or_else(
                        || args.get(1).cloned().unwrap_or(Value::Ref(None)),
                        |name| debug_profiles_map(&format!("profile/{name}")),
                    )
            };
            Some(Ok(value))
        }
        _ => None,
    }
}

pub(crate) fn illegal_state(message: impl Into<String>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalStateException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

fn illegal_argument(message: impl Into<String>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/IllegalArgumentException".into(),
        message: Some(message.into()),
        frame: None,
    }
}

const DEBUG_IDS: &[&str] = &[
    "game_version",
    "fps",
    "tps",
    "memory",
    "detailed_memory",
    "system_specs",
    "looking_at_block_state",
    "looking_at_block_tags",
    "looking_at_fluid_state",
    "looking_at_fluid_tags",
    "looking_at_entity",
    "looking_at_entity_tags",
    "chunk_render_stats",
    "chunk_generation_stats",
    "entity_render_stats",
    "particle_render_stats",
    "chunk_source_stats",
    "player_position",
    "player_section_position",
    "player_speed",
    "light_levels",
    "heightmap",
    "biome",
    "local_difficulty",
    "day_count",
    "entity_spawn_counts",
    "sound_mood",
    "sound_cache",
    "post_effects",
    "entity_hitboxes",
    "chunk_borders",
    "three_dimensional_crosshair",
    "chunk_section_paths",
    "gpu_utilization",
    "simple_performance_impactors",
    "chunk_section_octree",
    "visualize_water_levels",
    "visualize_heightmap",
    "visualize_collision_boxes",
    "visualize_entity_supporting_blocks",
    "visualize_block_light_levels",
    "visualize_sky_light_levels",
    "visualize_solid_faces",
    "visualize_chunks_on_server",
    "visualize_sky_light_sections",
    "chunk_section_visibility",
];

const HUD_IDS: &[&str] = &[
    "misc_overlays",
    "crosshair",
    "spectator_menu",
    "hotbar",
    "armor_bar",
    "health_bar",
    "food_bar",
    "air_bar",
    "mount_health",
    "info_bar",
    "experience_level",
    "info_bar_foreground",
    "held_item_tooltip",
    "spectator_tooltip",
    "mob_effects",
    "boss_bar",
    "sleep",
    "demo_timer",
    "scoreboard",
    "overlay_message",
    "title_and_subtitle",
    "chat",
    "player_list",
    "subtitles",
];

/// Static fields whose values are canonical identifiers or enum constants.
pub(crate) fn static_field(state: &mut State, r: &MethodRef) -> Option<Value> {
    if let Some(value) = model_layers::static_field(&mut state.model_data, r) {
        return Some(value);
    }
    // A jar reaches a private mapper through a Mixin's `@Shadow`, an accessor or an access
    // widener, all of which resolve to this field.
    if r.name == "ID_MAPPER"
        && r.descriptor == ID_MAPPER_DESC
        && let Some(mapper) = IdMapper::ALL
            .into_iter()
            .find(|mapper| mapper.owner() == r.owner)
    {
        return Some(crate::runtime::game_object::client_value(mapper.handle().to_owned()));
    }
    let cache_key = format!("{}#{}:{}", r.owner, r.name, r.descriptor);
    if let Some(value) = state.static_values.get(&cache_key) {
        return Some(value.clone());
    }
    let lower_name = r.name.to_ascii_lowercase();
    let value = if (r.owner == VANILLA_HUD
        && r.descriptor == "Lnet/minecraft/resources/Identifier;"
        && HUD_IDS.iter().any(|id| *id == lower_name))
        || (r.owner == DEBUG_ENTRIES
            && r.descriptor == "Lnet/minecraft/resources/Identifier;"
            && DEBUG_IDS.iter().any(|id| *id == lower_name))
    {
        Some(crate::runtime::host_ids::identifier_of_text(&format!(
            "minecraft:{lower_name}"
        )))
    } else if r.owner == DEBUG_ENTRIES && r.name == "PROFILES" && r.descriptor == "Ljava/util/Map;"
    {
        Some(debug_profiles_map("profiles"))
    } else if r.owner == DEBUG_STATUS
        && r.descriptor == "Lnet/minecraft/client/gui/components/debug/DebugScreenEntryStatus;"
        && matches!(r.name.as_str(), "IN_OVERLAY" | "ALWAYS_ON")
    {
        Some(debug_status(&r.name))
    } else if r.owner == DEBUG_PROFILE
        && r.descriptor == "Lnet/minecraft/client/gui/components/debug/DebugScreenProfile;"
        && matches!(r.name.as_str(), "DEFAULT" | "PERFORMANCE")
    {
        Some(Value::Ref(Some(format!("enum/{DEBUG_PROFILE}/{}", r.name))))
    } else {
        None
    }?;
    state.static_values.insert(cache_key, value.clone());
    Some(value)
}

fn model_layer_identity(state: &State, value: &Value) -> Option<(String, String)> {
    let object = crate::runtime::jar_object::instance_key(value)?;
    let (id, layer) = state.model_locations.get(object)?;
    Some((
        format!("{id}\u{1f}{layer}"),
        format!("ModelLayerLocation[model={id}, layer={layer}]"),
    ))
}

fn particle_unit_codec(particle_key: &str, declared: &str, name: &str) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::OpaqueCodec,
        &[
            Value::Ref(Some(declared.to_owned())),
            Value::Ref(Some(format!("particle/{particle_key}"))),
            Value::Ref(Some(name.to_owned())),
        ],
    ))
}

/// Static factories and registration-only static APIs.
pub(crate) fn invoke(
    state: &mut State,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if let Some(value) = model_layers::invoke(&mut state.model_data, r, args) {
        return Some(value);
    }
    match (r.owner.as_str(), r.name.as_str()) {
        (PARTICLE_TYPES, "simple") => {
            let limiter = match r.descriptor.as_str() {
                "()Lnet/minecraft/core/particles/SimpleParticleType;" => false,
                "(Z)Lnet/minecraft/core/particles/SimpleParticleType;" => {
                    matches!(args.first(), Some(Value::Int(value)) if *value != 0)
                }
                _ => return None,
            };
            let key = state.next_particle_type;
            state.next_particle_type = state.next_particle_type.saturating_add(1);
            let particle = Value::Host(HostRef::new(
                HostKind::ParticleType,
                format!("simple/{key}/{}/", i32::from(limiter)),
            ));
            let particle_key = match &particle {
                Value::Host(handle) => handle.key().to_owned(),
                _ => unreachable!(),
            };
            state.particle_codecs.insert(
                particle_key.clone(),
                (
                    particle_unit_codec(&particle_key, MAP_CODEC, "codec"),
                    particle_unit_codec(&particle_key, STREAM_CODEC, "streamCodec"),
                ),
            );
            Some(Ok(particle))
        }
        (PARTICLE_TYPES, "complex") => {
            let limiter = match (r.descriptor.as_str(), args.len()) {
                (
                    "(Lcom/mojang/serialization/MapCodec;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/particles/ParticleType;",
                    2,
                )
                | (
                    "(Ljava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/core/particles/ParticleType;",
                    2,
                ) => false,
                (
                    "(ZLcom/mojang/serialization/MapCodec;Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/core/particles/ParticleType;",
                    3,
                )
                | (
                    "(ZLjava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/core/particles/ParticleType;",
                    3,
                ) => {
                    matches!(args.first(), Some(Value::Int(value)) if *value != 0)
                }
                _ => return None,
            };
            let key = state.next_particle_type;
            state.next_particle_type = state.next_particle_type.saturating_add(1);
            let family = if r.descriptor.contains("java/util/function/Function") {
                "complex-function"
            } else {
                "complex"
            };
            let particle = Value::Host(HostRef::new(
                HostKind::ParticleType,
                format!("{family}/{key}/{}/", i32::from(limiter)),
            ));
            if family == "complex" {
                let particle_key = match &particle {
                    Value::Host(handle) => handle.key().to_owned(),
                    _ => unreachable!(),
                };
                state.particle_codecs.insert(
                    particle_key,
                    (args[args.len() - 2].clone(), args[args.len() - 1].clone()),
                );
            }
            Some(Ok(particle))
        }
        (PARTICLE_REGISTRY, "getInstance") => Some(Ok(client_handle("particle-provider-registry"))),
        (PARTICLE_REGISTRY, "register") => {
            let particle_type = args.first().cloned().unwrap_or(Value::Ref(None));
            let provider = args.get(1).cloned().unwrap_or(Value::Ref(None));
            state.registrations.push(Registration::ParticleProvider {
                particle_type,
                provider,
            });
            Some(Ok(Value::Void))
        }
        (DEBUG_ENTRIES, "register") if args.len() == 2 => {
            let id = identifier(&args[0]).unwrap_or_else(|| value_key(&args[0]));
            state.registrations.push(Registration::DebugEntry {
                id: id.clone(),
                entry: args[1].clone(),
            });
            Some(Ok(args[0].clone()))
        }
        (ENTITY_RENDERERS, "register") if args.len() == 2 => {
            state.registrations.push(Registration::EntityRenderer {
                entity_type: args[0].clone(),
                provider: args[1].clone(),
            });
            Some(Ok(Value::Void))
        }
        (MODEL_LAYERS, "registerModelLayer") if args.len() == 2 => {
            if args[0] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("ModelLayerLocation cannot be null".into()),
                    frame: None,
                }));
            }
            if args[1] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("TexturedLayerDefinitionProvider cannot be null".into()),
                    frame: None,
                }));
            }
            let (key, text) = model_layer_identity(state, &args[0])?;
            if !state.model_layers.insert(key) {
                return Some(Err(illegal_argument(format!(
                    "Cannot replace registration for model layer \"{text}\""
                ))));
            }
            state.registrations.push(Registration::ModelLayer {
                location: args[0].clone(),
                provider: args[1].clone(),
            });
            Some(Ok(Value::Void))
        }
        (MODEL_LAYERS, "registerArmorModelLayers") if args.len() == 2 => {
            if args[0] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("ArmorModelSet cannot be null".into()),
                    frame: None,
                }));
            }
            if args[1] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("TexturedArmorModelSetProvider cannot be null".into()),
                    frame: None,
                }));
            }
            let key = value_key(&args[0]);
            if !state.armor_layers.insert(key.clone()) {
                return Some(Err(illegal_argument(format!(
                    "Cannot replace registration for armor model layer \"{key}\""
                ))));
            }
            state.registrations.push(Registration::ModelLayer {
                location: args[0].clone(),
                provider: args[1].clone(),
            });
            Some(Ok(Value::Void))
        }
        (PREPARABLE_MODEL_LOADING, "register") if args.len() == 2 => {
            if args[0] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("data loader must not be null".into()),
                    frame: None,
                }));
            }
            if args[1] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("plugin must not be null".into()),
                    frame: None,
                }));
            }
            state.registrations.push(Registration::ModelLoadingPlugin {
                plugin: args[1].clone(),
            });
            Some(Ok(Value::Void))
        }
        (MODEL_LOADING, "register") if args.len() == 1 => {
            if args[0] == Value::Ref(None) {
                return Some(Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("plugin must not be null".into()),
                    frame: None,
                }));
            }
            state.registrations.push(Registration::ModelLoadingPlugin {
                plugin: args[0].clone(),
            });
            Some(Ok(Value::Void))
        }
        _ => None,
    }
}

/// Instance calls on the particle registry singleton.
pub(crate) fn instance(
    state: &mut State,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if let Some(value) = model_layers::instance(&mut state.model_data, r, receiver, args) {
        return Some(value);
    }
    if let Some(answer) = profile_map_call(r, receiver, args) {
        return Some(answer);
    }
    if r.owner == MODEL_LOCATION
        && r.name == "<init>"
        && matches!(
            r.descriptor.as_str(),
            "(Lnet/minecraft/resources/Identifier;Ljava/lang/String;)V"
                | "(Ljava/lang/Object;Ljava/lang/String;)V"
        )
    {
        let (Some(object), Some(id), Some(layer)) = (
            crate::runtime::jar_object::instance_key(receiver).map(str::to_owned),
            args.first().and_then(identifier),
            args.get(1).and_then(crate::runtime::expect_ref).cloned(),
        ) else {
            return None;
        };
        state.model_locations.insert(object, (id, layer));
        return Some(Ok(Value::Void));
    }
    if let Value::Host(handle) = receiver
        && handle.kind() == HostKind::ParticleType
    {
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("codec", "()Lcom/mojang/serialization/MapCodec;") => {
                return state
                    .particle_codecs
                    .get(handle.key())
                    .map(|(codec, _)| Ok(codec.clone()));
            }
            ("streamCodec", "()Lnet/minecraft/network/codec/StreamCodec;") => {
                return state
                    .particle_codecs
                    .get(handle.key())
                    .map(|(_, stream_codec)| Ok(stream_codec.clone()));
            }
            ("getOverrideLimiter", "()Z") => {
                let enabled = handle
                    .key()
                    .split('/')
                    .nth(2)
                    .is_some_and(|value| value == "1");
                return Some(Ok(Value::Int(i32::from(enabled))));
            }
            ("getType", "()Lnet/minecraft/core/particles/SimpleParticleType;")
                if handle.key().starts_with("simple/") =>
            {
                return Some(Ok(receiver.clone()));
            }
            _ => {}
        }
    }
    if r.owner != PARTICLE_REGISTRY || r.name != "register" || args.len() != 2 {
        return None;
    }
    if crate::runtime::game_object::handle_key(receiver) != Some("client/particle-provider-registry") {
        return None;
    }
    state.registrations.push(Registration::ParticleProvider {
        particle_type: args[0].clone(),
        provider: args[1].clone(),
    });
    Some(Ok(Value::Void))
}

/// DFU 10.0.21's `MapCodec.unit` (`MapCodec$10`).
fn is_unit_map(value: &Value) -> bool {
    crate::runtime::dfu_codec::is_unit_map(value)
        || matches!(value, Value::Host(h) if h.kind() == HostKind::JarObject
            && h.class() == Some("com/mojang/serialization/MapCodec$10"))
}

/// `Codec$n`, the anonymous `PrimitiveCodec`s of DFU 10.0.21's `Codec` (javap).
const PRIMITIVE_CODEC_CLASSES: [&str; 11] = [
    "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19",
];
/// The `Codec` fields that hold them.
const PRIMITIVE_CODEC_FIELDS: [&str; 11] = [
    "BOOL",
    "BYTE",
    "SHORT",
    "INT",
    "LONG",
    "FLOAT",
    "DOUBLE",
    "STRING",
    "BYTE_BUFFER",
    "INT_STREAM",
    "LONG_STREAM",
];

/// A codec whose own methods run no mod code when others are composed over it: DFU 10.0.21's
/// eleven `PrimitiveCodec` constants (`Codec$9` to `Codec$19`, constant `toString`) and an
/// `EnumCodec` (`Object`'s `toString`). `Codec.xmap` calls `toString()` on what it wraps, so any
/// other codec may reach a mod's method.
fn is_leaf_codec(value: &Value) -> bool {
    let Value::Host(handle) = value else {
        return false;
    };
    match handle.kind() {
        HostKind::JarObject => handle.class().is_some_and(|class| {
            class == "net/minecraft/util/StringRepresentable$EnumCodec"
                || class
                    .strip_prefix("com/mojang/serialization/Codec$")
                    .is_some_and(|n| PRIMITIVE_CODEC_CLASSES.contains(&n))
        }),
        HostKind::DfuCodec => {
            crate::runtime::dfu_codec::static_constant_parts(handle).is_some_and(|(owner, name)| {
                owner == "com/mojang/serialization/Codec"
                    && PRIMITIVE_CODEC_FIELDS.contains(&name.as_str())
            })
        }
        _ => false,
    }
}

/// 26.3 `SelectItemModelProperty.Type.create(map, codec)` (javap): `new Type(mapCodec(...))`, a
/// new object each time. The builder runs at once, but over a unit map and a leaf codec it only
/// composes codecs. `None`, so counted, for any other operand. The caller asks
/// [`crate::runtime::StdHost::select_property_type_exact`] first.
pub(crate) fn create_select_type(
    state: &mut State,
    r: &MethodRef,
    args: &[Value],
    numbers: &mut crate::runtime::jar_object::Numbers<'_>,
) -> Option<Result<Value, NativeError>> {
    if r.owner != SELECT_PROPERTY_TYPE
        || r.name != "create"
        || r.descriptor != SELECT_TYPE_CREATE_DESC
        || !matches!(args, [map, codec] if is_unit_map(map) && is_leaf_codec(codec))
        || state.select_types.len() >= crate::runtime::property_builder_row_cap()
    {
        return None;
    }
    let made = numbers.handle(SELECT_PROPERTY_TYPE);
    if let Ok(Value::Host(handle)) = &made {
        state
            .select_types
            .insert(handle.key().to_owned(), handle.origin());
    }
    Some(made)
}

/// A call on a type [`create_select_type`] made. The record's `equals` compares two
/// `RecordCodecBuilder$2`, whose `equals` is `Object`'s, so only the same object is equal. Its
/// component, hash and text are not modelled: refused, never a neutral answer.
pub(crate) fn select_type_call(
    state: &State,
    r: &MethodRef,
    receiver: &HostRef,
    args: &[Value],
) -> Result<Value, NativeError> {
    if r.name == "equals" && r.descriptor == "(Ljava/lang/Object;)Z" {
        match args {
            [Value::Ref(None)] => return Ok(Value::Int(0)),
            [Value::Host(other)] if state.owns_select_type(other) => {
                if let Some(same) = receiver.same_object(other) {
                    return Ok(Value::Int(i32::from(same)));
                }
            }
            _ => {}
        }
    }
    Err(NativeError::UnknownHostCall(r.clone()))
}

/// What a `put` the model can answer does ([`id_mapper_put`]).
#[derive(Debug)]
pub(crate) struct IdMapperPut {
    mapper: IdMapper,
    id: String,
    codec: Value,
    /// The caller counts the call as well: the id is one the mapper's own `bootstrap()` binds,
    /// whose vanilla codec is not held, or nothing reads this mapper's registrations.
    pub(crate) counts: bool,
}

/// How `value.equals(bound)` answers for a value a mapper already holds.
#[derive(Clone, Copy, PartialEq)]
enum SameValue {
    Yes,
    No,
    Unknown,
}

/// Classes whose `equals` is `Object`'s: DataFixerUpper 10.0.21's `MapCodec`s (`MapCodec.of`,
/// `unit`, `RecordCodecBuilder.mapCodec`, `dispatchMap`...). `OptionalFieldCodec`,
/// `SimpleMapCodec`, `EitherMapCodec` and `PairMapCodec` override it, and so may a jar's class.
const IDENTITY_EQUALITY: &[&str] = &[
    "java/lang/Object",
    "com/mojang/serialization/Codec$3",
    "com/mojang/serialization/MapCodec$1",
    "com/mojang/serialization/MapCodec$2",
    "com/mojang/serialization/MapCodec$3",
    "com/mojang/serialization/MapCodec$4",
    "com/mojang/serialization/MapCodec$10",
    "com/mojang/serialization/MapCodec$Dependent",
    "com/mojang/serialization/MapCodec$RecursiveMapCodec",
    "com/mojang/serialization/codecs/KeyDispatchCodec",
    "com/mojang/serialization/codecs/RecordCodecBuilder$2",
];

/// Whether `value`'s `equals` and `hashCode` are known to be `Object`'s.
fn has_identity_equality(value: &HostRef) -> bool {
    match value.kind() {
        HostKind::JarObject => value
            .class()
            .is_some_and(|class| IDENTITY_EQUALITY.contains(&class)),
        HostKind::DfuCodec => crate::runtime::dfu_codec::has_identity_equality(value),
        _ => false,
    }
}

/// `HashBiMap` asks the new value: `Objects.equal(value, entry.value)`.
fn same_value(value: &HostRef, bound: &Value) -> SameValue {
    let Value::Host(bound) = bound else {
        return SameValue::Unknown;
    };
    if value.same_object(bound) == Some(true) {
        return SameValue::Yes;
    }
    if has_identity_equality(value) && value.same_object(bound) == Some(false) {
        SameValue::No
    } else {
        SameValue::Unknown
    }
}

/// Whether a `put` on `receiver` that [`id_mapper_put`] refuses is counted as well. The
/// conditional and tint source mappers' fields used to count on every read; now that the read is
/// answered, an unsupported use is counted here instead.
pub(crate) fn refused_put_counts(receiver: &Value) -> bool {
    matches!(
        crate::runtime::game_object::handle_key(receiver).and_then(IdMapper::of_handle),
        Some(IdMapper::ConditionalProperty | IdMapper::ItemTint)
    )
}

/// 26.3 `ExtraCodecs.LateBoundIdMapper.put(id, value)` on a modelled `ID_MAPPER`:
/// `Objects.requireNonNull(value, () -> "Value for " + id + " is null")`, then
/// `idToValue.put(id, value)` on a `HashBiMap`, then `return this`. Nothing is recorded here:
/// the caller applies the answer with [`record_id_mapper_put`].
///
/// `HashBiMap.put` throws before it changes anything when another id holds an equal value. The
/// message ends in the codec's `toString()`, which the model cannot give, so that call is
/// refused rather than thrown with a made-up message. A value whose equality with a held one is
/// not known, a value that is no codec object of the jar's and an id that is no `Identifier`
/// are refused too.
pub(crate) fn id_mapper_put(
    state: &State,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<IdMapperPut, NativeError>> {
    if r.owner != LATE_BOUND_ID_MAPPER || r.name != "put" {
        return None;
    }
    let mapper = IdMapper::of_handle(crate::runtime::game_object::handle_key(receiver)?)?;
    let refuse = || Some(Err(NativeError::UnknownHostCall(r.clone())));
    let [key, value] = args else {
        return refuse();
    };
    if r.descriptor != ID_MAPPER_PUT_DESC {
        return refuse();
    }
    let id = identifier(key);
    if matches!(value, Value::Ref(None)) {
        // The null check comes first, and `null` is a key a `HashBiMap` takes.
        let id = match (&id, key) {
            (Some(id), _) => id.as_str(),
            (None, Value::Ref(None)) => "null",
            _ => return refuse(),
        };
        return Some(Err(NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: Some(format!("Value for {id} is null")),
            frame: None,
        }));
    }
    let (Some(id), Value::Host(codec)) = (id, value) else {
        return refuse();
    };
    if !matches!(codec.kind(), HostKind::JarObject | HostKind::DfuCodec) {
        return refuse();
    }
    let replaces_vanilla = mapper.binds(&id);
    if replaces_vanilla && mapper == IdMapper::RangeSelectProperty {
        // Its registrations reach the host's own item models, where replacing a built-in
        // property is not modelled.
        return refuse();
    }
    let select = mapper == IdMapper::SelectProperty;
    if select && !state.owns_select_type(codec) {
        // A type from elsewhere, or no `Type` at all.
        return refuse();
    }
    let conditional = mapper == IdMapper::ConditionalProperty;
    if conditional && !is_unit_map(value) {
        // `HashBiMap` asks the value for its hash. `MapCodec.unit`'s class has `Object`'s
        // `hashCode` and `equals`; another codec may run a mod's.
        return refuse();
    }
    let tint = mapper == IdMapper::ItemTint;
    if tint && !has_identity_equality(codec) {
        // The same question: a mod's own codec class may run code for its hash.
        return refuse();
    }
    for (other, bound) in id_mapper_entries(state, mapper) {
        // Two types `create` made are equal only when they are one object.
        let same = match bound {
            Value::Host(held) if select => match codec.same_object(held) {
                Some(true) => SameValue::Yes,
                Some(false) => SameValue::No,
                None => SameValue::Unknown,
            },
            _ => same_value(codec, bound),
        };
        match same {
            SameValue::No => {}
            SameValue::Yes if other == id => {}
            SameValue::Yes | SameValue::Unknown => return refuse(),
        }
    }
    Some(Ok(IdMapperPut {
        mapper,
        id,
        codec: value.clone(),
        // No item definition reads a select or conditional property or a tint source from here.
        counts: replaces_vanilla || select || conditional || tint,
    }))
}

/// The map after `put`: a held id keeps its place (`HashBiMap.replaceNodeForKey`), a new one
/// goes last.
pub(crate) fn record_id_mapper_put(state: &mut State, put: IdMapperPut) {
    let IdMapperPut {
        mapper, id, codec, ..
    } = put;
    let held = state
        .registrations
        .iter_mut()
        .find_map(|registration| match registration {
            Registration::IdMapper {
                mapper: other,
                id: bound,
                codec,
            } if *other == mapper && *bound == id => Some(codec),
            _ => None,
        });
    match held {
        Some(held) => *held = codec,
        None => state
            .registrations
            .push(Registration::IdMapper { mapper, id, codec }),
    }
}

fn id_mapper_entries(state: &State, mapper: IdMapper) -> impl Iterator<Item = (&str, &Value)> {
    state
        .registrations
        .iter()
        .filter_map(move |registration| match registration {
            Registration::IdMapper {
                mapper: other,
                id,
                codec,
            } if *other == mapper => Some((id.as_str(), codec)),
            _ => None,
        })
}

/// What the jar's code put into `mapper`, in the map's order: each id with its `MapCodec`.
pub(crate) fn id_mapper_registrations(state: &State, mapper: IdMapper) -> Vec<(String, Value)> {
    id_mapper_entries(state, mapper)
        .map(|(id, codec)| (id.to_owned(), codec.clone()))
        .collect()
}

pub(crate) fn summary(state: &State) -> serde_json::Value {
    let order = state
        .registrations
        .iter()
        .map(|registration| match registration {
            Registration::DebugEntry { id, .. } => format!("debug:{id}"),
            Registration::ParticleProvider { .. } => "particle_provider".to_owned(),
            Registration::MenuScreen { .. } => "menu_screen".to_owned(),
            Registration::EntityRenderer { .. } => "entity_renderer".to_owned(),
            Registration::ModelLayer { .. } => "model_layer".to_owned(),
            Registration::ModelLoadingPlugin { .. } => "model_loading_plugin".to_owned(),
            Registration::IdMapper { mapper, id, .. } => format!("{}:{id}", mapper.label()),
        })
        .collect::<Vec<_>>();
    serde_json::json!({ "count": order.len(), "order": order })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, StdHost};

    fn register(
        host: &mut StdHost,
        menu: &Value,
        constructor: &Value,
    ) -> Result<Value, NativeError> {
        host.invoke(
            &MethodRef {
                owner: MENU_SCREENS.into(),
                name: "register".into(),
                descriptor: "(Lnet/minecraft/world/inventory/MenuType;Lnet/minecraft/client/gui/screens/MenuScreens$ScreenConstructor;)V".into(),
            },
            &[menu.clone(), constructor.clone()],
        )
    }

    fn object(key: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, key))
    }

    fn duplicate(result: Result<Value, NativeError>, key: &str) {
        let Err(NativeError::UncaughtException { class, message, .. }) = &result else {
            panic!("not rejected: {result:?}")
        };
        assert_eq!(class, "java/lang/IllegalStateException");
        assert_eq!(
            message.as_deref(),
            Some(format!("Duplicate registration for {key}").as_str())
        );
    }

    fn count(host: &StdHost) -> u64 {
        host.client_registration_summary()["count"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn menu_screens_reject_a_genuine_duplicate_by_its_registry_id() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let menu = object("net/minecraft/world/inventory/MenuType#01");
        let other = object("net/minecraft/world/inventory/MenuType#02");
        let (first, second) = (object("demo/Screen#03"), object("demo/Screen#04"));
        host.record_observed_registry("minecraft:menu", "demo:terminal".into(), menu.clone());
        assert_eq!(register(&mut host, &menu, &first).unwrap(), Value::Void);
        assert_eq!(register(&mut host, &other, &first).unwrap(), Value::Void);
        duplicate(register(&mut host, &menu, &second), "demo:terminal");
        // HashMap.put ran before the throw: one entry, holding the later constructor.
        assert_eq!(count(&host), 2);
        assert_eq!(host.client_menu_constructor(&menu), Some(second));
        assert_eq!(host.client_menu_constructor(&other), Some(first.clone()));
        // The host saw no registry entry for this one: rejected, without a made-up id.
        assert!(matches!(
            register(&mut host, &other, &first),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(count(&host), 2);
    }

    #[test]
    fn menu_screens_keep_a_null_type_out_of_the_registrations() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let null = Value::Ref(None);
        let menu = object("net/minecraft/world/inventory/MenuType#01");
        let screen = object("demo/Screen#02");
        assert_eq!(register(&mut host, &null, &screen).unwrap(), Value::Void);
        assert_eq!(count(&host), 0);
        assert!(!host.client_menu_screen_registered(&null));
        // String.valueOf(BuiltInRegistries.MENU.getKey(null)).
        duplicate(register(&mut host, &null, &screen), "null");
        // A null constructor binds nothing, so the next registration is no duplicate.
        assert_eq!(register(&mut host, &menu, &null).unwrap(), Value::Void);
        assert_eq!(count(&host), 0);
        assert!(!host.client_menu_screen_registered(&menu));
        assert_eq!(register(&mut host, &menu, &screen).unwrap(), Value::Void);
        assert_eq!(count(&host), 1);
    }

    fn mapper_field(owner: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: "ID_MAPPER".into(),
            descriptor: ID_MAPPER_DESC.into(),
        }
    }

    fn mapper(host: &mut StdHost, mapper: IdMapper) -> Value {
        host.get_static(&mapper_field(mapper.owner())).unwrap()
    }

    fn mapper_put() -> MethodRef {
        MethodRef {
            owner: LATE_BOUND_ID_MAPPER.into(),
            name: "put".into(),
            descriptor: ID_MAPPER_PUT_DESC.into(),
        }
    }

    fn put(
        host: &mut StdHost,
        mapper: &Value,
        id: &Value,
        codec: &Value,
    ) -> Result<Value, NativeError> {
        host.invoke_instance(&mapper_put(), mapper, &[id.clone(), codec.clone()])
    }

    fn id(text: &str) -> Value {
        crate::runtime::host_ids::identifier_of_text(text)
    }

    /// `MapCodec.unit(...)`'s object, as the bridge names it.
    fn unit_codec(n: u32) -> Value {
        object(&format!("com/mojang/serialization/MapCodec$10#{n}"))
    }

    fn refused(result: Result<Value, NativeError>) {
        assert!(
            matches!(&result, Err(NativeError::UnknownHostCall(r)) if *r == mapper_put()),
            "{result:?}"
        );
    }

    #[test]
    fn item_model_mappers_record_a_jars_codec_in_its_own_map() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let models = mapper(&mut host, IdMapper::ItemModel);
        let special = mapper(&mut host, IdMapper::SpecialModelRenderer);
        let range = mapper(&mut host, IdMapper::RangeSelectProperty);
        let same = |a: &Value, b: &Value| match (a, b) {
            (Value::Host(a), Value::Host(b)) => a.same_object(b),
            _ => panic!("{a:?} {b:?}"),
        };
        // `static final`: every read is one object, and it lives as long as its class.
        for (kind, held) in [
            (IdMapper::ItemModel, &models),
            (IdMapper::SpecialModelRenderer, &special),
            (IdMapper::RangeSelectProperty, &range),
        ] {
            assert_eq!(same(&mapper(&mut host, kind), held), Some(true));
            let Value::Host(handle) = held else {
                unreachable!()
            };
            assert!(host.is_strongly_reachable_handle(handle));
            assert_eq!(handle.declared_types(), [LATE_BOUND_ID_MAPPER]);
        }
        assert_eq!(same(&models, &special), Some(false));
        assert_eq!(same(&models, &range), Some(false));

        let (azure, rechiseled) = (unit_codec(1), unit_codec(2));
        // `put` returns the mapper.
        assert_eq!(
            put(&mut host, &special, &id("azurelib:azurelib"), &azure).unwrap(),
            special
        );
        let stack = id("rechiseled:chisel_stack_renderer");
        assert_eq!(
            put(&mut host, &models, &stack, &rechiseled).unwrap(),
            models
        );
        // One codec may stand in two maps: each is its own `HashBiMap`.
        put(&mut host, &range, &stack, &rechiseled).unwrap();
        assert_eq!(
            host.client_special_model_renderers(),
            [("azurelib:azurelib".to_owned(), azure)]
        );
        let recorded = [("rechiseled:chisel_stack_renderer".to_owned(), rechiseled)];
        assert_eq!(host.client_item_model_types(), recorded);
        assert_eq!(host.client_range_select_properties(), recorded);
        assert_eq!(
            host.client_registration_summary()["order"],
            serde_json::json!([
                "special_model_renderer:azurelib:azurelib",
                "item_model_type:rechiseled:chisel_stack_renderer",
                "range_select_property:rechiseled:chisel_stack_renderer",
            ])
        );
        assert!(host.unknown_host_calls().is_empty());
    }

    /// `HashBiMap.put`: the pair it holds is a no-op, a new value takes the key's place, and
    /// the value it replaced is free again.
    #[test]
    fn a_held_mapper_id_keeps_its_place() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let models = mapper(&mut host, IdMapper::ItemModel);
        let (a, b, c) = (unit_codec(1), unit_codec(2), unit_codec(3));
        for (name, codec) in [
            ("demo:one", &a),
            ("demo:two", &b),
            ("demo:one", &a),
            ("demo:one", &c),
            // Vanilla binds no such id: it is a new one.
            ("minecraft:demo", &a),
        ] {
            put(&mut host, &models, &id(name), codec).unwrap();
        }
        assert_eq!(
            host.client_item_model_types(),
            [
                ("demo:one".to_owned(), c),
                ("demo:two".to_owned(), b),
                ("minecraft:demo".to_owned(), a),
            ]
        );
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn a_null_mapper_value_throws_the_games_exception() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let models = mapper(&mut host, IdMapper::ItemModel);
        let null = Value::Ref(None);
        for (key, text) in [(id("demo:one"), "demo:one"), (null.clone(), "null")] {
            let result = put(&mut host, &models, &key, &null);
            let Err(NativeError::UncaughtException { class, message, .. }) = &result else {
                panic!("not thrown: {result:?}")
            };
            assert_eq!(class, "java/lang/NullPointerException");
            assert_eq!(
                message.as_deref(),
                Some(format!("Value for {text} is null").as_str())
            );
        }
        assert!(host.client_item_model_types().is_empty());
    }

    /// What the model cannot answer exactly is refused, and leaves the map as it was.
    #[test]
    fn mapper_puts_without_an_exact_answer_are_refused() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let models = mapper(&mut host, IdMapper::ItemModel);
        let (a, b) = (unit_codec(1), unit_codec(2));
        put(&mut host, &models, &id("demo:one"), &a).unwrap();
        put(&mut host, &models, &id("demo:two"), &b).unwrap();
        let before = host.client_item_model_types();
        // Bound to another id: the real put throws "value already present: <codec>" first.
        refused(put(&mut host, &models, &id("demo:three"), &a));
        refused(put(&mut host, &models, &id("demo:two"), &a));
        // A class that overrides `equals`, or may: it can equal a held codec.
        for class in [
            "com/mojang/serialization/codecs/SimpleMapCodec",
            "demo/Codec",
        ] {
            let codec = object(&format!("{class}#7"));
            refused(put(&mut host, &models, &id("demo:three"), &codec));
            refused(put(&mut host, &models, &id("demo:one"), &codec));
        }
        // No codec object of the jar's, and no `Identifier`.
        let text = Value::Ref(Some("demo:codec".into()));
        refused(put(&mut host, &models, &id("demo:three"), &text));
        refused(put(&mut host, &models, &id("demo:three"), &models));
        refused(put(&mut host, &models, &Value::Ref(None), &unit_codec(3)));
        refused(put(
            &mut host,
            &models,
            &object("demo/Key#8"),
            &unit_codec(3),
        ));
        let mut wrong = mapper_put();
        wrong.descriptor = "(Ljava/lang/Object;Ljava/lang/Object;)V".into();
        let args = [id("demo:three"), unit_codec(3)];
        assert!(matches!(
            host.invoke_instance(&wrong, &models, &args),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert_eq!(host.client_item_model_types(), before);
        // With nothing held to compare against, an unknown `equals` is not asked.
        let special = mapper(&mut host, IdMapper::SpecialModelRenderer);
        put(
            &mut host,
            &special,
            &id("demo:one"),
            &object("demo/Codec#7"),
        )
        .unwrap();
    }

    /// Replacing a built-in type is what the game does, and counts: its vanilla codec is not
    /// held. A built-in numeric property would reach the host's own item models, so is refused.
    #[test]
    fn replacing_a_built_in_mapper_id_counts() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let special = mapper(&mut host, IdMapper::SpecialModelRenderer);
        let codec = unit_codec(1);
        assert_eq!(
            put(&mut host, &special, &id("minecraft:shield"), &codec).unwrap(),
            special
        );
        let put_key = format!("{LATE_BOUND_ID_MAPPER}#put{ID_MAPPER_PUT_DESC}");
        assert_eq!(host.unknown_host_calls(), [(put_key, 1)]);
        // The put happened, so the codec is bound.
        refused(put(&mut host, &special, &id("demo:one"), &codec));
        let range = mapper(&mut host, IdMapper::RangeSelectProperty);
        refused(put(&mut host, &range, &id("minecraft:damage"), &codec));
        assert!(host.client_range_select_properties().is_empty());
    }

    fn select_create() -> MethodRef {
        MethodRef {
            owner: SELECT_PROPERTY_TYPE.into(),
            name: "create".into(),
            descriptor: SELECT_TYPE_CREATE_DESC.into(),
        }
    }

    /// The real call path: the host's allocating door, then the plain (counting) one.
    fn create(host: &mut StdHost, next: &mut usize, map: &Value, codec: &Value) -> Value {
        let args = [map.clone(), codec.clone()];
        match host.allocating_call(&select_create(), None, &args, next) {
            Some(answer) => answer.unwrap(),
            None => host.invoke(&select_create(), &args).unwrap(),
        }
    }

    fn owned(host: &StdHost, value: &Value) -> bool {
        matches!(value, Value::Host(h) if host.owns_select_property_type(h))
    }

    /// Travelers Backpack's (`Codec.INT`) and Lootr's (an `EnumCodec`) types, put as they do.
    #[test]
    fn select_property_types_register_and_every_put_counts() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let mut next = 40;
        let int = object("com/mojang/serialization/Codec$12#2");
        let choice = object("net/minecraft/util/StringRepresentable$EnumCodec#3");
        let hose = create(&mut host, &mut next, &unit_codec(1), &int);
        let config = create(&mut host, &mut next, &unit_codec(1), &choice);
        assert_eq!(next, 42);
        assert!(owned(&host, &hose) && owned(&host, &config));
        // The key alone is not the object.
        let Value::Host(handle) = &hose else {
            unreachable!()
        };
        assert!(!host.owns_select_property_type(&HostRef::new(HostKind::JarObject, handle.key())));
        let select = mapper(&mut host, IdMapper::SelectProperty);
        assert!(host.unknown_host_calls().is_empty());

        let modes = id("travelersbackpack:hose_modes");
        put(&mut host, &select, &modes, &hose).unwrap();
        put(&mut host, &select, &id("lootr:config"), &config).unwrap();
        // The held pair again changes nothing, and a new type takes its id's place.
        put(&mut host, &select, &modes, &hose).unwrap();
        let other = create(&mut host, &mut next, &unit_codec(1), &int);
        put(&mut host, &select, &modes, &other).unwrap();
        // The replaced type is free again, and a built-in id is one more counted put.
        put(&mut host, &select, &id("minecraft:local_time"), &hose).unwrap();
        assert_eq!(
            host.client_select_properties(),
            [
                ("travelersbackpack:hose_modes".to_owned(), other),
                ("lootr:config".to_owned(), config),
                ("minecraft:local_time".to_owned(), hose),
            ]
        );
        assert!(host.client_item_model_types().is_empty());
        let put_key = format!("{LATE_BOUND_ID_MAPPER}#put{ID_MAPPER_PUT_DESC}");
        assert_eq!(host.unknown_host_calls(), [(put_key, 5)]);
    }

    #[test]
    fn select_property_puts_without_an_exact_answer_change_nothing() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let mut next = 40;
        let int = object("com/mojang/serialization/Codec$12#2");
        let hose = create(&mut host, &mut next, &unit_codec(1), &int);
        let select = mapper(&mut host, IdMapper::SelectProperty);
        put(&mut host, &select, &id("demo:one"), &hose).unwrap();
        let held = host.client_select_properties();
        let counts = host.unknown_host_calls();
        // The real put throws "value already present: <Type's text>".
        refused(put(&mut host, &select, &id("demo:two"), &hose));
        for foreign in [
            object(&format!("{SELECT_PROPERTY_TYPE}#07")),
            object("java/lang/Object#8"),
            unit_codec(1),
        ] {
            refused(put(&mut host, &select, &id("demo:two"), &foreign));
        }
        refused(put(&mut host, &select, &Value::Ref(None), &hose));
        let null = put(&mut host, &select, &id("demo:two"), &Value::Ref(None));
        assert!(
            matches!(&null, Err(NativeError::UncaughtException { class, message, .. })
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Value for demo:two is null")),
            "{null:?}"
        );
        assert_eq!(host.client_select_properties(), held);
        assert_eq!(host.unknown_host_calls(), counts);
    }

    /// `xmap` asks the codec for its text, which may be a mod's method.
    #[test]
    fn select_types_over_other_operands_stay_counted() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let mut next = 40;
        let int = object("com/mojang/serialization/Codec$12#2");
        let null = Value::Ref(None);
        let mut calls = 0;
        for (map, codec) in [
            (object("demo/Map#1"), int.clone()),
            (null.clone(), int.clone()),
            (unit_codec(1), object("demo/Codec#4")),
            (unit_codec(1), object("com/mojang/serialization/Codec$8#4")),
            (unit_codec(1), object("com/mojang/serialization/Codec$20#4")),
            (unit_codec(1), null),
        ] {
            let made = create(&mut host, &mut next, &map, &codec);
            assert!(!owned(&host, &made), "{made:?}");
            calls += 1;
        }
        let key = format!("{SELECT_PROPERTY_TYPE}#create{SELECT_TYPE_CREATE_DESC}");
        assert_eq!(host.unknown_host_calls(), [(key, calls)]);
        assert_eq!(next, 40);
        // A server has no such class.
        let mut server = StdHost::new().with_environment_type("SERVER");
        let made = create(&mut server, &mut next, &unit_codec(1), &int);
        assert!(!owned(&server, &made));
    }

    #[test]
    fn a_select_types_equality_is_its_identity_and_the_rest_is_refused() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let mut next = 40;
        let int = object("com/mojang/serialization/Codec$12#2");
        let a = create(&mut host, &mut next, &unit_codec(1), &int);
        let b = create(&mut host, &mut next, &unit_codec(1), &int);
        let mut call = |name: &str, descriptor: &str, args: &[Value]| {
            let r = MethodRef {
                owner: SELECT_PROPERTY_TYPE.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            host.allocating_call(&r, Some(&a), args, &mut next).unwrap()
        };
        const EQUALS: &str = "(Ljava/lang/Object;)Z";
        for (other, equal) in [(a.clone(), 1), (b, 0), (Value::Ref(None), 0)] {
            assert_eq!(call("equals", EQUALS, &[other]).unwrap(), Value::Int(equal));
        }
        let foreign = object(&format!("{SELECT_PROPERTY_TYPE}#07"));
        for result in [
            call("equals", EQUALS, &[foreign]),
            call("hashCode", "()I", &[]),
            call("toString", "()Ljava/lang/String;", &[]),
            call("switchCodec", "()Lcom/mojang/serialization/MapCodec;", &[]),
        ] {
            assert!(
                matches!(result, Err(NativeError::UnknownHostCall(_))),
                "{result:?}"
            );
        }
    }

    /// Before the launch's selection is installed (`Pending`, or the HotSpot embedder's
    /// bootstrap pass, which enforces hooks it does not know yet) nothing shows the class is
    /// unedited: both calls count as they did.
    #[test]
    fn select_properties_wait_for_the_launchs_selection() {
        let mut pass = StdHost::new().with_environment_type("CLIENT");
        pass.enforce_game_mixin_hooks();
        let mut pending = StdHost::new().with_environment_type("CLIENT");
        pending.install_game_mixins(crate::runtime::GameMixins::Pending);
        for host in [&mut pass, &mut pending] {
            let read = host.get_static(&mapper_field(SELECT_PROPERTIES)).unwrap();
            assert!(!matches!(&read, Value::Host(h) if is_id_mapper_handle(h.key())));
            let int = object("com/mojang/serialization/Codec$12#2");
            let made = create(host, &mut 40, &unit_codec(1), &int);
            assert!(!owned(host, &made));
            assert_eq!(host.unknown_host_call_count(), 2);
        }
    }

    /// Farmer's Delight's `skillet/is_cooking`, put as its client entrypoint does.
    #[test]
    fn conditional_properties_register_and_every_put_counts() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let conditional = mapper(&mut host, IdMapper::ConditionalProperty);
        assert_eq!(
            mapper(&mut host, IdMapper::ConditionalProperty),
            conditional
        );
        assert!(host.unknown_host_calls().is_empty());

        let cooking = id("farmersdelight:skillet/is_cooking");
        put(&mut host, &conditional, &cooking, &unit_codec(1)).unwrap();
        put(&mut host, &conditional, &id("demo:other"), &unit_codec(2)).unwrap();
        // The held pair again changes nothing, and a new codec takes its id's place.
        put(&mut host, &conditional, &cooking, &unit_codec(1)).unwrap();
        put(&mut host, &conditional, &cooking, &unit_codec(3)).unwrap();
        // The replaced codec is free again.
        put(
            &mut host,
            &conditional,
            &id("minecraft:broken"),
            &unit_codec(1),
        )
        .unwrap();
        assert_eq!(
            host.client_conditional_properties(),
            [
                (
                    "farmersdelight:skillet/is_cooking".to_owned(),
                    unit_codec(3)
                ),
                ("demo:other".to_owned(), unit_codec(2)),
                ("minecraft:broken".to_owned(), unit_codec(1)),
            ]
        );
        assert!(host.client_item_model_types().is_empty());
        assert!(host.client_select_properties().is_empty());
        let put_key = format!("{LATE_BOUND_ID_MAPPER}#put{ID_MAPPER_PUT_DESC}");
        assert_eq!(host.unknown_host_calls(), [(put_key, 5)]);
    }

    /// Each refused `put` counts once and records nothing. A `null` codec is the game's own throw.
    #[test]
    fn conditional_puts_without_an_exact_answer_count_and_change_nothing() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let conditional = mapper(&mut host, IdMapper::ConditionalProperty);
        let codec = unit_codec(1);
        put(&mut host, &conditional, &id("demo:one"), &codec).unwrap();
        let held = host.client_conditional_properties();
        let two = id("demo:two");
        let null = Value::Ref(None);
        let refusals = [
            // The real put throws "value already present: <the property's text>".
            (two.clone(), codec.clone()),
            (null.clone(), unit_codec(2)),
            (object("demo/Id#4"), unit_codec(2)),
            (two.clone(), object("demo/Codec#5")),
            (two.clone(), object("java/lang/Object#6")),
            (two.clone(), object("com/mojang/serialization/MapCodec$2#7")),
            (
                two.clone(),
                object("com/mojang/serialization/codecs/RecordCodecBuilder$2#8"),
            ),
            (two.clone(), Value::Int(1)),
        ];
        let put_key = format!("{LATE_BOUND_ID_MAPPER}#put{ID_MAPPER_PUT_DESC}");
        let mut calls = 1;
        for (key, value) in &refusals {
            refused(put(&mut host, &conditional, key, value));
            calls += 1;
            assert_eq!(host.unknown_host_calls(), [(put_key.clone(), calls)]);
        }
        let thrown = put(&mut host, &conditional, &two, &null);
        assert!(
            matches!(&thrown, Err(NativeError::UncaughtException { class, message, .. })
                if class == "java/lang/NullPointerException"
                    && message.as_deref() == Some("Value for demo:two is null")),
            "{thrown:?}"
        );
        assert_eq!(host.client_conditional_properties(), held);
        assert_eq!(host.unknown_host_calls(), [(put_key, calls)]);
    }

    /// As [`select_properties_wait_for_the_launchs_selection`].
    #[test]
    fn conditional_properties_wait_for_the_launchs_selection() {
        let mut pass = StdHost::new().with_environment_type("CLIENT");
        pass.enforce_game_mixin_hooks();
        let mut pending = StdHost::new().with_environment_type("CLIENT");
        pending.install_game_mixins(crate::runtime::GameMixins::Pending);
        for host in [&mut pass, &mut pending] {
            let read = host
                .get_static(&mapper_field(CONDITIONAL_PROPERTIES))
                .unwrap();
            assert!(!matches!(&read, Value::Host(h) if is_id_mapper_handle(h.key())));
            assert_eq!(
                host.unknown_host_calls(),
                [(
                    format!("{CONDITIONAL_PROPERTIES}#ID_MAPPER{ID_MAPPER_DESC}"),
                    1
                )]
            );
        }
    }

    /// Travelers Backpack's three tint sources: record codecs, put as its client entrypoint does.
    #[test]
    fn item_tint_sources_register_and_every_put_counts() {
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let tints = mapper(&mut host, IdMapper::ItemTint);
        assert_eq!(mapper(&mut host, IdMapper::ItemTint), tints);
        assert!(host.unknown_host_calls().is_empty());
        let record = |n: u32| {
            object(&format!(
                "com/mojang/serialization/codecs/RecordCodecBuilder$2#{n}"
            ))
        };
        let mut held = Vec::new();
        for (n, path) in [(1, "backpack_dye"), (2, "left_fluid"), (3, "right_fluid")] {
            let name = format!("travelersbackpack:{path}");
            put(&mut host, &tints, &id(&name), &record(n)).unwrap();
            held.push((name, record(n)));
        }
        // A built-in id is one more counted put.
        put(&mut host, &tints, &id("minecraft:dye"), &record(4)).unwrap();
        held.push(("minecraft:dye".to_owned(), record(4)));
        assert_eq!(host.client_item_tint_sources(), held);
        assert!(host.client_item_model_types().is_empty());

        let put_key = format!("{LATE_BOUND_ID_MAPPER}#put{ID_MAPPER_PUT_DESC}");
        let mut calls = 4;
        assert_eq!(host.unknown_host_calls(), [(put_key.clone(), calls)]);
        // Each refusal counts once and records nothing: a codec under a second id, a class whose
        // `hashCode` is not known, and a key that is no `Identifier`.
        let other = id("demo:other");
        for (key, value) in [
            (other.clone(), record(1)),
            (other.clone(), object("demo/Codec#5")),
            (other, Value::Int(1)),
            (object("demo/Id#6"), record(7)),
        ] {
            refused(put(&mut host, &tints, &key, &value));
            calls += 1;
            assert_eq!(host.unknown_host_calls(), [(put_key.clone(), calls)]);
        }
        assert_eq!(host.client_item_tint_sources(), held);
    }

    /// As [`select_properties_wait_for_the_launchs_selection`].
    #[test]
    fn item_tint_sources_wait_for_the_launchs_selection() {
        let mut pass = StdHost::new().with_environment_type("CLIENT");
        pass.enforce_game_mixin_hooks();
        let mut pending = StdHost::new().with_environment_type("CLIENT");
        pending.install_game_mixins(crate::runtime::GameMixins::Pending);
        for host in [&mut pass, &mut pending] {
            let read = host.get_static(&mapper_field(ITEM_TINT_SOURCES)).unwrap();
            assert!(!matches!(&read, Value::Host(h) if is_id_mapper_handle(h.key())));
            assert_eq!(
                host.unknown_host_calls(),
                [(format!("{ITEM_TINT_SOURCES}#ID_MAPPER{ID_MAPPER_DESC}"), 1)]
            );
        }
    }

    #[test]
    fn other_mappers_and_servers_stay_counted() {
        let modelled = IdMapper::ALL.map(IdMapper::owner);
        for (side, owners) in [
            (
                "CLIENT",
                &[
                    "net/minecraft/client/renderer/texture/atlas/SpriteSources",
                    "demo/ItemModels",
                ][..],
            ),
            ("SERVER", &modelled[..]),
        ] {
            for owner in owners {
                let mut host = StdHost::new().with_environment_type(side);
                let field = mapper_field(owner);
                let read = host.get_static(&field);
                assert!(
                    !matches!(&read, Ok(Value::Host(h)) if is_id_mapper_handle(h.key())),
                    "{owner}: {read:?}"
                );
                assert_eq!(
                    host.unknown_host_calls(),
                    [(format!("{owner}#ID_MAPPER{ID_MAPPER_DESC}"), 1)]
                );
            }
        }
        // The field's exact type only.
        let mut host = StdHost::new().with_environment_type("CLIENT");
        let mut field = mapper_field(IdMapper::ItemModel.owner());
        field.descriptor = "Ljava/lang/Object;".into();
        assert!(
            !matches!(host.get_static(&field), Ok(Value::Host(h)) if is_id_mapper_handle(h.key()))
        );
    }
}
