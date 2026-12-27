//! Vanilla entity registration and synchronized-data handles.
//!
//! Every object this model hands the jar (an `EntityType$Builder`, an `EntityType`,
//! an `EntityDataAccessor`, the `MobCategory` and `EntityDataSerializers`
//! constants) is keyed as a jar object, `class#n`, with `n` from the running heap's allocator
//! (`jar_object::Numbers`, lent through `Host::allocating_call` / `allocating_static_field` /
//! `allocating_enum_values`). #669: they used to count from
//! `700_000`/`710_000`/`720_000`, and an accessor was keyed by its data id, numbers the heap
//! also hands out (and frees): two holders' accessors with one id were one object, and a
//! model's object could be born collected. A call that reaches the model without the
//! allocator answers only what needs no new object.
use crate::runtime::category_mixins::Added;
use crate::runtime::hotspot_api::CategoryWrite;
use crate::runtime::jar_object::{self, Numbers};
use crate::runtime::{MethodRef, NativeError, Value, expect_float, expect_int, expect_ref};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
struct Builder {
    origin: u64,
    offsets: Offsets,
    category: String,
    fire_immune: bool,
    summon: bool,
    serialize: bool,
    explicit_no_loot: bool,
    far_from_player: bool,
    peaceful: bool,
    track_deltas: bool,
    tracking: i32,
    interval: i32,
}
#[derive(Debug, Clone)]
struct Entity {
    origin: u64,
    // Do not expose EntityAttachments until its remaining defaults can be
    // constructed. Retain the explicit input lists on the built entity.
    _offsets: Offsets,
    category: String,
    fire_immune: bool,
    summon: bool,
    serialize: bool,
    explicit_no_loot: bool,
    far_from_player: bool,
    peaceful: bool,
    track_deltas: bool,
    tracking: i32,
    interval: i32,
    description: String,
}

#[derive(Debug, Default, Clone)]
struct Offsets {
    vehicle: Vec<f64>,
    passenger: Vec<f64>,
    name_tag: Vec<f64>,
}

impl crate::runtime::StdHost {
    /// 26.3 EntityType.Builder.passengerAttachments(float...) visits
    /// every array element in order, attaching (+0, y, +0) and returning
    /// this. Only the bridge's current array snapshot is admissible.
    pub fn capture_passenger_offsets(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        elements: &[Value],
    ) -> Option<Value> {
        if self.entity_companion_hidden(r) {
            return None;
        }
        self.record_passenger_offsets(r, receiver, elements)
    }

