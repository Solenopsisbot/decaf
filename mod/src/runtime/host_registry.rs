//! Registries and registry holders as host handles (#156 P4, second half):
//! `Registry`, a NeoForge/Forge registry holder, and the value a holder
//! registered. Their rows are in the kind table (`host_ref.rs`); the
//! expected values are the real 26.3 classes' on Java 25
//! (`tests/fixture_host_registries.rs`).
//!
//! These were text a jar `String` could spell: `registry/<id>` was both a
//! registry (`BuiltInRegistries.ITEM`) and its key (`Registries.ITEM`), and
//! `holder/<register>/<name>`, `registered/<register>/<name>` named a holder
//! and its value by joining the register's text with the entry's name. A
//! registry key is now a `ResourceKey` handle in `minecraft:root`
//! (`host_ids.rs`), and these three are handles:
//!
//! * `Registry`: key one digit for what the host knows of its implementation
//!   (`0` only a `Registry`, `1` a `MappedRegistry`, `2` a
//!   `DefaultedMappedRegistry`, `3` the root `MappedRegistry`, `4` a
//!   `MappedRegistry` created by `registerSimple`) followed by the registry's
//!   id. Each key is canonical. The separate discriminant for simple
//!   registries avoids aliasing a Fabric builder using the same id.
//!   For `0` the exact class is unknown. Calls to `getClass()` count and
//!   `instanceof` answers from the types the registry surely is.
//!   A vanilla built-in registry is a `MappedRegistry` (a
//!   `DefaultedMappedRegistry` for the ten defaulted ones), and so is one
//!   Fabric's `FabricRegistryBuilder.create`/`createDefaulted` built
//!   (fabric-registry-sync 8.0.4 bytecode); NeoForge's own only a `Registry`.
//! * holder: a `DeferredHolder` (NeoForge) or `RegistryObject` (Forge) one
//!   `DeferredRegister.register` call made. Key: [`HostRef::of_values`] of the
//!   loader, the registration's serial and the entry's `ResourceKey` (or
//!   `null` when the host could not name it). Each `register` makes one
//!   holder object and `getEntries` hands back those same objects, so the
//!   serial names one allocation: canonical. `equals` is identity (26.3:
//!   two holders for one id are not equal), `hashCode` an identity hash.
//! * registered: the value a holder's supplier makes, which the host does
//!   not run: an object of no known class, key the registration's serial.
//!   One per registration (`get()` answers the same object): canonical.
//!
//! The facts the host recorded for a holder (its register, entry name and
//! value) live in `StdHost::holder_rows`, by serial; nothing is parsed back
//! out of a key's text.

use crate::runtime::host_ref::{HostKind, HostRef, Methods, Nested, instance_of_class};
use crate::runtime::{NativeError, Value};

/// The types every `Registry` surely is (Java 25's closure of the 26.3
/// interface).
const REGISTRY_TYPES: &[&str] = &[
    "net/minecraft/core/Registry",
    "net/minecraft/core/IdMap",
    "java/lang/Iterable",
    "com/mojang/serialization/Keyable",
    "net/minecraft/core/HolderLookup$RegistryLookup",
    "net/minecraft/core/HolderLookup",
    "net/minecraft/core/HolderGetter",
    "net/minecraft/core/HolderOwner",
];

/// A `MappedRegistry`, so a `WritableRegistry`.
const BUILT_IN_TYPES: &[&str] = &[
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/WritableRegistry",
    "net/minecraft/core/Registry",
    "net/minecraft/core/IdMap",
    "java/lang/Iterable",
    "com/mojang/serialization/Keyable",
    "net/minecraft/core/HolderLookup$RegistryLookup",
    "net/minecraft/core/HolderLookup",
    "net/minecraft/core/HolderGetter",
    "net/minecraft/core/HolderOwner",
];

/// A `DefaultedMappedRegistry`.
const DEFAULTED_TYPES: &[&str] = &[
    "net/minecraft/core/DefaultedMappedRegistry",
    "net/minecraft/core/DefaultedRegistry",
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/WritableRegistry",
    "net/minecraft/core/Registry",
    "net/minecraft/core/IdMap",
    "java/lang/Iterable",
    "com/mojang/serialization/Keyable",
    "net/minecraft/core/HolderLookup$RegistryLookup",
    "net/minecraft/core/HolderLookup",
    "net/minecraft/core/HolderGetter",
    "net/minecraft/core/HolderOwner",
];

/// The 26.3 `BuiltInRegistries` fields of type `DefaultedRegistry`, by id.
const DEFAULTED: &[&str] = &[
    "minecraft:game_event",
    "minecraft:fluid",
    "minecraft:block",
    "minecraft:entity_type",
    "minecraft:item",
    "minecraft:chunk_status",
    "minecraft:villager_type",
    "minecraft:villager_profession",
    "minecraft:memory_module_type",
    "minecraft:sensor_type",
];

/// A NeoForge `DeferredHolder` (Java 25's closure).
const DEFERRED_HOLDER_TYPES: &[&str] = &[
    "net/neoforged/neoforge/registries/DeferredHolder",
    "net/minecraft/core/Holder$Reference",
    "net/minecraft/core/Holder",
    "java/util/function/Supplier",
];

/// A Forge `RegistryObject` (no Forge jar on hand: only the interface its
/// callers use).
const REGISTRY_OBJECT_TYPES: &[&str] = &[
    "net/minecraftforge/registries/RegistryObject",
    "java/util/function/Supplier",
];

/// Game classes no registry is (a `MappedRegistry` neither extends nor is
/// extended by them; single inheritance does the rest).
const NOT_MAPPED_REGISTRY: &[&str] = &[
    crate::runtime::host_ids::IDENTIFIER,
    crate::runtime::host_ids::RESOURCE_KEY,
    crate::runtime::host_ids::TAG_KEY,
    crate::runtime::host_ids::BLOCK_ITEM_ID,
    "net/minecraft/core/Holder$Reference",
    "net/neoforged/neoforge/registries/DeferredHolder",
    "net/minecraftforge/registries/RegistryObject",
    "net/minecraft/world/entity/EntityType",
];

/// Game classes no `DeferredHolder` is (`Holder.Reference`'s line).
const NOT_DEFERRED_HOLDER: &[&str] = &[
    crate::runtime::host_ids::IDENTIFIER,
    crate::runtime::host_ids::RESOURCE_KEY,
    crate::runtime::host_ids::TAG_KEY,
    crate::runtime::host_ids::BLOCK_ITEM_ID,
    "net/minecraft/core/MappedRegistry",
    "net/minecraft/core/DefaultedMappedRegistry",
    "net/minecraftforge/registries/RegistryObject",
];

/// [`instance_of_class`] (#163: `true` from the declared types, `false` only
/// when proved, counted otherwise), and one more proof: a declared *class*
/// (`MappedRegistry`, `DeferredHolder`) rules out a game class that is not
/// in its line. An interface stays unknown: another jar's Mixin may add it.
fn declared_instance_of(
    handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn crate::runtime::host_ref::ClassHierarchy,
    class: &str,
    unrelated: &[&str],
) -> Option<bool> {
    instance_of_class(handle, wanted, hierarchy).or_else(|| {
        let declared = match handle.kind() {
            HostKind::Registry => registry_types(handle.key()),
            _ => holder_types(handle.key()),
        };
        if handle.kind() == HostKind::Registry
            && let Some(exact) = registry_class(handle.key())
            && (hierarchy.is_interface(wanted) == Some(false)
                || crate::runtime::host_ref::exact_class_rules_out(exact, wanted)
                || (exact == "net/minecraft/core/MappedRegistry"
                    && wanted == "net/minecraft/core/DefaultedMappedRegistry"))
        {
            return Some(false);
        }
        (declared.contains(&class) && unrelated.contains(&wanted)).then_some(false)
    })
}

/// What the host knows of a registry's implementation: the first character
/// of a `Registry` key.
pub(crate) const ONLY_REGISTRY: char = '0';
pub(crate) const MAPPED: char = '1';
pub(crate) const DEFAULTED_MAPPED: char = '2';
/// A loader-created mapped registry installed in the root. A separate
/// builder using the same resource id has no claim to this identity.
pub(crate) const SIMPLE_MAPPED: char = '4';

/// BuiltInRegistries.REGISTRY is the root MappedRegistry. It isn't one of
/// its own entries. A custom builder using the same id must not acquire
/// its identity, static lifetime or entries.
const ROOT_HANDLE: &str = "3minecraft:root";

pub(crate) fn root_registry() -> Value {
    Value::Host(HostRef::new(HostKind::Registry, ROOT_HANDLE))
}

pub(crate) fn is_root_registry(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::Registry && handle.key() == ROOT_HANDLE)
}

/// Whether `id` is a vanilla built-in or one of NeoForge 26.3.0.101's 10 built-in
/// `MappedRegistry` instances created with `Lifecycle.stable()`.
pub(crate) fn is_stable_built_in(id: &str) -> bool {
    crate::runtime::vanilla_registries::is_built_in(id) || crate::runtime::neoforge_registries::is_built_in(id)
}

