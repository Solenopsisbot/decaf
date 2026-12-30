//! Game ids as host handles (#156 P4, first half): `Identifier`,
//! `ResourceKey`, `TagKey` and `BlockItemId`, their keys and their rows in
//! the kind table (`host_ref.rs`), checked against the real 26.3
//! `server-game.jar` on Java 25 (`tests/fixture_host_ids.rs`).
//!
//! These were text a jar `String` could spell (`identifier/a:x`,
//! `tag-key/…|…`, `resource-key/<registry marker>/<id marker>`,
//! `block-item-id/<id>,<id>`), so the string `"identifier/a:x"` was the id
//! `a:x` to every reader that looked at the prefix.
//!
//! Keys (equal keys are equal objects):
//!
//! * `Identifier`: `namespace:path`. Not interned in vanilla: two
//!   `Identifier.parse("a:x")` are equal but not `==`, so the kind is not
//!   canonical. Only verified producers establish separate allocations.
//! * `ResourceKey`: the registry's id and the location (both
//!   `namespace:path`; `minecraft:item` for `Registries.ITEM`), written with
//!   the one nested-key encoder ([`HostRef::of_values`]) so no jar text can
//!   spell another key's parts. A key whose registry the host cannot name (a
//!   registry argument no model knows) is an *unnamed* key holding the two
//!   arguments: its location still answers, its `toString` and registry id
//!   are counted. `ResourceKey.create` interns (a weak map keyed by the
//!   registry's id and the location), so the kind is canonical. Different
//!   keys prove nothing for an unnamed key, so `equals` between those is
//!   counted.
//! * `TagKey`: its registry key's whole identity (that key's registry and
//!   location: `TagKey` compares the registry key by identity, so a key in
//!   another registry that merely shares the id is another tag) and its
//!   location, or the unnamed form. `TagKey.create` interns too: canonical.
//! * `BlockItemId`: [`HostRef::of_values`] of the block and item ids it was
//!   created from. A record, not interned: not canonical.
//!
//! `ResourceKey` keeps `Object.hashCode`, an identity hash, and `TagKey`'s and
//! `BlockItemId`'s record `hashCode` mixes in their keys' identity hashes, so
//! all three `hashCode`s are counted, never answered (Java 25 prints a
//! different number per JVM).
//!
//! A registry key (`Registries.ITEM`) is the named `ResourceKey` in
//! `minecraft:root` ([`registry_key_of`]); the registry itself
//! (`BuiltInRegistries.ITEM`) is a `Registry` handle (`host_registry.rs`).

use crate::runtime::host_ref::{HostKind, HostRef, KeyInterning, Methods};
use crate::runtime::{Host, Value};

pub(crate) const IDENTIFIER: &str = "net/minecraft/resources/Identifier";

/// `ClassRule::FromKey` for `HostKind::FabricStaticIdentifier`, which shares runtime class
/// `net/minecraft/resources/Identifier` with `HostKind::Identifier` (whose row owns the unique
/// `ClassRule::Fixed` slot in `host_ref.rs`).
pub(crate) fn identifier_class(_: &str) -> &str {
    IDENTIFIER
}

/// `Identifier`'s name before the 1.21 rename; an older jar's
/// `ResourceLocation` is the same handle.
const RESOURCE_LOCATION: &str = "net/minecraft/resources/ResourceLocation";
pub(crate) const RESOURCE_KEY: &str = "net/minecraft/resources/ResourceKey";
pub(crate) const TAG_KEY: &str = "net/minecraft/tags/TagKey";
pub(crate) const BLOCK_ITEM_ID: &str = "net/minecraft/references/BlockItemId";

/// An `Identifier` for an already validated `namespace` and `path`.
pub(crate) fn identifier(namespace: &str, path: &str) -> Value {
    Value::Host(HostRef::new(
        HostKind::Identifier,
        format!("{namespace}:{path}"),
    ))
}

/// An `Identifier` for `namespace:path` text the host already holds (a bare
/// path is `minecraft`'s, as `Identifier.parse` reads it).
/// A canonical static Identifier owned by a Fabric/Minecraft class.
pub(crate) fn static_identifier(id: &str) -> Value {
    Value::Host(HostRef::new(
        HostKind::FabricStaticIdentifier,
        id.to_owned(),
    ))
}

pub(crate) fn identifier_of_text(id: &str) -> Value {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    identifier(namespace, path)
}

/// The `namespace:path` an `Identifier` handle names.
pub(crate) fn identifier_key(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle)
            if matches!(
                handle.kind(),
                HostKind::Identifier | HostKind::FabricStaticIdentifier
            ) =>
        {
            Some(handle.key())
        }
        _ => None,
    }
}

/// The `namespace:path` of an id value: an `Identifier` handle, or a
/// registry key (`Registries.X`, a key in `minecraft:root`) naming its
/// registry's id.
pub(crate) fn named_id(value: &Value) -> Option<String> {
    identifier_key(value).map(str::to_owned).or_else(|| {
        let (registry, location) = resource_key_parts(value)?;
        (registry == ROOT).then_some(location)
    })
}

/// `Registries.X`/`ResourceKey.createRegistryKey(id)`: the registry key
/// `ResourceKey[minecraft:root / id]`, interned like every key.
pub(crate) fn registry_key_of(id: &str) -> Value {
    resource_key_named(ROOT, id)
}

/// The identity of a registry key argument, what `ResourceKey.equals`
/// (identity, on interned keys) compares: a named `ResourceKey` handle's
/// registry id and location (`Registries.X` is `(minecraft:root, X)`);
/// anything else is unknown.
fn registry_key_identity(value: &Value) -> Option<(String, String)> {
    resource_key_parts(value)
}

impl crate::runtime::StdHost {
    /// Java's generation-aware handle table supplies weak interning in this mode.
    pub fn use_jvm_resource_keys(&mut self, pinned: bool) {
        self.resource_keys.mode = if pinned {
            KeyInterning::Jvm
        } else {
            KeyInterning::Unverified
        };
    }

    /// Only typed factory arguments establish allocation identity. The named
    /// key stays structural for equality, registry lookups and marker encoding.
    pub fn bind_resource_key(
        &mut self,
        mut key: Value,
        parent: Option<&Value>,
        location: &Value,
    ) -> Value {
        if self.resource_keys.mode == KeyInterning::Unverified {
            return key;
        }
        let Some((registry, id)) = resource_key_parts(&key) else {
            return key;
        };
        if identifier_key(location) != Some(&id) {
            return key;
        }
        // Resolve both fields from an existing static, even if a nested
        // registry key supplies an equal but separately allocated name.
        let declared = crate::runtime::vanilla_registry_keys::is_static_resource_key(
            &registry,
            &id,
            self.is_neoforge_game_classes(),
        );
        let existing = if declared && let Some(owner) = self.pending_key_owner(&registry, &id) {
            self.note_pending_key(owner, registry.clone(), id);
            false
        } else {
            declared
                || matches!(&key, Value::Host(h) if self.resource_keys.promoted.contains_key(h.key()))
        };
        let location = self
            .owned_key_location(&key)
            .unwrap_or_else(|| location.clone());
        let name = match parent {
            Some(parent) if !existing => self.key_location(parent),
            _ => self.key_registry_name(&key),
        };
        if let Some(name) = name
            && identifier_key(&name) == Some(&registry)
            && let Value::Host(handle) = &mut key
        {
            self.resource_keys.bind(handle, [name, location]);
        }
        key
    }