    /// As above, for a caller that has checked the companions.
    pub(crate) fn record_passenger_offsets(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        elements: &[Value],
    ) -> Option<Value> {
        if r.owner != BUILDER
            || r.name != "passengerAttachments"
            || r.descriptor != "([F)Lnet/minecraft/world/entity/EntityType$Builder;"
            || class(receiver)? != BUILDER
        {
            return None;
        }
        let row = self.entity_registration.builders.get_mut(&key(receiver)?)?;
        if !matches!(receiver, Value::Host(h) if h.origin() == row.origin) {
            return None;
        }
        let offsets = elements
            .iter()
            .map(|v| match v {
                Value::Float(y) => Some(f64::from(*y as f32)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        row.offsets.passenger.extend(offsets);
        Some(receiver.clone())
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct State {
    builders: BTreeMap<String, Builder>,
    entities: BTreeMap<String, Entity>,
    ids: BTreeMap<String, u16>,
    /// Classes whose last data id this run is unknown: a `defineId` for one was not answered
    /// by `StdHost::take_entity_data_id` (the JVM model declined it, or refused it), while the
    /// real registry took an id. No later answer may build on them.
    unknown_ids: BTreeSet<String>,
    supers: BTreeMap<String, String>,
    registered: BTreeSet<String>,
    /// Each accessor's data id, by the accessor's key: a new object per `defineId`, so the
    /// key cannot be the id.
    accessors: BTreeMap<String, u16>,
    /// The static constants made so far (`MobCategory.CREATURE`, `EntityDataSerializers.INT`),
    /// by `<class>.<NAME>`: one object for the run, numbered on first read. Collection roots
    /// ([`Self::root_texts`]): a static final field is never unreachable.
    constants: BTreeMap<String, Value>,
    /// The `MobCategory` constants the launch's Mixins add after 26.3's
    /// (`StdHost::extend_categories`). Empty without a proof.
    added_categories: Vec<Added>,
    /// The `MobCategory` constants, by name, whose `getMaxInstancesPerChunk` or
    /// `getDespawnDistance` a store of a Mixin's method may have changed
    /// ([`Self::note_category_write`]). Never cleared.
    changed_capacity: BTreeSet<String>,
    changed_despawn: BTreeSet<String>,
    /// [`Self::first_missing_categories`] answered true.
    missing_categories_noted: bool,
}

impl State {
    pub(crate) fn extend_categories(&mut self, added: &[Added]) {
        self.added_categories = added.to_vec();
    }

    pub(crate) fn added_categories(&self) -> &[Added] {
        &self.added_categories
    }

    fn added_category(&self, name: &str) -> Option<&Added> {
        self.added_categories
            .iter()
            .find(|added| added.name == name)
    }

    /// The capacity the constructor of the constant `name` gets.
    pub(crate) fn original_capacity(&self, name: &str) -> Option<i32> {
        vanilla_category(name)
            .map(|(max, ..)| max)
            .or_else(|| self.added_category(name).map(|added| added.capacity))
    }

    /// A store of ServerCore's setters (`hotspot_api/category_extension.rs`). The value is not
    /// kept. A getter it may have changed is unanswered from here on.
    pub(crate) fn note_category_write(&mut self, name: &str, write: CategoryWrite) {
        let Some((max, _, _, despawn)) = vanilla_category(name) else {
            // Neither getter of an added constant is answered.
            return;
        };
        match write {
            CategoryWrite::Capacity(value) if value != max => {
                self.changed_capacity.insert(name.to_owned());
            }
            // Java's `(int) (max * factor)`, which Rust's cast matches for NaN and overflow too.
            // `max` is still 26.3's here, or the name is in the set already.
            CategoryWrite::Scale(factor) if (f64::from(max) * factor) as i32 != max => {
                self.changed_capacity.insert(name.to_owned());
            }
            CategoryWrite::DespawnDistance(value) if value != despawn => {
                self.changed_despawn.insert(name.to_owned());
            }
            _ => {}
        }
    }

    /// True once, and only while no added constant is modelled.
    pub(crate) fn first_missing_categories(&mut self) -> bool {
        self.added_categories.is_empty()
            && !std::mem::replace(&mut self.missing_categories_noted, true)
    }
}

/// The capacity, two flags and despawn distance 26.3's initializer gives a `MobCategory`.
fn vanilla_category(name: &str) -> Option<(i32, bool, bool, i32)> {
    Some(match name {
        "MONSTER" => (70, false, false, 128),
        "CREATURE" => (10, true, true, 128),
        "AMBIENT" => (15, true, false, 128),
        "AXOLOTLS" => (5, true, false, 128),
        "UNDERGROUND_WATER_CREATURE" => (5, true, false, 128),
        "WATER_CREATURE" => (5, true, false, 128),
        "WATER_AMBIENT" => (20, true, false, 64),
        "MISC" => (-1, true, true, 128),
        _ => return None,
    })
}

/// `r` on a constant an enum Mixin adds. The capacity and the despawn distance are unanswered:
/// the accepted Mixins hook the one and may write the other.
fn added_category_call(added: &Added, r: &MethodRef) -> Option<Value> {
    let text = |text: &str| Value::Ref(Some(text.to_owned()));
    Some(match (r.name.as_str(), r.descriptor.as_str()) {
        ("name" | "toString", "()Ljava/lang/String;") => text(&added.name),
        ("getName" | "getSerializedName", "()Ljava/lang/String;") => text(&added.serialized),
        ("getDebugAbbreviation", "()Ljava/lang/String;") => text(&added.abbreviation),
        ("isFriendly", "()Z") => Value::Int(i32::from(added.friendly)),
        ("isPersistent", "()Z") => Value::Int(i32::from(added.persistent)),
        ("getNoDespawnDistance", "()I") => Value::Int(32),
        _ => return None,
    })
}

impl crate::runtime::StdHost {
    /// `ClassTreeIdRegistry.define(class)` (26.3, called by `SynchedEntityData.defineId`) for a
    /// class whose superclass chain the JVM reported: `chain` is the class itself, then each
    /// superclass up to, not including, `java/lang/Object`.
    ///
    /// The registry answers the nearest class in that chain that has defined an id (the class
    /// itself first), plus one, or 0 when none has; then stores the new id for the class, *before*
    /// `defineId` checks it against 254. A vanilla class's last id is its vanilla
    /// initializer's (`vanilla_entity_data_pool`) unless this run defined more on it. A vanilla
    /// class missing from that table makes the answer unknown: `None`, and no id is taken. A
    /// mod class that defined none is passed over, as the registry's walk does.
    ///
    /// The JVM wrapper answers only after checking the chain's initializers ran in the order the
    /// game's would (the caller is the class itself) and that no game mixin adds synced data
    /// to a vanilla class in it.
    pub fn take_entity_data_id(&mut self, chain: &[String]) -> Option<u16> {
        let (class, supers) = chain.split_first()?;
        let state = &mut self.entity_registration;
        if chain.iter().any(|class| state.unknown_ids.contains(class)) {
            return None;
        }
        let mut last = None;
        for current in std::iter::once(class).chain(supers) {
            if let Some(id) = state.ids.get(current) {
                last = Some(*id);
                break;
            }
            if current.starts_with("net/minecraft/") {
                let (_parent, max) = crate::runtime::vanilla_entity_data_pool::row(current)?;
                if max.is_some() {
                    last = max;
                    break;
                }
            }
        }
        let id = last.map_or(0, |last| last.saturating_add(1));
        state.ids.insert(class.clone(), id);
        Some(id)
    }

    /// A `defineId(class, …)` the JVM model did not answer: the real registry took an id for
    /// `class` there, so its pool, and every subclass's, is unknown from now on.
    pub fn forget_entity_data_ids(&mut self, class: &str) {
        self.entity_registration
            .unknown_ids
            .insert(class.to_owned());
    }

    /// True only for a live EntityType.Builder.build allocation in this
    /// model. Copying the class and number never recovers its origin.
    pub fn is_built_entity_type(&self, handle: &crate::runtime::HostRef) -> bool {
        handle.kind() == crate::runtime::HostKind::JarObject
            && self
                .entity_registration
                .entities
                .get(handle.key())
                .is_some_and(|entity| entity.origin == handle.origin())
    }
}

impl State {
    pub(crate) fn entry_count(&self) -> usize {
        self.builders.len() + self.entities.len() + self.accessors.len()
    }

    // A builder can outlive a build, even with no corresponding JVM field row.
    pub(crate) fn builder_keys(&self) -> impl Iterator<Item = &str> {
        self.builders.keys().map(String::as_str)
    }

    pub(crate) fn retain_keys(&mut self, keep: impl Fn(&str) -> bool) {
        self.builders.retain(|key, _| keep(key));
        self.entities.retain(|key, _| keep(key));
        self.registered.retain(|key| keep(key));
        self.accessors.retain(|key, _| keep(key));
    }

    /// The constants' keys: roots of a collection, so their numbers are never freed.
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        out.extend(self.constants.values().filter_map(jar_object::object_key));
    }

    pub(crate) fn register_entity_type(&mut self, value: &Value) -> bool {
        let Some(key) = jar_object::instance_key(value) else {
            return false;
        };
        if self
            .entities
            .get(key)
            .is_some_and(|e| matches!(value, Value::Host(h) if h.origin() == e.origin))
        {
            self.registered.insert(key.to_owned());
            true
        } else {
            false
        }
    }
}

const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
const ENTITY: &str = "net/minecraft/world/entity/EntityType";
const ACCESSOR: &str = "net/minecraft/network/syncher/EntityDataAccessor";
const SERIALIZER: &str = "net/minecraft/network/syncher/EntityDataSerializer";
const MOB_CATEGORY: &str = "net/minecraft/world/entity/MobCategory";
/// `MobCategory`'s constants, in ordinal order (26.3).
const CATEGORIES: [&str; 8] = [
    "MONSTER",
    "CREATURE",
    "AMBIENT",
    "AXOLOTLS",
    "UNDERGROUND_WATER_CREATURE",
    "WATER_CREATURE",
    "WATER_AMBIENT",
    "MISC",
];

/// A new object of `class` numbered by the heap; `None` (unanswered) with no allocator.
fn new_object(
    numbers: Option<&mut Numbers<'_>>,
    class: &str,
) -> Option<Result<Value, NativeError>> {
    Some(numbers?.handle(class))
}

/// The static constant `class.name`: the object made on its first read, numbered by the heap
/// then. `None` (unanswered) when it is not made yet and there is no allocator.
fn constant(
    state: &mut State,
    numbers: Option<&mut Numbers<'_>>,
    class: &str,
    name: &str,
) -> Option<Result<Value, NativeError>> {
    let slot = format!("{class}.{name}");
    if let Some(value) = state.constants.get(&slot) {
        return Some(Ok(value.clone()));
    }
    let value = match numbers?.handle(class) {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    state.constants.insert(slot, value.clone());
    Some(Ok(value))
}
fn class(value: &Value) -> Option<&str> {
    jar_object::value_marker_class(value)
}
fn key(value: &Value) -> Option<String> {
    jar_object::instance_key(value).map(str::to_owned)
}
fn arg_string(v: &Value) -> Option<String> {
    crate::runtime::host_ids::identifier_key(v)
        .map(str::to_owned)
        .or_else(|| expect_ref(v).cloned())
}
/// Names supplied by the model, checked against the independent enum audit.
pub(crate) fn enum_constant_names(owner: &str) -> Option<&'static [&'static str]> {
    (owner == MOB_CATEGORY).then_some(CATEGORIES.as_slice())
}

/// `MobCategory.values()`: its constants, in ordinal order, made on first use.
pub(crate) fn enum_values(
    state: &mut State,
    owner: &str,
    mut numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Vec<Value>, NativeError>> {
    if owner != MOB_CATEGORY {
        return None;
    }
    let constants = CATEGORIES
        .iter()
        .map(|name| category_constant(state, numbers.as_deref_mut(), name))
        .collect::<Option<Vec<_>>>()?;
    Some(constants.into_iter().collect())
}

/// The `MobCategory` constant `name`.
pub(crate) fn category_constant(
    state: &mut State,
    numbers: Option<&mut Numbers<'_>>,
    name: &str,
) -> Option<Result<Value, NativeError>> {
    (CATEGORIES.contains(&name) || state.added_category(name).is_some()).then_some(())?;
    constant(state, numbers, MOB_CATEGORY, name)
}

/// The name of the `MobCategory` constant `value` is, if it is one this model made.
fn category_name<'a>(state: &'a State, value: &Value) -> Option<&'a str> {
    if let Some(index) = category_index(state, value) {
        return Some(CATEGORIES[index]);
    }
    let added = state.added_categories.iter().find(|added| {
        state
            .constants
            .get(&format!("{MOB_CATEGORY}.{}", added.name))
            .is_some_and(|constant| constant == value)
    })?;
    Some(added.name.as_str())
}

/// Index in the vanilla inventory. Only a caller that proved the inventory
/// unmodified can use this as the runtime ordinal.
pub(super) fn category_index(state: &State, value: &Value) -> Option<usize> {
    CATEGORIES.iter().position(|name| {
        state
            .constants
            .get(&format!("{MOB_CATEGORY}.{name}"))
            .is_some_and(|constant| constant == value)
    })
}

/// The `EntityDataSerializers` constant `name`, if 26.3 declares it.
fn serializer_handle(
    state: &mut State,
    numbers: Option<&mut Numbers<'_>>,
    name: &str,
) -> Option<Result<Value, NativeError>> {
    let names = [
        "BYTE",
        "INT",
        "LONG",
        "FLOAT",
        "STRING",
        "COMPONENT",
        "OPTIONAL_COMPONENT",
        "ITEM_STACK",
        "BLOCK_STATE",
        "OPTIONAL_BLOCK_STATE",
        "BOOLEAN",
        "PARTICLE",
        "PARTICLES",
        "ROTATIONS",
        "BLOCK_POS",
        "OPTIONAL_BLOCK_POS",
        "DIRECTION",
        "OPTIONAL_LIVING_ENTITY_REFERENCE",
        "POSE",
        "CAT_VARIANT",
        "FROG_VARIANT",
        "WOLF_VARIANT",
        "WOLF_SOUND_VARIANT",
        "PIG_VARIANT",
        "PIG_SOUND_VARIANT",
        "COW_VARIANT",
        "COW_SOUND_VARIANT",
        "CHICKEN_VARIANT",
        "CHICKEN_SOUND_VARIANT",
        "ARMADILLO_STATE",
        "SNIFFER_STATE",
        "WEATHERING_COPPER_STATE",
        "COPPER_GOLEM_STATE",
        "VECTOR3",
        "QUATERNION",
        "RESOLVABLE_PROFILE",
        "HUMANOID_ARM",
        "DYE_COLOR",
        "VILLAGER_DATA",
        "OPTIONAL_UNSIGNED_INT",
    ];
    names.contains(&name).then_some(())?;
    constant(state, numbers, SERIALIZER, name)
}

fn category(state: &State, v: &Value) -> Option<String> {
    category_name(state, v).map(str::to_owned).or_else(|| {
        expect_ref(v)
            .and_then(|s| s.strip_prefix("enum/net/minecraft/world/entity/MobCategory/"))
            .map(str::to_owned)
    })
}

/// A `getstatic` of a `MobCategory` or `EntityDataSerializers` constant: the one object for
/// it, made (with `numbers`) on its first read.
pub(crate) fn static_field(
    state: &mut State,
    r: &MethodRef,
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    if r.owner == MOB_CATEGORY && r.descriptor == "Lnet/minecraft/world/entity/MobCategory;" {
        return category_constant(state, numbers, &r.name);
    }
    if r.owner == "net/minecraft/network/syncher/EntityDataSerializers"
        && r.descriptor == "Lnet/minecraft/network/syncher/EntityDataSerializer;"
    {
        let names = [
            "BYTE",
            "INT",
            "LONG",
            "FLOAT",
            "STRING",
            "COMPONENT",
            "OPTIONAL_COMPONENT",
            "ITEM_STACK",
            "BLOCK_STATE",
            "OPTIONAL_BLOCK_STATE",
            "OPTIONAL_GLOBAL_POS",
            "BOOLEAN",
            "PARTICLE",
            "PARTICLES",
            "ROTATIONS",
            "BLOCK_POS",
            "OPTIONAL_BLOCK_POS",
            "DIRECTION",
            "OPTIONAL_LIVING_ENTITY_REFERENCE",
            "POSE",
            "CAT_VARIANT",
            "CAT_SOUND_VARIANT",
            "FROG_VARIANT",
            "WOLF_VARIANT",
            "WOLF_SOUND_VARIANT",
            "PIG_VARIANT",
            "PIG_SOUND_VARIANT",
            "COW_VARIANT",
            "COW_SOUND_VARIANT",
            "CHICKEN_VARIANT",
            "CHICKEN_SOUND_VARIANT",
            "ARMADILLO_STATE",
            "SNIFFER_STATE",
            "WEATHERING_COPPER_STATE",
            "COPPER_GOLEM_STATE",
            "VECTOR3",
            "QUATERNION",
            "RESOLVABLE_PROFILE",
            "HUMANOID_ARM",
            "DYE_COLOR",
            "VILLAGER_DATA",
            "OPTIONAL_UNSIGNED_INT",
        ];
        if names.iter().any(|n| *n == r.name) {
            return serializer_handle(state, numbers, &r.name);
        }
    }
    None
}

/// `SynchedEntityData.defineId` and `EntityType.Builder.of`/`createNothing`: each a new object,
/// numbered by `numbers`; unanswered without it.
pub(crate) fn static_call(
    state: &mut State,
    r: &MethodRef,
    args: &[Value],
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    if r.owner == "net/minecraft/network/syncher/SynchedEntityData" && r.name == "defineId" {
        let class_name = args.first().and_then(crate::runtime::host_class::class_name)?;
        return define_id(state, class_name, numbers);
    }
    if r.owner == BUILDER && (r.name == "of" || r.name == "createNothing") {
        let cat = args
            .get(1)
            .or_else(|| args.first())
            .and_then(|arg| category(state, arg))?;
        let far_from_player = matches!(cat.as_str(), "CREATURE" | "MISC");
        let v = match new_object(numbers, BUILDER)? {
            Ok(v) => v,
            Err(error) => return Some(Err(error)),
        };
        let k = key(&v).unwrap();
        let Value::Host(handle) = &v else { return None };
        state.builders.insert(
            k,
            Builder {
                origin: handle.origin(),
                offsets: Offsets::default(),
                category: cat,
                fire_immune: false,
                summon: true,
                serialize: true,
                // Only an explicit noLootTable() proves absence. The default is
                // key-dependent and is not modelled here.
                explicit_no_loot: false,
                far_from_player,
                peaceful: true,
                track_deltas: true,
                tracking: 5,
                interval: 3,
            },
        );
        return Some(Ok(v));
    }
    None
}

/// An instance call on one of this model's objects. `build` and
/// `getCategory` hand out an object, numbered by `numbers`; without it they are unanswered.
pub(crate) fn instance_call(
    state: &mut State,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    let marker = class(receiver)?;
    let k = key(receiver)?;
    if marker == ACCESSOR && r.name == "id" && r.descriptor == "()I" {
        return Some(Ok(Value::Int(accessor_id(state, receiver)?)));
    }
    if marker == BUILDER && r.owner == BUILDER {
        let row = state.builders.get(&k)?;
        if !matches!(receiver, Value::Host(h) if h.origin() == row.origin) {
            return None;
        }
        if r.name == "build" {
            // No allocator: unanswered, and the builder stays.
            let numbers = numbers?;
            let id = args
                .first()
                .and_then(crate::runtime::host_ids::key_location)
                .and_then(|v| crate::runtime::host_ids::identifier_key(&v).map(str::to_owned))
                .or_else(|| args.first().and_then(arg_string))?;
            let v = match numbers.handle(ENTITY) {
                Ok(v) => v,
                Err(error) => return Some(Err(error)),
            };
            let Value::Host(handle) = &v else {
                return None;
            };
            // Each build snapshots the current settings. Fluent calls may reuse this builder.
            let b = row.clone();
            let ek = key(&v).unwrap();
            state.entities.insert(
                ek,
                Entity {
                    origin: handle.origin(),
                    _offsets: b.offsets,
                    category: b.category,
                    fire_immune: b.fire_immune,
                    summon: b.summon,
                    serialize: b.serialize,
                    explicit_no_loot: b.explicit_no_loot,
                    far_from_player: b.far_from_player,
                    peaceful: b.peaceful,
                    track_deltas: b.track_deltas,
                    tracking: b.tracking,
                    interval: b.interval,
                    description: format!("entity.{}", id.replace(':', ".")),
                },
            );
            return Some(Ok(v));
        }
        let b = state.builders.get_mut(&k)?;
        match r.name.as_str() {
            "sized" if args.len() >= 2 => {
                expect_float(r, &args[0]).ok()?;
                expect_float(r, &args[1]).ok()?;
            }
            "clientTrackingRange" => b.tracking = expect_int(r, args.first()?).ok()?,
            "updateInterval" => b.interval = expect_int(r, args.first()?).ok()?,
            "fireImmune" => b.fire_immune = true,
            "noSummon" => b.summon = false,
            "noSave" => b.serialize = false,
            "noLootTable"
                if r.owner == BUILDER
                    && r.descriptor == "()Lnet/minecraft/world/entity/EntityType$Builder;"
                    && args.is_empty() =>
            {
                b.explicit_no_loot = true;
            }
            "canSpawnFarFromPlayer" => b.far_from_player = true,
            "notInPeaceful" => b.peaceful = false,
            "dontTrackDeltas" => b.track_deltas = false,
            // 26.3 ridingOffset and nameTagOffset delegate to attach with
            // x=z=+0.0f. EntityAttachments.Builder widens to double and
            // appends each point, including repeats, in insertion order.
            "ridingOffset" | "nameTagOffset"
                if r.owner == BUILDER
                    && r.descriptor == "(F)Lnet/minecraft/world/entity/EntityType$Builder;"
                    && matches!(args, [Value::Float(_)]) =>
            {
                let y = expect_float(r, &args[0]).ok()? as f32;
                if r.name == "ridingOffset" {
                    b.offsets.vehicle.push(f64::from(-y));
                } else {
                    b.offsets.name_tag.push(f64::from(y));
                }
            }
            "eyeHeight" => {
                expect_float(r, args.first()?).ok()?;
            }
            "noUpdateInterval" => b.interval = i32::MAX,
            _ => {
                // A caller can discard a counted setter's result and reuse the
                // original builder. Its loot setting is no longer proven.
                if r.owner == BUILDER {
                    b.explicit_no_loot = false;
                }
                return None;
            }
        }
        return Some(Ok(receiver.clone()));
    }
    if marker == MOB_CATEGORY {
        let name = category_name(state, receiver)?;
        if let Some(added) = state.added_category(name) {
            return added_category_call(added, r).map(Ok);
        }
        let (max, friendly, persistent, despawn) = vanilla_category(name)?;
        return Some(Ok(match r.name.as_str() {
            "name" => Value::Ref(Some(name.to_owned())),
            "getName" | "getSerializedName" => Value::Ref(Some(name.to_ascii_lowercase())),
            "toString" => Value::Ref(Some(name.to_owned())),
            "getDebugAbbreviation" => Value::Ref(Some(
                match name {
                    "MONSTER" => "MO",
                    "CREATURE" => "C",
                    "AMBIENT" => "AM",
                    "AXOLOTLS" => "AX",
                    "UNDERGROUND_WATER_CREATURE" => "UWC",
                    "WATER_CREATURE" => "WC",
                    "WATER_AMBIENT" => "WA",
                    _ => "MI",
                }
                .into(),
            )),
            "getMaxInstancesPerChunk" if !state.changed_capacity.contains(name) => Value::Int(max),
            "isFriendly" => Value::Int(friendly as i32),
            "isPersistent" => Value::Int(persistent as i32),
            "getDespawnDistance" if !state.changed_despawn.contains(name) => Value::Int(despawn),
            "getNoDespawnDistance" => Value::Int(32),
            _ => return None,
        }));
    }
    if marker == ENTITY {
        if !state.registered.contains(&k) {
            return None;
        }
        let e = state.entities.get(&k)?;
        if !matches!(receiver, Value::Host(h) if h.origin() == e.origin) {
            return None;
        }
        // Only the origin-checked snapshot in entity_builder can answer
        // dimensions. Never allocate a second record on a fallback route.
        if r.name == "getCategory" {
            let category = e.category.clone();
            return category_constant(state, numbers, &category);
        }
        let out = match (r.name.as_str(), r.descriptor.as_str()) {
            ("getDefaultLootTable", "()Ljava/util/Optional;")
                if r.owner == ENTITY && args.is_empty() && e.explicit_no_loot =>
            {
                crate::runtime::host_optional::empty_optional()
            }
            ("canSerialize", "()Z") => Value::Int(e.serialize as i32),
            ("canSpawnFarFromPlayer", "()Z") => Value::Int(e.far_from_player as i32),
            ("isAllowedInPeaceful", "()Z") => Value::Int(e.peaceful as i32),
            ("trackDeltas", "()Z") => Value::Int(e.track_deltas as i32),
            ("clientTrackingRange", "()I") => Value::Int(e.tracking),
            ("updateInterval", "()I") => Value::Int(e.interval),
            ("fireImmune", "()Z") => Value::Int(e.fire_immune as i32),
            ("canSummon", "()Z") => Value::Int(e.summon as i32),
            ("getDescriptionId", "()Ljava/lang/String;") | ("toString", "()Ljava/lang/String;") => {
                Value::Ref(Some(e.description.clone()))
            }
            _ => return None,
        };
        return Some(Ok(out));
    }
    None
}

fn pool_last(state: &State, class: &str) -> Option<u16> {
    if let Some(last) = state.ids.get(class) {
        return Some(*last);
    }
    let (_parent, max) = crate::runtime::vanilla_entity_data_pool::row(class)?;
    max
}

pub(crate) fn note_hierarchy(state: &mut State, entries: &[(String, String)]) {
    state.supers.extend(entries.iter().cloned());
}

/// `SynchedEntityData.defineId(class, …)`: the next data id of `class`, on a new
/// `EntityDataAccessor` (numbered by `numbers`; unanswered without it, and no id is taken).
pub(crate) fn define_id(
    state: &mut State,
    class_name: &str,
    numbers: Option<&mut Numbers<'_>>,
) -> Option<Result<Value, NativeError>> {
    let mut current = class_name.to_owned();
    let id = loop {
        if let Some(last) = pool_last(state, &current) {
            break last.saturating_add(1);
        }
        if current == "net/minecraft/world/entity/Entity" {
            break 0;
        }
        if let Some((table_parent, _)) = crate::runtime::vanilla_entity_data_pool::row(&current) {
            current = table_parent?.to_owned();
        } else {
            if current.starts_with("net/minecraft/") {
                return None;
            }
            let Some(parent) = state.supers.get(&current) else {
                break 0;
            };
            current = parent.clone();
        }
    };
    if id > 254 {
        return Some(Err(NativeError::UncaughtException {
            class: "java/lang/IllegalArgumentException".into(),
            message: Some(format!("Data value id is too big with {id}! (Max is 254)")),
            frame: None,
        }));
    }
    // A new object per call, as `new EntityDataAccessor<>(id, serializer)` is on 26.3: two
    // holders' accessors with one id are two objects.
    let accessor = match new_object(numbers, ACCESSOR)? {
        Ok(accessor) => accessor,
        Err(error) => return Some(Err(error)),
    };
    state.ids.insert(class_name.to_owned(), id);
    state.accessors.insert(key(&accessor).unwrap(), id);
    Some(Ok(accessor))
}

/// The data id of an accessor this model made.
pub(crate) fn accessor_id(state: &State, value: &Value) -> Option<i32> {
    (class(value) == Some(ACCESSOR))
        .then(|| state.accessors.get(jar_object::instance_key(value)?))
        .flatten()
        .map(|id| i32::from(*id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, StdHost, host_ids, host_registry};

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn builder_method(name: &str, parameters: &str) -> MethodRef {
        method(BUILDER, name, &format!("({parameters})L{BUILDER};"))
    }

    fn builder(host: &mut StdHost, next: &mut usize) -> Value {
        let category = host
            .allocating_static_field(
                &method(
                    MOB_CATEGORY,
                    "MISC",
                    "Lnet/minecraft/world/entity/MobCategory;",
                ),
                next,
            )
            .unwrap()
            .unwrap();
        let of = builder_method(
            "of",
            "Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;",
        );
        host.allocating_call(
            &of,
            None,
            &[crate::runtime::callback_marker::test_token("factory"), category],
            next,
        )
        .unwrap()
        .unwrap()
    }

    fn build(host: &mut StdHost, next: &mut usize, builder: &Value, id: &str) -> Value {
        let build = method(
            BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let key = host_ids::resource_key_named("minecraft:entity_type", id);
        host.allocating_call(&build, Some(builder), &[key], next)
            .unwrap()
            .unwrap()
    }

    fn counted(host: &mut StdHost, method: &MethodRef, receiver: &Value, args: &[Value]) {
        let before = host.unknown_host_call_count();
        assert!(
            matches!(
                host.invoke_instance(method, receiver, args),
                Err(NativeError::UnknownHostCall(ref call)) if call == method
            ),
            "{method:?}"
        );
        assert_eq!(host.unknown_host_call_count(), before + 1);
    }

    #[test]
    fn vanilla_entity_type_builder_origin_is_live_and_scoped() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let b = builder(&mut host, &mut next);
        let Value::Host(entity) = build(&mut host, &mut next, &b, "demo:custom") else {
            panic!("missing entity")
        };
        assert!(host.is_built_entity_type(&entity));
        assert!(!entity.is_vanilla_entity_type());
        let fake = crate::runtime::HostRef::new(entity.kind(), entity.key());
        assert!(!host.is_built_entity_type(&fake));
        assert!(!StdHost::new().is_built_entity_type(&entity));
        host.entity_registration.retain_keys(|_| false);
        assert!(!host.is_built_entity_type(&entity));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn explicit_no_loot_survives_sizing_build_and_registration() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let b = builder(&mut host, &mut next);
        let other = builder(&mut host, &mut next);
        let clear = builder_method("noLootTable", "");
        let get = method(ENTITY, "getDefaultLootTable", "()Ljava/util/Optional;");
        for (setter, args) in [
            (clear.clone(), vec![]),
            (clear.clone(), vec![]),
            (
                builder_method("sized", "FF"),
                vec![Value::Float(0.5), Value::Float(0.5)],
            ),
            (
                builder_method("clientTrackingRange", "I"),
                vec![Value::Int(8)],
            ),
            (builder_method("updateInterval", "I"), vec![Value::Int(2)]),
        ] {
            assert_eq!(host.invoke_instance(&setter, &b, &args).unwrap(), b);
        }
        let entity = build(&mut host, &mut next, &b, "demo:one");
        let default = build(&mut host, &mut next, &other, "demo:two");
        assert_eq!(next, 5);
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(host.invoke_instance(&clear, &b, &[]).unwrap(), b);
        counted(&mut host, &get, &entity, &[]);
        let register = method(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        for (id, value) in [("one", &entity), ("two", &default)] {
            let registry = host_registry::registry("minecraft:entity_type");
            let identifier = host_ids::identifier("demo", id);
            assert_eq!(
                host.invoke(&register, &[registry, identifier, value.clone()])
                    .unwrap(),
                *value
            );
        }
        assert_eq!(
            host.invoke_instance(&get, &entity, &[]).unwrap(),
            crate::runtime::host_optional::empty_optional()
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY, "getWidth", "()F"), &entity, &[])
                .unwrap(),
            Value::Float(0.5)
        );
        assert_eq!(
            host.invoke_instance(&method(ENTITY, "canSerialize", "()Z"), &entity, &[])
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(host.unknown_host_call_count(), 1);
        let loot = host.invoke_instance(&get, &default, &[]).unwrap();
        assert_eq!(
            crate::runtime::host_optional::optional_present(&loot),
            Some(crate::runtime::entity_builder::default_entity_loot_table("demo:two"))
        );
        counted(
            &mut host,
            &method(ENTITY, "getDefaultLootTable", "()Ljava/lang/Object;"),
            &entity,
            &[],
        );
        counted(
            &mut host,
            &method(BUILDER, "getDefaultLootTable", "()Ljava/util/Optional;"),
            &entity,
            &[],
        );
        counted(&mut host, &get, &entity, &[Value::Int(0)]);
    }

    #[test]
    fn passenger_offsets_copy_the_float_array_in_order() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let b = builder(&mut host, &mut next);
        let method = builder_method("passengerAttachments", "[F");
        let mut input = [Value::Float(-0.0), Value::Float(0.5)];
        assert!(
            host.capture_passenger_offsets(&method, &b, &[Value::Float(2.0), Value::Int(1)])
                .is_none()
        );
        assert!(
            host.capture_passenger_offsets(
                &builder_method("passengerAttachments", "[D"),
                &b,
                &input
            )
            .is_none()
        );
        assert_eq!(
            host.capture_passenger_offsets(&method, &b, &input),
            Some(b.clone())
        );
        input[0] = Value::Float(-0.25);
        assert_eq!(
            host.capture_passenger_offsets(&method, &b, &input),
            Some(b.clone())
        );
        assert_eq!(
            host.capture_passenger_offsets(&method, &b, &[]),
            Some(b.clone())
        );
        let e = build(&mut host, &mut next, &b, "demo:passengers");
        let row = &host.entity_registration.entities[&key(&e).unwrap()];
        assert_eq!(row._offsets.passenger, [0.0, 0.5, -0.25, 0.5]);
        assert!(row._offsets.passenger[0].is_sign_negative());
        assert_eq!(
            host.capture_passenger_offsets(&method, &b, &input),
            Some(b.clone())
        );
        let second = build(&mut host, &mut next, &b, "demo:again");
        let rows = &host.entity_registration.entities;
        assert_eq!(rows[&key(&e).unwrap()]._offsets.passenger.len(), 4);
        assert_eq!(rows[&key(&second).unwrap()]._offsets.passenger.len(), 6);
    }

    #[test]
    fn entity_offsets_append_real_vertical_coordinates_and_preserve_loot() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let b = builder(&mut host, &mut next);
        assert_eq!(
            host.invoke_instance(&builder_method("noLootTable", ""), &b, &[])
                .unwrap(),
            b
        );
        for (name, y) in [
            ("ridingOffset", 0.25),
            ("nameTagOffset", -0.5),
            ("ridingOffset", 0.0),
        ] {
            assert_eq!(
                host.invoke_instance(&builder_method(name, "F"), &b, &[Value::Float(y)])
                    .ok()
                    .as_ref(),
                Some(&b)
            );
        }
        let e = build(&mut host, &mut next, &b, "demo:offsets");
        let row = &host.entity_registration.entities[&key(&e).unwrap()];
        assert!(row.explicit_no_loot);
        assert_eq!(row._offsets.vehicle, [-0.25, 0.0]);
        assert!(row._offsets.vehicle[1].is_sign_negative());
        assert_eq!(row._offsets.name_tag, [-0.5]);
        assert_eq!(host.unknown_host_call_count(), 0);
        assert_eq!(
            host.invoke_instance(
                &builder_method("ridingOffset", "F"),
                &b,
                &[Value::Float(0.25)]
            )
            .unwrap(),
            b
        );
        assert_eq!(
            host.entity_registration.entities[&key(&e).unwrap()]
                ._offsets
                .vehicle,
            [-0.25, 0.0]
        );
        let other = builder(&mut host, &mut next);
        counted(
            &mut host,
            &builder_method("ridingOffset", "D"),
            &other,
            &[Value::Float(0.25)],
        );
        counted(
            &mut host,
            &builder_method("ridingOffset", "F"),
            &other,
            &[Value::Int(0)],
        );
    }

    #[test]
    fn no_loot_requires_an_exact_call_and_a_live_builder() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut next = 0;
        let b = builder(&mut host, &mut next);
        let clear = builder_method("noLootTable", "");
        let text = Value::Ref(key(&b));
        let foreign = jar_object::handle(format!("{BUILDER}#99"));
        counted(&mut host, &clear, &text, &[]);
        counted(&mut host, &clear, &foreign, &[]);
        counted(
            &mut host,
            &method(ENTITY, "noLootTable", &clear.descriptor),
            &b,
            &[],
        );
        counted(
            &mut host,
            &builder_method("noLootTable", "I"),
            &b,
            &[Value::Int(0)],
        );
        counted(&mut host, &clear, &b, &[Value::Int(0)]);
        assert!(!host.entity_registration.builders[&key(&b).unwrap()].explicit_no_loot);

        // A malformed setter can already taint the first builder. Start clean
        // to isolate the effect of discarding the unknown setter's result.
        let b = builder(&mut host, &mut next);
        assert_eq!(host.invoke_instance(&clear, &b, &[]).unwrap(), b);
        let earlier = build(&mut host, &mut next, &b, "demo:earlier");
        let register = method(
            "net/minecraft/core/Registry",
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let registry = host_registry::registry("minecraft:entity_type");
        let id = host_ids::identifier("demo", "earlier");
        assert_eq!(
            host.invoke(&register, &[registry, id, earlier.clone()])
                .unwrap(),
            earlier
        );
        counted(
            &mut host,
            &builder_method("unsupportedOffset", "F"),
            &b,
            &[Value::Float(0.25)],
        );

        // An unproved loot choice must stop the build before the product
        // exists. An uncertain getter cannot undo a skipped key intern.
        let build = method(
            BUILDER,
            "build",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
        );
        let id = host_ids::resource_key_named("minecraft:entity_type", "demo:unknown");
        let before = (next, host.unknown_host_call_count());
        assert!(matches!(
            host.allocating_call(&build, Some(&b), &[id], &mut next),
            Some(Err(NativeError::UnknownHostCall(ref call))) if call == &build
        ));
        assert_eq!(
            (next, host.unknown_host_call_count()),
            (before.0, before.1 + 1)
        );
        assert_eq!(host.entity_registration.entities.len(), 1);
        assert_eq!(host.registrations().len(), 1);
        assert_eq!(
            host.invoke_instance(
                &method(ENTITY, "getDefaultLootTable", "()Ljava/util/Optional;"),
                &earlier,
                &[],
            )
            .unwrap(),
            crate::runtime::host_optional::empty_optional()
        );
    }

    #[test]
    fn captured_subclass_pool_rows_match_java25() {
        let mut state = State::default();
        note_hierarchy(
            &mut state,
            &[
                (
                    "demo/Child".into(),
                    "net/minecraft/world/entity/Entity".into(),
                ),
                (
                    "demo/Sibling".into(),
                    "net/minecraft/world/entity/Entity".into(),
                ),
                ("demo/Grandchild".into(), "demo/Child".into()),
                (
                    "demo/ProjectileChild".into(),
                    "net/minecraft/world/entity/projectile/Projectile".into(),
                ),
                (
                    "demo/PathfinderChild".into(),
                    "net/minecraft/world/entity/PathfinderMob".into(),
                ),
                (
                    "demo/TamableChild".into(),
                    "net/minecraft/world/entity/TamableAnimal".into(),
                ),
            ],
        );
        let rows = [
            ("child", "demo/Child"),
            ("sibling", "demo/Sibling"),
            ("grandchild", "demo/Grandchild"),
            ("child2", "demo/Child"),
            ("projectile", "demo/ProjectileChild"),
            ("pathfinder", "demo/PathfinderChild"),
            ("tamable", "demo/TamableChild"),
        ];
        let mut next = 0;
        let mut numbers = Numbers::new(&mut next);
        let captured = rows
            .iter()
            .map(|(label, class)| {
                let id = define_id(&mut state, class, Some(&mut numbers))
                    .unwrap()
                    .unwrap();
                format!("{label}={}", accessor_id(&state, &id).unwrap())
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_eq!(captured, crate::runtime::vendored_vanilla_entity_data_subclass_txt::VENDORED_DATA);
    }

    /// `chain` as the JVM reports it: the class, then its superclasses below `Object`, the
    /// vanilla ones from the captured table's parent column.
    fn jvm_chain(mods: &[&str], vanilla: &str) -> Vec<String> {
        let mut chain: Vec<String> = mods.iter().map(|class| (*class).to_owned()).collect();
        let mut current = Some(vanilla.to_owned());
        while let Some(class) = current.filter(|class| class != "java/lang/Object") {
            current = crate::runtime::vanilla_entity_data_pool::row(&class)
                .and_then(|(parent, _)| parent)
                .map(str::to_owned);
            chain.push(class);
        }
        chain
    }

    #[test]
    fn w1220_jvm_chain_ids_match_java25() {
        // The same seven calls as `captured_subclass_pool_rows_match_java25`, against the same
        // JDK 25 capture, with each superclass chain read from the JVM instead of noted.
        let mut host = StdHost::new();
        let rows = [
            (
                "child",
                jvm_chain(&["demo/Child"], "net/minecraft/world/entity/Entity"),
            ),
            (
                "sibling",
                jvm_chain(&["demo/Sibling"], "net/minecraft/world/entity/Entity"),
            ),
            (
                "grandchild",
                jvm_chain(
                    &["demo/Grandchild", "demo/Child"],
                    "net/minecraft/world/entity/Entity",
                ),
            ),
            (
                "child2",
                jvm_chain(&["demo/Child"], "net/minecraft/world/entity/Entity"),
            ),
            (
                "projectile",
                jvm_chain(
                    &["demo/ProjectileChild"],
                    "net/minecraft/world/entity/projectile/Projectile",
                ),
            ),
            (
                "pathfinder",
                jvm_chain(
                    &["demo/PathfinderChild"],
                    "net/minecraft/world/entity/PathfinderMob",
                ),
            ),
            (
                "tamable",
                jvm_chain(
                    &["demo/TamableChild"],
                    "net/minecraft/world/entity/TamableAnimal",
                ),
            ),
        ];
        let captured = rows
            .iter()
            .map(|(label, chain)| format!("{label}={}", host.take_entity_data_id(chain).unwrap()))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_eq!(captured, crate::runtime::vendored_vanilla_entity_data_subclass_txt::VENDORED_DATA);
    }

    #[test]
    fn w1220_jvm_chain_passes_over_silent_classes_and_stores_before_the_bound() {
        let mut host = StdHost::new();
        // A mod class that defined nothing is passed over, to the vanilla ancestor's last id.
        let silent = jvm_chain(
            &["demo/Leaf", "demo/Silent"],
            "net/minecraft/world/entity/Mob",
        );
        assert_eq!(host.take_entity_data_id(&silent), Some(16));
        // A holder outside the entity tree starts at 0.
        assert_eq!(
            host.take_entity_data_id(&["demo/Holder".to_owned()]),
            Some(0)
        );
        // An unknown vanilla ancestor takes no id.
        let unknown = vec![
            "demo/Odd".to_owned(),
            "net/minecraft/world/entity/Unknown".to_owned(),
        ];
        assert_eq!(host.take_entity_data_id(&unknown), None);
        assert_eq!(host.take_entity_data_id(&["demo/Odd".to_owned()]), Some(0));
        // `ClassTreeIdRegistry.define` stores the id before `defineId` refuses it: after 255
        // the class's next id is 256, and a subclass continues from there.
        let base = vec!["demo/Base".to_owned()];
        for expected in 0..=255 {
            assert_eq!(host.take_entity_data_id(&base), Some(expected));
        }
        assert_eq!(host.take_entity_data_id(&base), Some(256));
        let sub = vec!["demo/Sub".to_owned(), "demo/Base".to_owned()];
        assert_eq!(host.take_entity_data_id(&sub), Some(257));
        assert_eq!(host.take_entity_data_id(&[]), None);
        // A call the JVM model declined took an id the run cannot see: the class and its
        // subclasses take no more.
        host.forget_entity_data_ids("demo/Base");
        assert_eq!(host.take_entity_data_id(&base), None);
        assert_eq!(host.take_entity_data_id(&sub), None);
        assert_eq!(
            host.take_entity_data_id(&["demo/Other".to_owned()]),
            Some(0)
        );
    }

    #[test]
    fn unlisted_vanilla_ancestor_is_counted() {
        let mut state = State::default();
        note_hierarchy(
            &mut state,
            &[(
                "demo/Unknown".into(),
                "net/minecraft/world/entity/Unknown".into(),
            )],
        );
        let mut next = 0;
        assert!(
            define_id(
                &mut state,
                "demo/Unknown",
                Some(&mut Numbers::new(&mut next))
            )
            .is_none()
        );
    }

    #[test]
    fn an_added_category_answers_only_what_no_mixin_can_change() {
        let mut state = State::default();
        let mut next = 0;
        let mut numbers = Numbers::new(&mut next);
        assert!(category_constant(&mut state, Some(&mut numbers), "GLARES").is_none());
        state.extend_categories(&[Added {
            name: "GLARES".into(),
            serialized: "demo:glares".into(),
            abbreviation: "GL".into(),
            capacity: 15,
            friendly: true,
            persistent: false,
        }]);
        let mut constant = |state: &mut State, name: &str| {
            category_constant(state, Some(&mut numbers), name).map(Result::unwrap)
        };
        let glares = constant(&mut state, "GLARES").unwrap();
        assert_eq!(constant(&mut state, "GLARES"), Some(glares.clone()));
        assert_ne!(constant(&mut state, "MISC"), Some(glares.clone()));
        assert_eq!(constant(&mut state, "RASCALS"), None);
        // Its position is not one in the vanilla inventory.
        assert_eq!(category_index(&state, &glares), None);
        let mut call = |name: &str, descriptor: &str| {
            let r = MethodRef {
                owner: MOB_CATEGORY.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            instance_call(&mut state, &r, &glares, &[], None).map(Result::unwrap)
        };
        let text = |text: &str| Some(Value::Ref(Some(text.into())));
        const STRING: &str = "()Ljava/lang/String;";
        assert_eq!(call("name", STRING), text("GLARES"));
        assert_eq!(call("getName", STRING), text("demo:glares"));
        assert_eq!(call("getSerializedName", STRING), text("demo:glares"));
        assert_eq!(call("getDebugAbbreviation", STRING), text("GL"));
        assert_eq!(call("isFriendly", "()Z"), Some(Value::Int(1)));
        assert_eq!(call("isPersistent", "()Z"), Some(Value::Int(0)));
        assert_eq!(call("getNoDespawnDistance", "()I"), Some(Value::Int(32)));
        assert_eq!(call("getMaxInstancesPerChunk", "()I"), None);
        assert_eq!(call("getDespawnDistance", "()I"), None);
        assert_eq!(state.original_capacity("GLARES"), Some(15));
        assert_eq!(state.original_capacity("RASCALS"), None);
        assert!(!state.first_missing_categories());
        assert!(State::default().first_missing_categories());
    }

    #[test]
    fn a_getter_is_unanswered_once_a_store_may_have_changed_it() {
        let mut state = State::default();
        let mut next = 0;
        let mut numbers = Numbers::new(&mut next);
        let mut getters = |state: &mut State, name: &str| {
            let constant = category_constant(state, Some(&mut numbers), name)
                .unwrap()
                .unwrap();
            ["getMaxInstancesPerChunk", "getDespawnDistance"].map(|getter| {
                let r = MethodRef {
                    owner: MOB_CATEGORY.into(),
                    name: getter.into(),
                    descriptor: "()I".into(),
                };
                match instance_call(state, &r, &constant, &[], None) {
                    Some(Ok(Value::Int(value))) => Some(value),
                    None => None,
                    other => panic!("{getter}: {other:?}"),
                }
            })
        };
        // The defaults of the mod's config store what is there.
        for write in [
            CategoryWrite::Capacity(70),
            CategoryWrite::DespawnDistance(128),
            CategoryWrite::SpawnInterval(9),
            CategoryWrite::Scale(1.0),
        ] {
            state.note_category_write("MONSTER", write);
        }
        assert_eq!(getters(&mut state, "MONSTER"), [Some(70), Some(128)]);
        state.note_category_write("MONSTER", CategoryWrite::DespawnDistance(64));
        assert_eq!(getters(&mut state, "MONSTER"), [Some(70), None]);
        state.note_category_write("MONSTER", CategoryWrite::Scale(0.5));
        assert_eq!(getters(&mut state, "MONSTER"), [None, None]);
        // Storing the old value again proves nothing about the other field.
        state.note_category_write("MONSTER", CategoryWrite::Capacity(70));
        assert_eq!(getters(&mut state, "MONSTER"), [None, None]);
        assert_eq!(getters(&mut state, "CREATURE"), [Some(10), Some(128)]);
        // (int) -0.5 is 0.
        state.note_category_write("MISC", CategoryWrite::Scale(0.5));
        assert_eq!(getters(&mut state, "MISC"), [None, Some(128)]);
        state.note_category_write("CREATURE", CategoryWrite::Capacity(11));
        assert_eq!(getters(&mut state, "CREATURE"), [None, Some(128)]);
    }

    #[test]
    fn builder_and_accessor_surface_keeps_vanilla_defaults() {
        let mut state = State::default();
        let mut next = 0;
        let mut numbers = Numbers::new(&mut next);
        let category = category_constant(&mut state, Some(&mut numbers), "CREATURE")
            .unwrap()
            .unwrap();
        let b = static_call(&mut state, &MethodRef { owner: BUILDER.into(), name: "of".into(), descriptor: "(Lnet/minecraft/world/entity/EntityType$EntityFactory;Lnet/minecraft/world/entity/MobCategory;)Lnet/minecraft/world/entity/EntityType$Builder;".into() }, &[Value::Ref(Some("factory".into())), category], Some(&mut numbers)).unwrap().unwrap();
        instance_call(
            &mut state,
            &MethodRef {
                owner: BUILDER.into(),
                name: "sized".into(),
                descriptor: "(FF)Lnet/minecraft/world/entity/EntityType$Builder;".into(),
            },
            &b,
            &[Value::Float(1.25), Value::Float(2.5)],
            None,
        )
        .unwrap()
        .unwrap();
        let id = define_id(
            &mut state,
            "net/minecraft/world/entity/Entity",
            Some(&mut numbers),
        )
        .unwrap()
        .unwrap();
        assert_eq!(accessor_id(&state, &id), Some(8));
        // Every object is numbered by the one allocator, from where it stood.
        assert_eq!(next, 3);
    }
}