/// A registry `id`'s implementation, as far as the host knows it: a vanilla
/// built-in's from 26.3's `BuiltInRegistries`, NeoForge's 10 `MappedRegistry`
/// fields from 26.3.0.101's `NeoForgeRegistries`, anything else's unknown.
fn known_implementation(id: &str) -> char {
    if DEFAULTED.contains(&id) {
        DEFAULTED_MAPPED
    } else if is_stable_built_in(id) {
        MAPPED
    } else {
        ONLY_REGISTRY
    }
}

/// `BuiltInRegistries.X`, NeoForge's own: the `Registry` for `id`.
pub(crate) fn registry(id: &str) -> Value {
    built_registry(known_implementation(id), id)
}

/// A registry the host built knowing its implementation (`MAPPED`, …), or a
/// vanilla built-in's (its table's).
pub(crate) fn built_registry(implementation: char, id: &str) -> Value {
    let implementation = match known_implementation(id) {
        ONLY_REGISTRY => implementation,
        built_in => built_in,
    };
    Value::Host(HostRef::new(
        HostKind::Registry,
        format!("{implementation}{id}"),
    ))
}

/// The id of a `Registry` handle.
pub(crate) fn registry_id(value: &Value) -> Option<&str> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::Registry => handle.key().get(1..),
        _ => None,
    }
}

/// Record whether a registry registration contributed a stable lifecycle.
pub(crate) fn note_registry_lifecycle(host: &mut crate::runtime::StdHost, id: &str, stable: Option<bool>) {
    let state = host
        .registry_lifecycles
        .entry(id.to_owned())
        .or_insert_with(|| is_stable_built_in(id));
    if stable != Some(true) {
        *state = false;
    }
}

/// Exact runtime class names for built-in registries.
pub(crate) const MAPPED_REGISTRY: &str = "net/minecraft/core/MappedRegistry";
pub(crate) const DEFAULTED_MAPPED_REGISTRY: &str = "net/minecraft/core/DefaultedMappedRegistry";

/// The exact runtime class of a `Registry` with this key, when proven against
/// Minecraft 26.3 (`26.3.jar`) and NeoForge 26.3.0.101 (`neoforge-26.3.0.101-universal.jar`):
/// `DefaultedMappedRegistry` for the 10 defaulted vanilla registries, `MappedRegistry` for
/// the remaining vanilla built-ins and NeoForge's 10 `NeoForgeRegistries`, and `None` when
/// only the `Registry` interface is known (`ONLY_REGISTRY`).
pub(crate) fn registry_class(key: &str) -> Option<&'static str> {
    match key.chars().next() {
        Some(DEFAULTED_MAPPED) => Some(DEFAULTED_MAPPED_REGISTRY),
        _ if key == ROOT_HANDLE => Some(MAPPED_REGISTRY),
        Some(MAPPED | SIMPLE_MAPPED) => Some(MAPPED_REGISTRY),
        _ => None,
    }
}

fn registry_class_instance_of(
    class: &str,
    wanted: &str,
    hierarchy: &dyn crate::runtime::host_ref::ClassHierarchy,
) -> Option<bool> {
    let declared = match class {
        DEFAULTED_MAPPED_REGISTRY => DEFAULTED_TYPES,
        MAPPED_REGISTRY => BUILT_IN_TYPES,
        _ => return None,
    };
    if wanted == "java/lang/Object"
        || declared.contains(&wanted)
        || hierarchy.is_instance(class, wanted) == Some(true)
    {
        return Some(true);
    }
    if hierarchy.is_interface(wanted) == Some(false)
        || crate::runtime::host_ref::exact_class_rules_out(class, wanted)
        || (class == MAPPED_REGISTRY && wanted == DEFAULTED_MAPPED_REGISTRY)
        || NOT_MAPPED_REGISTRY.contains(&wanted)
    {
        return Some(false);
    }
    None
}

pub(crate) const REGISTRY_CLASS_SIDE: crate::runtime::host_ref::ClassSide = crate::runtime::host_ref::ClassSide {
    owns: |class| matches!(class, MAPPED_REGISTRY | DEFAULTED_MAPPED_REGISTRY),
    instance_of: registry_class_instance_of,
    // `DefaultedMappedRegistry` always extends `MappedRegistry`; `MappedRegistry`'s own superclass
    // differs between Fabric (`Object`) and NeoForge (`BaseMappedRegistry`), so leave it `None`.
    superclass: |class| (class == DEFAULTED_MAPPED_REGISTRY).then(|| MAPPED_REGISTRY.to_owned()),
    is_interface: |_| Some(false),
    classes: || {
        vec![
            MAPPED_REGISTRY.to_owned(),
            DEFAULTED_MAPPED_REGISTRY.to_owned(),
        ]
    },
};

/// The declared types of a `Registry` with this key.
pub(crate) fn registry_types(key: &str) -> &'static [&'static str] {
    match key.chars().next() {
        Some(DEFAULTED_MAPPED) => DEFAULTED_TYPES,
        _ if key == ROOT_HANDLE => BUILT_IN_TYPES,
        Some(MAPPED | SIMPLE_MAPPED) => BUILT_IN_TYPES,
        _ => REGISTRY_TYPES,
    }
}

/// Which loader's holder class a holder is.
const NEOFORGE: i32 = 0;
const FORGE: i32 = 1;

/// The holder of registration `serial`, with the entry's key when known.
fn holder(forge: bool, serial: usize, key: &Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::Holder,
        &[
            Value::Int(if forge { FORGE } else { NEOFORGE }),
            Value::Int(serial as i32),
            key.clone(),
        ],
    ))
}

/// The value registration `serial` registered.
fn registered(serial: usize) -> Value {
    Value::Host(HostRef::new(HostKind::Registered, serial.to_string()))
}

/// A holder handle's parts: whether it is Forge's, its serial, its key.
fn holder_parts(handle: &HostRef) -> Option<(bool, usize, Value)> {
    match handle.values()?.as_slice() {
        [Value::Int(loader), Value::Int(serial), key] => Some((
            *loader == FORGE,
            usize::try_from(*serial).ok()?,
            key.clone(),
        )),
        _ => None,
    }
}

/// The registration serial a holder or registered value names: what a
/// caller keys its own tables by (the NeoForge attachment bridge does).
pub(crate) fn holder_serial(value: &Value) -> Option<usize> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::Holder => {
            holder_parts(handle).map(|(_, serial, _)| serial)
        }
        _ => None,
    }
}

fn registered_serial(value: &Value) -> Option<usize> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::Registered => handle.key().parse().ok(),
        _ => None,
    }
}

/// The declared types of a holder, by its key: its loader's class.
pub(crate) fn holder_types(key: &str) -> &'static [&'static str] {
    // The key's first value is the loader (`i0`/`i1`, `value_marker`'s int).
    if key.starts_with(&format!("i{FORGE},")) {
        REGISTRY_OBJECT_TYPES
    } else {
        DEFERRED_HOLDER_TYPES
    }
}

/// A registered value's class is whatever the jar's supplier makes.
pub(crate) fn no_types(_key: &str) -> &'static [&'static str] {
    &[]
}

/// `Object.equals`: identity, which a canonical key decides.
fn identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) => handle.same_object(other),
        _ => Some(false),
    })
}

/// A built-in `MappedRegistry`'s 26.3 `toString` is exact only while every
/// observed registration kept a stable lifecycle. Unknown or experimental
/// registration info leaves the call counted.
pub(crate) fn registry_text(host: &crate::runtime::StdHost, value: &Value) -> Option<Value> {
    let id = registry_id(value)?;
    if !is_stable_built_in(id) || !host.registry_lifecycle_stable(id) {
        return None;
    }
    Some(Value::Ref(Some(format!(
        "Registry[ResourceKey[minecraft:root / {id}] (Stable)]"
    ))))
}

pub(crate) const REGISTRY_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of: |handle, wanted, hierarchy| {
        declared_instance_of(
            handle,
            wanted,
            hierarchy,
            "net/minecraft/core/MappedRegistry",
            NOT_MAPPED_REGISTRY,
        )
    },
    crosses_jars: |_, _| true,
    compare_to: None,
};

/// `DeferredHolder.toString`: `"DeferredHolder{" + key + "}"` (26.3.0.101,
/// `String.format`); a Forge holder's or an unnamed key's is counted.
fn holder_to_string(
    handle: &HostRef,
    nested: &mut dyn Nested,
) -> Result<Option<String>, NativeError> {
    let Some((forge, _, key)) = holder_parts(handle) else {
        return Ok(None);
    };
    if forge || key == Value::Ref(None) {
        return Ok(None);
    }
    Ok(nested
        .text(&key)?
        .map(|key| format!("DeferredHolder{{{key}}}")))
}

/// The entry `ResourceKey` of a `HostKind::Holder` handle, when known (non-null).
pub(crate) fn holder_key(handle: &HostRef) -> Option<Value> {
    holder_parts(handle).and_then(|(_, _, key)| (key != Value::Ref(None)).then_some(key))
}