    pub(crate) fn create_tag_key(
        &mut self,
        registry: &Value,
        location: &Value,
        id: Option<String>,
    ) -> Value {
        let mut tag = tag_key(registry, location, id);
        let Some((root, name, text)) = tag_key_parts(&tag) else {
            return tag;
        };
        if self.resource_keys.mode == KeyInterning::Unverified
            || identifier_key(location) != Some(&text)
        {
            return tag;
        }
        if let Some(decl) = crate::runtime::vanilla_values::tag_declaration(&root, &name, &text) {
            if !decl.exact(self) {
                return tag;
            }
            if self.key_owner_initialized(&decl.owner) {
                return self.static_tag(decl);
            }
            self.note_pending_tag(decl);
        }
        if let Value::Host(handle) = &mut tag {
            self.resource_keys
                .bind(handle, [registry.clone(), location.clone()]);
        }
        tag
    }

    pub(crate) fn key_location(&mut self, key: &Value) -> Option<Value> {
        self.owned_key_location(key).or_else(|| key_location(key))
    }

    pub(crate) fn owned_key_location(&mut self, key: &Value) -> Option<Value> {
        if let Value::Host(handle) = key
            && handle.kind() == HostKind::ResourceKey
            && let Some([_, location]) = self.resource_keys.promoted.get(handle.key())
        {
            return Some(location.clone());
        }
        if let Some(value) = self
            .fabric_rules
            .key_identifier(key)
            .or_else(|| self.registered_key_location(key))
        {
            return Some(value);
        }
        if self.resource_keys.mode != KeyInterning::Unverified
            && let Some((registry, id)) = resource_key_parts(key)
            && self.owns_static_key(&registry, &id)
        {
            let entity = registry == crate::runtime::vanilla_entity_types::REGISTRY;
            // Registries.<clinit> calls Identifier.withDefaultNamespace once
            // per declaration. Only the first materialization owns that
            // allocation. A promoted or registered winner above takes priority.
            let registry_name = self.resource_keys.mode == KeyInterning::Native
                && registry == ROOT
                && crate::runtime::vanilla_registries::is_known_registry_key(&id)
                && self.game_class_exact("net/minecraft/core/registries/Registries")
                && self.game_class_exact(RESOURCE_KEY)
                && self.game_class_exact("net/minecraft/resources/ResourceKey$InternKey")
                && self.game_class_exact(IDENTIFIER);
            return Some(
                self.registered_locations
                    .entry((registry, id.clone()))
                    .or_insert_with(|| {
                        if entity || registry_name {
                            Value::Host(HostRef::vanilla_key_location(&id))
                        } else {
                            identifier_of_text(&id)
                        }
                    })
                    .clone(),
            );
        }
        None
    }

    pub(crate) fn key_registry_name(&mut self, key: &Value) -> Option<Value> {
        if let Value::Host(h) = key
            && let Some([name, _]) = self
                .resource_keys
                .promoted
                .get(h.key())
                .or_else(|| h.resource_key_fields())
        {
            return Some(name.clone());
        }
        let (registry, _) = resource_key_parts(key)?;
        if self.resource_keys.mode == KeyInterning::Unverified {
            return Some(identifier_of_text(&registry));
        }
        if registry == ROOT {
            return Some(
                self.resource_keys
                    .root
                    .get_or_insert_with(|| identifier_of_text(ROOT))
                    .clone(),
            );
        }
        self.key_location(&registry_key_of(&registry))
    }
}

/// Which default loot table of an entity a `ResourceKey` may name.
enum LootKey {
    No,
    Named(String),
    Unknown,
}

fn loot_key(key: &Value) -> LootKey {
    let (registry, location) = match pair(key) {
        Some((HostKind::ResourceKey, Pair::Named(ids))) => match <[String; 2]>::try_from(ids) {
            Ok([registry, location]) => (Some(registry), Some(location)),
            Err(_) => (None, None),
        },
        Some((HostKind::ResourceKey, Pair::Unnamed(registry, location))) => (
            registry_name(&registry),
            identifier_key(&location).map(str::to_owned),
        ),
        _ if is_resource_key(key) => (None, None),
        _ => return LootKey::No,
    };
    let entity = |id: &str| {
        id.split_once(':')
            .map_or(id, |(_, path)| path)
            .starts_with("entities/")
    };
    if registry
        .as_deref()
        .is_some_and(|name| name != "minecraft:loot_table")
        || location.as_deref().is_some_and(|id| !entity(id))
    {
        return LootKey::No;
    }
    match (registry, location) {
        (Some(_), Some(id)) => LootKey::Named(id),
        _ => LootKey::Unknown,
    }
}

/// The history behind `EntityType$Builder.build` where a Mixin may keep every key for good.
/// These record which keys were made. They change no interning.
impl crate::runtime::StdHost {
    /// A call answered here made or found `key`. If the JVM has had no object for it, it must get
    /// one before a `build` can rely on that name: the answer may never reach Java.
    pub fn note_answered_resource_key(&mut self, key: &Value) {
        match loot_key(key) {
            LootKey::No => {}
            LootKey::Named(id) => {
                let keys = &mut self.resource_keys;
                if !keys.loot_keys.contains_key(&id) {
                    *keys.unplaced_loot_keys.entry(id).or_default() += 1;
                }
            }
            LootKey::Unknown => self.note_unnamed_resource_key(),
        }
    }

    /// The game may have made any key, so no later loot table key has a settled history.
    pub fn note_unnamed_resource_key(&mut self) {
        self.resource_keys.unnamed_loot_key = true;
    }

    /// The game ran the `ResourceKey.create` `r` that was refused here, counted or not. `args` is
    /// `None` when they could not be read.
    pub fn note_refused_key_create(&mut self, r: &crate::runtime::MethodRef, args: Option<&[Value]>) {
        let Some([registry, location]) = args else {
            return self.note_unnamed_resource_key();
        };
        // That overload throws for a null registry before it makes a key.
        if matches!(registry, Value::Ref(None))
            && r.descriptor == crate::runtime::hotspot_api::RESOURCE_KEY_CREATE
        {
            return;
        }
        let id = identifier_key(location).map(str::to_owned);
        self.note_unseen_resource_key(&resource_key(registry, location, id));
    }

    /// Count the `ResourceKey.create` `r` that made `key`. Counting it alone would leave the key
    /// unnamed.
    pub(crate) fn count_named_key_create(
        &mut self,
        r: &crate::runtime::MethodRef,
        key: &Value,
    ) -> Result<Value, crate::runtime::NativeError> {
        let unnamed = self.resource_keys.unnamed_loot_key;
        let answer = self.unknown_host_call(r);
        self.resource_keys.unnamed_loot_key = unnamed;
        self.note_unseen_resource_key(key);
        answer
    }