/// `DeferredHolder` extends `Holder$Reference` (NeoForge 26.3.0.101), which patches
/// `Holder$Reference.equals` to compare `key()` across `Holder$Reference` subclasses,
/// and Forge's `RegistryObject.equals` compares `name`. Symmetric with
/// `host_registry_holder::identity_equals`: answer `false` when both sides have named
/// distinct keys (or the other is `Holder$Direct`/intrusive), and count same-key,
/// unknown-key, or `JarObject` comparisons.
fn holder_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    let Value::Host(other_h) = other else {
        return Ok(Some(false));
    };
    if handle.same_object(other_h) == Some(true) {
        return Ok(Some(true));
    }
    match other_h.kind() {
        HostKind::Holder => {
            if let (Some(k1), Some(k2)) = (holder_key(handle), holder_key(other_h))
                && crate::runtime::host_ids::named_keys_differ(&k1, &k2)
            {
                return Ok(Some(false));
            }
            Ok(None)
        }
        HostKind::RegistryHolder => {
            if crate::runtime::host_registry_holder::is_direct_or_intrusive(other) {
                return Ok(Some(false));
            }
            if let (Some(k1), Some(k2)) = (
                holder_key(handle),
                crate::runtime::host_registry_holder::reference_entry_key(other),
            ) && crate::runtime::host_ids::named_keys_differ(&k1, &k2)
            {
                return Ok(Some(false));
            }
            Ok(None)
        }
        HostKind::JarObject => Ok(None),
        _ => Ok(handle.same_object(other_h)),
    }
}

pub(crate) const HOLDER_METHODS: Methods = Methods {
    to_string: holder_to_string,
    // `Holder.Reference` keeps `Object.hashCode`: an identity hash.
    hash_code: |_, _| Ok(None),
    equals: holder_equals,
    instance_of: |handle, wanted, hierarchy| {
        declared_instance_of(
            handle,
            wanted,
            hierarchy,
            "net/neoforged/neoforge/registries/DeferredHolder",
            NOT_DEFERRED_HOLDER,
        )
    },
    // A holder is its jar's registration.
    crosses_jars: |_, _| false,
    compare_to: None,
};

/// A registered value: an object of the jar's own class, which the host
/// never made. Every object method is counted but identity.
pub(crate) const REGISTERED_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of: instance_of_class,
    crosses_jars: |_, _| false,
    compare_to: None,
};

/// A `FabricRegistryBuilder` (`fabric_registry.rs`): a final class that
/// keeps `Object`'s `toString`/`hashCode` (an identity hash: counted) and
/// `equals` (identity).
pub(crate) const BUILDER_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of: |handle, wanted, hierarchy| {
        let class = handle.class()?;
        if wanted == class
            || wanted == "java/lang/Object"
            || hierarchy.is_instance(class, wanted) == Some(true)
        {
            return Some(true);
        }
        // It extends `Object` and a Mixin adds no superclass: no other class
        // is a supertype. An interface a loaded Mixin may add is unknown.
        (hierarchy.is_interface(wanted) == Some(false)).then_some(false)
    },
    crosses_jars: |_, _| false,
    compare_to: None,
};

/// The text forms this family's objects had before they were handles. The
/// runtime makes no value spelled so any more, so a text value spelled so is
/// a jar `String` (#177 review B1, M1).
const RETIRED_MARKERS: &[&str] = &[
    "registry/",
    "holder/",
    "registered/",
    "fabric-registry-builder/",
    "deferred-register/",
];

/// The game classes only this family's handles (or a jar's own objects) are.
fn family_class(target: &str) -> bool {
    target == crate::runtime::fabric_registry::BUILDER
        || [
            crate::runtime::host_deferred_register::NEOFORGE,
            crate::runtime::host_deferred_register::DATA_COMPONENTS,
            crate::runtime::host_deferred_register::FORGE,
        ]
        .contains(&target)
        || [
            DEFAULTED_TYPES,
            DEFERRED_HOLDER_TYPES,
            REGISTRY_OBJECT_TYPES,
        ]
        .iter()
        .any(|types| types.contains(&target) && !target.starts_with("java/"))
        || matches!(
            target,
            "net/neoforged/neoforge/registries/DeferredItem"
                | "net/neoforged/neoforge/registries/DeferredBlock"
        )
}

/// Whether `text` is spelled like one of this family's retired markers: the
/// runtime makes no value spelled so, so such a text is a jar `String`.
pub(crate) fn spells_retired_marker(text: &str) -> bool {
    RETIRED_MARKERS
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// `checkcast` of a String spelled like a retired marker to one of this
/// family's game classes: Java's `ClassCastException`, naming `String`.
pub(crate) fn retired_marker_cast(value: &Value, target: &str) -> Option<String> {
    let Value::Ref(Some(text)) = value else {
        return None;
    };
    (family_class(target) && spells_retired_marker(text)).then(|| "java/lang/String".to_owned())
}

/// When NeoForge binds a holder to its entry (`DeferredHolder.bind`): at its
/// registry's `RegisterEvent`, which this runtime does not post
/// (`neoforge_lifecycle.rs`). Before it every holder is unbound (#177 review
/// B2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Binding {
    /// Mod construction: no `RegisterEvent` has fired.
    #[default]
    Construct,
    /// The registry step: some registries' events have fired, and which is
    /// not modelled, so every answer is counted.
    Registering,
    /// After the registry step: the host models every registration as done.
    Bound,
}

/// `DeferredHolder.value()`'s NPE for an unbound holder (26.3.0.101 @12–31:
/// `"Trying to access unbound value: " + key()`).
fn unbound_value(registry: &str, location: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(format!(
            "Trying to access unbound value: ResourceKey[{registry} / {location}]"
        )),
        frame: None,
    }
}

/// What a `DeferredRegister` row says about one id being in its registry now.
///
/// The register records its entries as holder rows while the mod is
/// constructed; NeoForge adds them to the registry only through the listener
/// its `register(IEventBus)` installs, at the `RegisterEvent`, which this
/// runtime runs as a whole step ([`Binding`]). So a row's membership is exact
/// only when the register joined a bus the host modelled (then its entries
/// are in after that step), or when it is a NeoForge register the host saw
/// never join one (then they never are). Anything else is counted (#721
/// review; the host is one jar's, so the other mods' registrations stay
/// invisible).
#[derive(Clone, Debug)]
pub(crate) enum DeferredState {
    /// The registry step ran and the register joined its mod bus: the
    /// registry holds the entry, with this value.
    Registered(Value),
    /// The entry is not in the registry: mod construction (no `RegisterEvent`
    /// has fired) or a register the host saw never join a bus.
    Unregistered,
    /// Whether the entry joins the registry is not modelled (an opaque bus,
    /// the registry step in progress, or a Forge register, whose bus call is
    /// not modelled).
    Unknown,
}

/// What a holder call asks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Value,
    Bound,
    Optional,
}

/// A row's entry key as `(registry, location)`, when that key is unbound
/// during construction: its registry holds no entry for it yet. An entry in
/// `minecraft`'s namespace may be one of vanilla's (bound already), so it is
/// left out (counted), as is a key the host could not name.
fn unbound_key(row: &HolderRow) -> Option<(String, String)> {
    let (registry, id) = row.id.as_ref()?;
    let key = crate::runtime::host_ids::resource_key(
        registry,
        &crate::runtime::host_ids::identifier_of_text(id),
        Some(id.clone()),
    );
    let (registry, location) = crate::runtime::host_ids::resource_key_parts(&key)?;
    (!location.starts_with("minecraft:")).then_some((registry, location))
}

/// What `DeferredRegister.register` recorded for one registration.
#[derive(Clone, Debug)]
pub(crate) struct HolderRow {
    /// The register's handle key (`host_deferred_register.rs`).
    pub(crate) register: String,
    /// Forge's `RegistryObject` rather than NeoForge's `DeferredHolder`.
    pub(crate) forge: bool,
    /// The registry key and validated id, when the register named them.
    pub(crate) id: Option<(Value, String)>,
}

/// The view cache's member name for a register's `getEntries()` view.
const ENTRIES: &str = "getEntries";

impl crate::runtime::StdHost {
    /// Record a `DeferredRegister.register` call: its holder and its value.
    pub(crate) fn new_holder(
        &mut self,
        register: &str,
        forge: bool,
        id: Option<(Value, Value)>,
    ) -> (Value, Value) {
        let serial = self.holder_rows.len();
        let id = id.and_then(|(registry, id)| {
            crate::runtime::host_ids::identifier_key(&id).map(|id| (registry, id.to_owned()))
        });
        let key = id.as_ref().map_or(Value::Ref(None), |(registry, id)| {
            crate::runtime::host_ids::resource_key(
                registry,
                &crate::runtime::host_ids::identifier_of_text(id),
                Some(id.clone()),
            )
        });
        self.holder_rows.push(HolderRow {
            register: register.to_owned(),
            forge,
            id,
        });
        (holder(forge, serial, &key), registered(serial))
    }

    /// The holders a register made, in registration order (`getEntries`).
    pub(crate) fn register_holders(&self, register: &str) -> Vec<Value> {
        self.holder_rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.register == register)
            .map(|(serial, row)| {
                let key = row.id.as_ref().map_or(Value::Ref(None), |(registry, id)| {
                    crate::runtime::host_ids::resource_key(
                        registry,
                        &crate::runtime::host_ids::identifier_of_text(id),
                        Some(id.clone()),
                    )
                });
                holder(row.forge, serial, &key)
            })
            .collect()
    }

    /// `DeferredRegister.getEntries()`. NeoForge 26.3.0.101 answers its
    /// `entriesView` field (`getfield entriesView; areturn`), which the
    /// constructor makes once as `Collections.unmodifiableSet(entries.keySet())`
    /// over the register's `LinkedHashMap` of holders: one object per register,
    /// an `UnmodifiableSet` whose mutators throw, in registration order, and
    /// live, so a `register` after `getEntries` shows in the view already
    /// handed out ([`Self::add_register_entry`]). Here the view reads a
    /// `LinkedHashSet` of the holders, which the jar never sees: what the view
    /// answers is the key set's (#182 P2).
    ///
    /// The view is the register's row in the host's one per-object view cache
    /// (`cached_collections`, keyed by the register's identity and
    /// `getEntries`).
    pub(crate) fn register_entries(&mut self, receiver: &Value, register: &str) -> Value {
        let cache = crate::runtime::cache_identity(receiver).map(|identity| (identity, ENTRIES.to_owned()));
        if let Some(view) = cache
            .as_ref()
            .and_then(|cache| self.cached_collections.get(cache))
            .filter(|view| self.unmodifiable_collections.contains_key(*view))
        {
            return crate::runtime::jar_object::collection(view.clone());
        }
        let source = self.empty_collection("set");
        let holders = self.register_holders(register);
        if let Some(values) =
            crate::runtime::expect_ref(&source).and_then(|marker| self.mutable_collections.get_mut(marker))
        {
            *values = holders;
        }
        let view = self
            .unmodifiable_view("set", &source)
            .expect("a new set is an object");
        if let (Some(cache), Some(marker)) = (cache, crate::runtime::expect_ref(&view)) {
            self.cached_collections.insert(cache, marker.clone());
        }
        view
    }

    /// The set a register's `getEntries()` view reads, once the view exists.
    pub(crate) fn register_entries_source(&self, receiver: &Value) -> Option<String> {
        let view = self
            .cached_collections
            .get(&(crate::runtime::cache_identity(receiver)?, ENTRIES.to_owned()))?;
        self.unmodifiable_collections.get(view)?.clone()
    }

    /// A `register` call's holder joins the set its register's view reads,
    /// once a view exists (before, [`Self::register_entries`] reads every row).
    pub(crate) fn add_register_entry(&mut self, receiver: &Value, holder: &Value) {
        let Some(marker) = self.register_entries_source(receiver) else {
            return;
        };
        if let Some(values) = self.mutable_collections.get_mut(&marker) {
            values.push(holder.clone());
        }
    }

    /// The row a holder (or, with `registered`, a registered value) names.
    fn holder_row(&self, value: &Value) -> Option<&HolderRow> {
        let serial = holder_serial(value).or_else(|| registered_serial(value))?;
        self.holder_rows.get(serial)
    }

    /// NeoForge's registry step began (`register_attachment_types`, the
    /// first `RegisterEvent` this runtime runs).
    pub(crate) fn holders_registering(&mut self) {
        if self.holder_binding == Binding::Construct {
            self.holder_binding = Binding::Registering;
        }
    }

    /// A loading stage after construction began: every `RegisterEvent` has
    /// fired.
    pub(crate) fn holders_bound(&mut self) {
        self.holder_binding = Binding::Bound;
    }

    /// A holder's `get`/`value`/`isBound`/`asOptional` (NeoForge), its
    /// `get`/`orElse`/`orElseGet`/`getOptional`/`isPresent` (Forge), and
    /// `Supplier.get` on a holder (the field type a mod usually gives it):
    /// all one arm, so one object never answers two ways. `None` for a call
    /// that is not one of these.
    pub(crate) fn holder_call(
        &mut self,
        r: &crate::runtime::MethodRef,
        receiver: &Value,
    ) -> Option<Result<Value, NativeError>> {
        const DEFERRED: &[&str] = &[
            "net/neoforged/neoforge/registries/DeferredHolder",
            "net/neoforged/neoforge/registries/DeferredItem",
            "net/neoforged/neoforge/registries/DeferredBlock",
        ];
        const HOLDER: &[&str] = &[
            "net/minecraft/core/Holder",
            "net/minecraft/core/Holder$Reference",
        ];
        const FORGE: &str = "net/minecraftforge/registries/RegistryObject";
        let owner = r.owner.as_str();
        let deferred = DEFERRED.contains(&owner);
        let ask = match (r.name.as_str(), r.descriptor.as_str()) {
            ("get", "()Ljava/lang/Object;")
                if deferred
                    || owner == FORGE
                    || (owner == "java/util/function/Supplier"
                        && holder_serial(receiver).is_some()) =>
            {
                Ask::Value
            }
            ("value", "()Ljava/lang/Object;") if deferred || HOLDER.contains(&owner) => Ask::Value,
            ("isBound", "()Z") if deferred || HOLDER.contains(&owner) => Ask::Bound,
            ("asOptional", "()Ljava/util/Optional;") if deferred => Ask::Optional,
            // Forge's (a `DeferredHolder` has neither in 26.3.0.101; kept for
            // older NeoForge callers, as before).
            ("getOptional", "()Ljava/util/Optional;") if deferred || owner == FORGE => {
                Ask::Optional
            }
            ("isPresent", "()Z") if deferred || owner == FORGE => Ask::Bound,
            ("orElse", "(Ljava/lang/Object;)Ljava/lang/Object;")
            | ("orElseGet", "(Ljava/util/function/Supplier;)Ljava/lang/Object;")
                if owner == FORGE =>
            {
                Ask::Value
            }
            _ => return None,
        };
        Some(self.holder_answer(r, receiver, ask))
    }

    fn holder_answer(
        &mut self,
        r: &crate::runtime::MethodRef,
        receiver: &Value,
        ask: Ask,
    ) -> Result<Value, NativeError> {
        // Anything but a holder the host made (a vanilla `Holder` it does
        // not model, a String a cast let through): counted.
        let Some((serial, row)) = holder_serial(receiver)
            .and_then(|serial| Some((serial, self.holder_rows.get(serial)?.clone())))
        else {
            return self.unknown_host_call(r);
        };
        let left_unbound = self
            .neoforge_attachments
            .holder_left_unbound(&serial.to_string());
        match self.holder_binding {
            // An attachment holder whose registration failed stays unbound;
            // its registry exists by now.
            Binding::Bound if left_unbound => match (ask, unbound_key(&row)) {
                (Ask::Bound, _) => Ok(Value::Int(0)),
                (Ask::Optional, _) => Ok(crate::runtime::host_optional::empty_optional()),
                (Ask::Value, Some((registry, location))) => {
                    Err(unbound_value(&registry, &location))
                }
                (Ask::Value, None) => self.unknown_host_call(r),
            },
            // The host models every registration as done.
            Binding::Bound => Ok(match ask {
                Ask::Bound => Value::Int(1),
                Ask::Value => self.holder_value(receiver).unwrap_or(Value::Ref(None)),
                Ask::Optional => crate::runtime::host_optional::optional_wrap(
                    self.holder_value(receiver).unwrap_or(Value::Ref(None)),
                ),
            }),
            Binding::Construct => match (row.forge, unbound_key(&row)) {
                // NeoForge 26.3.0.101: `isBound` is `bind(false)`, then
                // `holder != null && holder.isBound()`; `asOptional` is
                // `isBound() ? Optional.of(value()) : Optional.empty()`.
                (false, Some(_)) if ask == Ask::Bound => Ok(Value::Int(0)),
                (false, Some(_)) if ask == Ask::Optional => {
                    Ok(crate::runtime::host_optional::empty_optional())
                }
                // `value()` (`get()` is `value()`) @0 `bind(true)`: the
                // registry is there (a vanilla one), the entry not yet, so
                // @9–31 throws. A registry the host cannot vouch for may
                // throw `bind`'s `IllegalStateException` instead: counted.
                (false, Some((registry, location)))
                    if crate::runtime::vanilla_registries::is_built_in(&registry) =>
                {
                    Err(unbound_value(&registry, &location))
                }
                // A Forge `RegistryObject` (no Forge jar to read), or a key
                // the host could not name.
                _ => self.unknown_host_call(r),
            },
            // Some registries' events have fired; which, the runtime does not
            // model.
            Binding::Registering => self.unknown_host_call(r),
        }
    }

    /// What a `DeferredRegister` row says about one id being in its registry
    /// now: [`DeferredState`].
    pub(crate) fn deferred_register_state(
        &self,
        registry: &str,
        id: &str,
    ) -> Option<DeferredState> {
        let (serial, register) = self
            .holder_rows
            .iter()
            .enumerate()
            .rfind(|(_, row)| {
                row.id.as_ref().is_some_and(|(key, row_id)| {
                    row_id == id && crate::runtime::host_ids::registry_name(key).as_deref() == Some(registry)
                })
            })
            .map(|(serial, row)| (serial, row.register.as_str()))?;
        let on_bus = self.deferred_bus_registered.contains(register);
        // A register the host saw handed to an opaque callee may have joined a
        // bus outside its view (`reachable_taint.rs`), so no state of it is
        // exact — not even the construction-time `Unregistered` (#721 review).
        if self.deferred_bus_unknown.contains(register) {
            return Some(DeferredState::Unknown);
        }
        Some(match self.holder_binding {
            // Built-in registries are frozen until the `RegisterEvent`; no
            // register's entries are in yet.
            Binding::Construct => DeferredState::Unregistered,
            Binding::Registering => DeferredState::Unknown,
            // A Forge register's `register(IEventBus)` is not modelled: whether
            // its entries joined is unknown.
            Binding::Bound
                if !on_bus
                    && crate::runtime::host_deferred_register::register_class(register)
                        == crate::runtime::host_deferred_register::FORGE =>
            {
                DeferredState::Unknown
            }
            Binding::Bound if on_bus => DeferredState::Registered(
                self.holders
                    .get(&serial)
                    .cloned()
                    .unwrap_or_else(|| registered(serial)),
            ),
            // A NeoForge register the host saw never handed to a bus: its
            // listener never runs, so the entry never joins the registry.
            Binding::Bound => DeferredState::Unregistered,
        })
    }

    /// A `DeferredRegister` an opaque callee can reach: it may have been
    /// handed to `register(IEventBus)` outside the host's view, so nothing
    /// about its entries' membership is exact (#721 review).
    pub(crate) fn note_deferred_register_escape(&mut self, key: &str) {
        self.deferred_bus_unknown.insert(key.to_owned());
    }

    /// `holder.get()`/`value()` once registration is done: the value the
    /// registration registered. `None` for no holder.
    pub(crate) fn holder_value(&self, value: &Value) -> Option<Value> {
        let serial = holder_serial(value)?;
        Some(
            self.holders
                .get(&serial)
                .cloned()
                .unwrap_or_else(|| registered(serial)),
        )
    }

    /// `DeferredHolder.getId()`/`RegistryObject.getId()`/
    /// `IForgeRegistryEntry.getRegistryName()`: the entry's `Identifier`;
    /// counted when the host does not know it.
    pub(crate) fn holder_id(
        &mut self,
        r: &crate::runtime::MethodRef,
        receiver: &Value,
    ) -> Result<Value, NativeError> {
        match self.holder_row(receiver).and_then(|row| row.id.clone()) {
            Some((_, id)) => Ok(crate::runtime::host_ids::identifier_of_text(&id)),
            None => self.unknown_host_call(r),
        }
    }

    /// `Holder.unwrapKey()`/`DeferredHolder.getKey()`: the entry's
    /// `ResourceKey.create(registryKey, id)`, unnamed when the register's
    /// registry key is one the host cannot name.
    pub(crate) fn holder_key(
        &mut self,
        r: &crate::runtime::MethodRef,
        receiver: &Value,
    ) -> Result<Value, NativeError> {
        match self.holder_row(receiver).and_then(|row| row.id.clone()) {
            Some((registry, id)) => Ok(crate::runtime::host_ids::resource_key(
                &registry,
                &crate::runtime::host_ids::identifier_of_text(&id),
                Some(id),
            )),
            None => self.unknown_host_call(r),
        }
    }

    /// Whether `handle`'s real-game counterpart is strongly reachable for the session
    /// (exact `public static final` fields of loaded game/loader classes for the active loader,
    /// or registered registry contents), so HotSpot must keep a strong session root to preserve
    /// Java identity under GC.
    ///
    /// Dynamic handles whose real-game maps hold weak values or allocate fresh instances
    /// (`ResourceKey.create(...)` for non-static keys in `ResourceKey.VALUES`, `opaque_codec`,
    /// `particle_unit_codec`, unregistered `AttachmentType.builder().build()`, freshly allocated
    /// `StreamCodec` factory results, and NeoForge-only statics on Fabric) return `false`.
    ///
    /// **Static-field boundary (NB2):** Real Minecraft 26.3 declares 2,923 static `ResourceKey`
    /// fields across ~100 classes (`Biomes`, `BlockIds`, `ItemIds`, `EntityTypeIds`,
    /// `BuiltInLootTables`, `BuiltinDimensionTypes`, etc.), plus 4 NeoForge-only static
    /// `ResourceKey` fields (`NeoForgeMod.POISON_DAMAGE`, `PipelineModifier.MODIFIERS_KEY`, and
    /// two private `ROOT_REGISTRY_KEY` fields). Reading any unmodeled static field directly via
    /// `get_static` stays counted. A dynamic `ResourceKey.create(...)` for an unmodeled static
    /// key's id is unpinned (matching real MC whenever the declaring class has not been
    /// initialized yet, and differing only if real bootstrap already ran `<clinit>` on that
    /// class). The same boundary applies to unmodeled static `TagKey` fields
    /// outside `vanilla_values::tag_declaration`.
    pub fn is_strongly_reachable_handle(&self, handle: &HostRef) -> bool {
        let neoforge = self.neoforge_game_classes.unwrap_or(false);
        match handle.kind() {
            // Pin only this host's actual command constants, never a fresh
            // check or predicate that happens to carry the same level.
            HostKind::CommandPermission => self.brigadier.holds_permission(handle),
            // 26.3's `Minecraft.instance` is static and stored once, so its one object keeps
            // its identity for the session. Only a Fabric launch states a client phase.
            // An item model `ID_MAPPER` is a `static final` field's object.
            HostKind::GameSingleton => {
                (handle.key() == crate::runtime::client_surface::MINECRAFT
                    && self.client.phase != crate::runtime::client_surface::ClientPhase::Unstated)
                    || crate::runtime::client_surface::is_id_mapper_handle(handle.key())
                    // `PackSource.BUILT_IN`, stored once by the interface's `<clinit>`.
                    || handle.key() == "game/pack-source/BUILT_IN"
                    // `DispenserBlock.DISPENSER_REGISTRY` holds it.
                    || handle.key() == crate::runtime::dispenser_brush::BRUSH_BEHAVIOR
            }
            // Exact `public static final` game codec fields (`ByteBufCodecs.*`, `ItemStack.*`,
            // `UUIDUtil.*`, `BlockPos.*`, `Identifier.*`, etc.); excludes non-static `opaque_codec`
            // and `particle_unit_codec`.
            HostKind::OpaqueCodec => {
                crate::runtime::host_codec::is_static_game_codec_handle(handle, neoforge)
            }
            // Only CompoundTag.CODEC is a static field among attachment-codec nodes.
            HostKind::ModelledCodec => handle.key() == crate::runtime::host_codec::COMPOUND_TAG_KEY,
            // Loader singletons (`FMLLoader.current` `AtomicReference` on NeoForge only).
            HostKind::LoaderSingleton => {
                neoforge && handle.key() == "net/neoforged/fml/loading/FMLLoader"
            }
            // Exact `public static final ResourceKey` fields on the active loader (`Registries.*`,
            // `Enchantments.*`, `CreativeModeTabs.*`, `DamageTypes.*`, `Level.OVERWORLD/NETHER/END`,
            // and on NeoForge only `NeoForgeRegistries$Keys.*`). Because `ResourceKey.create`
            // interns through `ResourceKey.VALUES`, a dynamic `create` equal to any static field
            // shares the same handle and is also pinned.
            HostKind::ResourceKey => crate::runtime::host_ids::resource_key_parts(&Value::Host(
                handle.clone(),
            ))
            .is_some_and(|(registry, location)| {
                self.owns_static_key(&registry, &location)
                    // MappedRegistry retains the key as well as its Identifier.
                    || (!neoforge && self.fabric_rules.holds_key(&registry, &location))
                    || (registry == "minecraft:root" && self.simple_registry(&location).is_some())
                    || (self.simple_registry(&registry).is_some()
                        && self.observed_registry_entry(&registry, &location).is_some())
            }),
            // Static built-ins and registries retained in the live root.
            HostKind::Registry => handle.key().get(1..).is_some_and(|id| {
                handle.key() == ROOT_HANDLE
                    || self.is_simple_registry(&Value::Host(handle.clone()))
                    || self.jar_registries.contains(id)
                    || self.is_unrun_root_entry(id)
                    || crate::runtime::vanilla_registries::is_built_in(id)
                    || (neoforge && crate::runtime::neoforge_registries::is_built_in(id))
            }),
            // Registered `AttachmentType`s are strongly reachable from
            // `NeoForgeRegistries.ATTACHMENT_TYPES` (NeoForge only).
            HostKind::AttachmentType => {
                neoforge && self.neoforge_attachments.is_registered(handle.key())
            }
            // Static `CommonComponents.EMPTY` (`MutableComponent` singleton); dynamic components
            // created by `Component.literal`/`translatable`/`empty` are NOT pinned.
            HostKind::Component => crate::runtime::vanilla_static::is_static_component(handle),
            // Captured static final block settings live for the session.
            HostKind::SoundType => crate::runtime::bootstrap_constants::captured_sound(handle.key()),
            HostKind::MapColor => crate::runtime::bootstrap_constants::map_color(handle.key()).is_some(),
            // NeoForge `PermissionTypes.{BOOLEAN,INTEGER,STRING,COMPONENT}` static final singletons
            // (NeoForge only).
            HostKind::NeoForgePermissionType => {
                neoforge && crate::runtime::bootstrap_constants::is_static_permission_type(handle)
            }
            // Fabric API static final `Identifier` constants (`Event.DEFAULT_PHASE`,
            // `ResourceReloaderKeys$Server.FUNCTIONS`, `ServerMessageDecoratorEvent.{CONTENT,STYLING}_PHASE`,
            // `RecipeSynchronization.RECIPE_SYNC_EVENT_PHASE`) on Fabric only.
            HostKind::FabricStaticIdentifier => !neoforge,
            // The registration retains this Identifier instance, never another
            // fresh object with the same text.
            HostKind::Identifier => {
                matches!(&self.resource_keys.root, Some(Value::Host(id)) if id.origin() == handle.origin())
                    || self.resource_keys.promoted.values().flatten().any(
                        |value| matches!(value, Value::Host(id) if id.origin() == handle.origin()),
                    )
                    || (!neoforge && self.fabric_rules.holds_identifier(handle))
                    || self.registered_locations.values().any(
                        |value| matches!(value, Value::Host(id) if id.origin() == handle.origin()),
                    )
            }
            HostKind::GameRuleCategory => self.verified_rule_handle(handle),
            HostKind::GameRegistryObject => handle.key() == "game/stat-type/minecraft:custom",
            // GameRuleEventsImpl.VALUE_UPDATES retains the event for the session.
            HostKind::FabricEvent => !neoforge && crate::runtime::host_events::is_rule_event(handle),
            // A declaration roots its interned tag only after initialization.
            HostKind::TagKey => crate::runtime::host_ids::tag_key_parts(&Value::Host(handle.clone()))
                .and_then(|(root, registry, id)| {
                    crate::runtime::vanilla_values::tag_declaration(&root, &registry, &id)
                })
                .is_some_and(|decl| self.owns_static_tag(decl, handle)),
            // Static `final` DFU `Codec` constants (`Identifier.CODEC`, `BlockPos.CODEC`,
            // `ExtraCodecs.{POSITIVE_INT,NON_NEGATIVE_INT}`, `Codec.*`); derived codecs are
            // unpinned.
            HostKind::DfuCodec => crate::runtime::dfu_codec::static_constant_parts(handle).is_some(),
            // FML 12.0.12 `ModInfo` instances are strongly reachable from `ModContainer.modInfo`
            // and `ModList.mods` for JVM lifetime (NeoForge only).
            HostKind::NeoForgeModInfo => neoforge,
            // Vanilla `game_owned` (`BuiltInRegistries` / `Attributes`) and `bound` registered
            // `Holder$Reference` entries are strongly reachable from their static registries;
            // standalone/intrusive unbound holders are unpinned.
            HostKind::RegistryHolder => crate::runtime::host_registry_holder::is_strongly_reachable(handle),
            // The registry holds each vanilla type for the session.
            HostKind::VanillaPoiType => handle.is_vanilla_poi_type(),
            // `SoundEvents.<NAME>` static final `SoundEvent` singletons carry `#static`; dynamic
            // `createVariableRangeEvent`/`createFixedRangeEvent`/`new SoundEvent` carry a serial
            // and stay unpinned.
            HostKind::GameValue => {
                // The only static chat roots are Style.EMPTY and the 16
                // named colours, including fromLegacyFormat aliases.
                (handle.key().starts_with("sound-event/") && handle.key().ends_with("#static"))
                    || (handle.chat_value_class().is_some() && handle.canonical())
                    // A game static's own object (`BlockPos.ZERO`) is held by its class.
                    || handle.static_root().is_some()
            }
            // The registry holds the actual built product, never its mutable builder.
            HostKind::JarObject => {
                handle.key() == "org/apache/commons/lang3/tuple/ImmutablePair#nullPair"
                    || self.registered_component_type(handle)
                    || self.registered_entity_handle(handle)
                    // The real Fabric builder also allocates loader-local
                    // products without a native builder row. Registration
                    // roots that exact allocation even without registry sync.
                    || (matches!(
                        handle.class(),
                        Some(crate::runtime::entity_builder::BLOCK_ENTITY_TYPE | crate::runtime::entity_builder::EXTENDED_BE_TYPE)
                    ) && self.registrations.iter().rev().any(|entry| {
                        entry.registry == "minecraft:block_entity_type"
                            && matches!(&entry.value, Value::Host(registered)
                                if registered.origin() == handle.origin() && registered == handle)
                    }))
                    || (!self.simple_registries.is_empty()
                        && self.registrations.iter().any(|entry| {
                            matches!(&entry.value, Value::Host(registered)
                                if registered.origin() == handle.origin())
                                && self.simple_registry(&entry.registry).is_some()
                        }))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, MethodRef, StdHost};

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn block_entity_registry_keeps_only_the_registered_allocation() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        // A Java-origin allocation can be registered without visiting the
        // modeled builder or the intrusive-holder constructor.
        let product = HostRef::new(
            HostKind::JarObject,
            format!("{}#07", crate::runtime::entity_builder::EXTENDED_BE_TYPE),
        );
        assert!(!host.is_strongly_reachable_handle(&product));
        host.invoke(
            &method(
                "net/minecraft/core/Registry",
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            &[
                registry("minecraft:block_entity_type"),
                crate::runtime::host_ids::identifier_of_text("demo:kiln"),
                Value::Host(product.clone()),
            ],
        ).unwrap();
        assert!(host.is_strongly_reachable_handle(&product));
        assert!(!host.is_strongly_reachable_handle(&HostRef::new(product.kind(), product.key())));
        assert!(!StdHost::new().is_strongly_reachable_handle(&product));
    }

    #[test]
    fn r7_b1_exact_static_field_reachability_and_loader_scoping() {
        let mut fabric = StdHost::new();
        let mut neoforge = StdHost::new().with_neoforge_game_classes(true);

        let key = |reg: &str, loc: &str| match crate::runtime::host_ids::resource_key_named(reg, loc) {
            Value::Host(h) => h,
            other => panic!("expected host ResourceKey: {other:?}"),
        };

        // Enchantments initializes after Fabric bootstrap.
        assert!(
            !fabric
                .is_strongly_reachable_handle(&key("minecraft:enchantment", "minecraft:knockback"))
        );
        fabric
            .get_static(&method(
                "net/minecraft/world/item/enchantment/Enchantments",
                "KNOCKBACK",
                "Lnet/minecraft/resources/ResourceKey;",
            ))
            .unwrap();
        // 1. Initialized static ResourceKey fields: pinned on BOTH Fabric and NeoForge.
        for (reg, loc) in [
            ("minecraft:root", "minecraft:item"),
            ("minecraft:root", "minecraft:worldgen/biome"),
            ("minecraft:root", "minecraft:data_component_predicate_type"),
            ("minecraft:root", "minecraft:worldgen/structure_processor"),
            ("minecraft:root", "minecraft:zombie_nautilus_variant"),
            ("minecraft:enchantment", "minecraft:knockback"),
            ("minecraft:creative_mode_tab", "minecraft:building_blocks"),
            ("minecraft:damage_type", "minecraft:in_fire"),
            ("minecraft:dimension", "minecraft:overworld"),
            ("minecraft:dimension", "minecraft:the_nether"),
            ("minecraft:dimension", "minecraft:the_end"),
        ] {
            let h = key(reg, loc);
            assert!(
                fabric.is_strongly_reachable_handle(&h),
                "Fabric must pin static ResourceKey[{reg} / {loc}]"
            );
            assert!(
                neoforge.is_strongly_reachable_handle(&h),
                "NeoForge must pin static ResourceKey[{reg} / {loc}]"
            );
        }

        // 2. Non-static / bogus REGISTRY_STATICS keys: NEVER pinned on either loader.
        for (reg, loc) in [
            ("minecraft:root", "minecraft:root"),
            ("minecraft:root", "minecraft:biome"),
            ("minecraft:root", "minecraft:attachment_type"),
            ("minecraft:root", "minecraft:armor_material"),
            ("minecraft:enchantment", "demo:custom_enchant"),
            ("minecraft:dimension", "demo:custom_dim"),
        ] {
            let h = key(reg, loc);
            assert!(
                !fabric.is_strongly_reachable_handle(&h),
                "Fabric must NOT pin non-static ResourceKey[{reg} / {loc}]"
            );
            assert!(
                !neoforge.is_strongly_reachable_handle(&h),
                "NeoForge must NOT pin non-static ResourceKey[{reg} / {loc}]"
            );
        }

        // 3. NeoForge-only statics: pinned on NeoForge, NOT pinned on Fabric.
        let nf_att_key = key("minecraft:root", "neoforge:attachment_types");
        assert!(neoforge.is_strongly_reachable_handle(&nf_att_key));
        assert!(!fabric.is_strongly_reachable_handle(&nf_att_key));

        let fml = HostRef::new(
            HostKind::LoaderSingleton,
            "net/neoforged/fml/loading/FMLLoader",
        );
        assert!(neoforge.is_strongly_reachable_handle(&fml));
        assert!(!fabric.is_strongly_reachable_handle(&fml));

        // 4. OpaqueCodec: static game codec fields are pinned; opaque_codec(declared) and
        //    particle_unit_codec are NOT pinned.
        let static_codec = match crate::runtime::host_codec::static_codec(
            "net/minecraft/network/codec/StreamCodec",
            "net/minecraft/network/codec/ByteBufCodecs",
            "VAR_INT",
        ) {
            Value::Host(h) => h,
            _ => panic!(),
        };
        assert!(fabric.is_strongly_reachable_handle(&static_codec));
        assert!(neoforge.is_strongly_reachable_handle(&static_codec));

        // 4b. R12 NB2: Inventory.DEFAULT_NAME static component is pinned on both loaders, while
        //     fresh Component.translatable("container.inventory") is NOT pinned.
        let inv_default = match crate::runtime::host_component::inventory_default_name() {
            Value::Host(h) => h,
            other => panic!("expected Component handle: {other:?}"),
        };
        assert!(fabric.is_strongly_reachable_handle(&inv_default));
        assert!(neoforge.is_strongly_reachable_handle(&inv_default));
        let fresh_translatable = match crate::runtime::component_value("translatable", "container.inventory")
        {
            Value::Host(h) => h,
            other => panic!("expected Component handle: {other:?}"),
        };
        assert!(!fabric.is_strongly_reachable_handle(&fresh_translatable));
        assert!(!neoforge.is_strongly_reachable_handle(&fresh_translatable));

        let dynamic_opaque = match crate::runtime::host_codec::opaque_codec("com/mojang/serialization/Codec")
        {
            Value::Host(h) => h,
            _ => panic!(),
        };
        assert!(!fabric.is_strongly_reachable_handle(&dynamic_opaque));
        assert!(!neoforge.is_strongly_reachable_handle(&dynamic_opaque));

        let particle_codec = HostRef::of_values(
            HostKind::OpaqueCodec,
            &[
                Value::Ref(Some("com/mojang/serialization/MapCodec".into())),
                Value::Ref(Some("particle/demo#0".into())),
                Value::Ref(Some("codec".into())),
            ],
        );
        assert!(!fabric.is_strongly_reachable_handle(&particle_codec));
        assert!(!neoforge.is_strongly_reachable_handle(&particle_codec));

        // 5. Real static ResourceKey fields Decaf does not model (e.g.
        //    BuiltinStructures.VILLAGE_PLAINS; w1220-p1b captured Biomes.PLAINS) must
        //    already be counted when read.
        let before = fabric.unknown_host_call_count();
        let _ = fabric.get_static(&method(
            "net/minecraft/world/level/levelgen/structure/BuiltinStructures",
            "VILLAGE_PLAINS",
            "Lnet/minecraft/resources/ResourceKey;",
        ));
        assert_eq!(fabric.unknown_host_call_count(), before + 1);

        // 6. R8 B1: Registries.BIOME answers exact MC 26.3 `minecraft:worldgen/biome` and is
        //    pinned; non-26.3 legacy REGISTRY_STATICS names are counted.
        let biome = fabric
            .get_static(&method(
                "net/minecraft/core/registries/Registries",
                "BIOME",
                "Lnet/minecraft/resources/ResourceKey;",
            ))
            .unwrap();
        assert_eq!(
            crate::runtime::host_ids::resource_key_parts(&biome),
            Some(("minecraft:root".into(), "minecraft:worldgen/biome".into()))
        );
        let Value::Host(biome_h) = biome else {
            panic!("expected host ResourceKey for Registries.BIOME");
        };
        assert!(fabric.is_strongly_reachable_handle(&biome_h));
        assert!(neoforge.is_strongly_reachable_handle(&biome_h));
        for (owner, name, desc) in [
            (
                "net/minecraft/core/registries/Registries",
                "REGISTRY",
                "Lnet/minecraft/resources/ResourceKey;",
            ),
            (
                "net/minecraft/core/registries/Registries",
                "ATTACHMENT_TYPE",
                "Lnet/minecraft/resources/ResourceKey;",
            ),
            (
                "net/minecraft/core/registries/Registries",
                "ARMOR_MATERIAL",
                "Lnet/minecraft/resources/ResourceKey;",
            ),
        ] {
            let before = fabric.unknown_host_call_count();
            let _ = fabric.get_static(&method(owner, name, desc));
            assert_eq!(
                fabric.unknown_host_call_count(),
                before + 1,
                "{owner}.{name} must be counted (not in 26.3)"
            );
        }

        // Both pinned 26.3 surfaces declare this static final Registry.
        let field = method(
            "net/minecraft/core/registries/BuiltInRegistries",
            "REGISTRY",
            "Lnet/minecraft/core/Registry;",
        );
        for host in [&mut fabric, &mut neoforge] {
            let before = host.unknown_host_call_count();
            let root = host.get_static(&field).unwrap();
            assert_eq!(root, super::root_registry());
            assert_eq!(host.get_static(&field).unwrap(), root);
            assert_eq!(host.unknown_host_call_count(), before);
            let Value::Host(handle) = root else { panic!() };
            assert!(host.is_strongly_reachable_handle(&handle));
        }

        // 7. R8 NB1: ValueObject static final singletons (CommonComponents.EMPTY,
        //    PermissionTypes.*, FabricStaticIdentifier, EntityTypeTags.*) are pinned iff
        //    they are real static final fields on the active loader; dynamic siblings are not.
        let Value::Host(empty_comp) = fabric
            .get_static(&method(
                "net/minecraft/network/chat/CommonComponents",
                "EMPTY",
                "Lnet/minecraft/network/chat/Component;",
            ))
            .unwrap()
        else {
            panic!("expected CommonComponents.EMPTY handle");
        };
        assert!(fabric.is_strongly_reachable_handle(&empty_comp));
        assert!(neoforge.is_strongly_reachable_handle(&empty_comp));
        let Value::Host(dyn_comp) = crate::runtime::host_component::literal("") else {
            panic!();
        };
        assert!(!fabric.is_strongly_reachable_handle(&dyn_comp));
        assert!(!neoforge.is_strongly_reachable_handle(&dyn_comp));

        for perm_name in ["BOOLEAN", "INTEGER", "STRING", "COMPONENT"] {
            let Value::Host(perm_h) = fabric
                .get_static(&method(
                    "net/neoforged/neoforge/server/permission/nodes/PermissionTypes",
                    perm_name,
                    "Lnet/neoforged/neoforge/server/permission/nodes/PermissionType;",
                ))
                .unwrap()
            else {
                panic!("expected PermissionTypes.{perm_name} handle");
            };
            assert!(neoforge.is_strongly_reachable_handle(&perm_h));
            assert!(!fabric.is_strongly_reachable_handle(&perm_h));
        }

        let Value::Host(static_id) = crate::runtime::host_ids::static_identifier("fabric:default") else {
            panic!();
        };
        assert!(fabric.is_strongly_reachable_handle(&static_id));
        assert!(!neoforge.is_strongly_reachable_handle(&static_id));
        let Value::Host(dyn_id) = crate::runtime::host_ids::identifier("fabric", "default") else {
            panic!();
        };
        assert!(!fabric.is_strongly_reachable_handle(&dyn_id));
        assert!(!neoforge.is_strongly_reachable_handle(&dyn_id));

        let Value::Host(arrows_tag) = fabric
            .get_static(&method(
                "net/minecraft/tags/EntityTypeTags",
                "ARROWS",
                "Lnet/minecraft/tags/TagKey;",
            ))
            .unwrap()
        else {
            panic!("expected EntityTypeTags.ARROWS handle");
        };
        assert!(fabric.is_strongly_reachable_handle(&arrows_tag));
        assert!(neoforge.is_strongly_reachable_handle(&arrows_tag));
        let Value::Host(custom_tag) = crate::runtime::host_ids::tag_key(
            &crate::runtime::host_ids::registry_key_of("minecraft:entity_type"),
            &crate::runtime::host_ids::identifier("demo", "custom"),
            Some("demo:custom".into()),
        ) else {
            panic!();
        };
        assert!(!fabric.is_strongly_reachable_handle(&custom_tag));
        assert!(!neoforge.is_strongly_reachable_handle(&custom_tag));

        // 8. R10: DfuCodec static constants, NeoForgeModInfo (NeoForge-only), bound/game-owned
        //    RegistryHolder vs standalone, static vs dynamic SoundEvent, and ImmutablePair#nullPair.
        let Value::Host(block_pos_codec) = fabric
            .get_static(&method(
                "net/minecraft/core/BlockPos",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ))
            .unwrap()
        else {
            panic!("expected BlockPos.CODEC handle");
        };
        assert!(fabric.is_strongly_reachable_handle(&block_pos_codec));
        assert!(neoforge.is_strongly_reachable_handle(&block_pos_codec));

        let derived_dfu = HostRef::new(HostKind::DfuCodec, "codec/list/0");
        assert!(!fabric.is_strongly_reachable_handle(&derived_dfu));
        assert!(!neoforge.is_strongly_reachable_handle(&derived_dfu));

        let mod_info = HostRef::new(HostKind::NeoForgeModInfo, "modinfo/demo");
        assert!(neoforge.is_strongly_reachable_handle(&mod_info));
        assert!(!fabric.is_strongly_reachable_handle(&mod_info));

        let Value::Host(static_sound) = fabric
            .get_static(&method(
                "net/minecraft/sounds/SoundEvents",
                "STONE_BREAK",
                "Lnet/minecraft/sounds/SoundEvent;",
            ))
            .unwrap()
        else {
            panic!("expected SoundEvents.STONE_BREAK handle");
        };
        assert!(fabric.is_strongly_reachable_handle(&static_sound));
        assert!(neoforge.is_strongly_reachable_handle(&static_sound));

        let Value::Host(dyn_sound) = fabric
            .invoke(
                &method(
                    "net/minecraft/sounds/SoundEvent",
                    "createVariableRangeEvent",
                    "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/sounds/SoundEvent;",
                ),
                &[crate::runtime::host_ids::identifier("demo", "ping")],
            )
            .unwrap()
        else {
            panic!("expected dynamic SoundEvent handle");
        };
        assert!(!fabric.is_strongly_reachable_handle(&dyn_sound));
        assert!(!neoforge.is_strongly_reachable_handle(&dyn_sound));

        let Value::Host(standalone_holder) = fabric
            .invoke(
                &method(
                    "net/minecraft/core/Holder$Reference",
                    "createStandAlone",
                    "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[
                    Value::Ref(None),
                    crate::runtime::host_ids::resource_key_named("minecraft:item", "demo:foo"),
                ],
            )
            .unwrap()
        else {
            panic!("expected standalone Holder$Reference handle");
        };
        assert!(!fabric.is_strongly_reachable_handle(&standalone_holder));
        assert!(!neoforge.is_strongly_reachable_handle(&standalone_holder));

        let Value::Host(bound_holder) = fabric
            .invoke(
                &method(
                    "net/minecraft/core/Registry",
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[
                    built_registry(MAPPED, "minecraft:sound_event"),
                    crate::runtime::host_ids::identifier("demo", "ping"),
                    Value::Host(dyn_sound),
                ],
            )
            .unwrap()
        else {
            panic!("expected bound Holder$Reference handle");
        };
        assert!(fabric.is_strongly_reachable_handle(&bound_holder));
        assert!(neoforge.is_strongly_reachable_handle(&bound_holder));

        let null_pair = HostRef::new(
            HostKind::JarObject,
            "org/apache/commons/lang3/tuple/ImmutablePair#nullPair",
        );
        assert!(fabric.is_strongly_reachable_handle(&null_pair));
        assert!(neoforge.is_strongly_reachable_handle(&null_pair));
        let fresh_pair = HostRef::new(
            HostKind::JarObject,
            "org/apache/commons/lang3/tuple/ImmutablePair#0",
        );
        assert!(!fabric.is_strongly_reachable_handle(&fresh_pair));
        assert!(!neoforge.is_strongly_reachable_handle(&fresh_pair));
    }

    /// `DeferredRegister.create(Registries.ITEM, "demo").register(name, ..)`.
    fn demo_holder(host: &mut StdHost, name: &str) -> Result<Value, NativeError> {
        let register = host.invoke(
            &method(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "create",
                "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredRegister;",
            ),
            &[
                crate::runtime::host_ids::registry_key_of("minecraft:item"),
                Value::Ref(Some("demo".into())),
            ],
        )?;
        host.invoke_instance(
            &method(
                "net/neoforged/neoforge/registries/DeferredRegister",
                "register",
                "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;",
            ),
            &register,
            &[
                Value::Ref(Some(name.into())),
                crate::runtime::callback_marker::test_token("supplier"),
            ],
        )
    }

    fn is_bound() -> MethodRef {
        method("net/minecraft/core/Holder", "isBound", "()Z")
    }

    /// M1: `Holder.isBound()` on anything that is no holder the host made (a
    /// registered value, a registry, a vanilla holder's text) is counted,
    /// never a silent `false`.
    #[test]
    fn is_bound_on_what_is_no_holder_is_counted() {
        let mut host = StdHost::new();
        demo_holder(&mut host, "x").unwrap();
        let registered = host.registrations()[0].value.clone();
        for receiver in [
            registered,
            registry("minecraft:item"),
            Value::Ref(Some(
                "holder/deferred-register/registry/minecraft:item/demo/x".into(),
            )),
        ] {
            let before = host.unknown_host_call_count();
            host.invoke_instance(&is_bound(), &receiver, &[]).unwrap();
            assert_eq!(host.unknown_host_call_count(), before + 1, "{receiver:?}");
        }
    }

    /// B2: unbound (exact) during construction, counted while the registry
    /// step runs, bound (the host's model of a finished registration) after.
    #[test]
    fn a_holder_binds_after_the_registry_step() {
        let mut host = StdHost::new();
        let holder = demo_holder(&mut host, "x").unwrap();
        let get = method(
            "net/neoforged/neoforge/registries/DeferredHolder",
            "get",
            "()Ljava/lang/Object;",
        );
        assert_eq!(
            host.invoke_instance(&is_bound(), &holder, &[]).unwrap(),
            Value::Int(0)
        );
        assert!(matches!(
            host.invoke_instance(&get, &holder, &[]),
            Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/NullPointerException"
        ));
        assert_eq!(host.unknown_host_call_count(), 0);
        host.holders_registering();
        host.invoke_instance(&is_bound(), &holder, &[]).unwrap();
        host.invoke_instance(&get, &holder, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), 2);
        host.holders_bound();
        assert_eq!(
            host.invoke_instance(&is_bound(), &holder, &[]).unwrap(),
            Value::Int(1)
        );
        let registered = host.registrations()[0].value.clone();
        assert_eq!(
            host.invoke_instance(&get, &holder, &[]).unwrap(),
            registered
        );
        // `Supplier.get` on the holder is the same arm.
        assert_eq!(
            host.invoke_instance(
                &method("java/util/function/Supplier", "get", "()Ljava/lang/Object;"),
                &holder,
                &[]
            )
            .unwrap(),
            registered
        );
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    /// Entry names spelled with every separator a key layer uses either fail
    /// as Java's `Identifier` does or name their own entry: `getId` reads
    /// back the literal name and no two holders share an id or a key
    /// ("keys never parse jar text", #156).
    #[test]
    fn entry_names_with_separators_round_trip_and_never_alias() {
        let alphabet = [
            "a", "|", ",", ":", "/", "\\", "#", "?", ".", "i1", "hhold:", "-", "_",
        ];
        let mut host = StdHost::new();
        let mut ids = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        let get_id = method(
            "net/neoforged/neoforge/registries/DeferredHolder",
            "getId",
            "()Lnet/minecraft/resources/Identifier;",
        );
        for a in alphabet {
            for b in alphabet {
                let name = format!("x{a}{b}");
                let valid = name
                    .chars()
                    .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '/' | '.' | '_' | '-'));
                let Ok(holder) = demo_holder(&mut host, &name) else {
                    assert!(!valid, "{name:?} was refused");
                    continue;
                };
                assert!(valid, "{name:?} was accepted");
                let id = host.invoke_instance(&get_id, &holder, &[]).unwrap();
                assert_eq!(
                    crate::runtime::host_ids::identifier_key(&id),
                    Some(format!("demo:{name}").as_str())
                );
                assert!(ids.insert(format!("demo:{name}")), "{name:?}");
                let Value::Host(handle) = &holder else {
                    panic!("{holder:?}")
                };
                assert!(keys.insert(handle.key().to_owned()), "{name:?}");
            }
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// A builder's key holds the registry it answers, whatever that
    /// registry's id is spelled with, and two registries never give one
    /// builder key.
    #[test]
    fn builder_keys_round_trip_their_registry() {
        let alphabet = [
            "a", "|", ",", ":", "/", "\\", "#", "?", "r", "i1", "hreg:", "\\,", "",
        ];
        let mut seen = std::collections::BTreeMap::new();
        for a in alphabet {
            for b in alphabet {
                let registry = built_registry(MAPPED, &format!("{a}{b}"));
                let builder = crate::runtime::fabric_registry::builder(registry.clone());
                let Value::Host(handle) = &builder else {
                    panic!("{builder:?}")
                };
                assert_eq!(handle.values(), Some(vec![registry.clone()]));
                if let Some(other) = seen.insert(handle.key().to_owned(), registry.clone()) {
                    assert_eq!(other, registry);
                }
            }
        }
    }

    /// Exact runtime classes proven against 26.3 (`26.3.jar`) and NeoForge
    /// 26.3.0.101 (`neoforge-26.3.0.101-universal.jar`): defaulted vanilla
    /// built-ins are `DefaultedMappedRegistry`, non-defaulted built-ins and
    /// NeoForge's 10 `NeoForgeRegistries` are `MappedRegistry`, and an
    /// unknown/custom registry leaves `class()` as `None`.
    #[test]
    fn registry_exact_classes_match_26_3_oracle() {
        let item = built_registry(DEFAULTED_MAPPED, "minecraft:item");
        let sound = built_registry(MAPPED, "minecraft:sound_event");
        let attachment = built_registry(MAPPED, "neoforge:attachment_types");
        let unknown = built_registry(ONLY_REGISTRY, "demo:custom");
        for (val, expected) in [
            (&item, Some(DEFAULTED_MAPPED_REGISTRY)),
            (&sound, Some(MAPPED_REGISTRY)),
            (&attachment, Some(MAPPED_REGISTRY)),
            (&unknown, None),
        ] {
            let Value::Host(handle) = val else {
                panic!("expected Host handle: {val:?}");
            };
            assert_eq!(handle.class(), expected, "{val:?}");
        }
    }
}