    /// The JVM has a new object for `key`. A second one for a name means the first was collected.
    pub fn note_new_resource_key(&mut self, key: &Value) {
        match loot_key(key) {
            LootKey::No => {}
            LootKey::Named(id) => {
                let keys = &mut self.resource_keys;
                // The object is for one of the calls answered before it. Nobody can say which.
                let made = keys.unplaced_loot_keys.remove(&id).unwrap_or(0);
                keys.loot_keys
                    .entry(id)
                    .and_modify(|lost| *lost = true)
                    .or_insert(made > 1);
            }
            LootKey::Unknown => self.note_unnamed_resource_key(),
        }
    }

    /// The game made `key` in a call that was refused here.
    pub fn note_unseen_resource_key(&mut self, key: &Value) {
        match loot_key(key) {
            LootKey::No => {}
            // One made earlier is the object that call got.
            LootKey::Named(id) => {
                self.resource_keys.loot_keys.entry(id).or_insert(true);
            }
            LootKey::Unknown => self.note_unnamed_resource_key(),
        }
    }

    /// Whether a table that drops dead keys and one that never does answer `key` alike: it was
    /// never made, or its first object is still there. `live`: the JVM has an object for it.
    pub fn loot_key_settled(&self, key: &Value, live: bool) -> bool {
        let LootKey::Named(id) = loot_key(key) else {
            return false;
        };
        !self.resource_keys.unnamed_loot_key
            && !self.resource_keys.unplaced_loot_keys.contains_key(&id)
            && self
                .resource_keys
                .loot_keys
                .get(&id)
                .is_none_or(|lost| live && !lost)
    }
}

/// The registry every registry key is in.
const ROOT: &str = "minecraft:root";

/// The id of the registry a registry-key argument names: what
/// `ResourceKey.create` reads (`registryKey.identifier()`, whatever registry
/// that key is in).
pub(crate) fn registry_name(value: &Value) -> Option<String> {
    registry_key_identity(value).map(|(_, location)| location)
}

/// The two forms of a `ResourceKey`/`TagKey` key, each written with the one
/// nested-key encoder ([`HostRef::of_values`]), so no text a jar passed can
/// spell another key's parts:
///
/// * named: `1`, then the ids as strings. A `ResourceKey`: its registry's id
///   and its location. A `TagKey`: its registry key's identity (that key's
///   registry and location, [`registry_key_identity`]) and its location,
///   since `TagKey` compares its registry key by identity, not by id.
/// * unnamed: `0`, the registry argument and the location (an `Identifier`
///   when the host knows its id): a registry argument the host cannot name.
enum Pair {
    Named(Vec<String>),
    Unnamed(Value, Value),
}

fn named_key(kind: HostKind, ids: &[&str]) -> Value {
    let mut values = vec![Value::Int(1)];
    values.extend(ids.iter().map(|id| Value::Ref(Some((*id).to_owned()))));
    Value::Host(HostRef::of_values(kind, &values))
}

fn unnamed_key(
    kind: HostKind,
    registry: &Value,
    location: &Value,
    location_id: Option<String>,
) -> Value {
    let location = location_id.map_or_else(|| location.clone(), |id| identifier_of_text(&id));
    Value::Host(HostRef::of_values(
        kind,
        &[Value::Int(0), registry.clone(), location],
    ))
}

fn pair(value: &Value) -> Option<(HostKind, Pair)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if !matches!(handle.kind(), HostKind::ResourceKey | HostKind::TagKey) {
        return None;
    }
    let values = handle.values()?;
    let parts = match values.as_slice() {
        [Value::Int(0), registry, location] => Pair::Unnamed(registry.clone(), location.clone()),
        [Value::Int(1), ids @ ..] => Pair::Named(
            ids.iter()
                .map(|id| crate::runtime::expect_ref(id).cloned())
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    };
    Some((handle.kind(), parts))
}

/// `ResourceKey.create(registry, location)`; `location_id` is the id the
/// location argument names, when the host knows it.
pub(crate) fn resource_key(
    registry: &Value,
    location: &Value,
    location_id: Option<String>,
) -> Value {
    match (registry_name(registry), location_id) {
        (Some(registry), Some(location)) => resource_key_named(&registry, &location),
        (_, location_id) => unnamed_key(HostKind::ResourceKey, registry, location, location_id),
    }
}

/// A named `ResourceKey` for two ids the host holds.
pub(crate) fn resource_key_named(registry: &str, location: &str) -> Value {
    named_key(HostKind::ResourceKey, &[registry, location])
}

/// The `(registry, location)` ids of a named `ResourceKey`.
pub(crate) fn resource_key_parts(value: &Value) -> Option<(String, String)> {
    match pair(value)? {
        (HostKind::ResourceKey, Pair::Named(ids)) => match <[String; 2]>::try_from(ids) {
            Ok([registry, location]) => Some((registry, location)),
            Err(_) => None,
        },
        _ => None,
    }
}

/// Whether `a` and `b` are provably distinct `ResourceKey` objects: both are *named* keys
/// (`registry`/`location` known) and their names differ. `ResourceKey.create` interns every key
/// through `VALUES.computeIfAbsent`, so two named keys with different names are two objects and
/// `==` between them is `false`. An unnamed key (its registry unresolved) may be the same key
/// as the other side under a different host representation, so it proves nothing (review13 NB2).
pub(crate) fn named_keys_differ(a: &Value, b: &Value) -> bool {
    match (resource_key_parts(a), resource_key_parts(b)) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    }
}

/// Whether `value` is a `ResourceKey` handle, named or not.
pub(crate) fn is_resource_key(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::ResourceKey)
}

/// `TagKey.create(registry, location)`: named only when the registry
/// argument's whole identity is known.
pub(crate) fn tag_key(registry: &Value, location: &Value, location_id: Option<String>) -> Value {
    match (registry_key_identity(registry), location_id) {
        (Some((key_registry, key_location)), Some(location)) => {
            named_key(HostKind::TagKey, &[&key_registry, &key_location, &location])
        }
        (_, location_id) => unnamed_key(HostKind::TagKey, registry, location, location_id),
    }
}

/// Whether `value` is a `TagKey` handle, named or not.
pub(crate) fn is_tag_key(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::TagKey)
}

/// The `(registry_key_registry, registry_key_location, location)` ids of a named `TagKey`.
pub(crate) fn tag_key_parts(value: &Value) -> Option<(String, String, String)> {
    match pair(value)? {
        (HostKind::TagKey, Pair::Named(ids)) => match <[String; 3]>::try_from(ids) {
            Ok([key_registry, key_location, location]) => {
                Some((key_registry, key_location, location))
            }
            Err(_) => None,
        },
        _ => None,
    }
}

/// A `ResourceKey`'s `identifier()` or a `TagKey`'s `location()`: the id of
/// a named key, or the location argument an unnamed one was made from.
pub(crate) fn key_location(value: &Value) -> Option<Value> {
    if let Value::Host(h) = value
        && let Some([_, location]) = h.key_fields()
    {
        return Some(location.clone());
    }
    match pair(value)?.1 {
        Pair::Named(ids) => ids.last().map(|location| identifier_of_text(location)),
        Pair::Unnamed(_, location) => Some(location),
    }
}

/// The registry key of a registry key's identity: the interned
/// `ResourceKey` (`Registries.X` for one in `minecraft:root`).
fn registry_key_value(registry: &str, location: &str) -> Value {
    resource_key_named(registry, location)
}

/// `ResourceKey.registryKey()` (`createRegistryKey(registryName)`) or
/// `TagKey.registry()`: the registry key the key was made in, else the
/// registry argument itself for an unnamed key.
pub(crate) fn key_registry(value: &Value) -> Option<Value> {
    if let Value::Host(h) = value
        && h.kind() == HostKind::TagKey
        && let Some([registry, _]) = h.key_fields()
    {
        return Some(registry.clone());
    }
    match pair(value)? {
        (HostKind::ResourceKey, Pair::Named(ids)) => Some(registry_key_value(ROOT, ids.first()?)),
        (_, Pair::Named(ids)) => match ids.as_slice() {
            [registry, location, _] => Some(registry_key_value(registry, location)),
            _ => None,
        },
        (_, Pair::Unnamed(registry, _)) => Some(registry),
    }
}

/// `key.isFor(registryKey)`. `ResourceKey.isFor` is
/// `registryName.equals(registryKey.identifier())`; `TagKey.isFor` is
/// `this.registry == registryKey`, the registry key's whole identity. An
/// unnamed key's own registry argument is that key only when provably so
/// (`None`: the caller counts).
pub(crate) fn key_is_for(value: &Value, registry_key: &Value) -> Option<bool> {
    match pair(value)? {
        (HostKind::ResourceKey, Pair::Named(ids)) => {
            Some(registry_name(registry_key).as_ref() == ids.first())
        }
        (_, Pair::Named(ids)) => {
            let identity = registry_key_identity(registry_key);
            Some(match (ids.as_slice(), identity) {
                ([registry, location, _], Some((other_registry, other_location))) => {
                    *registry == other_registry && *location == other_location
                }
                _ => false,
            })
        }
        (_, Pair::Unnamed(own, _)) => match (&own, registry_key) {
            (Value::Host(own), Value::Host(other)) => own.same_object(other).filter(|same| *same),
            (own, other) => (own == other).then_some(true),
        },
    }
}

/// `BlockItemId.create(block, item)` for its two id values.
pub(crate) fn block_item_id(block: &Value, item: &Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::BlockItemId,
        &[block.clone(), item.clone()],
    ))
}

/// The block and item ids a `BlockItemId` handle was created from.
pub(crate) fn block_item_id_parts(value: &Value) -> Option<(Value, Value)> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::BlockItemId => {
            match handle.values()?.as_slice() {
                [block, item] => Some((block.clone(), item.clone())),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether running `equals`/`hashCode` on `value` has no observable effect
/// (it compares and hashes its own ids only).
pub(crate) fn pure_equality(value: &Value) -> bool {
    matches!(
        value,
        Value::Host(handle) if matches!(
            handle.kind(),
            HostKind::Identifier
                | HostKind::FabricStaticIdentifier
                | HostKind::ResourceKey
                | HostKind::TagKey
        )
    )
}

/// `instanceof` for a game class the runtime does not hold: its own
/// supertypes, or an interface a loaded Mixin adds (the hierarchy). These
/// classes' superclass chains are fixed (a Mixin adds interfaces, never a
/// superclass), so any other *class* is a proved "no"; another interface is
/// unknown (another jar's Mixin may add it, as #163 settles) and counted.
fn instance_of(
    handle: &HostRef,
    wanted: &str,
    supertypes: &[&str],
    hierarchy: &dyn crate::runtime::host_ref::ClassHierarchy,
) -> Option<bool> {
    // Every kind here has a fixed class.
    let class = handle.class()?;
    if wanted == class || wanted == "java/lang/Object" || supertypes.contains(&wanted) {
        return Some(true);
    }
    if hierarchy.is_instance(class, wanted) == Some(true) {
        return Some(true);
    }
    let a_class = [IDENTIFIER, RESOURCE_KEY, TAG_KEY, BLOCK_ITEM_ID].contains(&wanted)
        || hierarchy.is_interface(wanted) == Some(false);
    a_class.then_some(false)
}

fn named(handle: &HostRef) -> bool {
    matches!(
        pair(&Value::Host(handle.clone())),
        Some((_, Pair::Named(_)))
    )
}

/// `ResourceKey.equals` is `Object.equals` (identity) and `TagKey.equals`
/// compares its interned registry key by identity and its location by
/// `equals`: for two named keys of `kind` both are key equality. An unnamed
/// key equals only itself: known when the same handle flows to both sides,
/// counted otherwise (its arguments may name what another key names).
fn pair_equals(handle: &HostRef, other: &Value) -> Option<bool> {
    let Value::Host(other) = other else {
        return Some(false);
    };
    if other.kind() != handle.kind() {
        return Some(false);
    }
    if named(handle) && named(other) {
        return Some(handle == other);
    }
    handle.same_object(other).filter(|same| *same)
}

/// `Identifier.toString()` and its `hashCode` (`31 * namespace.hashCode() +
/// path.hashCode()`); `equals` is another `Identifier` with the same parts.
pub(crate) const IDENTIFIER_METHODS: Methods = Methods {
    to_string: |handle, _| Ok(Some(handle.key().to_owned())),
    hash_code: |handle, _| Ok(Some(crate::runtime::hash_map_order::identifier_hash(handle.key()))),
    equals: |handle, other, _| {
        Ok(match other {
            // An object a `new ResourceLocation(..)` built (pre-1.21): its id
            // lives in the host's table, which no `Nested` reaches.
            other if crate::runtime::jar_object::is_object(other) => crate::runtime::jar_object::object_class(other)
                .is_none_or(|class| class != RESOURCE_LOCATION && class != IDENTIFIER)
                .then_some(false),
            Value::Host(other) => Some(
                matches!(
                    other.kind(),
                    HostKind::Identifier | HostKind::FabricStaticIdentifier
                ) && other.key() == handle.key(),
            ),
            _ => Some(false),
        })
    },
    instance_of: |handle, wanted, hierarchy| {
        instance_of(
            handle,
            wanted,
            &[RESOURCE_LOCATION, "java/lang/Comparable"],
            hierarchy,
        )
    },
    crosses_jars: |_, _| true,
    // `compareTo(null)` reads `null.path`: a `NullPointerException`.
    compare_to: Some(|handle, other, _| match other {
        Value::Ref(None) => Err(crate::runtime::NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: None,
            frame: None,
        }),
        other => Ok(identifier_compare(handle, other)),
    }),
};

/// `Identifier.compareTo`: the paths by `String.compareTo`, then the
/// namespaces on a tie. Any other value is not an `Identifier` (a JVM throws
/// `ClassCastException`): unknown here.
fn identifier_compare(handle: &HostRef, other: &Value) -> Option<i32> {
    let (namespace, path) = handle.key().split_once(':')?;
    let (other_namespace, other_path) = identifier_key(other)?.split_once(':')?;
    Some(
        match crate::runtime::java_identifier::java_compare(path, other_path) {
            0 => crate::runtime::java_identifier::java_compare(namespace, other_namespace),
            order => order,
        },
    )
}

/// `"ResourceKey[" + registryName + " / " + identifier + "]"` and
/// `"TagKey[" + registry.identifier() + " / " + location + "]"`: the last two
/// ids of a named key.
fn pair_text(handle: &HostRef, class: &str) -> Option<String> {
    match pair(&Value::Host(handle.clone()))?.1 {
        Pair::Named(ids) => match ids.as_slice() {
            [.., registry, location] => Some(format!("{class}[{registry} / {location}]")),
            _ => None,
        },
        Pair::Unnamed(..) => None,
    }
}

pub(crate) const RESOURCE_KEY_METHODS: Methods = Methods {
    // `"ResourceKey[" + registryName + " / " + identifier + "]"`.
    to_string: |handle, _| Ok(pair_text(handle, "ResourceKey")),
    // `Object.hashCode`: an identity hash.
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| Ok(pair_equals(handle, other)),
    instance_of: |handle, wanted, hierarchy| instance_of(handle, wanted, &[], hierarchy),
    crosses_jars: |handle, _| named(handle),
    // Not `Comparable`: a `TreeSet` of keys throws `ClassCastException`.
    compare_to: None,
};

pub(crate) const TAG_KEY_METHODS: Methods = Methods {
    // `"TagKey[" + registry.identifier() + " / " + location + "]"`.
    to_string: |handle, _| Ok(pair_text(handle, "TagKey")),
    // The record's hash mixes in its registry key's identity hash.
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| Ok(pair_equals(handle, other)),
    instance_of: |handle, wanted, hierarchy| {
        instance_of(handle, wanted, &["java/lang/Record"], hierarchy)
    },
    crosses_jars: |handle, _| named(handle),
    // Not `Comparable`: a `TreeSet` of keys throws `ClassCastException`.
    compare_to: None,
};

/// The `ResourceKey` text of a `BlockItemId` component: `registry` and the
/// id the component was created from.
fn component_text(registry: &str, id: &Value) -> Option<String> {
    Some(format!("ResourceKey[{registry} / {}]", identifier_key(id)?))
}

fn block_item_to_string(handle: &HostRef) -> Option<String> {
    let (block, item) = block_item_id_parts(&Value::Host(handle.clone()))?;
    Some(format!(
        "BlockItemId[block={}, item={}]",
        component_text("minecraft:block", &block)?,
        component_text("minecraft:item", &item)?
    ))
}

/// The record's `equals`: both components' keys by identity, which for two
/// interned keys made from named ids is id equality.
fn block_item_equals(handle: &HostRef, other: &Value) -> Option<bool> {
    if block_item_id_parts(other).is_none() {
        return Some(false);
    }
    let ids = |value: &Value| {
        let (block, item) = block_item_id_parts(value)?;
        Some((
            identifier_key(&block)?.to_owned(),
            identifier_key(&item)?.to_owned(),
        ))
    };
    Some(ids(&Value::Host(handle.clone()))? == ids(other)?)
}

pub(crate) const BLOCK_ITEM_ID_METHODS: Methods = Methods {
    to_string: |handle, _| Ok(block_item_to_string(handle)),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| Ok(block_item_equals(handle, other)),
    instance_of: |handle, wanted, hierarchy| {
        instance_of(handle, wanted, &["java/lang/Record"], hierarchy)
    },
    crosses_jars: |handle, crosses| handle.values().is_some_and(|ids| ids.iter().all(crosses)),
    compare_to: None,
};

impl crate::runtime::StdHost {
    /// `DeferredRegister.create(registryKey, namespace)` (and its
    /// `createDataComponents`): a new register of `class`, named `text` in the
    /// registration rows, remembering what it was made from.
    pub(crate) fn new_deferred_register(
        &mut self,
        class: &str,
        text: &str,
        registry: &Value,
        namespace: Option<&String>,
    ) -> Value {
        let register = crate::runtime::host_deferred_register::new_register(class, text);
        if let Some((key, _)) = crate::runtime::host_deferred_register::parts(&register) {
            let made = namespace.map(|namespace| (registry.clone(), namespace.clone()));
            self.deferred_registers.insert(key.to_owned(), made);
        }
        register
    }

    /// `DeferredRegister.register(name, ..)`: NeoForge builds the entry's id
    /// with `Identifier.fromNamespaceAndPath(namespace, name)` (Forge with
    /// `new ResourceLocation(modid, name)`), which throws for a namespace or
    /// name outside the id alphabet. `Ok(None)` when the register's
    /// arguments are unknown here (nothing is validated or recorded).
    pub(crate) fn deferred_register_id(
        &mut self,
        forge: bool,
        register: &str,
        name: &str,
    ) -> Result<Option<(Value, Value)>, crate::runtime::NativeError> {
        let Some(Some((registry, namespace))) = self.deferred_registers.get(register).cloned()
        else {
            return Ok(None);
        };
        let owner = if forge { RESOURCE_LOCATION } else { IDENTIFIER };
        let id = crate::runtime::java_identifier::checked(owner, &namespace, name)?;
        Ok(Some((registry, id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_key_tests_dereference_the_registry_before_comparing() {
        use crate::runtime::{MethodRef, NativeError, StdHost};

        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let registry = registry_key_of("minecraft:item");
        let entry = resource_key_named("minecraft:item", "minecraft:stone");
        let tag = tag_key(
            &registry,
            &identifier_of_text("stone"),
            Some("minecraft:stone".into()),
        );
        let null = Value::Ref(None);
        let unnamed = resource_key(&registry, &null, None);
        for (name, result) in [("isFor", "Z"), ("cast", "Ljava/util/Optional;")] {
            let mut call = MethodRef {
                owner: RESOURCE_KEY.into(),
                name: name.into(),
                descriptor: format!("(Lnet/minecraft/resources/ResourceKey;){result}"),
            };
            for key in [&registry, &entry, &unnamed] {
                assert!(matches!(
                    host.invoke_instance(&call, key, std::slice::from_ref(&null)),
                    Err(NativeError::UncaughtException { class, message: Some(message), .. })
                        if class == "java/lang/NullPointerException"
                        && message == "Cannot invoke \"net.minecraft.resources.ResourceKey.identifier()\" because \"registry\" is null"
                ));
            }
            let valid = host
                .invoke_instance(&call, &entry, std::slice::from_ref(&registry))
                .unwrap();
            assert_eq!(
                valid,
                if name == "isFor" {
                    Value::Int(1)
                } else {
                    crate::runtime::optional_wrap(entry.clone())
                }
            );
            call.owner = TAG_KEY.into();
            let miss = host
                .invoke_instance(&call, &tag, std::slice::from_ref(&null))
                .unwrap();
            assert_eq!(
                miss,
                if name == "isFor" {
                    Value::Int(0)
                } else {
                    crate::runtime::empty_optional()
                }
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn static_key_fields_keep_the_first_live_pair_across_class_initialization() {
        use crate::runtime::{MethodRef, StdHost};
        let field = |host: &mut StdHost, owner: &str, name: &str| {
            host.get_static(&MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
            })
            .unwrap()
        };
        let origin = |value: &Value| {
            let Value::Host(id) = value else { panic!() };
            id.origin()
        };
        let nested = |host: &mut StdHost, registry: &Value, id: &Value| {
            let key = resource_key_named(
                identifier_key(registry).unwrap(),
                identifier_key(id).unwrap(),
            );
            let parent = host.bind_resource_key(
                resource_key_named("fixture:top", identifier_key(registry).unwrap()),
                Some(&registry_key_of("fixture:top")),
                registry,
            );
            host.bind_resource_key(key, Some(&parent), id)
        };
        for neo in [false, true] {
            for seen in [false, true] {
                let mut host = StdHost::with_counted_history()
                    .with_neoforge_game_classes(neo)
                    .with_strict_unknown_host_calls();
                let desert =
                    |h: &mut StdHost| field(h, "net/minecraft/world/level/biome/Biomes", "DESERT");
                let old = seen.then(|| desert(&mut host));
                let name = identifier_of_text("worldgen/biome");
                let id = identifier_of_text("desert");
                let duplicate = nested(&mut host, &name, &id);
                let original = old.unwrap_or_else(|| desert(&mut host));
                assert_eq!(duplicate, original);
                let biome = field(
                    &mut host,
                    "net/minecraft/core/registries/Registries",
                    "BIOME",
                );
                let canonical = origin(&host.key_location(&biome).unwrap());
                for k in [original, duplicate] {
                    assert_eq!(origin(&host.key_registry_name(&k).unwrap()), canonical);
                    assert_ne!(origin(&host.key_location(&k).unwrap()), origin(&id));
                }
                assert_eq!(host.unknown_host_call_count(), 0);
            }
        }

        let mut host = StdHost::with_counted_history()
            .with_neoforge_game_classes(false)
            .with_strict_unknown_host_calls();
        host.set_resource_key_pre_launch(true);
        let equipment = identifier_of_text("equipment_asset");
        let key = host.bind_resource_key(
            registry_key_of("minecraft:equipment_asset"),
            None,
            &equipment,
        );
        let name = identifier_of_text("worldgen/biome");
        let id = identifier_of_text("plains");
        let plains = nested(&mut host, &name, &id);
        host.set_resource_key_pre_launch(false);
        drop((key, plains));
        let equipment_root = field(
            &mut host,
            "net/minecraft/world/item/equipment/EquipmentAssets",
            "ROOT_ID",
        );
        assert_eq!(
            origin(&host.key_location(&equipment_root).unwrap()),
            origin(&equipment)
        );
        let plains = field(
            &mut host,
            "net/minecraft/world/level/biome/Biomes",
            "PLAINS",
        );
        assert_eq!(
            origin(&host.key_registry_name(&plains).unwrap()),
            origin(&name)
        );
        assert_eq!(origin(&host.key_location(&plains).unwrap()), origin(&id));

        let noises = "net/minecraft/world/level/levelgen/Noises";
        let name = identifier_of_text("worldgen/noise");
        let temp = identifier_of_text("temperature");
        let stale = identifier_of_text("erosion");
        drop(nested(&mut host, &name, &stale));
        let key = nested(&mut host, &name, &temp);
        assert_eq!(origin(&host.key_location(&key).unwrap()), origin(&temp));
        field(&mut host, noises, "VEGETATION");
        drop(key);
        let static_key = field(&mut host, noises, "TEMPERATURE");
        assert_eq!(
            origin(&host.key_registry_name(&static_key).unwrap()),
            origin(&name)
        );
        assert_eq!(
            origin(&host.key_location(&static_key).unwrap()),
            origin(&temp)
        );
        let erosion = nested(&mut host, &name, &stale);
        assert_ne!(
            origin(&host.key_location(&erosion).unwrap()),
            origin(&stale)
        );
        assert_ne!(
            origin(&host.key_registry_name(&erosion).unwrap()),
            origin(&name)
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn bootstrap_promotes_only_live_damage_block_and_item_keys() {
        let origin = |value: &Value| {
            let Value::Host(id) = value else { panic!() };
            id.origin()
        };
        let pinned = |host: &crate::runtime::StdHost, value: &Value| {
            let Value::Host(h) = value else { panic!() };
            host.is_strongly_reachable_handle(h)
        };
        for (registry, path) in [
            ("minecraft:damage_type", "in_fire"),
            ("minecraft:item", "stone"),
            ("minecraft:block", "stone"),
            ("minecraft:item", "stick"),
        ] {
            let mut host = crate::runtime::StdHost::with_counted_history()
                .with_neoforge_game_classes(false)
                .with_strict_unknown_host_calls();
            host.set_resource_key_pre_launch(true);
            let first = identifier_of_text(path);
            let key = resource_key_named(registry, identifier_key(&first).unwrap());
            let make = |host: &mut crate::runtime::StdHost, id: &Value| {
                host.bind_resource_key(key.clone(), Some(&registry_key_of(registry)), id)
            };
            let early = make(&mut host, &first);
            assert_eq!(origin(&host.key_location(&early).unwrap()), origin(&first));
            assert!(!pinned(&host, &early) && !pinned(&host, &first));
            drop(early);
            let replacement = identifier_of_text(path);
            let live = make(&mut host, &replacement);
            host.set_resource_key_pre_launch(false);
            drop(live);
            assert!(pinned(&host, &key) && pinned(&host, &replacement));
            assert!(!pinned(&host, &first));
            let duplicate = make(&mut host, &first);
            assert_eq!(
                origin(&host.key_location(&duplicate).unwrap()),
                origin(&replacement)
            );
            assert_eq!(host.unknown_host_call_count(), 0);
        }

        // A dead early generation must not split the shared default pair.
        let mut host = crate::runtime::StdHost::with_counted_history();
        host.set_resource_key_pre_launch(true);
        let item = resource_key_named("minecraft:item", "minecraft:stone");
        let block = resource_key_named("minecraft:block", "minecraft:stone");
        let stale = identifier_of_text("stone");
        drop(host.bind_resource_key(item.clone(), None, &stale));
        host.set_resource_key_pre_launch(false);
        let location = host.key_location(&item).unwrap();
        assert_ne!(origin(&location), origin(&stale));
        assert_eq!(
            origin(&location),
            origin(&host.key_location(&block).unwrap())
        );
    }

    #[test]
    fn loot_key_history_tells_a_lost_key_from_a_live_or_new_one() {
        let loot = |id: &str| resource_key_named("minecraft:loot_table", id);
        let key = loot("demo:entities/a");
        let settled = |host: &crate::runtime::StdHost, key: &Value| {
            [true, false].map(|live| host.loot_key_settled(key, live))
        };
        let mut host = crate::runtime::StdHost::with_counted_history();
        assert_eq!(settled(&host, &key), [true, true]);
        // Neither another registry nor another folder matters.
        for other in [
            resource_key_named("minecraft:item", "demo:entities/a"),
            loot("demo:blocks/a"),
            registry_key_of("demo:entities/a"),
            unnamed_key(
                HostKind::ResourceKey,
                &registry_key_of("minecraft:item"),
                &Value::Ref(None),
                None,
            ),
            unnamed_key(
                HostKind::ResourceKey,
                &Value::Ref(None),
                &Value::Ref(None),
                Some("demo:blocks/a".into()),
            ),
            tag_key(
                &registry_key_of("minecraft:loot_table"),
                &Value::Ref(None),
                Some("demo:entities/a".into()),
            ),
        ] {
            host.note_new_resource_key(&other);
            host.note_unseen_resource_key(&other);
        }
        assert_eq!(settled(&host, &key), [true, true]);
        host.note_new_resource_key(&key);
        assert_eq!(settled(&host, &key), [true, false]);
        // The game reused the first object in a call that was refused here.
        host.note_unseen_resource_key(&key);
        assert_eq!(settled(&host, &key), [true, false]);
        host.note_new_resource_key(&key);
        assert_eq!(settled(&host, &key), [false, false]);

        let other = loot("demo:entities/b");
        assert_eq!(settled(&host, &other), [true, true]);
        host.note_unseen_resource_key(&other);
        assert_eq!(settled(&host, &other), [false, false]);
        host.note_new_resource_key(&other);
        assert_eq!(settled(&host, &other), [false, false]);

        let last = loot("demo:entities/c");
        assert_eq!(settled(&host, &last), [true, true]);
        host.note_new_resource_key(&unnamed_key(
            HostKind::ResourceKey,
            &Value::Ref(None),
            &Value::Ref(None),
            Some("demo:entities/c".into()),
        ));
        assert_eq!(settled(&host, &last), [false, false]);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    fn create_method() -> crate::runtime::MethodRef {
        crate::runtime::MethodRef {
            owner: RESOURCE_KEY.into(),
            name: "create".into(),
            descriptor: crate::runtime::hotspot_api::RESOURCE_KEY_CREATE.into(),
        }
    }

    #[test]
    fn a_counted_or_refused_key_create_unsettles_what_it_may_have_made() {
        let loot = |id: &str| resource_key_named("minecraft:loot_table", id);
        let key = loot("demo:entities/a");
        let other = loot("demo:entities/b");
        let create = create_method();
        let tables = registry_key_of("minecraft:loot_table");
        let items = registry_key_of("minecraft:item");
        let id = identifier_of_text("demo:entities/a");
        let unknown = Value::Host(HostRef::new(HostKind::UnknownValue, "counted".to_owned()));
        let settled =
            |host: &crate::runtime::StdHost| [&key, &other].map(|key| host.loot_key_settled(key, false));
        // Any counted one, whatever path counted it. A live first object does not help.
        let mut host = crate::runtime::StdHost::with_counted_history();
        host.note_new_resource_key(&key);
        assert!(host.loot_key_settled(&key, true));
        let _ = host.unknown_host_call(&create);
        assert_eq!(host.unknown_host_call_count(), 1);
        assert!(!host.loot_key_settled(&key, true));
        assert_eq!(settled(&host), [false, false]);
        // Another counted member of the class makes no key here.
        let mut host = crate::runtime::StdHost::with_counted_history();
        let _ = host.unknown_host_call(&crate::runtime::MethodRef {
            name: "registryKey".into(),
            descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
            ..create.clone()
        });
        assert_eq!(settled(&host), [true, true]);
        // One counted with its name known.
        let _ = host.count_named_key_create(
            &create,
            &resource_key_named("minecraft:entity_type", "minecraft:pig"),
        );
        assert_eq!(settled(&host), [true, true]);
        let _ = host.count_named_key_create(&create, &key);
        assert_eq!(settled(&host), [false, true]);
        assert_eq!(host.unknown_host_call_count(), 3);
        // Refused with what is known of its operands.
        for (args, expected) in [
            (Some([tables.clone(), id.clone()]), [false, true]),
            (Some([tables.clone(), unknown.clone()]), [false, false]),
            (Some([unknown.clone(), id.clone()]), [false, false]),
            (Some([unknown.clone(), unknown.clone()]), [false, false]),
            (Some([items, unknown.clone()]), [true, true]),
            (
                Some([unknown, identifier_of_text("demo:blocks/a")]),
                [true, true],
            ),
            (Some([Value::Ref(None), id.clone()]), [true, true]),
            (None, [false, false]),
        ] {
            let mut host = crate::runtime::StdHost::with_counted_history();
            host.note_refused_key_create(&create, args.as_ref().map(|args| args.as_slice()));
            assert_eq!(settled(&host), expected, "{args:?}");
        }
    }

    #[test]
    fn an_answered_key_create_needs_its_object_before_a_build() {
        use crate::runtime::Host;
        let key = resource_key_named("minecraft:loot_table", "demo:entities/a");
        let args = [
            registry_key_of("minecraft:loot_table"),
            identifier_of_text("demo:entities/a"),
        ];
        let made = |calls: usize| {
            let mut host = crate::runtime::StdHost::with_counted_history();
            for _ in 0..calls {
                assert_eq!(host.invoke(&create_method(), &args).unwrap(), key);
            }
            // The answer has not reached Java, and may never.
            assert!(!host.loot_key_settled(&key, true));
            assert!(!host.loot_key_settled(&key, false));
            host.note_new_resource_key(&key);
            host
        };
        let mut host = made(1);
        assert!(host.loot_key_settled(&key, true));
        assert!(!host.loot_key_settled(&key, false));
        // The next call finds the live object.
        host.invoke(&create_method(), &args).unwrap();
        assert!(host.loot_key_settled(&key, true));
        // The object may be the second call's.
        assert!(!made(2).loot_key_settled(&key, true));
    }

    #[test]
    fn pre_launch_structural_fields_are_counted_without_a_factory() {
        for verified in [false, true] {
            let mut host = crate::runtime::StdHost::with_counted_history().with_neoforge_game_classes(false);
            host.use_jvm_resource_keys(verified);
            host.set_resource_key_pre_launch(true);
            let key = resource_key_named("minecraft:item", "minecraft:stone");
            for name in ["identifier", "registry"] {
                let method = crate::runtime::MethodRef {
                    owner: RESOURCE_KEY.into(),
                    name: name.into(),
                    descriptor: "()Lnet/minecraft/resources/Identifier;".into(),
                };
                host.invoke_instance(&method, &key, &[]).unwrap();
            }
            assert_eq!(host.unknown_host_call_count(), 2);
            let Value::Host(h) = key else { panic!() };
            assert!(!host.is_strongly_reachable_handle(&h));
        }
    }

    #[test]
    fn live_key_fields_follow_the_first_factory_and_expire_with_the_key() {
        use crate::runtime::{MethodRef, StdHost};

        let origin = |value: &Value| {
            let Value::Host(h) = value else { panic!() };
            h.origin()
        };
        let method = |name: &str, descriptor: &str| MethodRef {
            owner: RESOURCE_KEY.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let registry = method(
            "createRegistryKey",
            "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
        );
        let create = method(
            "create",
            "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;",
        );
        let location = method("identifier", "()Lnet/minecraft/resources/Identifier;");
        let name = method("registry", "()Lnet/minecraft/resources/Identifier;");
        let read = |host: &mut StdHost, key: &Value| {
            origin(&host.invoke_instance(&location, key, &[]).unwrap())
        };
        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let biome = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/Registries".into(),
                name: "BIOME".into(),
                descriptor: "Lnet/minecraft/resources/ResourceKey;".into(),
            })
            .unwrap();
        let static_id = read(&mut host, &biome);
        assert_eq!(static_id, read(&mut host, &biome));
        let first = identifier_of_text("fixture:same");
        let second = identifier_of_text("fixture:same");
        let third = identifier_of_text("fixture:same");
        let make = |host: &mut StdHost, id: &Value| {
            host.invoke(&registry, std::slice::from_ref(id)).unwrap()
        };
        let parent = make(&mut host, &first);
        let again = make(&mut host, &second);
        assert_eq!(read(&mut host, &again), origin(&first));
        let entry = host.invoke(&create, &[parent, second.clone()]).unwrap();
        let same = host.invoke(&create, &[again, third.clone()]).unwrap();
        assert_eq!(read(&mut host, &same), origin(&second));
        assert_eq!(
            origin(&host.invoke_instance(&name, &entry, &[]).unwrap()),
            origin(&first)
        );
        let replacement = make(&mut host, &third);
        assert_eq!(read(&mut host, &replacement), origin(&third));
        assert_eq!(
            origin(&host.invoke_instance(&name, &entry, &[]).unwrap()),
            origin(&first)
        );
        drop((entry, same));
        let next = host
            .invoke(&create, &[replacement.clone(), first.clone()])
            .unwrap();
        assert_eq!(read(&mut host, &next), origin(&first));
        assert_eq!(host.unknown_host_call_count(), 0);

        // A second launch has separate static roots and no prior dynamic interns.
        let mut other = StdHost::with_counted_history().with_strict_unknown_host_calls();
        assert_ne!(read(&mut other, &biome), static_id);
        let new_parent = make(&mut other, &second);
        assert_eq!(read(&mut other, &new_parent), origin(&second));
        assert_eq!(read(&mut host, &replacement), origin(&third));
    }

    #[test]
    fn record_and_tag_fields_expire_with_the_last_owner() {
        let weak = |value: &Value| {
            let Value::Host(h) = value else { panic!() };
            h.weak_key()
        };
        let factory = crate::runtime::MethodRef {
            owner: BLOCK_ITEM_ID.into(),
            name: "create".into(),
            descriptor: "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/references/BlockItemId;".into(),
        };
        for neo in [false, true] {
            let mut host = crate::runtime::StdHost::with_counted_history()
                .with_neoforge_game_classes(neo)
                .with_strict_unknown_host_calls();
            for _ in 0..2 {
                let id = || identifier_of_text("fixture:same");
                let block = id();
                let item = id();
                let name = id();
                let location = id();
                let loser = id();
                let fields = [&block, &item, &name, &location].map(weak);
                let lost = weak(&loser);
                let pair = host.invoke(&factory, &[block, item]).unwrap();
                let other = host
                    .invoke(&factory, &[loser.clone(), loser.clone()])
                    .unwrap();
                let parent = host.bind_resource_key(registry_key_of("fixture:same"), None, &name);
                let tag = host.create_tag_key(&parent, &location, named_id(&location));
                let again = host.create_tag_key(&parent, &loser, named_id(&loser));
                drop((pair, parent, tag, name, location, loser));
                assert!(lost.upgrade().is_none());
                assert!(fields.iter().all(|f| f.upgrade().is_some()));
                let Value::Host(h) = &again else { panic!() };
                assert!(
                    HostRef::new(HostKind::TagKey, h.key())
                        .key_fields()
                        .is_none()
                );
                drop((other, again));
                assert!(fields.iter().all(|f| f.upgrade().is_none()));
            }
            let original = static_identifier("fabric:default");
            let dynamic = identifier_of_text("fabric:default");
            let earlier = host
                .invoke(&factory, &[original.clone(), original])
                .unwrap();
            let pair = host
                .invoke(&factory, &[dynamic.clone(), dynamic.clone()])
                .unwrap();
            assert_eq!(pair, block_item_id(&dynamic, &dynamic));
            drop(earlier);
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    /// Key parts made of text with every separator a layer uses (`|`, `,`,
    /// `:`, `/`, `\`, `#`, `?`, the encoder's tags) read back as themselves,
    /// and two different part lists never make one key: no jar text can
    /// spell another key's registry or location ("keys never parse jar
    /// text", #156).
    #[test]
    fn key_parts_with_separators_round_trip_and_never_alias() {
        let alphabet = [
            "a", "|", ",", ":", "/", "\\", "#", "?", "r", "i1", "hrk:", "\\,", "",
        ];
        let texts: Vec<String> = alphabet
            .iter()
            .flat_map(|a| alphabet.iter().map(move |b| format!("{a}{b}")))
            .collect();
        let mut seen = std::collections::BTreeMap::new();
        for (index, registry) in texts.iter().enumerate() {
            let location = &texts[(index * 7 + 3) % texts.len()];
            let key = resource_key_named(registry, location);
            assert_eq!(
                resource_key_parts(&key),
                Some((registry.clone(), location.clone())),
                "{registry:?} {location:?}"
            );
            let registry_key = registry_key_of(registry);
            let tag = tag_key(&registry_key, &Value::Ref(None), Some(location.clone()));
            assert_eq!(key_location(&tag), Some(identifier_of_text(location)));
            assert_eq!(key_registry(&tag), Some(registry_key));
            let Value::Host(handle) = &key else {
                panic!("{key:?}")
            };
            let parts = (registry.clone(), location.clone());
            if let Some(other) = seen.insert(handle.key().to_owned(), parts.clone()) {
                assert_eq!(other, parts);
            }
        }
    }

    #[test]
    fn fabric_static_identifier_exact_class_instance_of_and_pure_equality() {
        struct EmptyHierarchy;
        impl crate::runtime::host_ref::ClassHierarchy for EmptyHierarchy {
            fn is_instance(&self, _: &str, _: &str) -> Option<bool> {
                None
            }
        }
        impl crate::runtime::host_ref::Nested for EmptyHierarchy {
            fn text_kept(&mut self, _: &crate::runtime::host_ref::HostRef) -> bool {
                true
            }
            fn hash(&mut self, _: &Value) -> Result<Option<i32>, crate::runtime::NativeError> {
                Ok(None)
            }
            fn equals(&mut self, _: &Value, _: &Value) -> Result<Option<bool>, crate::runtime::NativeError> {
                Ok(None)
            }
            fn text(&mut self, _: &Value) -> Result<Option<String>, crate::runtime::NativeError> {
                Ok(None)
            }
        }
        let static_val = static_identifier("fabric:default");
        let dyn_val = identifier("fabric", "default");
        let other_val = identifier("fabric", "other");
        let Value::Host(static_h) = &static_val else {
            panic!()
        };
        let Value::Host(dyn_h) = &dyn_val else {
            panic!()
        };
        assert_eq!(static_h.class(), Some(IDENTIFIER));
        assert!(pure_equality(&static_val));
        assert_eq!(
            static_h.instance_of(IDENTIFIER, &EmptyHierarchy),
            Some(true)
        );
        assert_eq!(
            static_h.instance_of("java/lang/Comparable", &EmptyHierarchy),
            Some(true)
        );
        assert_eq!(
            static_h.instance_of(RESOURCE_KEY, &EmptyHierarchy),
            Some(false)
        );
        // Value equality holds symmetrically between FabricStaticIdentifier and Identifier.
        let mut nested = EmptyHierarchy;
        assert_eq!(static_h.equals(&dyn_val, &mut nested).unwrap(), Some(true));
        assert_eq!(dyn_h.equals(&static_val, &mut nested).unwrap(), Some(true));
        assert_eq!(
            static_h.equals(&other_val, &mut nested).unwrap(),
            Some(false)
        );
    }
}
