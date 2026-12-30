//! `Holder.Reference` and `Holder.Direct` handles produced by a jar's own
//! registry calls.
//!
//! A registration carries the registry key, entry id, registered value and
//! binding state. A reference returned for an observed registration is bound
//! when the registry lifecycle has supplied its value; a direct holder keeps
//! only the value and therefore has no invented registry id. A jar can obtain
//! these handles only from modeled host calls; spelling an old marker in a
//! `String` never aliases one. Vanilla holders whose registry contents or tags
//! belong to the game stay outside this model.

use crate::runtime::block_entity_types;
use crate::runtime::dfu_either;
use crate::runtime::host_ids;
use crate::runtime::host_ref::{ClassHierarchy, HostKind, HostRef, Methods, Nested, exact_class_rules_out};
use crate::runtime::{Holding, Host, MethodRef, NativeError, StdHost, Value};
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "net/minecraft/core/Holder$Reference";
const HOLDER: &str = "net/minecraft/core/Holder";
const KIND: &str = "net/minecraft/core/Holder$Kind";
const HOLDER_TYPES: &[&str] = &[OWNER, HOLDER, "java/lang/Object"];

/// Per-allocation serial for unbound `Holder.Reference.createStandAlone` and
/// `createIntrusive` calls: each call allocates a fresh `new Holder$Reference(...)`
/// in MC 26.3 and NeoForge 26.3.0.101, so two calls with identical arguments must
/// never alias to the same `HostRef` or JVM object.
static NEXT_UNBOUND_HOLDER: AtomicU64 = AtomicU64::new(0);

/// A holder reference is a concrete game object. Its object hash is the
/// identity hash and therefore remains counted; bound/game-owned holders carry
/// a canonical 6-element key per registration, while unbound `createStandAlone`
/// and `createIntrusive` allocations append a unique per-allocation serial.
fn holder_with_owner_serial(
    registry_key: Value,
    id: Value,
    value: Value,
    bound: bool,
    game_owned: bool,
    owner: Value,
    serial: Option<u64>,
) -> Value {
    match serial {
        Some(n) => Value::Host(HostRef::of_values(
            HostKind::RegistryHolder,
            &[
                registry_key,
                id,
                value,
                Value::Int(i32::from(bound)),
                Value::Int(i32::from(game_owned)),
                owner,
                Value::Long(n as i64),
            ],
        )),
        None => Value::Host(HostRef::of_values(
            HostKind::RegistryHolder,
            &[
                registry_key,
                id,
                value,
                Value::Int(i32::from(bound)),
                Value::Int(i32::from(game_owned)),
                owner,
            ],
        )),
    }
}

fn holder(registry_key: Value, id: Value, value: Value, bound: bool, game_owned: bool) -> Value {
    holder_with_owner_serial(
        registry_key,
        id,
        value,
        bound,
        game_owned,
        Value::Ref(None),
        None,
    )
}

struct Parts {
    registry_key: Value,
    id: String,
    value: Value,
    bound: bool,
    game_owned: bool,
    owner: Value,
}

fn parts(value: &Value) -> Option<Parts> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::RegistryHolder {
        return None;
    }
    let values = handle.values()?;
    let [registry_key, id, value, bound, game_owned, owner] = match values.len() {
        6 => <[Value; 6]>::try_from(values).ok()?,
        7 if matches!(values[6], Value::Long(_)) => {
            <[Value; 6]>::try_from(values[..6].to_vec()).ok()?
        }
        _ => return None,
    };
    let id = host_ids::identifier_key(&id)?.to_owned();
    host_ids::resource_key_parts(&registry_key)?;
    let bound = match bound {
        Value::Int(0) => false,
        Value::Int(1) => true,
        _ => return None,
    };
    let game_owned = match game_owned {
        Value::Int(0) => false,
        Value::Int(1) => true,
        _ => return None,
    };
    Some(Parts {
        registry_key,
        id,
        value,
        bound,
        game_owned,
        owner,
    })
}

fn entry_key(parts: &Parts) -> Value {
    host_ids::resource_key(
        &parts.registry_key,
        &host_ids::identifier_of_text(&parts.id),
        Some(parts.id.clone()),
    )
}

fn registry_key_for_registry(registry: &Value) -> Option<Value> {
    let id = crate::runtime::host_registry::registry_id(registry)?;
    Some(host_ids::registry_key_of(id))
}

fn key_parts(key: &Value) -> Option<(Value, Value, String)> {
    let registry_key = host_ids::key_registry(key)?;
    let id = host_ids::key_location(key)?;
    let id_text = host_ids::identifier_key(&id)?.to_owned();
    Some((registry_key, id, id_text))
}

fn same_registry(registry: &Value, registry_key: &Value) -> bool {
    let Some(registry_id) = crate::runtime::host_registry::registry_id(registry) else {
        return false;
    };
    host_ids::registry_name(registry_key).as_deref() == Some(registry_id)
}

fn make_for_identifier(registry: &Value, id: &Value, value: &Value, bound: bool) -> Option<Value> {
    let registry_key = registry_key_for_registry(registry)?;
    let id_text = host_ids::identifier_key(id)?.to_owned();
    Some(holder(
        registry_key,
        host_ids::identifier_of_text(&id_text),
        value.clone(),
        bound,
        false,
    ))
}

pub(crate) fn make_for_key(
    registry: &Value,
    key: &Value,
    value: &Value,
    bound: bool,
) -> Option<Value> {
    let (registry_key, _id, id_text) = key_parts(key)?;
    if !same_registry(registry, &registry_key) {
        return None;
    }
    Some(holder(
        registry_key_for_registry(registry)?,
        host_ids::identifier_of_text(&id_text),
        value.clone(),
        bound,
        false,
    ))
}

/// The canonical bound `Holder$Reference` for an `Item` id, unified with
/// [`registry_entry`] / [`entry_holder`] so mod-registered items share the exact
/// same `HostRef` (`bound=true, game_owned=false`) across `registerForHolder`,
/// `MappedRegistry.register`, `BuiltInRegistries.ITEM.get`, `wrapAsHolder`,
/// `Item.builtInRegistryHolder`, `ItemStack.getItemHolder`, `ItemStackTemplate.item`,
/// and `Item.CODEC` decoding, while unoverridden vanilla items keep `game_owned=true`.
pub(crate) fn item_holder_for_id(host: &StdHost, id: &str) -> Value {
    match registry_entry(host, "minecraft:item", id) {
        Entry::Present(value) => entry_holder("minecraft:item", id, value, false),
        Entry::PresentVanilla(value) => entry_holder("minecraft:item", id, value, true),
        Entry::Absent | Entry::Unknown => vanilla(
            "minecraft:item",
            id,
            crate::runtime::recipe_models::item_value_for_id(host, id),
        ),
    }
}

/// Whether `value` is a bound `Holder$Reference` (either a vanilla `game_owned`
/// entry or a bound mod registration). Unbound standalone and intrusive holders
/// return `false`.
pub(crate) fn is_bound_reference(value: &Value) -> bool {
    parts(value).is_some_and(|p| p.bound || p.game_owned)
}

/// The entry `ResourceKey` of a keyed `Holder$Reference`, or `None` for direct/intrusive holders.
pub(crate) fn reference_entry_key(value: &Value) -> Option<Value> {
    parts(value).map(|p| entry_key(&p))
}

/// Whether `value` is a `Holder$Direct` or an intrusive `Holder$Reference` (`keyOrNull() == null`),
/// neither of which can equal a distinct keyed `DeferredHolder`.
pub(crate) fn is_direct_or_intrusive(value: &Value) -> bool {
    direct_parts(value).is_some() || intrusive_value(value).is_some()
}

/// The item id of a **bound** `minecraft:item` `Holder$Reference`, or `None` for
/// unbound holders, `Holder$Direct`, or other registries.
pub(crate) fn bound_item_holder_id(value: &Value) -> Option<String> {
    let p = parts(value)?;
    if !(p.bound || p.game_owned) {
        return None;
    }
    (host_ids::registry_name(&p.registry_key).as_deref() == Some("minecraft:item")).then_some(p.id)
}

/// A holder for an entry the 26.3 game registered before the mod runs.
///
/// The registry id and entry id are exact facts from the game's static
/// initialisers. `value` remains a game object handle; this module does not
/// invent any of that object's methods.
pub(crate) fn vanilla(registry: &str, id: &str, value: Value) -> Value {
    holder(
        host_ids::registry_key_of(registry),
        host_ids::identifier_of_text(id),
        value,
        true,
        true,
    )
}

/// Unwrap a `Holder<T>` (`Holder$Reference` or `Holder$Direct`) for host calls
/// such as `ServerLevel.playSeededSound` that evaluate `holder.value()`.
/// Returns `(value, Some(registry_id))` for a bound reference holder,
/// `(value, None)` for a direct holder, `Err(IllegalStateException)` for an
/// unbound reference holder, or `None` when `value` is not a modelled holder.
pub(crate) fn unwrap_sound_holder(
    host: &mut StdHost,
    value: &Value,
) -> Option<Result<(Value, Option<String>), NativeError>> {
    if let Some((inner, _components)) = direct_parts(value) {
        return Some(Ok((inner, None)));
    }
    if let Some((inner, _owner)) = intrusive_value(value) {
        return Some(Ok((inner, None)));
    }
    let parts = parts(value)?;
    if parts.game_owned || parts.bound {
        Some(Ok((parts.value, Some(parts.id))))
    } else {
        match unbound_value(host, &parts) {
            Ok(Some(error)) => Some(Err(error)),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// The registered id of a vanilla holder, for game surfaces that accept a
/// holder as an argument while retaining the holder's typed identity.
pub(crate) fn registered_id(value: &Value) -> Option<String> {
    parts(value).map(|parts| parts.id)
}

fn reference_from_key(key: &Value, value: Value, bound: bool, owner: Value) -> Option<Value> {
    let (registry_key, id, _id_text) = key_parts(key)?;
    let serial = (!bound).then(|| NEXT_UNBOUND_HOLDER.fetch_add(1, Ordering::Relaxed));
    Some(holder_with_owner_serial(
        registry_key,
        id,
        value,
        bound,
        false,
        owner,
        serial,
    ))
}

fn owner_supported(owner: &Value) -> bool {
    match owner {
        Value::Ref(None) => true,
        Value::Host(handle) if handle.kind() == HostKind::Registry => {
            handle.key().chars().next().is_some_and(|implementation| {
                implementation == crate::runtime::host_registry::MAPPED
                    || implementation == crate::runtime::host_registry::SIMPLE_MAPPED
                    || implementation == crate::runtime::host_registry::DEFAULTED_MAPPED
            })
        }
        _ => false,
    }
}

const BLOCK_ENTITY: &str = "minecraft:block_entity_type";

/// One intrusive reference per verified vanilla or Fabric product. The registry retains
/// the pair before registration in its identity map, then in byValue. Keep
/// the same reference, including when it escaped to a Java collection.
#[derive(Debug, Clone)]
pub(crate) struct BlockEntityHolder {
    bound_key: Option<Value>,
    product: Value,
    reference: Value,
    counts: usize,
    uninterrupted: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl BlockEntityHolder {
    pub(super) fn roots(&self) -> impl Iterator<Item = &Value> {
        [&self.product, &self.reference]
            .into_iter()
            .chain(self.bound_key.as_ref())
    }
}

impl StdHost {
    /// Called by the verified BlockEntityType constructor route, after the
    /// constructor charge. No other jar object can claim the reference.
    pub fn begin_block_entity(
        &mut self,
        product: &Value,
        uninterrupted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<Value> {
        if !self.real_fabric_selection
            || self.is_neoforge_game_classes()
            || !matches!(product, Value::Host(h) if h.kind() == HostKind::JarObject &&
            matches!(h.class(), Some(
                crate::runtime::entity_builder::BLOCK_ENTITY_TYPE | crate::runtime::entity_builder::EXTENDED_BE_TYPE
            )))
            || self.block_entity_holder(BLOCK_ENTITY, product).is_some()
        {
            return None;
        }
        let reference = intrusive_holder(
            crate::runtime::host_registry::registry(BLOCK_ENTITY),
            product.clone(),
        );
        self.block_entity_holders.push(BlockEntityHolder {
            bound_key: None,
            product: product.clone(),
            reference: reference.clone(),
            counts: self.unknown_host_call_count(),
            uninterrupted,
        });
        Some(reference)
    }

    pub(crate) fn block_entity_holder(&self, registry: &str, product: &Value) -> Option<Value> {
        if registry != BLOCK_ENTITY {
            return None;
        }
        self.block_entity_holders
            .iter()
            .find(|row| row.product == *product)
            .map(|row| row.reference.clone())
    }

    /// Only the live key pinned by the JVM registration can bind this
    /// intrusive reference. An equal identifier supplied by another call
    /// need not be the object kept by the registry.
    pub fn retain_block_entity_key(&mut self, winner: &Value) {
        let Value::Host(handle) = winner else { return };
        let Some([_, location]) = handle.resource_key_fields() else {
            return;
        };
        let Some((registry, id)) = host_ids::resource_key_parts(winner) else {
            return;
        };
        if registry != BLOCK_ENTITY
            || self.registered_locations.get(&(registry, id.clone())) != Some(location)
        {
            return;
        }
        let Some(entry) = self.registrations.last() else {
            return;
        };
        if entry.registry != BLOCK_ENTITY || entry.id != id {
            return;
        }
        if let Some(holder) = self
            .block_entity_holders
            .iter_mut()
            .find(|row| row.product == entry.value)
        {
            holder.bound_key.get_or_insert_with(|| winner.clone());
        }
    }

    pub(crate) fn block_entity_conflict(&self, registry: &str, id: &str, product: &Value) -> bool {
        if registry != BLOCK_ENTITY {
            return false;
        }
        // MappedRegistry.register checks byLocation and byValue before touching
        // intrusive holders. Vanilla entries predate every observed mod write.
        // Early Fabric launches can have rows but no holders.
        block_entity_types::is_vanilla_id(id)
            || matches!(product, Value::Host(h) if block_entity_types::vanilla_id(h).is_some())
            || self.observed_product_conflict(registry, id, product)
    }

    pub(crate) fn entity_type_conflict(&self, id: &str, product: &Value) -> bool {
        crate::runtime::vanilla_entity_types::registration_conflict(id, product)
            || self.observed_product_conflict(crate::runtime::vanilla_entity_types::REGISTRY, id, product)
    }

    // Both entity registries reject an occupied id or an already registered
    // allocation, even when registration did not publish a holder. Separate
    // builds from the same builder and key can yield distinct products.
    fn observed_product_conflict(&self, registry: &str, id: &str, product: &Value) -> bool {
        self.registrations.iter().any(|entry| {
            entry.registry == registry
                && (entry.id == id
                    || matches!((&entry.value, product), (Value::Host(registered), Value::Host(value))
                        if registered.origin() == value.origin() && registered == value))
        })
    }
}

fn intrusive_holder(owner: Value, value: Value) -> Value {
    let serial = NEXT_UNBOUND_HOLDER.fetch_add(1, Ordering::Relaxed);
    holder_with_owner_serial(
        Value::Ref(None),
        Value::Ref(None),
        value,
        false,
        false,
        owner,
        Some(serial),
    )
}

fn intrusive_value(value: &Value) -> Option<(Value, Value)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::RegistryHolder {
        return None;
    }
    let values = handle.values()?;
    let arr = match values.len() {
        6 => <[Value; 6]>::try_from(values).ok()?,
        7 if matches!(values[6], Value::Long(_)) => {
            <[Value; 6]>::try_from(values[..6].to_vec()).ok()?
        }
        _ => return None,
    };
    let [
        Value::Ref(None),
        Value::Ref(None),
        value,
        Value::Int(0),
        Value::Int(0),
        owner,
    ] = arr
    else {
        return None;
    };
    Some((value, owner))
}

fn exact_text(host: &mut StdHost, value: &Value) -> Result<Option<String>, NativeError> {
    if crate::runtime::jar_object::is_object(value) {
        return Ok(None);
    }
    if let Some(text) = host.modelled_to_string_checked(value)? {
        return Ok(Some(text));
    }
    Ok(match value {
        Value::Ref(Some(text)) if crate::runtime::value_class::is_plain_string(text) => Some(text.clone()),
        Value::Ref(None) => Some("null".into()),
        Value::Host(_) => None,
        _ => Some(crate::runtime::value_text(value)),
    })
}

fn intrusive_unbound_value(
    host: &mut StdHost,
    value: &Value,
    owner: &Value,
) -> Result<Option<NativeError>, NativeError> {
    let Some(text) = exact_text(host, value)? else {
        return Ok(None);
    };
    let Some(owner) = exact_text(host, owner)? else {
        return Ok(None);
    };
    Ok(Some(NativeError::UncaughtException {
        class: "java/lang/IllegalStateException".into(),
        message: Some(format!(
            "Trying to access unbound value '{text}' from registry {owner}"
        )),
        frame: None,
    }))
}

/// `Registry.registerForHolder`'s two 26.3 overloads. An unmodelled registry,
/// id or value shape stays counted instead of inventing a holder.
pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner == OWNER && r.name == "createStandAlone" {
        if r.descriptor
            != "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;"
        {
            return Some(host.unknown_host_call(r));
        }
        let (Some(owner), Some(key)) = (args.first(), args.get(1)) else {
            return Some(host.unknown_host_call(r));
        };
        if !owner_supported(owner) {
            return Some(host.unknown_host_call(r));
        }
        return Some(
            reference_from_key(key, Value::Ref(None), false, owner.clone())
                .map_or_else(|| host.unknown_host_call(r), Ok),
        );
    }
    if r.owner == OWNER && r.name == "createIntrusive" {
        if r.descriptor
            != "(Lnet/minecraft/core/HolderOwner;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;"
        {
            return Some(host.unknown_host_call(r));
        }
        let (Some(owner), Some(value)) = (args.first(), args.get(1)) else {
            return Some(host.unknown_host_call(r));
        };
        if !owner_supported(owner) {
            return Some(host.unknown_host_call(r));
        }
        return Some(Ok(intrusive_holder(owner.clone(), value.clone())));
    }
    if r.owner == HOLDER && r.name == "direct" {
        let valid = matches!(
            r.descriptor.as_str(),
            "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;"
                | "(Ljava/lang/Object;Lnet/minecraft/core/component/DataComponentMap;)Lnet/minecraft/core/Holder;"
        );
        if !valid {
            return Some(host.unknown_host_call(r));
        }
        let value = args.first().cloned().unwrap_or(Value::Void);
        let components = args.get(1).cloned().unwrap_or(Value::Ref(None));
        return Some(Ok(direct_holder(value, components)));
    }
    if r.owner != "net/minecraft/core/Registry" || r.name != "registerForHolder" {
        return None;
    }
    let [registry, id_or_key, value] = args else {
        return Some(host.unknown_host_call(r));
    };
    if crate::runtime::host_registry::is_root_registry(registry)
        || crate::runtime::host_registry::registry_id(registry).is_some_and(|id| {
            host.simple_registry(id).is_some()
                && !host.accept_simple_registration(r, registry, args)
        })
    {
        return Some(host.unknown_host_call(r));
    }
    if crate::runtime::host_registry::registry_id(registry) == Some(BLOCK_ENTITY) {
        let id = host_ids::identifier_key(id_or_key)
            .map(str::to_owned)
            .or_else(|| host_ids::resource_key_parts(id_or_key).map(|(_, id)| id));
        if id.is_some_and(|id| host.block_entity_conflict(BLOCK_ENTITY, &id, value)) {
            return Some(host.unknown_host_call(r));
        }
    }
    if crate::runtime::host_registry::registry_id(registry) == Some("minecraft:game_rule") {
        let id = host_ids::identifier_key(id_or_key)
            .map(str::to_owned)
            .or_else(|| host_ids::resource_key_parts(id_or_key).map(|(_, id)| id));
        if id
            .as_deref()
            .is_some_and(|id| host.rule_registration_conflict("minecraft:game_rule", id, value))
        {
            return Some(host.unknown_host_call(r));
        }
    }
    if crate::runtime::host_registry::registry_id(registry) == Some(crate::runtime::vanilla_entity_types::REGISTRY)
        && let Some(id) = id_argument(crate::runtime::vanilla_entity_types::REGISTRY, id_or_key)
        && host.entity_type_conflict(&id, value)
    {
        return Some(host.unknown_host_call(r));
    }
    // `registerForHolder` is `MappedRegistry.register`, which starts with
    // `Objects.requireNonNull(value)`: a null value throws and registers nothing, so the call
    // is counted and nothing is recorded or bound (r22 review M1, as `register` does, r21 FU1).
    if matches!(value, Value::Ref(None)) {
        return Some(host.unknown_host_call(r));
    }
    // This model returns a bound reference for accepted registrations. In 26.3
    // an intrusive registration supplies the missing key. A fresh nonintrusive
    // vanilla registry binds the value at freeze, while the pinned Fabric
    // registry-sync hook and patched NeoForge bind it during registration.
    // A mod id alone proves no hook, and the registry id cannot distinguish
    // a fresh instance from an already frozen built-in (which rejects writes).
    let answer = match r.descriptor.as_str() {
        "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;" =>
        {
            let holder = make_for_identifier(registry, id_or_key, value, true);
            if holder.is_some()
                && let (Some(registry), Some(id)) = (
                    crate::runtime::host_registry::registry_id(registry),
                    host_ids::identifier_key(id_or_key),
                )
            {
                host.record_observed_registry(registry, id.to_owned(), value.clone());
            }
            holder
        }
        "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;" =>
        {
            let holder = make_for_key(registry, id_or_key, value, true);
            if holder.is_some()
                && let (Some(registry), Some((_, id))) = (
                    crate::runtime::host_registry::registry_id(registry),
                    host_ids::resource_key_parts(id_or_key),
                )
            {
                host.record_observed_registry(registry, id, value.clone());
            }
            holder
        }
        _ => None,
    };
    let answer = answer.map(|holder| {
        host.retain_native_registration(id_or_key);
        host.block_entity_holder(
            crate::runtime::host_registry::registry_id(registry).unwrap_or_default(),
            value,
        )
        .unwrap_or(holder)
    });
    Some(answer.map_or_else(|| host.unknown_host_call(r), Ok))
}

fn id_argument<'v>(registry: &str, value: &'v Value) -> Option<std::borrow::Cow<'v, str>> {
    if let Some(id) = host_ids::identifier_key(value) {
        return Some(std::borrow::Cow::Borrowed(id));
    }
    let (key_registry, id) = host_ids::resource_key_parts(value)?;
    (key_registry == registry).then_some(std::borrow::Cow::Owned(id))
}

/// Whether `id` is a vanilla block or item. `vanilla_value` answers `Some` for
/// exactly these, so a caller that needs only that answer asks here and builds
/// no handle (`containsKey` on the hot path).
pub(crate) fn vanilla_block_or_item(registry: &str, id: &str) -> bool {
    if !id.starts_with("minecraft:") {
        return false;
    }
    match registry {
        "minecraft:block" => crate::runtime::vanilla_blocks::is_vanilla_id(id),
        "minecraft:item" => crate::runtime::vanilla_items::is_vanilla_item_id(id),
        _ => false,
    }
}

fn vanilla_value(registry: &str, id: &str) -> Option<Value> {
    if vanilla_block_or_item(registry, id) {
        return Some(crate::runtime::game_object::server_value(format!(
            "game/{registry_family}/{id}",
            registry_family = match registry {
                "minecraft:block" => "block",
                "minecraft:item" => "item",
                _ => unreachable!("known vanilla registry family"),
            }
        )));
    }
    if registry == "minecraft:entity_type" {
        return crate::runtime::vanilla_entity_types::handle(id);
    }
    None
}

/// [`registry_entry`]'s membership, without building the entry's value: `Some(true)` for
/// `Present`/`PresentVanilla`, `Some(false)` for `Absent`, `None` (counted) for `Unknown`. It
/// must stay in step with `registry_entry`: same sources, same order.
fn registry_membership(host: &StdHost, registry: &str, id: &str) -> Option<bool> {
    if host.observed_registry_entry(registry, id).is_some()
        || vanilla_block_or_item(registry, id)
        || registry == "minecraft:entity_type"
            && crate::runtime::vanilla_entity_types::ENTITY_TYPES.contains(&id)
    {
        return Some(true);
    }
    match host.deferred_register_state(registry, id)? {
        crate::runtime::host_registry::DeferredState::Registered(_) => Some(true),
        crate::runtime::host_registry::DeferredState::Unregistered => Some(false),
        crate::runtime::host_registry::DeferredState::Unknown => None,
    }
}

/// One registry lookup's membership answer.
enum Entry {
    /// The host holds the entry, with this value.
    Present(Value),
    /// The host holds the entry as one of the game's own, so `get` answers the
    /// game's bound holder for it.
    PresentVanilla(Value),
    /// The entry is not in the registry, for a `DeferredRegister` row the host
    /// knows did not join the registry (it never joined a bus, or the registry
    /// step has not run).
    Absent,
    /// The host cannot say: an id it did not observe, is not vanilla and has
    /// no `DeferredRegister` row is counted, never answered `false` (#696,
    /// #721 review: the host is one jar's, so another mod's registration is
    /// invisible).
    Unknown,
}

/// What `registry` holds for `id` (#721): the run's observed registrations
/// first (a mod-registered id answers exactly), then the captured vanilla
/// table, then a `DeferredRegister` row (whose entry joins the registry only
/// after the registry step, and only if the register joined a bus), and
/// otherwise `Unknown` — counted.
fn registry_entry(host: &StdHost, registry: &str, id: &str) -> Entry {
    if let Some(entry) = host.observed_registry_entry(registry, id) {
        return Entry::Present(entry.value.clone());
    }
    if let Some(value) = vanilla_value(registry, id) {
        // An edited lookup may answer another entry, so the captured table names no object.
        // Membership is not identity, so `registry_membership` keeps its answer.
        if registry == crate::runtime::vanilla_entity_types::REGISTRY && !host.vanilla_entities_ready() {
            return Entry::Unknown;
        }
        return Entry::PresentVanilla(value);
    }
    if let Some(state) = host.deferred_register_state(registry, id) {
        return match state {
            crate::runtime::host_registry::DeferredState::Registered(value) => Entry::Present(value),
            crate::runtime::host_registry::DeferredState::Unregistered => Entry::Absent,
            crate::runtime::host_registry::DeferredState::Unknown => Entry::Unknown,
        };
    }
    Entry::Unknown
}

/// The holder `get` answers for an entry the host holds. A vanilla entry is
/// the game's own bound holder; every other one is the registration this run
/// saw.
fn entry_holder(registry: &str, id: &str, value: Value, vanilla_entry: bool) -> Value {
    if vanilla_entry {
        vanilla(registry, id, value)
    } else {
        holder(
            host_ids::registry_key_of(registry),
            host_ids::identifier_of_text(id),
            value,
            true,
            false,
        )
    }
}

/// What a registry's `get` finds for an id.
enum Reference {
    /// The bound holder of an entry the host holds.
    Held(Value),
    /// [`Entry::Absent`].
    Missing,
    /// [`Entry::Unknown`]: counted, never answered empty.
    Unknown,
}

fn entry_reference(host: &StdHost, registry: &str, id: &str) -> Reference {
    if registry == crate::runtime::sound_event::REGISTRY
        && !host.is_neoforge_game_classes()
        && crate::runtime::sound_event::is_vanilla_sound(id)
        && host.observed_registry_entry(registry, id).is_none()
    {
        return Reference::Held(crate::runtime::sound_event::reference(id));
    }
    match registry_entry(host, registry, id) {
        Entry::Present(value) => Reference::Held(
            host.block_entity_holder(registry, &value)
                .unwrap_or_else(|| entry_holder(registry, id, value, false)),
        ),
        Entry::PresentVanilla(value) => Reference::Held(entry_holder(registry, id, value, true)),
        Entry::Absent => Reference::Missing,
        Entry::Unknown => Reference::Unknown,
    }
}

fn vanilla_value_id<'a>(registry: &str, value: &'a Value) -> Option<&'a str> {
    let marker = crate::runtime::game_object::handle_key(value)?;
    let prefix = match registry {
        "minecraft:block" => "game/block/",
        "minecraft:item" => "game/item/",
        "minecraft:entity_type" if matches!(value, Value::Host(h) if h.is_vanilla_entity_type()) => {
            "game/entity_type/"
        }
        _ => return None,
    };
    let id = marker.strip_prefix(prefix)?;
    vanilla_value(registry, id).as_ref()?;
    Some(id)
}

const BLOCK: &str = "minecraft:block";
const ITEM: &str = "minecraft:item";
const BLOCK_HOLDER_DESC: &str = "Lnet/minecraft/core/Holder$Reference;";

/// Game methods checked by [`StdHost::item_holder_kept`] (verified against 26.3 bytecode).
#[cfg(test)]
pub(crate) const ITEM_HOLDER_GATE_METHODS: &[(&str, &str, &str)] = &[
    (
        crate::runtime::ITEM_CLASS,
        "<init>",
        "(Lnet/minecraft/world/item/Item$Properties;)V",
    ),
    (
        crate::runtime::ITEM_CLASS,
        "builtInRegistryHolder",
        "()Lnet/minecraft/core/Holder$Reference;",
    ),
    (
        "net/minecraft/core/MappedRegistry",
        "createIntrusiveHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
    ),
    (
        "net/minecraft/core/DefaultedMappedRegistry",
        "createIntrusiveHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
    ),
];

/// Game fields checked by [`StdHost::item_holder_kept`] (verified against 26.3 bytecode).
#[cfg(test)]
pub(crate) const ITEM_HOLDER_GATE_FIELDS: &[(&str, &str, &str)] = &[
    (
        crate::runtime::ITEM_CLASS,
        "builtInRegistryHolder",
        BLOCK_HOLDER_DESC,
    ),
    (
        "net/minecraft/world/item/Items",
        "AIR",
        "Lnet/minecraft/world/item/Item;",
    ),
];

impl StdHost {
    /// `Block.builtInRegistryHolder()` of one of the game's own blocks.
    ///
    /// MC 26.3 (javap): `Block.<init>` stores `BuiltInRegistries.BLOCK.createIntrusiveHolder(this)`
    /// in the final field `builtInRegistryHolder` (5..15), and the getter returns that field.
    /// `MappedRegistry.register` takes that same reference out of `unregisteredIntrusiveHolders`,
    /// binds its key and puts it in `byKey`, `byLocation`, `byValue` and `byId` (97..232). So once
    /// `Blocks.<clinit>` has run, the getter's answer is the very reference `Registry.get` and
    /// `wrapAsHolder` give for the block, bound for as long as the block lives.
    ///
    /// `None`, which the caller counts, for everything not proven so: a mod's block (unregistered,
    /// its reference has no key yet), an id this run saw registered again (supermartijn642's
    /// override rebinds the old reference to the new block), a NeoForge surface, and a launch whose
    /// Mixins may change which reference the field holds ([`Self::block_holder_kept`]).
    fn vanilla_block_holder(&self, r: &MethodRef, receiver: &Value) -> Option<Value> {
        if r.owner != crate::runtime::BLOCK_CLASS
            || r.name != "builtInRegistryHolder"
            || r.descriptor != "()Lnet/minecraft/core/Holder$Reference;"
            || self.is_neoforge_game_classes()
        {
            return None;
        }
        let id = vanilla_value_id(BLOCK, receiver)?;
        if self.observed_registry_entry(BLOCK, id).is_some() || !self.block_holder_kept() {
            return None;
        }
        Some(vanilla(BLOCK, id, receiver.clone()))
    }

    /// Whether every block's `builtInRegistryHolder()` answers the reference the vanilla
    /// constructor got from the registry, as far as the launch's Mixins go: none has code in or in
    /// place of the getter, a constructor of `Block` or `createIntrusiveHolder`, and none can store
    /// the field, by opening it or from an initializer of its own. A Mixin that only shadows the
    /// field, or handles another method, changes nothing here.
    ///
    /// `false` while the selection is pending, incomplete or changed since it was read. Handlers on
    /// `MappedRegistry.register` are not asked about, as `Registry.get` does not ask either.
    fn block_holder_kept(&self) -> bool {
        self.intrusive_holder_kept(
            crate::runtime::BLOCK_CLASS,
            "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V",
            &|_| false,
        )
    }

    /// [`Self::block_holder_kept`] for `Item`. 26.3's `Item.<init>` stores
    /// `BuiltInRegistries.ITEM.createIntrusiveHolder(this)` in the final field of the same name,
    /// and `builtInRegistryHolder()` returns it (non-final, so Mixins on `AirItem` or any other
    /// vanilla `Item` subclass can override it).
    pub(crate) fn item_holder_kept(&self) -> bool {
        const AIR_ITEM: &str = "net/minecraft/world/item/AirItem";
        const ITEM_PKG: &str = "net/minecraft/world/item/";
        const HOLDER_METHOD: &str = "()Lnet/minecraft/core/Holder$Reference;";
        let none = |_: &str| false;
        let subclasses_untouched = match self.game_mixins() {
            crate::runtime::GameMixins::Absent => true,
            crate::runtime::GameMixins::Pending => false,
            crate::runtime::GameMixins::Selected(selection) => {
                selection.whole()
                    && selection
                        .by_target
                        .keys()
                        .filter(|target| target.starts_with(ITEM_PKG))
                        .all(|target| {
                            self.game_method_untouched(
                                target,
                                "builtInRegistryHolder",
                                HOLDER_METHOD,
                                &none,
                            )
                        })
            }
        };
        self.intrusive_holder_kept(
            crate::runtime::ITEM_CLASS,
            "(Lnet/minecraft/world/item/Item$Properties;)V",
            &none,
        ) && self.game_method_untouched(AIR_ITEM, "builtInRegistryHolder", HOLDER_METHOD, &none)
            && self.game_static_final_kept(
                "net/minecraft/world/item/Items",
                "AIR",
                "Lnet/minecraft/world/item/Item;",
            )
            && subclasses_untouched
    }

    /// Whether `id` is one of the game's own items and this run saw nothing registered as it.
    pub(crate) fn vanilla_item_unreplaced(&self, id: &str) -> bool {
        vanilla_block_or_item(ITEM, id) && self.observed_registry_entry(ITEM, id).is_none()
    }

    /// Whether [`item_holder_for_id`] of `id`, the id `item` was resolved to, is the reference
    /// `item.builtInRegistryHolder()` answers on Fabric: `item` is one of the game's own items, or
    /// a vanilla `net/minecraft/world/item/*` instance this run registered last under `id` (mod
    /// `Item` subclasses may override non-final `builtInRegistryHolder()`), and no Mixin changes
    /// the field or overrides `builtInRegistryHolder()`.
    pub(crate) fn item_holder_known(&self, item: &Value, id: &str) -> bool {
        let registered_vanilla_class = || {
            let key = crate::runtime::jar_object::object_key(item);
            let vanilla_item_class = crate::runtime::jar_object::object_class(item)
                .is_some_and(|class| class.starts_with("net/minecraft/world/item/"));
            key.is_some()
                && vanilla_item_class
                && self
                    .observed_registry_entry(ITEM, id)
                    .is_some_and(|entry| crate::runtime::jar_object::object_key(&entry.value) == key)
        };
        (self.vanilla_item_unreplaced(id) || registered_vanilla_class()) && self.item_holder_kept()
    }

    /// `constructor` is `owner`'s only constructor. `read` names the Mixins whose code there was
    /// read and leaves the field alone.
    fn intrusive_holder_kept(
        &self,
        owner: &str,
        constructor: &str,
        read: &dyn Fn(&str) -> bool,
    ) -> bool {
        const CREATE: &str = "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;";
        let none = |_: &str| false;
        self.game_method_untouched(owner, "<init>", constructor, read)
            && [
                (
                    owner,
                    "builtInRegistryHolder",
                    "()Lnet/minecraft/core/Holder$Reference;",
                ),
                (
                    "net/minecraft/core/MappedRegistry",
                    "createIntrusiveHolder",
                    CREATE,
                ),
                // The registry's own class: a method merged here overrides `MappedRegistry`'s.
                (
                    "net/minecraft/core/DefaultedMappedRegistry",
                    "createIntrusiveHolder",
                    CREATE,
                ),
            ]
            .iter()
            .all(|(owner, name, descriptor)| {
                self.game_method_untouched(owner, name, descriptor, &none)
            })
            && self.game_field_untouched(owner, "builtInRegistryHolder", BLOCK_HOLDER_DESC)
            && self.game_initializers_leave(owner, "builtInRegistryHolder", BLOCK_HOLDER_DESC)
    }

    /// 26.3 BlockItemIds.<clinit> uses create(String) for all 752 shared
    /// names in the captured block and item tables except wheat. That factory
    /// passes one Identifier to both keys. WHEAT_CROP pairs wheat with
    /// wheat_seeds, and ItemIds.WHEAT constructs a separate key.
    fn vanilla_location(&mut self, registry: &str, id: &str) -> Value {
        let owner = if registry == "minecraft:item"
            && id != "minecraft:wheat"
            && crate::runtime::vanilla_blocks::is_vanilla_id(id)
        {
            "minecraft:block"
        } else {
            registry
        };
        self.registered_locations
            .entry((owner.to_owned(), id.to_owned()))
            .or_insert_with(|| host_ids::identifier_of_text(id))
            .clone()
    }

    pub(crate) fn registered_key_location(&mut self, key: &Value) -> Option<Value> {
        let (registry, id) = host_ids::resource_key_parts(key)?;
        // A block entity field proves the reverse lookup only. Looking it up
        // must not change how an independently supplied ResourceKey is read.
        if registry == BLOCK_ENTITY {
            return None;
        }
        if vanilla_block_or_item(&registry, &id) {
            return self
                .pending_key_owner(&registry, &id)
                .is_none()
                .then(|| self.vanilla_location(&registry, &id));
        }
        self.registered_locations.get(&(registry, id)).cloned()
    }

    /// Registry.register(Registry, String, Object) parses its own Identifier,
    /// then interns the entry key. Only a completed write of this exact built
    /// entity supplies the location. Its build key may have a different name.
    pub fn string_entity_registration_key(
        &mut self,
        r: &MethodRef,
        args: &[Value],
        answer: &Value,
    ) -> Option<Value> {
        let [registry, Value::Ref(Some(text)), Value::Host(product)] = args else {
            return None;
        };
        let row = self.registrations.last()?;
        if r.owner != "net/minecraft/core/Registry"
            || r.name != "register"
            || r.descriptor
                != "(Lnet/minecraft/core/Registry;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;"
            || row.registry != crate::runtime::vanilla_entity_types::REGISTRY
            || crate::runtime::host_registry::registry_id(registry) != Some(row.registry.as_str())
            || !self.is_built_entity_type_exact(product)
            || !matches!(answer, Value::Host(h) if h.origin() == product.origin())
            || !matches!(&row.value, Value::Host(h) if h.origin() == product.origin())
            || !self.game_class_exact(host_ids::IDENTIFIER)
            || !self.game_class_exact(host_ids::RESOURCE_KEY)
        {
            return None;
        }
        let (namespace, path) = text.split_once(':').unwrap_or(("minecraft", text));
        let parsed = crate::runtime::java_identifier::checked(host_ids::IDENTIFIER, namespace, path).ok()?;
        if host_ids::identifier_key(&parsed)? != row.id {
            return None;
        }
        // The internal parse is fresh. A live key still wins both fields,
        // in the native interner here or at JVM materialization.
        let location = Value::Host(HostRef::vanilla_key_location(&row.id));
        let key = host_ids::resource_key_named(&row.registry, &row.id);
        Some(self.bind_resource_key(key, None, &location))
    }

    /// After a successful native registration the registry owns both
    /// fields even after the caller drops the key. On HotSpot the live
    /// handle, not the Rust factory candidate, identifies the winner.
    pub(crate) fn retain_native_registration(&mut self, argument: &Value) {
        if self.resource_keys.mode != crate::runtime::host_ref::KeyInterning::Native {
            return;
        }
        let Some(row) = self.registrations.last() else {
            return;
        };
        if !self.keeps_its_entries(&row.registry) {
            return;
        }
        let key = if let Some(id) = host_ids::identifier_key(argument) {
            let key = host_ids::resource_key_named(&row.registry, id);
            self.bind_resource_key(key, None, argument)
        } else {
            argument.clone()
        };
        if let Value::Host(handle) = &key
            && let Some(fields) = handle.resource_key_fields()
            && self.retain_registered_location(&key, &fields[1])
        {
            self.resource_keys
                .promoted
                .entry(handle.key().to_owned())
                .or_insert_with(|| fields.clone());
        }
    }

    /// Require the actual key fields and a matching completed registration.
    pub fn retain_registered_location(&mut self, key: &Value, location: &Value) -> bool {
        let Some((registry, id)) = host_ids::resource_key_parts(key) else {
            return false;
        };
        if !self.keeps_its_entries(&registry)
            || host_ids::identifier_key(location) != Some(&id)
            || !self
                .registrations
                .last()
                .is_some_and(|entry| entry.registry == registry && entry.id == id)
        {
            return false;
        }
        self.registered_locations
            .entry((registry, id))
            .or_insert_with(|| location.clone());
        true
    }

    /// 26.3 Items identities proved by the captured Java 25 field table.
    /// A conflicting observed registration cannot establish a stable lifecycle.
    pub fn vanilla_item_codec_key(&mut self, registry: &Value, item: &Value) -> Option<Value> {
        if registry != &crate::runtime::host_registry::registry("minecraft:item") {
            return None;
        }
        let id = vanilla_value_id("minecraft:item", item)?;
        if !self.derived_kept(crate::runtime::derived_answers::Derived::ItemEntries)
            || self.observed_registry_entry("minecraft:item", id).is_some()
        {
            return None;
        }
        self.owned_key_location(&host_ids::resource_key_named("minecraft:item", id))
    }

    /// The 26.3 item `registry` holds under `id`, the way back from
    /// [`Self::vanilla_item_codec_key`]. `None` for an id that is not vanilla: whether a mod
    /// registered it by now, and with what, is not answered here.
    pub fn vanilla_item_codec_value(&self, registry: &Value, id: &Value) -> Option<Value> {
        if registry != &crate::runtime::host_registry::registry("minecraft:item") {
            return None;
        }
        self.vanilla_item_named(host_ids::identifier_key(id)?)
    }

    fn vanilla_item_named(&self, id: &str) -> Option<Value> {
        if !self.derived_kept(crate::runtime::derived_answers::Derived::ItemEntries)
            || self.observed_registry_entry("minecraft:item", id).is_some()
        {
            return None;
        }
        vanilla_value("minecraft:item", id)
    }

    /// The names of the items in `ingredient`, in its order, as `Ingredient.CODEC` writes them.
    /// `None` unless it is a list of vanilla items other than air and no selected game Mixin
    /// changes what the codec does with it ([`Self::game_ingredient_codec_kept`]).
    pub fn vanilla_ingredient_codec_keys(&mut self, ingredient: &Value) -> Option<Vec<Value>> {
        let Value::Host(handle) = ingredient else {
            return None;
        };
        if handle.kind() != HostKind::Ingredient
            || !self.derived_kept(crate::runtime::derived_answers::Derived::Ingredients)
            || !self.game_ingredient_codec_kept()
        {
            return None;
        }
        let crate::runtime::recipe_models::IngredientSpec::Items(ids) =
            self.recipes.ingredients.get(handle.key())?
        else {
            return None;
        };
        let ids = ids.clone();
        if !self.plain_item_names(ids.iter().map(String::as_str)) {
            return None;
        }
        ids.iter()
            .map(|id| self.owned_key_location(&host_ids::resource_key_named("minecraft:item", id)))
            .collect()
    }

    /// The ingredient `Ingredient.CODEC` reads from the names `ids`, on the terms of
    /// [`Self::vanilla_ingredient_codec_keys`].
    pub fn vanilla_ingredient_codec_value(&mut self, ids: &[Value]) -> Option<Value> {
        let ids: Vec<String> = ids
            .iter()
            .map(|id| host_ids::identifier_key(id).map(str::to_owned))
            .collect::<Option<_>>()?;
        (self.derived_kept(crate::runtime::derived_answers::Derived::Ingredients)
            && self.game_ingredient_codec_kept()
            && self.plain_item_names(ids.iter().map(String::as_str)))
        .then(|| {
            self.recipes
                .alloc_ingredient(crate::runtime::recipe_models::IngredientSpec::Items(ids))
        })
    }

    /// Whether `ids` is a list `Ingredient`'s codec takes both ways: not empty, every name a
    /// vanilla item's, none of them air.
    fn plain_item_names<'a>(&self, ids: impl Iterator<Item = &'a str>) -> bool {
        let mut any = false;
        for id in ids {
            any = true;
            if id == "minecraft:air" || self.vanilla_item_named(id).is_none() {
                return false;
            }
        }
        any
    }
}

fn registry_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    // The id-indexed registration table can hold a jar registry named
    // minecraft:root. Only registry_lookup may resolve actual root entries.
    if crate::runtime::host_registry::is_root_registry(receiver) {
        return None;
    }
    let registry = crate::runtime::host_registry::registry_id(receiver)?;
    if host.simple_registry(registry).is_some() && !host.is_simple_registry(receiver) {
        return Some(host.unknown_host_call(r));
    }
    if let Some(answer) = crate::runtime::facade_server::built_in_query(host, registry, r, args) {
        return Some(answer);
    }
    if let Some(found) = crate::runtime::vanilla_poi_types::lookup(host, r, receiver, args) {
        return Some(Ok(found));
    }
    if registry == crate::runtime::vanilla_entity_types::REGISTRY
        && matches!(args, [Value::Host(h)] if h.is_entity_constant()
            || h.is_vanilla_entity_type()
                && (!host.vanilla_entities_ready() || !host.entity_keys_exact()))
    {
        return Some(host.unknown_host_call(r));
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("get", "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;")
        | ("get", "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;") => {
            let Some(id) = args.first().and_then(|value| id_argument(registry, value)) else {
                return Some(host.unknown_host_call(r));
            };
            Some(match entry_reference(host, registry, &id) {
                Reference::Held(holder) => Ok(crate::runtime::host_optional::optional_wrap(holder)),
                Reference::Missing => Ok(crate::runtime::host_optional::empty_optional()),
                Reference::Unknown => host.unknown_host_call(r),
            })
        }
        // `HolderGetter.getOrThrow`, which no 26.3 registry overrides: `get(key).orElseThrow(() ->
        // new IllegalStateException("Missing element " + key))`.
        (
            "getOrThrow",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;",
        ) => {
            let Some(key) = args.first() else {
                return Some(host.unknown_host_call(r));
            };
            let Some(id) = id_argument(registry, key) else {
                return Some(host.unknown_host_call(r));
            };
            if !host.game_method_exact("net/minecraft/core/HolderGetter", &r.name, &r.descriptor) {
                return Some(host.unknown_host_call(r));
            }
            Some(match entry_reference(host, registry, &id) {
                Reference::Held(holder) => Ok(holder),
                Reference::Missing => match exact_text(host, key) {
                    Ok(Some(text)) => Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalStateException".into(),
                        message: Some(format!("Missing element {text}")),
                        frame: None,
                    }),
                    Ok(None) => host.unknown_host_call(r),
                    Err(error) => Err(error),
                },
                Reference::Unknown => host.unknown_host_call(r),
            })
        }
        ("getOptional", "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;")
        | ("getOptional", "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;") => {
            let Some(id) = args.first().and_then(|value| id_argument(registry, value)) else {
                return Some(host.unknown_host_call(r));
            };
            Some(match registry_entry(host, registry, &id) {
                Entry::Present(value) | Entry::PresentVanilla(value) => {
                    Ok(crate::runtime::host_optional::optional_wrap(value))
                }
                Entry::Absent => Ok(crate::runtime::host_optional::empty_optional()),
                Entry::Unknown => host.unknown_host_call(r),
            })
        }
        ("wrapAsHolder", "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;") => {
            let Some(value) = args.first() else {
                return Some(host.unknown_host_call(r));
            };
            if registry == crate::runtime::sound_event::REGISTRY
                && !host.is_neoforge_game_classes()
                && let Some(id) = crate::runtime::sound_event::direct_id(value)
                && host.observed_registry_entry(registry, id).is_none()
            {
                return Some(Ok(crate::runtime::sound_event::reference(id)));
            }
            if let Some(id) = vanilla_value_id(registry, value) {
                return Some(Ok(vanilla(registry, id, value.clone())));
            }
            if let Holding::Entry(entry) = host.registration_holding(registry, value) {
                if let Some(holder) = host.block_entity_holder(registry, value) {
                    return Some(Ok(holder));
                }
                return Some(Ok(entry_holder(
                    registry,
                    &entry.id,
                    entry.value.clone(),
                    false,
                )));
            }
            // Real registries already hold vanilla, NeoForge, and other mods' entries
            // whose values Decaf does not tabulate; returning Holder$Direct would guess.
            // So would an entry equal to `value` that may be another object (r21 F1).
            Some(host.unknown_host_call(r))
        }
        ("getValue", "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;")
        | ("getValue", "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;")
        | ("getValueOrThrow", "(Lnet/minecraft/resources/ResourceKey;)Ljava/lang/Object;") => {
            let Some(id) = args.first().and_then(|value| id_argument(registry, value)) else {
                return Some(host.unknown_host_call(r));
            };
            if let Some(entry) = host.observed_registry_entry(registry, &id) {
                return Some(Ok(entry.value.clone()));
            }
            if registry == "minecraft:block"
                && let Some(block) = host.copper_chest(&id)
            {
                return Some(Ok(block));
            }
            if matches!(registry, "minecraft:block" | "minecraft:item") {
                if let Some(value) = vanilla_value(registry, &id) {
                    return Some(Ok(value));
                }
                return Some(host.unknown_host_call(r));
            }
            if registry == "minecraft:entity_type"
                && host.vanilla_entities_ready()
                && let Some(value) = crate::runtime::vanilla_entity_types::handle(&id)
            {
                return Some(Ok(value));
            }
            Some(host.unknown_host_call(r))
        }
        ("getResourceKey", "(Ljava/lang/Object;)Ljava/util/Optional;") => {
            // Rebuilding the key from entry text loses its original Identifier.
            if host.is_simple_registry(receiver) {
                return Some(host.unknown_host_call(r));
            }
            let Some(value) = args.first() else {
                return Some(host.unknown_host_call(r));
            };
            if let Some(id) = vanilla_value_id(registry, value) {
                return Some(Ok(crate::runtime::host_optional::optional_wrap(
                    host_ids::resource_key(
                        &host_ids::registry_key_of(registry),
                        &host_ids::identifier_of_text(id),
                        Some(id.to_owned()),
                    ),
                )));
            }
            // Only the registered object itself has a key (`byValue` is an IdentityHashMap).
            let Holding::Entry(entry) = host.registration_holding(registry, value) else {
                return Some(host.unknown_host_call(r));
            };
            Some(Ok(crate::runtime::host_optional::optional_wrap(
                host_ids::resource_key(
                    &host_ids::registry_key_of(registry),
                    &host_ids::identifier_of_text(&entry.id),
                    Some(entry.id.clone()),
                ),
            )))
        }
        ("getKey", "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;") => {
            let Some(value) = args.first() else {
                return Some(host.unknown_host_call(r));
            };
            // A reverse lookup must preserve the Identifier of the first
            // interned ResourceKey. Text or the latest registration operand
            // alone cannot identify that Java object.
            if host.is_simple_registry(receiver) {
                return Some(host.unknown_host_call(r));
            }
            if let Some(id) = vanilla_value_id(registry, value) {
                return Some(
                    match host.owned_key_location(&host_ids::resource_key_named(registry, id)) {
                        Some(location) => Ok(location),
                        None => host.unknown_host_call(r),
                    },
                );
            }
            if registry == BLOCK_ENTITY
                && let Value::Host(handle) = value
                && let Some(id) = block_entity_types::vanilla_id(handle)
            {
                return Some(Ok(host.vanilla_location(registry, id)));
            }
            let Holding::Entry(entry) = host.registration_holding(registry, value) else {
                return Some(host.unknown_host_call(r));
            };
            if let Some(location) = host
                .registered_locations
                .get(&(entry.registry.clone(), entry.id.clone()))
            {
                return Some(Ok(location.clone()));
            }
            if matches!(registry, "minecraft:block" | "minecraft:item") {
                return Some(host.unknown_host_call(r));
            }
            if registry == "minecraft:game_rule"
                && let Some(identifier) = host.fabric_rules.identifier(value)
            {
                return Some(Ok(identifier));
            }
            Some(Ok(host_ids::identifier_of_text(&entry.id)))
        }
        ("containsKey", "(Lnet/minecraft/resources/Identifier;)Z")
        | ("containsKey", "(Lnet/minecraft/resources/ResourceKey;)Z") => {
            let Some(id) = args.first().and_then(|value| id_argument(registry, value)) else {
                return Some(host.unknown_host_call(r));
            };
            // Only this host's new, untainted simple registry establishes
            // absence. Vanilla and third-party misses retain their old policy.
            if host.simple_registry_complete(receiver)
                && r.descriptor == "(Lnet/minecraft/resources/Identifier;)Z"
                && matches!(args, [arg] if host_ids::identifier_key(arg).is_some())
            {
                return Some(Ok(Value::Int(i32::from(
                    host.observed_registry_entry(registry, &id).is_some(),
                ))));
            }
            // `registry_entry`'s answer without building the entry's value: H2 (decaf-hotspot's
            // bridge) answers `containsKey` on its hot path.
            Some(match registry_membership(host, registry, &id) {
                Some(present) => Ok(Value::Int(present as i32)),
                None => host.unknown_host_call(r),
            })
        }
        _ => None,
    }
}

fn is_id(parts: &Parts, id: &Value) -> Option<bool> {
    Some(host_ids::identifier_key(id)? == parts.id)
}

fn is_key(parts: &Parts, key: &Value) -> Option<bool> {
    Some(entry_key(parts) == *key)
}

fn holder_to_string(
    handle: &HostRef,
    nested: &mut dyn Nested,
) -> Result<Option<String>, NativeError> {
    let value = Value::Host(handle.clone());
    if let Some((value, owner)) = intrusive_value(&value) {
        // The serialized handle alone cannot distinguish pending from bound.
        if crate::runtime::host_registry::registry_id(&owner) == Some(BLOCK_ENTITY) {
            return Ok(None);
        }
        let text = nested.text(&value)?;
        return Ok(text.map(|text| format!("Reference{{null={text}}}")));
    }
    let parts =
        parts(&value).ok_or_else(|| NativeError::Metadata("malformed registry holder".into()))?;
    let key = nested.text(&entry_key(&parts))?;
    let value = if parts.bound {
        nested.text(&parts.value)?
    } else {
        Some("null".into())
    };
    Ok(key
        .zip(value)
        .map(|(key, value)| format!("Reference{{{key}={value}}}")))
}

fn unbound_value(host: &mut StdHost, parts: &Parts) -> Result<Option<NativeError>, NativeError> {
    let Some(registry) = host_ids::registry_name(&parts.registry_key) else {
        return Ok(None);
    };
    let Some(owner) = exact_text(host, &parts.owner)? else {
        return Ok(None);
    };
    let key = format!("ResourceKey[{registry} / {}]", parts.id);
    Ok(Some(NativeError::UncaughtException {
        class: "java/lang/IllegalStateException".into(),
        message: Some(format!(
            "Trying to access unbound value '{key}' from registry {owner}"
        )),
        frame: None,
    }))
}

const DIRECT_OWNER: &str = "net/minecraft/core/Holder$Direct";

fn direct_holder(value: Value, components: Value) -> Value {
    Value::Host(HostRef::of_values(
        HostKind::DirectHolder,
        &[value, components],
    ))
}

fn direct_parts(value: &Value) -> Option<(Value, Value)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != HostKind::DirectHolder {
        return None;
    }
    <[Value; 2]>::try_from(handle.values()?)
        .ok()
        .map(|[value, components]| (value, components))
}

fn direct_identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) if other.kind() == HostKind::DirectHolder => handle.same_object(other),
        _ => Some(false),
    })
}

fn direct_instance_of(
    _handle: &HostRef,
    wanted: &str,
    hierarchy: &dyn ClassHierarchy,
) -> Option<bool> {
    if wanted == "java/lang/Object"
        || wanted == HOLDER
        || hierarchy.is_instance(DIRECT_OWNER, wanted) == Some(true)
    {
        return Some(true);
    }
    if wanted == OWNER || wanted == DIRECT_OWNER {
        return Some(wanted == DIRECT_OWNER);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(DIRECT_OWNER, wanted))
        .then_some(false)
}

pub(crate) const DIRECT_METHODS: Methods = Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: direct_identity_equals,
    instance_of: direct_instance_of,
    crosses_jars: |_, _| false,
    compare_to: None,
};

fn direct_holder_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let (value, _components) = direct_parts(receiver)?;
    let answer = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (HOLDER | DIRECT_OWNER, "value", "()Ljava/lang/Object;") => Ok(value),
        (HOLDER | DIRECT_OWNER, "isBound", "()Z")
        | (HOLDER | DIRECT_OWNER, "areComponentsBound", "()Z") => Ok(Value::Int(1)),
        (HOLDER | DIRECT_OWNER, "is", "(Lnet/minecraft/resources/Identifier;)Z")
        | (HOLDER | DIRECT_OWNER, "is", "(Lnet/minecraft/resources/ResourceKey;)Z")
        | (HOLDER | DIRECT_OWNER, "is", "(Lnet/minecraft/tags/TagKey;)Z") => Ok(Value::Int(0)),
        (HOLDER | DIRECT_OWNER, "is", "(Lnet/minecraft/core/Holder;)Z") => {
            let Some(Value::Host(other)) = args.first() else {
                return Some(host.unknown_host_call(r));
            };
            if other.kind() == HostKind::DirectHolder
                && matches!(receiver, Value::Host(handle) if handle.same_object(other).is_some_and(|same| same))
            {
                Ok(Value::Int(1))
            } else {
                return Some(host.unknown_host_call(r));
            }
        }
        (HOLDER | DIRECT_OWNER, "unwrapKey", "()Ljava/util/Optional;")
        | (HOLDER | DIRECT_OWNER, "getRegisteredNameIfPresent", "()Ljava/util/Optional;") => {
            Ok(crate::runtime::host_optional::empty_optional())
        }
        (HOLDER | DIRECT_OWNER, "getRegisteredName", "()Ljava/lang/String;") => {
            Ok(Value::Ref(Some("[unregistered]".into())))
        }
        (HOLDER | DIRECT_OWNER, "unwrap", "()Lcom/mojang/datafixers/util/Either;") => {
            Ok(dfu_either::right(&value))
        }
        (HOLDER | DIRECT_OWNER, "kind", "()Lnet/minecraft/core/Holder$Kind;") => {
            Ok(Value::Ref(Some(format!("enum/{KIND}/DIRECT"))))
        }
        _ => return Some(host.unknown_host_call(r)),
    };
    Some(answer)
}

/// Whether a `Holder$Reference` handle is strongly reachable in the real game (either a vanilla
/// `game_owned` built-in registry/attribute entry or a `bound` entry registered in a static
/// built-in registry). Standalone and intrusive unbound holders are not pinned.
pub(crate) fn is_strongly_reachable(handle: &HostRef) -> bool {
    handle.is_vanilla_sound_holder()
        || parts(&Value::Host(handle.clone())).is_some_and(|p| p.game_owned || p.bound)
}

impl StdHost {
    /// The Java object in the built-in registry row just written by
    /// `Registry.registerForHolder`. Require the actual bound holder payload
    /// and the same allocation in the row. A parsed key cannot prove either.
    pub fn current_holder_registration(&self, holder: &HostRef) -> Option<&Value> {
        if holder.kind() != HostKind::RegistryHolder {
            return None;
        }
        let [
            key,
            id,
            Value::Host(value),
            Value::Int(1),
            Value::Int(0),
            Value::Ref(None),
        ] = holder.held()
        else {
            return None;
        };
        let (root, registry) = host_ids::resource_key_parts(key)?;
        let row = self.registrations().last()?;
        let Value::Host(recorded) = &row.value else {
            return None;
        };
        (root == "minecraft:root"
            && crate::runtime::vanilla_registries::is_built_in(&registry)
            && registry == row.registry
            && host_ids::identifier_key(id)? == row.id.as_str()
            && value.kind() == HostKind::JarObject
            && recorded == value
            && recorded.origin() == value.origin())
        .then_some(&row.value)
    }

    /// Whether `registry` holds its entries for the whole run: a static registry of the game, or
    /// one a mod put in the root (`registerSimple`, `FabricRegistryBuilder#buildAndRegister`).
    /// The host cannot say how long any other registry lives.
    fn keeps_its_entries(&self, registry: &str) -> bool {
        crate::runtime::vanilla_registries::is_built_in(registry)
            || self.jar_registries.contains(registry)
            || self.simple_registry(registry).is_some()
            || (self.neoforge_game_classes == Some(true)
                && crate::runtime::neoforge_registries::is_built_in(registry))
    }

    /// Whether `registry` is one whose entries live for the whole run.
    pub fn holds_for_the_run(&self, registry: &Value) -> bool {
        crate::runtime::host_registry::registry_id(registry).is_some_and(|id| self.keeps_its_entries(id))
    }

    /// `Registry.register` and `registerForHolder` with an `Identifier` intern the same key as
    /// `ResourceKey.create(registry.key(), identifier)` before delegating, and `registry` holds
    /// that key for the run.
    pub fn registration_key(&self, registry: &Value, identifier: &Value) -> Option<Value> {
        let registry = crate::runtime::host_registry::registry_id(registry)?;
        let location = host_ids::identifier_key(identifier)?;
        self.keeps_its_entries(registry)
            .then(|| host_ids::resource_key_named(registry, location))
    }

    /// Whether the row just written by `Registry.register`, `registerForHolder` or
    /// `MappedRegistry#register` holds this very `object` in `registry`, which holds it for the
    /// run. An equal key with another origin is not that allocation. A `Ref` has no origin here,
    /// so equal text matches: the bridge refuses a Java `String` value before it gets this far.
    pub fn is_current_registration(&self, registry: &Value, object: &Value) -> bool {
        let (Some(registry), Some(row)) = (
            crate::runtime::host_registry::registry_id(registry),
            self.registrations().last(),
        ) else {
            return false;
        };
        registry == row.registry
            && self.keeps_its_entries(registry)
            && match (&row.value, object) {
                (Value::Host(recorded), Value::Host(object)) => {
                    recorded == object && recorded.origin() == object.origin()
                }
                (Value::Ref(Some(recorded)), Value::Ref(Some(object))) => recorded == object,
                _ => false,
            }
    }
}

fn identity_equals(
    handle: &HostRef,
    other: &Value,
    _: &mut dyn Nested,
) -> Result<Option<bool>, NativeError> {
    Ok(match other {
        Value::Host(other) if other.kind() == HostKind::RegistryHolder => {
            if handle.same_object(other) == Some(true) {
                return Ok(Some(true));
            }
            let lhs = Value::Host(handle.clone());
            let rhs = Value::Host(other.clone());
            // Two distinct intrusive holders (or an intrusive holder vs any distinct
            // Holder$Reference) have `keyOrNull() == null`, so BOTH Vanilla/Fabric (`Object.equals`)
            // and NeoForge (`if (ref.keyOrNull() == null || this.keyOrNull() == null) return false;`)
            // return `false`.
            if intrusive_value(&lhs).is_some() || intrusive_value(&rhs).is_some() {
                return Ok(Some(false));
            }
            // NeoForge 26.3.0.101 patches `Holder$Reference.equals` to compare `key()` across
            // `Holder$Reference` instances while Vanilla/Fabric inherits `Object.equals`. Count
            // whenever two distinct keyed `RegistryHolder`s share the same `(registry_key, id)`.
            if let (Some(a), Some(b)) = (parts(&lhs), parts(&rhs))
                && a.registry_key == b.registry_key
                && a.id == b.id
            {
                return Ok(None);
            }
            handle.same_object(other)
        }
        // Symmetric with `host_registry::holder_equals`: distinct named keys (or direct/intrusive
        // `Holder$Reference`) are `false` on both loaders; same-key or unknown-key comparisons
        // against `DeferredHolder` stay counted (`None`).
        Value::Host(other) if other.kind() == HostKind::Holder => {
            let lhs = Value::Host(handle.clone());
            if is_direct_or_intrusive(&lhs) {
                return Ok(Some(false));
            }
            if let (Some(k1), Some(k2)) = (
                reference_entry_key(&lhs),
                crate::runtime::host_registry::holder_key(other),
            ) && crate::runtime::host_ids::named_keys_differ(&k1, &k2)
            {
                return Ok(Some(false));
            }
            None
        }
        // Any unknown subclass of `Holder$Reference` can compare equal on NeoForge; never answer
        // a silent `false`.
        Value::Host(other)
            if other.kind() == HostKind::JarObject
                || other.class().is_none_or(|c| {
                    matches!(
                        c,
                        "net/neoforged/neoforge/registries/DeferredHolder"
                            | "net/minecraft/core/registries/PatchedRegistry$LazyHolder"
                    )
                }) =>
        {
            None
        }
        _ => Some(false),
    })
}

fn instance_of(_handle: &HostRef, wanted: &str, hierarchy: &dyn ClassHierarchy) -> Option<bool> {
    if HOLDER_TYPES.contains(&wanted) || hierarchy.is_instance(OWNER, wanted) == Some(true) {
        return Some(true);
    }
    (hierarchy.is_interface(wanted) == Some(false) || exact_class_rules_out(OWNER, wanted))
        .then_some(false)
}

pub(crate) const METHODS: Methods = Methods {
    to_string: holder_to_string,
    // `Holder.Reference` inherits `Object.hashCode`: an identity hash.
    hash_code: |_, _| Ok(None),
    equals: identity_equals,
    instance_of,
    crosses_jars: |_, _| false,
    compare_to: None,
};

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if direct_parts(receiver).is_some() {
        return direct_holder_call(host, r, receiver, args);
    }
    if r.owner == "net/minecraft/world/level/block/entity/BlockEntityType"
        && r.name == "builtInRegistryHolder"
        && r.descriptor == "()Lnet/minecraft/core/Holder$Reference;"
        && let Some(holder) = host.block_entity_holder(BLOCK_ENTITY, receiver)
    {
        return Some(Ok(holder));
    }
    if r.owner == crate::runtime::BLOCK_CLASS
        && r.name == "builtInRegistryHolder"
        && r.descriptor == "()Lnet/minecraft/core/Holder$Reference;"
    {
        // Falling through for a vanilla block would give UnknownHostCall without
        // recording the missing holder. This getter has no alternative model.
        return Some(match host.vanilla_block_holder(r, receiver) {
            Some(holder) if args.is_empty() => Ok(holder),
            _ => host.unknown_host_call(r),
        });
    }
    if let Some((value, owner)) = intrusive_value(receiver) {
        if crate::runtime::host_registry::registry_id(&owner) == Some(BLOCK_ENTITY)
            && let Some(row) = host
                .block_entity_holders
                .iter()
                .find(|row| row.reference == *receiver)
        {
            match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
                (OWNER | HOLDER, "value", "()Ljava/lang/Object;") => return Some(Ok(value)),
                (OWNER | HOLDER, "isBound", "()Z") => {
                    let known = row.counts == host.unknown_host_call_count()
                        && row.uninterrupted.load(Ordering::Acquire);
                    return Some(match host.registration_holding(BLOCK_ENTITY, &value) {
                        Holding::Entry(_) => Ok(Value::Int(1)),
                        Holding::NotSeen if known => Ok(Value::Int(0)),
                        _ => host.unknown_host_call(r),
                    });
                }
                (OWNER, "key", "()Lnet/minecraft/resources/ResourceKey;")
                    if host.game_class_exact(OWNER) =>
                {
                    if let Some(winner) = &row.bound_key {
                        return Some(Ok(winner.clone()));
                    }
                    return Some(host.unknown_host_call(r));
                }
                // A registration without a pinned key proves no location identity.
                _ => return Some(host.unknown_host_call(r)),
            }
        }
        let error_method = matches!(
            (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
            (
                HOLDER | OWNER,
                "key",
                "()Lnet/minecraft/resources/ResourceKey;"
            ) | (HOLDER | OWNER, "getRegisteredName", "()Ljava/lang/String;")
                | (
                    HOLDER | OWNER,
                    "getRegisteredNameIfPresent",
                    "()Ljava/util/Optional;"
                )
                | (HOLDER | OWNER, "unwrapKey", "()Ljava/util/Optional;")
                | (
                    HOLDER | OWNER,
                    "unwrap",
                    "()Lcom/mojang/datafixers/util/Either;"
                )
                | (
                    HOLDER | OWNER,
                    "is",
                    "(Lnet/minecraft/resources/Identifier;)Z"
                )
                | (
                    HOLDER | OWNER,
                    "is",
                    "(Lnet/minecraft/resources/ResourceKey;)Z"
                )
        );
        if error_method {
            return match intrusive_unbound_value(host, &value, &owner) {
                Ok(Some(error)) => Some(Err(error)),
                Ok(None) => Some(host.unknown_host_call(r)),
                Err(error) => Some(Err(error)),
            };
        }
        let answer = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (HOLDER | OWNER, "value", "()Ljava/lang/Object;") => Ok(value),
            (HOLDER | OWNER, "isBound", "()Z") | (HOLDER | OWNER, "areComponentsBound", "()Z") => {
                Ok(Value::Int(0))
            }
            (HOLDER | OWNER, "kind", "()Lnet/minecraft/core/Holder$Kind;") => {
                Ok(Value::Ref(Some(format!("enum/{KIND}/REFERENCE"))))
            }
            _ => return Some(host.unknown_host_call(r)),
        };
        return Some(answer);
    }
    if crate::runtime::host_registry::registry_id(receiver).is_some() {
        return registry_call(host, r, receiver, args);
    }
    if let Value::Host(h) = receiver
        && h.is_vanilla_sound_holder()
        && let Some(answer) = crate::runtime::sound_event::holder_call(host, r, h, args)
    {
        return Some(Ok(answer));
    }
    if let Some(answer) = crate::runtime::vanilla_poi_types::type_call(host, r, receiver) {
        return Some(answer);
    }
    if let Value::Host(h) = receiver
        && let Some(answer) = crate::runtime::vanilla_poi_types::holder_call(host, r, h)
    {
        return Some(answer);
    }
    let parts = parts(receiver)?;
    // Inherited Object members use this host kind's fixed class and identity
    // methods in StdHost's common dispatch.
    if matches!(
        (r.name.as_str(), r.descriptor.as_str()),
        ("getClass", "()Ljava/lang/Class;")
            | ("equals", "(Ljava/lang/Object;)Z")
            | ("hashCode", "()I")
    ) {
        return None;
    }
    let answer = match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
        (HOLDER | OWNER, "key", "()Lnet/minecraft/resources/ResourceKey;") => Ok(entry_key(&parts)),
        (HOLDER | OWNER, "value", "()Ljava/lang/Object;") => {
            // Vanilla constants are game-owned and already bound during
            // bootstrap; jar registrations use the same bound-state rule
            // after their registry lifecycle binds them.
            if parts.game_owned || parts.bound {
                Ok(parts.value.clone())
            } else {
                match unbound_value(host, &parts) {
                    Ok(Some(error)) => Err(error),
                    Ok(None) => return Some(host.unknown_host_call(r)),
                    Err(error) => return Some(Err(error)),
                }
            }
        }
        (HOLDER | OWNER, "getRegisteredName", "()Ljava/lang/String;") => {
            Ok(Value::Ref(Some(parts.id.clone())))
        }
        (HOLDER | OWNER, "getRegisteredNameIfPresent", "()Ljava/util/Optional;") => Ok(
            crate::runtime::host_optional::optional_wrap(Value::Ref(Some(parts.id.clone()))),
        ),
        (HOLDER | OWNER, "unwrapKey", "()Ljava/util/Optional;") => {
            Ok(crate::runtime::host_optional::optional_wrap(entry_key(&parts)))
        }
        (HOLDER | OWNER, "unwrap", "()Lcom/mojang/datafixers/util/Either;") => {
            Ok(dfu_either::left(&entry_key(&parts)))
        }
        (HOLDER | OWNER, "kind", "()Lnet/minecraft/core/Holder$Kind;") => {
            Ok(Value::Ref(Some(format!("enum/{KIND}/REFERENCE"))))
        }
        (HOLDER | OWNER, "isBound", "()Z") => Ok(Value::Int(i32::from(parts.bound))),
        (HOLDER | OWNER, "areComponentsBound", "()Z") => Ok(Value::Int(0)),
        (HOLDER | OWNER, "is", "(Lnet/minecraft/resources/Identifier;)Z") => {
            let Some(id) = args.first().and_then(|value| is_id(&parts, value)) else {
                return Some(host.unknown_host_call(r));
            };
            Ok(Value::Int(i32::from(id)))
        }
        (HOLDER | OWNER, "is", "(Lnet/minecraft/resources/ResourceKey;)Z") => {
            let Some(key) = args.first().and_then(|value| is_key(&parts, value)) else {
                return Some(host.unknown_host_call(r));
            };
            Ok(Value::Int(i32::from(key)))
        }
        // Tags, predicates, holder comparisons and component state depend on
        // game-owned binding, so they remain counted by design.
        _ => return Some(host.unknown_host_call(r)),
    };
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{Host, MethodRef};

    fn method(name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: "net/minecraft/core/Registry".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    /// The two directions of `Ingredient.CODEC` and of `BuiltInRegistries.ITEM.byNameCodec()`.
    #[test]
    fn an_ingredient_of_vanilla_items_is_its_names_and_back() {
        use crate::runtime::recipe_models::IngredientSpec;
        let mut host = StdHost::with_counted_history();
        let items = crate::runtime::host_registry::registry("minecraft:item");
        let spec =
            |ids: &[&str]| IngredientSpec::Items(ids.iter().map(|id| (*id).into()).collect());
        let names = |keys: Vec<Value>| -> Vec<String> {
            keys.iter()
                .map(|key| host_ids::identifier_key(key).unwrap().to_owned())
                .collect()
        };
        let two = ["minecraft:stone", "minecraft:diamond_pickaxe"];
        let ingredient = host.recipes.alloc_ingredient(spec(&two));
        let keys = host.vanilla_ingredient_codec_keys(&ingredient).unwrap();
        assert_eq!(names(keys.clone()), two);
        let read = host.vanilla_ingredient_codec_value(&keys).unwrap();
        let Value::Host(read) = read else { panic!() };
        assert_eq!(host.recipes.ingredients[read.key()], spec(&two));
        for (key, id) in keys.iter().zip(two) {
            let item = host.vanilla_item_codec_value(&items, key).unwrap();
            assert_eq!(Some(item.clone()), vanilla_value("minecraft:item", id));
            assert_eq!(
                names(vec![host.vanilla_item_codec_key(&items, &item).unwrap()]),
                [id]
            );
        }

        // Air, an empty list, a tag and a name that is not vanilla have no answer here.
        for other in [
            spec(&["minecraft:stone", "minecraft:air"]),
            spec(&["demo:gem"]),
            spec(&[]),
            IngredientSpec::Tag("minecraft:planks".into()),
        ] {
            let ingredient = host.recipes.alloc_ingredient(other.clone());
            assert_eq!(
                host.vanilla_ingredient_codec_keys(&ingredient),
                None,
                "{other:?}"
            );
        }
        let name = |id: &str| host_ids::identifier_of_text(id);
        for ids in [&["minecraft:air"][..], &["demo:gem"], &[]] {
            let ids: Vec<_> = ids.iter().map(|id| name(id)).collect();
            assert_eq!(host.vanilla_ingredient_codec_value(&ids), None, "{ids:?}");
        }
        assert_eq!(
            host.vanilla_item_codec_value(&items, &name("demo:gem")),
            None
        );
        let blocks = crate::runtime::host_registry::registry("minecraft:block");
        assert_eq!(
            host.vanilla_item_codec_value(&blocks, &name("minecraft:stone")),
            None
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_counted_field_access_ends_the_item_and_ingredient_answers() {
        use crate::runtime::recipe_models::IngredientSpec;
        let items = crate::runtime::host_registry::registry("minecraft:item");
        for (owner, name, descriptor, holders) in [
            (
                "net/minecraft/world/item/crafting/Ingredient",
                "values",
                "Lnet/minecraft/core/HolderSet;",
                false,
            ),
            (
                "net/minecraft/core/Holder$Reference",
                "value",
                "Ljava/lang/Object;",
                true,
            ),
        ] {
            let mut host = StdHost::with_counted_history();
            let ingredient = host
                .recipes
                .alloc_ingredient(IngredientSpec::Items(vec!["minecraft:stone".into()]));
            let keys = host.vanilla_ingredient_codec_keys(&ingredient).unwrap();
            let item = host.vanilla_item_codec_value(&items, &keys[0]).unwrap();
            host.note_state_access(&MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            });
            assert_eq!(host.vanilla_ingredient_codec_keys(&ingredient), None);
            assert_eq!(host.vanilla_ingredient_codec_value(&keys), None);
            assert_eq!(
                host.vanilla_item_codec_value(&items, &keys[0]).is_none(),
                holders
            );
            assert_eq!(
                host.vanilla_item_codec_key(&items, &item).is_none(),
                holders
            );
        }
    }

    #[test]
    fn vanilla_reverse_identifiers_belong_to_the_bootstrap_keys() {
        let mut host = StdHost::with_counted_history();
        let get = method(
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let mut location = |registry: &str, id: &str| {
            let key = host_ids::resource_key_named(registry, id);
            let value = vanilla_value(registry, id).unwrap();
            let location = host
                .invoke_instance(&get, &crate::runtime::host_registry::registry(registry), &[value])
                .unwrap();
            let Value::Host(h) = location else { panic!() };
            let Value::Host(original) = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/resources/ResourceKey".into(),
                        name: "identifier".into(),
                        descriptor: "()Lnet/minecraft/resources/Identifier;".into(),
                    },
                    &key,
                    &[],
                )
                .unwrap()
            else {
                panic!()
            };
            assert_eq!(h.origin(), original.origin());
            assert!(host.is_strongly_reachable_handle(&h));
            h.origin()
        };
        let stone = location("minecraft:block", "minecraft:stone");
        assert_eq!(stone, location("minecraft:block", "minecraft:stone"));
        assert_eq!(stone, location("minecraft:item", "minecraft:stone"));
        assert_ne!(
            location("minecraft:block", "minecraft:wheat"),
            location("minecraft:item", "minecraft:wheat")
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    fn block_holder() -> MethodRef {
        MethodRef {
            owner: crate::runtime::BLOCK_CLASS.into(),
            name: "builtInRegistryHolder".into(),
            descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
        }
    }

    /// Whether `Blocks.STONE.builtInRegistryHolder()` is answered, and not counted.
    fn answers_stone(host: &mut StdHost) -> bool {
        let stone = vanilla_value(BLOCK, "minecraft:stone").unwrap();
        let before = host.unknown_host_call_count();
        let answer = host.invoke_instance(&block_holder(), &stone, &[]);
        let counted = host.unknown_host_call_count() - before;
        let held = matches!(&answer, Ok(Value::Host(h)) if h.kind() == HostKind::RegistryHolder);
        assert_eq!(counted, usize::from(!held), "{answer:?}");
        held
    }

    /// Stoneworks' `Blocks.STONE.builtInRegistryHolder()`: the reference the block registry holds.
    #[test]
    fn a_vanilla_blocks_holder_is_the_registrys_own() {
        let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
        let registry = crate::runtime::host_registry::registry(BLOCK);
        for (field, id) in [
            ("STONE", "minecraft:stone"),
            ("PURPUR_PILLAR", "minecraft:purpur_pillar"),
        ] {
            let block = host
                .get_static(&MethodRef {
                    owner: "net/minecraft/world/level/block/Blocks".into(),
                    name: field.into(),
                    descriptor: "Lnet/minecraft/world/level/block/Block;".into(),
                })
                .unwrap();
            let holder = host.invoke_instance(&block_holder(), &block, &[]).unwrap();
            assert_eq!(
                host.invoke_instance(&block_holder(), &block, &[]).unwrap(),
                holder
            );
            let wrapped = host
                .invoke_instance(
                    &method(
                        "wrapAsHolder",
                        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
                    ),
                    &registry,
                    std::slice::from_ref(&block),
                )
                .unwrap();
            assert_eq!(wrapped, holder);
            let Reference::Held(held) = entry_reference(&host, BLOCK, id) else {
                panic!("{id} is not held");
            };
            assert_eq!(held, holder);
            let mut read = |name: &str, descriptor: &str| {
                host.invoke_instance(
                    &MethodRef {
                        owner: OWNER.into(),
                        name: name.into(),
                        descriptor: descriptor.into(),
                    },
                    &holder,
                    &[],
                )
                .unwrap()
            };
            assert_eq!(read("value", "()Ljava/lang/Object;"), block);
            assert_eq!(read("isBound", "()Z"), Value::Int(1));
            assert_eq!(
                host_ids::resource_key_parts(&read(
                    "key",
                    "()Lnet/minecraft/resources/ResourceKey;"
                )),
                Some((BLOCK.to_owned(), id.to_owned()))
            );
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// A mod's block, a block the game does not have and text that only spells a handle prove no
    /// holder. Neither does an id registered again, nor a NeoForge surface.
    #[test]
    fn an_unproven_blocks_holder_stays_counted() {
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/world/level/block/Block#9101",
        ));
        for receiver in [
            own.clone(),
            crate::runtime::game_object::server_value("game/block/demo:slate".to_owned()),
            Value::Ref(Some("game/block/minecraft:stone".into())),
            vanilla_value("minecraft:item", "minecraft:stone").unwrap(),
        ] {
            let host = StdHost::new();
            assert_eq!(host.vanilla_block_holder(&block_holder(), &receiver), None);
        }
        let mut host = StdHost::with_counted_history();
        let _ = host.invoke_instance(&block_holder(), &own, &[]);
        assert!(host.unknown_host_call_count() > 0);

        let mut host = StdHost::with_counted_history();
        assert!(answers_stone(&mut host));
        host.record_observed_registry(BLOCK, "demo:slate".to_owned(), own.clone());
        assert!(answers_stone(&mut host));
        host.record_observed_registry(BLOCK, "minecraft:stone".to_owned(), own);
        assert!(!answers_stone(&mut host));

        let mut host = StdHost::with_counted_history();
        host.set_neoforge_game_classes_if_unset(true);
        assert!(!answers_stone(&mut host));
    }

    /// The Mixins that may change which reference the field holds, and the shapes the 26.3 pack
    /// has on these classes, which cannot.
    #[test]
    fn a_mixin_on_a_blocks_holder_withholds_it() {
        use crate::runtime::{ClassFile, GameMixins, Selection};
        use std::collections::{BTreeMap, BTreeSet};
        const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
        const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
        const CREATE: &str = "@Inject(method = \"createIntrusiveHolder\", at = @At(\"HEAD\"), \
             cancellable = true) private void h(CallbackInfo ci) {}";
        const MERGED: &str =
            "public Holder.Reference createIntrusiveHolder(Object value) { return null; }";
        let block = crate::runtime::BLOCK_CLASS;
        let cases = [
            (
                "Getter",
                block,
                "@Inject(method = \"builtInRegistryHolder\", at = @At(\"HEAD\"), \
                 cancellable = true) private void h(CallbackInfo ci) {}",
                false,
            ),
            (
                "Constructor",
                block,
                "@Redirect(method = \"<init>\", at = @At(value = \"INVOKE\", target = \
                 \"Lnet/minecraft/core/DefaultedRegistry;createIntrusiveHolder(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;\")) \
                 private Holder.Reference h(Object registry, Object value) { return null; }",
                false,
            ),
            (
                "Opened",
                block,
                "@Shadow @Final @Mutable private Holder.Reference builtInRegistryHolder;",
                false,
            ),
            (
                "Setter",
                block,
                "@Accessor(\"builtInRegistryHolder\") abstract void demo$set(Holder.Reference h);",
                false,
            ),
            (
                "Initializer",
                block,
                "@Shadow private Holder.Reference builtInRegistryHolder; \
                 private Object own = builtInRegistryHolder = null;",
                false,
            ),
            ("Create", REGISTRY, CREATE, false),
            ("CreateMerged", DEFAULTED, MERGED, false),
            (
                "Shadowed",
                block,
                "@Shadow @Final private Holder.Reference builtInRegistryHolder; \
                 private boolean allowCulling = true; \
                 public Object demo$holder() { return builtInRegistryHolder; }",
                true,
            ),
            (
                "Gameplay",
                block,
                "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"), cancellable = true) \
                 private void h(CallbackInfo ci) {}",
                true,
            ),
            (
                "Registered",
                REGISTRY,
                "@Inject(method = \"register\", at = @At(\"RETURN\")) \
                 private void h(CallbackInfo ci) {}",
                true,
            ),
        ];
        let mut sources = vec![
            (
                "org/spongepowered/asm/mixin/injection/Redirect.java".to_owned(),
                "package org.spongepowered.asm.mixin.injection; \
                 public @interface Redirect { String[] method() default {}; At at(); }"
                    .to_owned(),
            ),
            (
                "net/minecraft/core/Holder.java".to_owned(),
                "package net.minecraft.core; public interface Holder { class Reference {} }"
                    .to_owned(),
            ),
        ];
        for (name, target, body, _) in &cases {
            let target = target.replace('/', ".");
            sources.push((
                format!("demo/{name}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.gen.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     import net.minecraft.core.Holder; \
                     @Mixin(targets = \"{target}\") public abstract class {name} {{ {body} }}"
                ),
            ));
        }
        let sources: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("block-holder", &sources) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .into_iter()
            .map(|(name, bytes)| (name, ClassFile::parse(&bytes).unwrap()))
            .collect();
        let answers = |mixins: GameMixins| {
            let mut host = StdHost::with_counted_history();
            host.install_game_mixins(mixins);
            answers_stone(&mut host)
        };
        for (name, target, _, kept) in cases {
            let rows: BTreeMap<String, BTreeSet<String>> =
                [(format!("demo/{name}"), [target.to_owned()].into())].into();
            let selection = Selection::build(&rows, vec![], &|class| classes.get(class));
            assert_eq!(
                answers(GameMixins::Selected(selection.into())),
                kept,
                "{name}"
            );
        }

        // Only a selection known to be whole proves anything.
        assert!(answers(GameMixins::Absent));
        assert!(!answers(GameMixins::Pending));
        assert!(answers(GameMixins::Selected(Selection::default().into())));
        for target in [block, REGISTRY, DEFAULTED] {
            let mut selection = Selection::default();
            selection.mark_incomplete(&[target.to_owned()].into());
            assert!(!answers(GameMixins::Selected(selection.into())), "{target}");
        }
        let mut host = StdHost::with_counted_history();
        host.install_game_mixins(GameMixins::Selected(Selection::default().into()));
        host.note_late_selection();
        assert!(!answers_stone(&mut host));
    }

    #[test]
    fn register_for_holder_keeps_the_first_interned_location() {
        for overload in ["Identifier", "ResourceKey"] {
            let mut host = StdHost::with_counted_history().with_strict_unknown_host_calls();
            let first = host_ids::identifier("demo", "entry");
            // This equal registry name is distinct from Registries.ITEM.identifier().
            let name = host_ids::identifier("minecraft", "item");
            let parent = host.bind_resource_key(
                host_ids::resource_key_named("demo:top", "minecraft:item"),
                Some(&host_ids::registry_key_of("demo:top")),
                &name,
            );
            let key = host.bind_resource_key(
                host_ids::resource_key_named("minecraft:item", "demo:entry"),
                Some(&parent),
                &first,
            );
            let argument = if overload == "Identifier" {
                host_ids::identifier("demo", "entry")
            } else {
                key.clone()
            };
            let registry = crate::runtime::host_registry::registry("minecraft:item");
            let value = host_ids::identifier("demo", "value");
            let holder = host.invoke(
                &method("registerForHolder", &format!("(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/{overload};Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;")),
                &[registry.clone(), argument, value.clone()],
            ).unwrap();
            drop((key, parent));
            let reopened = host
                .invoke_instance(
                    &MethodRef {
                        owner: OWNER.into(),
                        name: "key".into(),
                        descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
                    },
                    &holder,
                    &[],
                )
                .unwrap();
            let reverse = host
                .invoke_instance(
                    &method(
                        "getKey",
                        "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
                    ),
                    &registry,
                    &[value],
                )
                .unwrap();
            let reopened_name = host.key_registry_name(&reopened).unwrap();
            assert_eq!(crate::runtime::same_java_object(&reopened_name, &name), Some(true));
            for actual in [host.key_location(&reopened).unwrap(), reverse] {
                assert_eq!(crate::runtime::same_java_object(&actual, &first), Some(true));
            }
            assert_eq!(host.unknown_host_call_count(), 0);
        }
    }

    #[test]
    fn vanilla_block_entity_locations_belong_to_their_registry_and_host() {
        let get = method(
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let registry = crate::runtime::host_registry::registry(BLOCK_ENTITY);
        let chest = MethodRef {
            owner: "net/minecraft/world/level/block/entity/BlockEntityTypes".into(),
            name: "CHEST".into(),
            descriptor: "Lnet/minecraft/world/level/block/entity/BlockEntityType;".into(),
        };
        let lookup = |host: &mut StdHost| {
            let product = host.get_static(&chest).unwrap();
            let Value::Host(location) = host.invoke_instance(&get, &registry, &[product]).unwrap()
            else {
                panic!("missing chest location")
            };
            assert_eq!(location.key(), "minecraft:chest");
            assert!(host.is_strongly_reachable_handle(&location));
            location.origin()
        };
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let first = lookup(&mut host);
        let block = host.vanilla_location("minecraft:block", "minecraft:chest");
        let item = host.vanilla_location("minecraft:item", "minecraft:chest");
        assert_eq!(crate::runtime::same_java_object(&block, &item), Some(true));
        let Value::Host(block) = block else { panic!() };
        assert_ne!(first, block.origin());
        assert_eq!(first, lookup(&mut host));
        assert_ne!(first, lookup(&mut StdHost::new()));
        let key = host_ids::resource_key_named(BLOCK_ENTITY, "minecraft:chest");
        assert!(host.registered_key_location(&key).is_none());
        assert!(host.registrations().is_empty());
        assert_eq!(host.unknown_host_call_count(), 0);

        let product = host.get_static(&chest).unwrap();
        let other = crate::runtime::host_registry::registry("demo:other");
        assert!(matches!(
            host.invoke_instance(&get, &other, &[product]),
            Err(NativeError::UnknownHostCall(_))
        ));
    }

    #[test]
    fn text_alone_cannot_prove_a_registered_block_or_item_location() {
        for registry in ["minecraft:block", "minecraft:item"] {
            let mut host = StdHost::with_counted_history();
            let value = host_ids::identifier("demo", "value");
            host.record_observed_registry(registry, "demo:entry".into(), value.clone());
            let get = method(
                "getKey",
                "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
            );
            let receiver = crate::runtime::host_registry::registry(registry);
            let _ = host.invoke_instance(&get, &receiver, &[value]);
            assert_eq!(host.unknown_host_call_count(), 1);
        }
    }

    /// r21 review F1. 26.3's `MappedRegistry.byValue` is an `IdentityHashMap` (`javap -c -p
    /// net.minecraft.core.MappedRegistry`), so `getKey`, `getResourceKey` and `wrapAsHolder`
    /// find only the very object registered. The reviewer's live oracle
    /// (`hj-scratch/rv21/OracleRegistryIdentity.java`, 26.3 under `unshare -rn`) registers
    /// `stat1 = Identifier.fromNamespaceAndPath("demo", "kills")` in `CUSTOM_STAT` and asks with
    /// an equal `stat2`: `getKey(stat2) == null`, `getResourceKey(stat2)` is empty and
    /// `wrapAsHolder(stat2)` is a keyless `Holder$Direct`, while `stat1` gets `demo:kills`.
    ///
    /// Here the registered objects themselves answer. An equal but distinct object, or a value
    /// whose identity the models do not carry (a `String`, a box), is counted: the host does not
    /// hold vanilla's entries, so it cannot prove the registry lacks the object, and an equal
    /// entry is no proof that it holds it.
    #[test]
    fn reverse_lookups_find_only_the_registered_object_itself() {
        let mut host = StdHost::new();
        let stat = crate::runtime::host_registry::registry("minecraft:custom_stat");
        let text = |t: &str| Value::Ref(Some(t.into()));
        let identifier = MethodRef {
            owner: "net/minecraft/resources/Identifier".into(),
            name: "fromNamespaceAndPath".into(),
            descriptor:
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;".into(),
        };
        let literal = MethodRef {
            owner: "net/minecraft/network/chat/Component".into(),
            name: "literal".into(),
            descriptor: "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;".into(),
        };
        let stat1 = host
            .invoke(&identifier, &[text("demo"), text("kills")])
            .unwrap();
        let stat2 = host
            .invoke(&identifier, &[text("demo"), text("kills")])
            .unwrap();
        let comp1 = host.invoke(&literal, &[text("x")]).unwrap();
        let comp2 = host.invoke(&literal, &[text("x")]).unwrap();
        // Equal values, two objects each (`stat1.equals(stat2)`, `stat1 != stat2`).
        assert_eq!(stat1, stat2);
        assert_eq!(crate::runtime::same_java_object(&stat1, &stat2), Some(false));
        // Reconstructing the same text lacks the factory allocation evidence.
        let rebuilt = host_ids::identifier_of_text("demo:kills");
        assert_eq!(stat1, rebuilt);
        assert_eq!(crate::runtime::same_java_object(&stat1, &rebuilt), None);
        assert_eq!(crate::runtime::same_java_object(&stat1, &stat1.clone()), Some(true));
        assert_eq!(crate::runtime::same_java_object(&comp1, &comp2), Some(false));
        // Two `null`s are no proof of one object; `null` and an object surely are two.
        assert_eq!(
            crate::runtime::same_java_object(&Value::Ref(None), &Value::Ref(None)),
            None
        );
        assert_eq!(
            crate::runtime::same_java_object(&Value::Ref(None), &stat1),
            Some(false)
        );
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        for (id, value) in [
            ("kills", stat1.clone()),
            ("comp", comp1.clone()),
            ("text", text("registered")),
            ("boxed", Value::Int(1000)),
        ] {
            let id = crate::runtime::host_ids::identifier("demo", id);
            host.invoke(&register, &[stat.clone(), id, value]).unwrap();
        }
        let get_key = method(
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let get_resource_key = method("getResourceKey", "(Ljava/lang/Object;)Ljava/util/Optional;");
        let wrap = method(
            "wrapAsHolder",
            "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        // The registered objects themselves: their own keys, nothing counted.
        for (value, id) in [(&stat1, "demo:kills"), (&comp1, "demo:comp")] {
            let key = host
                .invoke_instance(&get_key, &stat, std::slice::from_ref(value))
                .unwrap();
            assert_eq!(host_ids::identifier_key(&key), Some(id));
            let resource_key = host
                .invoke_instance(&get_resource_key, &stat, std::slice::from_ref(value))
                .unwrap();
            let resource_key =
                crate::runtime::host_optional::optional_payload(&resource_key).expect("a present Optional");
            assert_eq!(
                resource_key,
                host_ids::resource_key(
                    &host_ids::registry_key_of("minecraft:custom_stat"),
                    &host_ids::identifier_of_text(id),
                    Some(id.to_owned()),
                )
            );
            let holder = host
                .invoke_instance(&wrap, &stat, std::slice::from_ref(value))
                .unwrap();
            assert!(
                matches!(&holder, Value::Host(h) if h.kind() == HostKind::RegistryHolder),
                "{holder:?}"
            );
            assert_eq!(host.unknown_host_call_count(), 0, "{id}");
        }

        // Equal but distinct objects (an `Identifier` and a `Component` built again), and the
        // registered `String` and box (whose `Value` carries no identity), each counted on
        // every lookup, never answered with the equal entry's key.
        for value in [stat2, comp2, text("registered"), Value::Int(1000)] {
            for lookup in [&get_key, &get_resource_key, &wrap] {
                let before = host.unknown_host_call_count();
                host.invoke_instance(lookup, &stat, std::slice::from_ref(&value))
                    .unwrap();
                assert_eq!(
                    host.unknown_host_call_count(),
                    before + 1,
                    "{}({value:?}) must be counted",
                    lookup.name
                );
            }
        }
    }

    /// `Registry.register(registry, id, null)`, by every overload: 26.3's
    /// `MappedRegistry.register` starts with `Objects.requireNonNull(value)`, so it throws and
    /// registers nothing. The host counts the call and records nothing, so a later
    /// `getKey(null)` is counted too, never answered with the id (r21 re-review FU1).
    #[test]
    fn a_null_registration_is_counted_and_never_answers_a_lookup() {
        let mut host = StdHost::new();
        let stat = crate::runtime::host_registry::registry("minecraft:custom_stat");
        let id = crate::runtime::host_ids::identifier("demo", "n");
        let key = host_ids::resource_key(
            &host_ids::registry_key_of("minecraft:custom_stat"),
            &id,
            Some("demo:n".to_owned()),
        );
        for (descriptor, key_arg) in [
            (
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
                id.clone(),
            ),
            (
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
                key.clone(),
            ),
            (
                "(Lnet/minecraft/core/Registry;Ljava/lang/String;Ljava/lang/Object;)Ljava/lang/Object;",
                Value::Ref(Some("demo:n".into())),
            ),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.invoke(
                &method("register", descriptor),
                &[stat.clone(), key_arg, Value::Ref(None)],
            );
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "register{descriptor} with null was not counted"
            );
        }
        assert!(
            host.registrations()
                .iter()
                .all(|entry| entry.id != "demo:n"),
            "a null registration was recorded"
        );
        let get_key = method(
            "getKey",
            "(Ljava/lang/Object;)Lnet/minecraft/resources/Identifier;",
        );
        let before = host.unknown_host_call_count();
        let answer = host
            .invoke_instance(&get_key, &stat, &[Value::Ref(None)])
            .unwrap();
        assert_ne!(host_ids::identifier_key(&answer), Some("demo:n"));
        assert_eq!(
            host.unknown_host_call_count(),
            before + 1,
            "getKey(null) answered"
        );
    }

    /// `Registry.registerForHolder(registry, id, null)`, by both 26.3 overloads: it is
    /// `MappedRegistry.register`, which throws on a null value and registers nothing. The host
    /// counts the call, answers no holder, and records nothing (r22 review M1).
    #[test]
    fn a_null_holder_registration_is_counted_and_records_nothing() {
        let mut host = StdHost::new();
        let stat = crate::runtime::host_registry::registry("minecraft:custom_stat");
        let id = crate::runtime::host_ids::identifier("demo", "n");
        let key = host_ids::resource_key(
            &host_ids::registry_key_of("minecraft:custom_stat"),
            &id,
            Some("demo:n".to_owned()),
        );
        for (descriptor, key_arg) in [
            (
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                id.clone(),
            ),
            (
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                key.clone(),
            ),
        ] {
            let before = host.unknown_host_call_count();
            let answer = host.invoke(
                &method("registerForHolder", descriptor),
                &[stat.clone(), key_arg, Value::Ref(None)],
            );
            assert!(
                !matches!(&answer, Ok(Value::Host(handle)) if handle.kind() == HostKind::RegistryHolder),
                "registerForHolder{descriptor} with null answered a holder: {answer:?}"
            );
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "registerForHolder{descriptor} with null was not counted"
            );
        }
        assert!(
            host.registrations()
                .iter()
                .all(|entry| entry.id != "demo:n"),
            "a null holder registration was recorded"
        );
    }

    #[test]
    fn block_entity_holder_key_needs_a_winning_registration_and_a_live_key() {
        let mut host = StdHost::new()
            .with_real_fabric_selection()
            .with_strict_unknown_host_calls();
        host.resource_keys.mode = crate::runtime::host_ref::KeyInterning::Jvm;
        let product =
            crate::runtime::jar_object::handle(format!("{}#17", crate::runtime::entity_builder::EXTENDED_BE_TYPE));
        let holder = host
            .begin_block_entity(
                &product,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            )
            .unwrap();
        let read = MethodRef {
            owner: OWNER.into(),
            name: "key".into(),
            descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
        };
        let text = "demo:bound";
        let location = host_ids::identifier_of_text(text);
        let key = host.bind_resource_key(
            host_ids::resource_key_named(BLOCK_ENTITY, text),
            None,
            &location,
        );
        host.retain_block_entity_key(&key);
        assert!(matches!(
            host.invoke_instance(&read, &holder, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        let register = method(
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        let answer = host
            .invoke(
                &register,
                &[
                    crate::runtime::host_registry::registry(BLOCK_ENTITY),
                    host_ids::identifier_of_text(text),
                    product,
                ],
            )
            .unwrap();
        assert_eq!(holder, answer);
        host.retain_block_entity_key(&key);
        assert!(matches!(
            host.invoke_instance(&read, &holder, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        assert!(host.retain_registered_location(&key, &location));
        host.retain_block_entity_key(&host_ids::resource_key_named(BLOCK_ENTITY, text));
        assert!(matches!(
            host.invoke_instance(&read, &holder, &[]),
            Err(NativeError::UnknownHostCall(_))
        ));
        host.retain_block_entity_key(&key);
        let Value::Host(actual) = host.invoke_instance(&read, &holder, &[]).unwrap() else {
            panic!()
        };
        assert_eq!(actual.resource_key_fields().unwrap()[1], location);
        assert_eq!(host.unknown_host_call_count(), 3);
    }

    #[test]
    fn block_entity_conflicts_precede_registration_with_or_without_intrusive_holders() {
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let for_holder = method(
            "registerForHolder",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
        );
        let mapped = MethodRef {
            owner: crate::runtime::host_registry::MAPPED_REGISTRY.into(),
            name: "register".into(),
            descriptor: "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;".into(),
        };
        let registry = crate::runtime::host_registry::registry(BLOCK_ENTITY);
        let key = |id| host_ids::resource_key_named(BLOCK_ENTITY, id);
        let build = |n| {
            crate::runtime::jar_object::handle(format!("{}#{n}", crate::runtime::entity_builder::EXTENDED_BE_TYPE))
        };
        for sync in [false, true] {
            let mut host = StdHost::new()
                .with_real_fabric_selection()
                .with_strict_unknown_host_calls();
            let first = build(1);
            let second = build(2);
            if sync {
                for product in [&first, &second] {
                    host.begin_block_entity(
                        product,
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
                    )
                    .unwrap();
                }
            }
            let original = host.block_entity_holder(BLOCK_ENTITY, &first);
            let holder = host
                .invoke(
                    &for_holder,
                    &[registry.clone(), key("demo:first"), first.clone()],
                )
                .unwrap();
            if sync {
                assert_eq!(original.as_ref(), Some(&holder));
            }
            let chest = host
                .get_static(&MethodRef {
                    owner: "net/minecraft/world/level/block/entity/BlockEntityTypes".into(),
                    name: "CHEST".into(),
                    descriptor: "Lnet/minecraft/world/level/block/entity/BlockEntityType;".into(),
                })
                .unwrap();
            let rows = host.registrations().to_vec();
            for (id, product) in [
                ("demo:first", &second),
                ("demo:second", &first),
                ("minecraft:chest", &second),
                ("demo:second", &chest),
            ] {
                let args = [
                    registry.clone(),
                    host_ids::identifier_of_text(id),
                    product.clone(),
                ];
                assert!(matches!(
                    host.invoke(&register, &args),
                    Err(NativeError::UnknownHostCall(_))
                ));
                let args = [registry.clone(), key(id), product.clone()];
                assert!(matches!(
                    host.invoke(&for_holder, &args),
                    Err(NativeError::UnknownHostCall(_))
                ));
                let info = Value::Ref(Some("registration/experimental".into()));
                assert!(matches!(
                    host.invoke_instance(&mapped, &registry, &[key(id), product.clone(), info]),
                    Err(NativeError::UnknownHostCall(_))
                ));
            }
            assert_eq!(host.unknown_host_call_count(), 12);
            assert_eq!(host.registrations(), rows);
            assert!(host.registry_lifecycle_stable(BLOCK_ENTITY));
            assert_eq!(host.block_entity_holder(BLOCK_ENTITY, &first), original);
            // Neither rejected argument was consumed. They still form a valid pair.
            let args = [
                registry.clone(),
                host_ids::identifier_of_text("demo:second"),
                second.clone(),
            ];
            assert_eq!(host.invoke(&register, &args).unwrap(), second);
            assert_eq!(host.registrations().len(), 2);
        }
    }

    #[test]
    fn only_exact_block_entity_type_classes_get_an_intrusive_holder() {
        let window = || std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut host = StdHost::new().with_real_fabric_selection();
        for (class, accepted) in [
            (crate::runtime::entity_builder::BLOCK_ENTITY_TYPE, true),
            (crate::runtime::entity_builder::EXTENDED_BE_TYPE, true),
            ("probe/CustomBlockEntityType", false),
        ] {
            let product = crate::runtime::jar_object::handle(format!("{class}#07"));
            let holder = host.begin_block_entity(&product, window());
            assert_eq!(holder.is_some(), accepted, "{class}");
            assert_eq!(host.block_entity_holder(BLOCK_ENTITY, &product), holder);
            // One constructor call creates one reference.
            assert!(host.begin_block_entity(&product, window()).is_none());
        }
    }

    #[test]
    fn block_entity_conflicts_are_scoped_to_the_registry_and_allocation() {
        let mut host = StdHost::new();
        let product =
            || crate::runtime::jar_object::handle(format!("{}#7", crate::runtime::entity_builder::EXTENDED_BE_TYPE));
        let first = product();
        host.record_observed_registry("demo:other", "demo:first".into(), first.clone());
        assert!(!host.block_entity_conflict(BLOCK_ENTITY, "demo:first", &first));
        host.record_observed_registry(BLOCK_ENTITY, "demo:first".into(), first.clone());
        assert!(!host.block_entity_conflict("demo:other", "demo:first", &first));
        // A newly constructed handle with the same text lacks the registered origin.
        assert!(!host.block_entity_conflict(BLOCK_ENTITY, "demo:second", &product()));
        assert!(host.block_entity_conflict(BLOCK_ENTITY, "demo:second", &first));
    }

    #[test]
    fn current_holder_registration_requires_the_observed_allocation() {
        let mut host = StdHost::new();
        let registry = crate::runtime::host_registry::registry("minecraft:particle_type");
        let id = host_ids::identifier("probe", "particle");
        let value = Value::Host(HostRef::new(HostKind::JarObject, "probe/Particle#01"));
        let holder = host
            .invoke(
                &method(
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[registry.clone(), id.clone(), value.clone()],
            )
            .unwrap();
        let accepts = |host: &StdHost, holder: &Value| {
            let Value::Host(h) = holder else {
                panic!("expected holder")
            };
            host.current_holder_registration(h).is_some()
        };
        assert!(accepts(&host, &holder));
        assert!(!accepts(&StdHost::new(), &holder));
        let Value::Host(h) = &holder else {
            unreachable!()
        };
        let text = Value::Host(HostRef::new(HostKind::RegistryHolder, h.key()));
        assert!(!accepts(&host, &text));
        for wrong in [
            make_for_identifier(&registry, &id, &value, false).unwrap(),
            vanilla("minecraft:particle_type", "probe:particle", value.clone()),
            make_for_identifier(
                &registry,
                &host_ids::identifier("probe", "other"),
                &value,
                true,
            )
            .unwrap(),
            make_for_identifier(
                &registry,
                &id,
                &Value::Host(HostRef::new(HostKind::JarObject, "probe/Particle#01")),
                true,
            )
            .unwrap(),
            make_for_identifier(
                &crate::runtime::host_registry::registry("minecraft:item"),
                &id,
                &value,
                true,
            )
            .unwrap(),
        ] {
            assert!(!accepts(&host, &wrong), "{wrong:?}");
        }
        let custom = crate::runtime::host_registry::registry("probe:custom");
        let other = make_for_identifier(&custom, &id, &value, true).unwrap();
        host.record_observed_registry("probe:custom", "probe:particle".into(), value);
        assert!(!accepts(&host, &other));
        assert!(!accepts(&host, &holder));
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn current_registration_requires_the_recorded_allocation() {
        let mut host = StdHost::new();
        let blocks = crate::runtime::host_registry::registry("minecraft:block");
        let items = crate::runtime::host_registry::registry("minecraft:item");
        let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
        let first = object("probe/Tile#01");
        assert!(!host.is_current_registration(&blocks, &first));
        let register = method(
            "register",
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let id = host_ids::identifier("probe", "tile");
        let answer = host
            .invoke(&register, &[blocks.clone(), id, first.clone()])
            .unwrap();
        assert_eq!(answer, first);
        assert!(host.is_current_registration(&blocks, &first));
        assert!(!host.is_current_registration(&items, &first));
        // The same key text is another allocation.
        assert!(!host.is_current_registration(&blocks, &object("probe/Tile#01")));
        assert!(!host.is_current_registration(&blocks, &object("probe/Tile#02")));
        assert!(!StdHost::new().is_current_registration(&blocks, &first));
        // A registry this host did not build is not evidence of a session root.
        let custom = crate::runtime::host_registry::registry("probe:custom");
        host.record_observed_registry("probe:custom", "probe:tile".into(), first.clone());
        assert!(!host.is_current_registration(&custom, &first));
        assert!(!host.is_current_registration(&blocks, &first));
        let location = host_ids::identifier("probe", "tile");
        assert!(host.registration_key(&custom, &location).is_none());
        // One a mod put in the root lives for the run, and so do its entries and their keys.
        host.jar_registries.insert("probe:custom".into());
        assert_eq!(
            host.registration_key(&custom, &location),
            Some(host_ids::resource_key_named("probe:custom", "probe:tile"))
        );
        assert!(host.is_current_registration(&custom, &first));
        assert!(!host.is_current_registration(&custom, &object("probe/Tile#01")));
        // Many registries hold functional interfaces: the entry is a lambda.
        let lambda = |key: &str| Value::Host(HostRef::new(HostKind::Callback, key));
        let supplier = lambda("@probe:one");
        let answer = host
            .invoke(
                &register,
                &[
                    custom.clone(),
                    host_ids::identifier("probe", "lambda"),
                    supplier.clone(),
                ],
            )
            .unwrap();
        assert_eq!(answer, supplier);
        assert!(host.is_current_registration(&custom, &supplier));
        assert!(!host.is_current_registration(&custom, &lambda("@probe:one")));
        assert!(!host.is_current_registration(&custom, &first));
    }

    #[test]
    fn register_for_holder_keeps_registry_id_value_and_forgery_separate() {
        let mut host = StdHost::new();
        let registry = crate::runtime::host_registry::registry("minecraft:item");
        let id = crate::runtime::host_ids::identifier("demo", "item");
        let holder = host
            .invoke(
                &method(
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[registry, id, Value::Ref(Some("value".into()))],
            )
            .unwrap();
        assert!(
            matches!(&holder, Value::Host(handle) if handle.kind() == HostKind::RegistryHolder)
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "getRegisteredName".into(),
                    descriptor: "()Ljava/lang/String;".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("demo:item".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "value".into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("value".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "isBound".into(),
                    descriptor: "()Z".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Int(1)
        );
        assert!(matches!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "is".into(),
                    descriptor: "(Lnet/minecraft/resources/Identifier;)Z".into(),
                },
                &holder,
                &[crate::runtime::host_ids::identifier("demo", "item")],
            )
            .unwrap(),
            Value::Int(1)
        ));
    }

    /// puzzleslib's `LazyHolder` finds its value by `getOrThrow` (easyanvils' menu type): the
    /// entry this run registered, never a holder for one the host did not see.
    #[test]
    fn get_or_throw_answers_only_an_entry_the_run_registered() {
        let mut host = StdHost::with_counted_history();
        let menus = crate::runtime::host_registry::registry("minecraft:menu");
        let get = method(
            "getOrThrow",
            "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;",
        );
        let key = host_ids::resource_key_named("minecraft:menu", "easyanvils:anvil");
        let value = Value::Ref(Some("menu".into()));

        // Not registered yet: the call is counted and its result is no holder.
        let unknown = host
            .invoke_instance(&get, &menus, std::slice::from_ref(&key))
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), 1);
        assert!(!matches!(&unknown, Value::Host(h) if h.kind() == HostKind::RegistryHolder));

        host.record_observed_registry("minecraft:menu", "easyanvils:anvil".into(), value.clone());
        let holder = host.invoke_instance(&get, &menus, &[key]).unwrap();
        let mut read = |name: &str, descriptor: &str| {
            host.invoke_instance(
                &MethodRef {
                    owner: OWNER.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
                &holder,
                &[],
            )
            .unwrap()
        };
        assert_eq!(read("isBound", "()Z"), Value::Int(1));
        assert_eq!(read("value", "()Ljava/lang/Object;"), value);
        assert_eq!(host.unknown_host_call_count(), 1);

        // A key of another registry names no entry of this one.
        let other = host_ids::resource_key_named("minecraft:item", "easyanvils:anvil");
        host.invoke_instance(&get, &menus, &[other]).unwrap();
        assert_eq!(host.unknown_host_call_count(), 2);
    }

    fn reference_row(label: &str, holder: &Value) -> String {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let mut call = |name: &str, descriptor: &str| {
            host.invoke_instance(
                &MethodRef {
                    owner: OWNER.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
                holder,
                &[],
            )
        };
        let key = call("key", "()Lnet/minecraft/resources/ResourceKey;").unwrap();
        let name = call("getRegisteredName", "()Ljava/lang/String;").unwrap();
        let optional = call("unwrapKey", "()Ljava/util/Optional;").unwrap();
        let either = call("unwrap", "()Lcom/mojang/datafixers/util/Either;").unwrap();
        let value = call("value", "()Ljava/lang/Object;");
        let bound = match call("isBound", "()Z").unwrap() {
            Value::Int(0) => false,
            Value::Int(1) => true,
            other => panic!("unexpected isBound result: {other:?}"),
        };
        let mut text = |value: &Value| exact_text(&mut host, value).unwrap().unwrap();
        let value = match value {
            Ok(value) => format!("OK:{}", text(&value)),
            Err(NativeError::UncaughtException {
                class,
                message: Some(message),
                ..
            }) => format!("THROW:{}:{message}", class.replace('/', ".")),
            Err(error) => panic!("unexpected value failure: {error:?}"),
        };
        format!(
            "{label}|{}|{}|{}|{}|{value}|{bound}|{}",
            text(&key),
            text(&name),
            text(&optional),
            text(&either),
            text(holder)
        )
    }

    #[test]
    fn nonintrusive_holder_snapshots_match_java_25() {
        // Use independent states. The host has no per-instance freeze transition
        // and these constructors neither select nor run a Fabric mixin.
        let registry =
            crate::runtime::host_registry::built_registry(crate::runtime::host_registry::MAPPED, "demo:registry");
        let key = host_ids::resource_key_named("demo:registry", "demo:item");
        let id = host_ids::identifier("demo", "item");
        let value = Value::Ref(Some("value".into()));

        // Only built-ins have modelled registry toString. Supply the stable
        // demo owner's display text as input to the standalone constructor.
        // The holder still has to throw and format its own exception.
        let root = registry_key_for_registry(&registry).unwrap();
        let root = StdHost::new().modelled_to_string(&root).unwrap();
        let owner = Value::Ref(Some(format!("Registry[{root} (Stable)]")));
        let before = reference_from_key(&key, Value::Ref(None), false, owner).unwrap();
        let after = make_for_key(&registry, &key, &value, true).unwrap();
        let sync = make_for_identifier(&registry, &id, &value, true).unwrap();

        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let fixture = "tests/fixtures/holder_reference/java25.txt";
        let path = [
            manifest.join(fixture),
            manifest.join("../crates/horizon-native-java").join(fixture),
        ]
        .into_iter()
        .find(|path| path.is_file())
        .expect("Java 25 holder oracle in the crate or its vendored runtime");
        let oracle = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            oracle.lines().collect::<Vec<_>>(),
            [
                reference_row("before", &before),
                reference_row("after", &after),
                reference_row("fabric-sync", &sync),
            ]
        );
    }

    #[test]
    fn synthetic_item_registration_is_bound_with_sync_metadata() {
        let mut host = StdHost::new()
            .with_run_loader(crate::runtime::class_precedence::RunLoader::Fabric)
            .with_mod("fabric-registry-sync-v0", "8.0.4");
        let holder = host
            .invoke(
                &method(
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[
                    crate::runtime::host_registry::registry("minecraft:item"),
                    crate::runtime::host_ids::identifier("demo", "item"),
                    Value::Ref(Some("value".into())),
                ],
            )
            .unwrap();
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "value".into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("value".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "isBound".into(),
                    descriptor: "()Z".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn synthetic_item_registration_is_bound_without_sync_metadata() {
        let mut host = StdHost::new().with_run_loader(crate::runtime::class_precedence::RunLoader::Fabric);
        let holder = host
            .invoke(
                &method(
                    "registerForHolder",
                    "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                ),
                &[
                    crate::runtime::host_registry::registry("minecraft:item"),
                    crate::runtime::host_ids::identifier("demo", "item"),
                    Value::Ref(Some("value".into())),
                ],
            )
            .unwrap();
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "isBound".into(),
                    descriptor: "()Z".into(),
                },
                &holder,
                &[],
            )
            .unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn direct_holder_answers_unregistered_facts_without_an_invented_id() {
        let mut host = StdHost::new();
        let value = Value::Ref(Some("effect".into()));
        let direct = host
            .invoke(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "direct".into(),
                    descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                },
                std::slice::from_ref(&value),
            )
            .unwrap();
        assert!(matches!(
            &direct,
            Value::Host(handle) if handle.kind() == HostKind::DirectHolder
        ));
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "getRegisteredName".into(),
                    descriptor: "()Ljava/lang/String;".into(),
                },
                &direct,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("[unregistered]".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "value".into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                },
                &direct,
                &[],
            )
            .unwrap(),
            value
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "kind".into(),
                    descriptor: "()Lnet/minecraft/core/Holder$Kind;".into(),
                },
                &direct,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("enum/net/minecraft/core/Holder$Kind/DIRECT".into()))
        );
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn changed_block_rows_stop_recipe_holder_resolution() {
        let mut host = StdHost::new();
        let block = holder(
            crate::runtime::host_ids::registry_key_of("minecraft:block"),
            crate::runtime::host_ids::identifier("minecraft", "stone"),
            crate::runtime::game_object::server_value("game/block/minecraft:stone".into()),
            true,
            true,
        );
        let id = crate::runtime::recipe_models::resolve_item_id;
        assert_eq!(id(&host, &block).as_deref(), Some("minecraft:stone"));
        host.note_block_item_map_replaced();
        assert_eq!(id(&host, &block), None);
    }

    #[test]
    fn a_bound_reference_answers_value_and_prints_it() {
        let mut host = StdHost::new();
        let bound = holder(
            crate::runtime::host_ids::registry_key_of("minecraft:item"),
            crate::runtime::host_ids::identifier("demo", "item"),
            Value::Ref(Some("value".into())),
            true,
            false,
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "value".into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                },
                &bound,
                &[],
            )
            .unwrap(),
            Value::Ref(Some("value".into()))
        );
        assert_eq!(
            host.invoke_instance(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "isBound".into(),
                    descriptor: "()Z".into(),
                },
                &bound,
                &[],
            )
            .unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn r11_b1_unbound_holders_carry_unique_serials_and_exact_intrusive_equals() {
        let mut host = StdHost::new();
        let key = crate::runtime::host_ids::resource_key_named("minecraft:item", "demo:foo");
        let other_key = crate::runtime::host_ids::resource_key_named("minecraft:item", "demo:bar");
        let standalone_m = MethodRef {
            owner: OWNER.into(),
            name: "createStandAlone".into(),
            descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
        };
        let intrusive_m = MethodRef {
            owner: OWNER.into(),
            name: "createIntrusive".into(),
            descriptor: "(Lnet/minecraft/core/HolderOwner;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;".into(),
        };

        let s1 = host
            .invoke(&standalone_m, &[Value::Ref(None), key.clone()])
            .unwrap();
        let s2 = host
            .invoke(&standalone_m, &[Value::Ref(None), key])
            .unwrap();
        let s3 = host
            .invoke(&standalone_m, &[Value::Ref(None), other_key])
            .unwrap();
        let i1 = host
            .invoke(
                &intrusive_m,
                &[Value::Ref(None), Value::Ref(Some("v".into()))],
            )
            .unwrap();
        let i2 = host
            .invoke(
                &intrusive_m,
                &[Value::Ref(None), Value::Ref(Some("v".into()))],
            )
            .unwrap();

        let (
            Value::Host(hs1),
            Value::Host(hs2),
            Value::Host(_hs3),
            Value::Host(hi1),
            Value::Host(hi2),
        ) = (&s1, &s2, &s3, &i1, &i2)
        else {
            panic!("expected RegistryHolder handles");
        };
        // Every createStandAlone / createIntrusive call allocates a fresh distinct object.
        assert_eq!(hs1.same_object(hs2), Some(false));
        assert_eq!(hi1.same_object(hi2), Some(false));
        assert!(!is_strongly_reachable(hs1));
        assert!(!is_strongly_reachable(hi1));

        struct DummyNested;
        impl Nested for DummyNested {
            fn hash(&mut self, _: &Value) -> Result<Option<i32>, NativeError> {
                Ok(None)
            }
            fn equals(&mut self, _: &Value, _: &Value) -> Result<Option<bool>, NativeError> {
                Ok(None)
            }
            fn text(&mut self, _: &Value) -> Result<Option<String>, NativeError> {
                Ok(None)
            }
        }
        let mut nested = DummyNested;
        // Self-equality is true.
        assert_eq!(identity_equals(hs1, &s1, &mut nested).unwrap(), Some(true));
        assert_eq!(identity_equals(hi1, &i1, &mut nested).unwrap(), Some(true));
        // Distinct intrusive holders return Some(false) on BOTH Fabric and NeoForge.
        assert_eq!(identity_equals(hi1, &i2, &mut nested).unwrap(), Some(false));
        assert_eq!(identity_equals(hi1, &s1, &mut nested).unwrap(), Some(false));
        assert_eq!(identity_equals(hs1, &i1, &mut nested).unwrap(), Some(false));
        // Distinct standalone holders with the SAME (registry_key, id) stay counted (None)
        // because NeoForge patches equals to compare keys while Fabric inherits Object.equals.
        assert_eq!(identity_equals(hs1, &s2, &mut nested).unwrap(), None);
        // Distinct standalone holders with DIFFERENT keys return Some(false).
        assert_eq!(identity_equals(hs1, &s3, &mut nested).unwrap(), Some(false));
        assert!(host.unknown_host_calls().is_empty());
    }

    #[test]
    fn r12_b1_b3_mod_item_holder_identity_unified_across_all_paths() {
        for loader in [
            crate::runtime::class_precedence::RunLoader::Fabric,
            crate::runtime::class_precedence::RunLoader::NeoForge,
        ] {
            let mut host = StdHost::new().with_run_loader(loader);
            let item_reg = crate::runtime::host_registry::registry("minecraft:item");
            let id1 = crate::runtime::host_ids::identifier("demo", "blade");
            let item1 = Value::Host(HostRef::new(
                HostKind::JarObject,
                "net/minecraft/world/item/Item#9001",
            ));

            // 1. Mod item registered via Registry.registerForHolder: every holder-producing
            //    path must return the exact same canonical HostRef (`same_object == Some(true)`).
            let h_reg = host
                .invoke(
                    &method(
                        "registerForHolder",
                        "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                    ),
                    &[item_reg.clone(), id1.clone(), item1.clone()],
                )
                .unwrap();
            let h_built_in = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/Item".into(),
                        name: "builtInRegistryHolder".into(),
                        descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &item1,
                    &[],
                )
                .unwrap();
            let h_get_opt = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "get".into(),
                        descriptor: "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;"
                            .into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&id1),
                )
                .unwrap();
            let h_get = host
                .invoke_instance(
                    &MethodRef {
                        owner: "java/util/Optional".into(),
                        name: "orElseThrow".into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    },
                    &h_get_opt,
                    &[],
                )
                .unwrap();
            let h_wrap = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "wrapAsHolder".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&item1),
                )
                .unwrap();
            let stack1 =
                crate::runtime::recipe_models::random_new(&mut host, "net/minecraft/world/item/ItemStack")
                    .unwrap();
            host.invoke_instance(
                &MethodRef {
                    owner: "net/minecraft/world/item/ItemStack".into(),
                    name: "<init>".into(),
                    descriptor: "(Lnet/minecraft/world/level/ItemLike;)V".into(),
                },
                &stack1,
                std::slice::from_ref(&item1),
            )
            .unwrap();
            let h_stack = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStack".into(),
                        name: "getItemHolder".into(),
                        descriptor: "()Lnet/minecraft/core/Holder;".into(),
                    },
                    &stack1,
                    &[],
                )
                .unwrap();
            let tpl1 = crate::runtime::recipe_models::random_new(
                &mut host,
                "net/minecraft/world/item/ItemStackTemplate",
            )
            .unwrap();
            host.invoke_instance(
                &MethodRef {
                    owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                    name: "<init>".into(),
                    descriptor: "(Lnet/minecraft/world/item/Item;)V".into(),
                },
                &tpl1,
                std::slice::from_ref(&item1),
            )
            .unwrap();
            let h_tpl = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                        name: "item".into(),
                        descriptor: "()Lnet/minecraft/core/Holder;".into(),
                    },
                    &tpl1,
                    &[],
                )
                .unwrap();
            for (label, got) in [
                ("builtInRegistryHolder", &h_built_in),
                ("Registry.get", &h_get),
                ("Registry.wrapAsHolder", &h_wrap),
                ("ItemStack.getItemHolder", &h_stack),
                ("ItemStackTemplate.item", &h_tpl),
            ] {
                assert_eq!(
                    got, &h_reg,
                    "[{loader:?}] R12 B1: {label} must share exact HostRef with registerForHolder"
                );
            }

            // 2. R12 B3: MappedRegistry.register(ResourceKey, T, RegistrationInfo) must return
            //    the bound Holder$Reference<T> with the exact same identity as all other paths.
            let key2 = crate::runtime::host_ids::resource_key_named("minecraft:item", "demo:wand");
            let item2 = Value::Host(HostRef::new(
                HostKind::JarObject,
                "net/minecraft/world/item/Item#9002",
            ));
            let h_mapped = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/MappedRegistry".into(),
                        name: "register".into(),
                        descriptor: "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;Lnet/minecraft/core/RegistrationInfo;)Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &item_reg,
                    &[
                        key2.clone(),
                        item2.clone(),
                        Value::Ref(Some("registration/stable".into())),
                    ],
                )
                .unwrap();
            assert!(
                matches!(&h_mapped, Value::Host(h) if h.kind() == HostKind::RegistryHolder),
                "[{loader:?}] R12 B3: MappedRegistry.register must return Holder$Reference, got {h_mapped:?}"
            );
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: HOLDER.into(),
                        name: "isBound".into(),
                        descriptor: "()Z".into(),
                    },
                    &h_mapped,
                    &[],
                )
                .unwrap(),
                Value::Int(1)
            );
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: HOLDER.into(),
                        name: "value".into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    },
                    &h_mapped,
                    &[],
                )
                .unwrap(),
                item2
            );
            let h2_built_in = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/Item".into(),
                        name: "builtInRegistryHolder".into(),
                        descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &item2,
                    &[],
                )
                .unwrap();
            let h2_get_opt = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "get".into(),
                        descriptor: "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
                            .into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&key2),
                )
                .unwrap();
            let h2_get = host
                .invoke_instance(
                    &MethodRef {
                        owner: "java/util/Optional".into(),
                        name: "orElseThrow".into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    },
                    &h2_get_opt,
                    &[],
                )
                .unwrap();
            let h2_wrap = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "wrapAsHolder".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&item2),
                )
                .unwrap();
            assert_eq!(h2_built_in, h_mapped);
            assert_eq!(h2_get, h_mapped);
            assert_eq!(h2_wrap, h_mapped);

            // 3. Vanilla Items.STONE stays unified with game_owned = true across all paths.
            let stone = crate::runtime::game_object::server_value("game/item/minecraft:stone".into());
            let stone_id = crate::runtime::host_ids::identifier("minecraft", "stone");
            let stone_bi = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/Item".into(),
                        name: "builtInRegistryHolder".into(),
                        descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &stone,
                    &[],
                )
                .unwrap();
            let stone_wrap = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "wrapAsHolder".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&stone),
                )
                .unwrap();
            let stone_get_opt = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/core/Registry".into(),
                        name: "get".into(),
                        descriptor: "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;"
                            .into(),
                    },
                    &item_reg,
                    std::slice::from_ref(&stone_id),
                )
                .unwrap();
            let stone_get = host
                .invoke_instance(
                    &MethodRef {
                        owner: "java/util/Optional".into(),
                        name: "orElseThrow".into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    },
                    &stone_get_opt,
                    &[],
                )
                .unwrap();
            assert_eq!(stone_bi, stone_wrap);
            assert_eq!(stone_bi, stone_get);
            assert!(
                host.unknown_host_calls().is_empty(),
                "[{loader:?}] unexpected counts: {:?}",
                host.unknown_host_calls()
            );
        }
    }

    #[test]
    fn r13_b1_b2_item_stack_template_and_stack_count_non_canonical_and_extra_overloads() {
        for loader in [
            crate::runtime::class_precedence::RunLoader::Fabric,
            crate::runtime::class_precedence::RunLoader::NeoForge,
        ] {
            let mut host = StdHost::new().with_run_loader(loader);
            let stone = crate::runtime::game_object::server_value("game/item/minecraft:stone".into());
            let air = crate::runtime::game_object::server_value("game/item/minecraft:air".into());
            let stone_key =
                crate::runtime::host_ids::resource_key_named("minecraft:item", "minecraft:stone");
            let air_key = crate::runtime::host_ids::resource_key_named("minecraft:item", "minecraft:air");
            let empty_patch = crate::runtime::recipe_models::empty_patch();
            let stone_bound = item_holder_for_id(&host, "minecraft:stone");

            let standalone = host
                .invoke(
                    &MethodRef {
                        owner: OWNER.into(),
                        name: "createStandAlone".into(),
                        descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &[Value::Ref(None), stone_key],
                )
                .unwrap();
            let standalone_air = host
                .invoke(
                    &MethodRef {
                        owner: OWNER.into(),
                        name: "createStandAlone".into(),
                        descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &[Value::Ref(None), air_key],
                )
                .unwrap();
            let intrusive = host
                .invoke(
                    &MethodRef {
                        owner: OWNER.into(),
                        name: "createIntrusive".into(),
                        descriptor: "(Lnet/minecraft/core/HolderOwner;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &[Value::Ref(None), stone.clone()],
                )
                .unwrap();
            let direct = host
                .invoke(
                    &MethodRef {
                        owner: HOLDER.into(),
                        name: "direct".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    std::slice::from_ref(&stone),
                )
                .unwrap();
            let direct_air = host
                .invoke(
                    &MethodRef {
                        owner: HOLDER.into(),
                        name: "direct".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    std::slice::from_ref(&air),
                )
                .unwrap();

            // resolve_item_id must reject unbound references and DirectHolder.
            assert_eq!(
                crate::runtime::recipe_models::resolve_item_id(&host, &standalone),
                None
            );
            assert_eq!(
                crate::runtime::recipe_models::resolve_item_id(&host, &intrusive),
                None
            );
            assert_eq!(crate::runtime::recipe_models::resolve_item_id(&host, &direct), None);
            assert_eq!(
                crate::runtime::recipe_models::resolve_item_id(&host, &stone_bound).as_deref(),
                Some("minecraft:stone")
            );

            // 1. Narrow main case succeeds cleanly (0 unknowns): bound canonical minecraft:item
            // Holder$Reference + non-null EMPTY patch.
            let tpl_main = crate::runtime::recipe_models::random_new(
                &mut host,
                "net/minecraft/world/item/ItemStackTemplate",
            )
            .unwrap();
            host.invoke_instance(
                &MethodRef {
                    owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                    name: "<init>".into(),
                    descriptor: "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V".into(),
                },
                &tpl_main,
                &[stone_bound.clone(), Value::Int(2), empty_patch.clone()],
            )
            .unwrap();
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                        name: "item".into(),
                        descriptor: "()Lnet/minecraft/core/Holder;".into(),
                    },
                    &tpl_main,
                    &[],
                )
                .unwrap(),
                stone_bound
            );
            assert!(
                host.unknown_host_calls().is_empty(),
                "[{loader:?}] main case counted unexpectedly: {:?}",
                host.unknown_host_calls()
            );

            // Bound canonical AIR or count == 0 still throws exact IllegalStateException.
            let air_bound = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/Item".into(),
                        name: "builtInRegistryHolder".into(),
                        descriptor: "()Lnet/minecraft/core/Holder$Reference;".into(),
                    },
                    &air,
                    &[],
                )
                .unwrap();
            let tpl_air = crate::runtime::recipe_models::random_new(
                &mut host,
                "net/minecraft/world/item/ItemStackTemplate",
            )
            .unwrap();
            let air_err = host
                .invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                        name: "<init>".into(),
                        descriptor: "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V".into(),
                    },
                    &tpl_air,
                    &[air_bound, Value::Int(1), empty_patch.clone()],
                )
                .unwrap_err();
            assert!(
                matches!(
                    &air_err,
                    NativeError::UncaughtException { class, message: Some(msg), .. }
                    if class == "java/lang/IllegalStateException" && msg == "Item must be non-empty"
                ),
                "[{loader:?}] bound AIR expected ISE, got {air_err:?}"
            );

            // ItemStack.is(Holder) compares by identity (false for standalone/direct).
            let stone_stack =
                crate::runtime::recipe_models::random_new(&mut host, "net/minecraft/world/item/ItemStack")
                    .unwrap();
            host.invoke_instance(
                &MethodRef {
                    owner: "net/minecraft/world/item/ItemStack".into(),
                    name: "<init>".into(),
                    descriptor: "(Lnet/minecraft/world/level/ItemLike;)V".into(),
                },
                &stone_stack,
                std::slice::from_ref(&stone),
            )
            .unwrap();
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStack".into(),
                        name: "is".into(),
                        descriptor: "(Lnet/minecraft/core/Holder;)Z".into(),
                    },
                    &stone_stack,
                    std::slice::from_ref(&stone_bound),
                )
                .unwrap(),
                Value::Int(1)
            );
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStack".into(),
                        name: "is".into(),
                        descriptor: "(Lnet/minecraft/core/Holder;)Z".into(),
                    },
                    &stone_stack,
                    std::slice::from_ref(&standalone),
                )
                .unwrap(),
                Value::Int(0)
            );
            assert_eq!(
                host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStack".into(),
                        name: "is".into(),
                        descriptor: "(Lnet/minecraft/core/Holder;)Z".into(),
                    },
                    &stone_stack,
                    std::slice::from_ref(&direct),
                )
                .unwrap(),
                Value::Int(0)
            );
            assert!(
                host.unknown_host_calls().is_empty(),
                "[{loader:?}] unexpected counts before non-canonical cases: {:?}",
                host.unknown_host_calls()
            );

            // 2. Round 13 B1/B2: direct holders (stone, AIR, null), unbound standalone/intrusive
            // holders, null patch, null item/holder, and NeoForge's 4 extra ItemStackTemplate
            // constructors MUST ALL BE COUNTED (no hand-written exception, no stored row).
            let direct_null = host
                .invoke(
                    &MethodRef {
                        owner: HOLDER.into(),
                        name: "direct".into(),
                        descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                    },
                    &[Value::Ref(None)],
                )
                .unwrap();
            let tpl_counted_cases: Vec<(&str, &str, Vec<Value>)> = vec![
                (
                    "direct(stone)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![direct.clone(), Value::Int(1), empty_patch.clone()],
                ),
                (
                    "direct(AIR)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![direct_air.clone(), Value::Int(1), empty_patch.clone()],
                ),
                (
                    "direct(null)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![direct_null, Value::Int(1), empty_patch.clone()],
                ),
                (
                    "standalone(stone)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![standalone.clone(), Value::Int(1), empty_patch.clone()],
                ),
                (
                    "standalone(AIR)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![standalone_air.clone(), Value::Int(1), empty_patch.clone()],
                ),
                (
                    "intrusive(stone)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![intrusive.clone(), Value::Int(1), empty_patch.clone()],
                ),
                (
                    "null patch (Holder,int,Patch)",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![stone_bound.clone(), Value::Int(1), Value::Ref(None)],
                ),
                (
                    "null patch (Item,Patch)",
                    "(Lnet/minecraft/world/item/Item;Lnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![stone.clone(), Value::Ref(None)],
                ),
                (
                    "null item (Item)",
                    "(Lnet/minecraft/world/item/Item;)V",
                    vec![Value::Ref(None)],
                ),
                // NeoForge's 4 extra constructors on ItemStackTemplate:
                (
                    "NeoForge (Item,int,Patch)",
                    "(Lnet/minecraft/world/item/Item;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![stone.clone(), Value::Int(2), empty_patch.clone()],
                ),
                (
                    "NeoForge (Holder)",
                    "(Lnet/minecraft/core/Holder;)V",
                    vec![stone_bound.clone()],
                ),
                (
                    "NeoForge (Holder,int)",
                    "(Lnet/minecraft/core/Holder;I)V",
                    vec![stone_bound.clone(), Value::Int(2)],
                ),
                (
                    "NeoForge (Holder,Patch)",
                    "(Lnet/minecraft/core/Holder;Lnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![stone_bound.clone(), empty_patch.clone()],
                ),
            ];
            for (label, desc, args) in tpl_counted_cases {
                let before = host.unknown_host_call_count();
                let tpl = crate::runtime::recipe_models::random_new(
                    &mut host,
                    "net/minecraft/world/item/ItemStackTemplate",
                )
                .unwrap();
                let res = host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStackTemplate".into(),
                        name: "<init>".into(),
                        descriptor: desc.into(),
                    },
                    &tpl,
                    &args,
                );
                assert!(
                    res.is_ok(),
                    "[{loader:?}] ItemStackTemplate({label}) must be counted, not throw hand-written {res:?}"
                );
                assert_eq!(
                    host.unknown_host_call_count(),
                    before + 1,
                    "[{loader:?}] ItemStackTemplate({label}) must increment unknown_host_call_count"
                );
                let Value::Host(h) = &tpl else {
                    panic!("expected host handle");
                };
                assert!(
                    !host.recipes.templates.contains_key(h.key()),
                    "[{loader:?}] ItemStackTemplate({label}) must not store template state"
                );
            }

            // 3. Round 13 B1/B2: ItemStack(Holder, ...) counts standalone, intrusive, direct,
            // null holder, and null patch without hand-written exceptions.
            let stack_counted_cases: Vec<(&str, &str, Vec<Value>)> = vec![
                (
                    "standalone",
                    "(Lnet/minecraft/core/Holder;)V",
                    vec![standalone.clone()],
                ),
                (
                    "intrusive",
                    "(Lnet/minecraft/core/Holder;)V",
                    vec![intrusive.clone()],
                ),
                (
                    "direct",
                    "(Lnet/minecraft/core/Holder;)V",
                    vec![direct.clone()],
                ),
                (
                    "null holder",
                    "(Lnet/minecraft/core/Holder;)V",
                    vec![Value::Ref(None)],
                ),
                (
                    "null patch",
                    "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V",
                    vec![stone_bound.clone(), Value::Int(1), Value::Ref(None)],
                ),
            ];
            for (label, desc, args) in stack_counted_cases {
                let before = host.unknown_host_call_count();
                let st = crate::runtime::recipe_models::random_new(
                    &mut host,
                    "net/minecraft/world/item/ItemStack",
                )
                .unwrap();
                let res = host.invoke_instance(
                    &MethodRef {
                        owner: "net/minecraft/world/item/ItemStack".into(),
                        name: "<init>".into(),
                        descriptor: desc.into(),
                    },
                    &st,
                    &args,
                );
                assert!(
                    res.is_ok(),
                    "[{loader:?}] ItemStack({label}) must be counted, not throw hand-written {res:?}"
                );
                assert_eq!(
                    host.unknown_host_call_count(),
                    before + 1,
                    "[{loader:?}] ItemStack({label}) must increment unknown_host_call_count"
                );
                let Value::Host(h) = &st else {
                    panic!("expected host handle");
                };
                assert!(
                    !host.recipes.stacks.contains_key(h.key()),
                    "[{loader:?}] ItemStack({label}) must not store stack state"
                );
            }
        }
    }

    /// Round 13 B5: NeoForge `DeferredHolder.equals(Holder$Reference)` must be symmetric with
    /// `Holder$Reference.equals(DeferredHolder)`: counted on same-key (never `Some(false)`),
    /// exact `false` on distinct known keys or direct/intrusive/non-holder values.
    #[test]
    fn r13_b5_deferred_holder_equals_reference_is_symmetric() {
        let mut host = StdHost::new().with_run_loader(crate::runtime::class_precedence::RunLoader::NeoForge);
        let item_reg = host_ids::registry_key_of("minecraft:item");
        let stone_id = host_ids::identifier_of_text("minecraft:stone");
        let dirt_id = host_ids::identifier_of_text("minecraft:dirt");
        let stone_key =
            host_ids::resource_key(&item_reg, &stone_id, Some("minecraft:stone".into()));
        let dirt_key = host_ids::resource_key(&item_reg, &dirt_id, Some("minecraft:dirt".into()));

        // Mint two distinct DeferredHolders for stone and one for dirt via DeferredRegister.
        let dr = host
            .invoke(
                &MethodRef {
                    owner: "net/neoforged/neoforge/registries/DeferredRegister".into(),
                    name: "create".into(),
                    descriptor: "(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredRegister;".into(),
                },
                &[item_reg.clone(), Value::Ref(Some("minecraft".into()))],
            )
            .unwrap();
        let dh_stone = host
            .invoke_instance(
                &MethodRef {
                    owner: "net/neoforged/neoforge/registries/DeferredRegister".into(),
                    name: "register".into(),
                    descriptor: "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;".into(),
                },
                &dr,
                &[Value::Ref(Some("stone".into())), Value::Ref(None)],
            )
            .unwrap();
        let dh_stone_2 = host
            .invoke_instance(
                &MethodRef {
                    owner: "net/neoforged/neoforge/registries/DeferredRegister".into(),
                    name: "register".into(),
                    descriptor: "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;".into(),
                },
                &dr,
                &[Value::Ref(Some("stone".into())), Value::Ref(None)],
            )
            .unwrap();
        let dh_dirt = host
            .invoke_instance(
                &MethodRef {
                    owner: "net/neoforged/neoforge/registries/DeferredRegister".into(),
                    name: "register".into(),
                    descriptor: "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;".into(),
                },
                &dr,
                &[Value::Ref(Some("dirt".into())), Value::Ref(None)],
            )
            .unwrap();

        let ref_stone = host
            .invoke(
                &MethodRef {
                    owner: OWNER.into(),
                    name: "createStandAlone".into(),
                    descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
                },
                &[Value::Ref(None), stone_key],
            )
            .unwrap();
        let ref_dirt = host
            .invoke(
                &MethodRef {
                    owner: OWNER.into(),
                    name: "createStandAlone".into(),
                    descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
                },
                &[Value::Ref(None), dirt_key],
            )
            .unwrap();
        let direct_stone = host
            .invoke(
                &MethodRef {
                    owner: HOLDER.into(),
                    name: "direct".into(),
                    descriptor: "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;".into(),
                },
                &[Value::Ref(Some("stone".into()))],
            )
            .unwrap();
        let intrusive = host
            .invoke(
                &MethodRef {
                    owner: OWNER.into(),
                    name: "createIntrusive".into(),
                    descriptor: "(Lnet/minecraft/core/HolderOwner;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;".into(),
                },
                &[Value::Ref(None), Value::Ref(Some("stone".into()))],
            )
            .unwrap();

        let eq = MethodRef {
            owner: "java/lang/Object".into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };

        // Reflexive: true, 0 counts.
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, std::slice::from_ref(&dh_stone))
                .unwrap(),
            Value::Int(1)
        );
        // Distinct keys (symmetric): false, 0 counts.
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, std::slice::from_ref(&dh_dirt))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, std::slice::from_ref(&ref_dirt))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &ref_dirt, std::slice::from_ref(&dh_stone))
                .unwrap(),
            Value::Int(0)
        );
        // Direct / intrusive / null / non-holder (symmetric): false, 0 counts.
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, std::slice::from_ref(&direct_stone))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &direct_stone, std::slice::from_ref(&dh_stone))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, std::slice::from_ref(&intrusive))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &intrusive, std::slice::from_ref(&dh_stone))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            host.invoke_instance(&eq, &dh_stone, &[Value::Ref(None)])
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(host.unknown_host_call_count(), 0);

        // Same key across DeferredHolder <-> Holder$Reference and distinct DeferredHolder <-> DeferredHolder:
        // MUST be counted symmetrically (never silent `false`).
        for (label, lhs, rhs) in [
            ("dh.equals(hRef)", &dh_stone, &ref_stone),
            ("hRef.equals(dh)", &ref_stone, &dh_stone),
            ("dh1.equals(dh2)", &dh_stone, &dh_stone_2),
            ("dh2.equals(dh1)", &dh_stone_2, &dh_stone),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.invoke_instance(&eq, lhs, std::slice::from_ref(rhs));
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "B5: {label} for same key must be counted symmetrically"
            );
        }
    }

    /// Round 14 BL3: `ItemStackTemplate.components()` is the record accessor of the field the
    /// canonical constructor stored verbatim (MC 26.3 `putfield components`), so it answers the
    /// very patch object the mod passed, the same object on every call, and `withCount` carries
    /// it (`new ItemStackTemplate(item, count, this.components)`). Round 13 allocated a fresh
    /// `recipe-patch/N` per call (`c1 == c2` false, `c1 == passed` false, 0 counts).
    #[test]
    fn r14_bl3_item_stack_template_components_keep_identity() {
        const TEMPLATE: &str = "net/minecraft/world/item/ItemStackTemplate";
        let components = MethodRef {
            owner: TEMPLATE.into(),
            name: "components".into(),
            descriptor: "()Lnet/minecraft/core/component/DataComponentPatch;".into(),
        };
        let with_count = MethodRef {
            owner: TEMPLATE.into(),
            name: "withCount".into(),
            descriptor: "(I)Lnet/minecraft/world/item/ItemStackTemplate;".into(),
        };
        let mut host = StdHost::new();
        let stone_bound = item_holder_for_id(&host, "minecraft:stone");
        let mut contents = crate::runtime::recipe_models::ComponentPatch::default();
        contents
            .entries
            .insert("minecraft:max_stack_size".into(), Some(Value::Int(16)));
        let passed = host.recipes.alloc_patch(contents.clone());
        let tpl = crate::runtime::recipe_models::random_new(&mut host, TEMPLATE).unwrap();
        host.invoke_instance(
            &MethodRef {
                owner: TEMPLATE.into(),
                name: "<init>".into(),
                descriptor: "(Lnet/minecraft/core/Holder;ILnet/minecraft/core/component/DataComponentPatch;)V".into(),
            },
            &tpl,
            &[stone_bound, Value::Int(1), passed.clone()],
        )
        .unwrap();
        let c1 = host.invoke_instance(&components, &tpl, &[]).unwrap();
        let c2 = host.invoke_instance(&components, &tpl, &[]).unwrap();
        assert_eq!(c1, passed, "components() == the patch the mod passed");
        assert_eq!(c2, c1, "components() == components()");
        let tpl3 = host
            .invoke_instance(&with_count, &tpl, &[Value::Int(3)])
            .unwrap();
        assert_ne!(tpl3, tpl);
        assert_eq!(
            host.invoke_instance(&components, &tpl3, &[]).unwrap(),
            passed,
            "withCount keeps this.components"
        );

        // A template the host built from decoded contents: one handle, kept for every call,
        // and the one `withCount` carries.
        let decoded = host
            .recipes
            .alloc_template(crate::runtime::recipe_models::TemplateData::bound(
                "minecraft:stone".into(),
                1,
                contents,
            ));
        let d1 = host.invoke_instance(&components, &decoded, &[]).unwrap();
        let d2 = host.invoke_instance(&components, &decoded, &[]).unwrap();
        assert_eq!(d1, d2);
        let decoded2 = host
            .invoke_instance(&with_count, &decoded, &[Value::Int(2)])
            .unwrap();
        assert_eq!(
            host.invoke_instance(&components, &decoded2, &[]).unwrap(),
            d1
        );
        assert!(
            host.unknown_host_calls().is_empty(),
            "{:?}",
            host.unknown_host_calls()
        );
    }

    /// Round 14 NB2: a `DeferredHolder`/`Holder$Reference` `equals` answers `false` from keys only
    /// when both keys are *named* and differ (`ResourceKey.create` interns, so distinct named keys
    /// are distinct objects). A key whose registry the host couldn't name may be the very key on
    /// the other side under another representation: counted. Round 13 compared the `Value`s.
    #[test]
    fn r14_nb2_holder_equals_answers_false_only_for_named_keys() {
        let named_stone = host_ids::resource_key_named("minecraft:item", "minecraft:stone");
        let named_dirt = host_ids::resource_key_named("minecraft:item", "minecraft:dirt");
        let unnamed_stone = host_ids::resource_key(
            &Value::Ref(Some("demo/UnresolvedRegistry".into())),
            &host_ids::identifier_of_text("minecraft:stone"),
            Some("minecraft:stone".into()),
        );
        assert!(host_ids::resource_key_parts(&unnamed_stone).is_none());
        assert!(host_ids::named_keys_differ(&named_stone, &named_dirt));
        assert!(!host_ids::named_keys_differ(&named_stone, &named_stone));
        assert!(!host_ids::named_keys_differ(&named_stone, &unnamed_stone));
        assert!(!host_ids::named_keys_differ(&unnamed_stone, &named_dirt));

        let mut host = StdHost::new().with_run_loader(crate::runtime::class_precedence::RunLoader::NeoForge);
        let item_registry = host_ids::registry_key_of("minecraft:item");
        let (dh_named_dirt, _) = host.new_holder(
            "demo:items",
            false,
            Some((
                item_registry.clone(),
                host_ids::identifier_of_text("minecraft:dirt"),
            )),
        );
        let (dh_unnamed_stone, _) = host.new_holder(
            "demo:unresolved",
            false,
            Some((
                Value::Ref(Some("demo/UnresolvedRegistry".into())),
                host_ids::identifier_of_text("minecraft:stone"),
            )),
        );
        let ref_stone = host
            .invoke(
                &MethodRef {
                    owner: OWNER.into(),
                    name: "createStandAlone".into(),
                    descriptor: "(Lnet/minecraft/core/HolderOwner;Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/core/Holder$Reference;".into(),
                },
                &[Value::Ref(None), named_stone],
            )
            .unwrap();
        let eq = MethodRef {
            owner: "java/lang/Object".into(),
            name: "equals".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
        };
        // Named and distinct: still exactly `false`.
        assert_eq!(
            host.invoke_instance(&eq, &dh_named_dirt, std::slice::from_ref(&ref_stone))
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(host.unknown_host_call_count(), 0);
        for (label, lhs, rhs) in [
            (
                "unnamed dh.equals(named hRef)",
                &dh_unnamed_stone,
                &ref_stone,
            ),
            (
                "named hRef.equals(unnamed dh)",
                &ref_stone,
                &dh_unnamed_stone,
            ),
            (
                "unnamed dh.equals(named dh)",
                &dh_unnamed_stone,
                &dh_named_dirt,
            ),
            (
                "named dh.equals(unnamed dh)",
                &dh_named_dirt,
                &dh_unnamed_stone,
            ),
        ] {
            let before = host.unknown_host_call_count();
            let _ = host.invoke_instance(&eq, lhs, std::slice::from_ref(rhs));
            assert_eq!(
                host.unknown_host_call_count(),
                before + 1,
                "NB2: {label} must be counted"
            );
        }
    }

    #[test]
    fn bf5_item_holder_kept_refuses_incomplete_item_subclass_and_items_air_mixin() {
        use crate::runtime::mixin_handlers::testing::javac;
        use crate::runtime::{ClassFile, GameMixins, Selection};
        use std::collections::{BTreeMap, BTreeSet};

        const POTION_ITEM: &str = "net/minecraft/world/item/PotionItem";
        const ITEMS: &str = "net/minecraft/world/item/Items";
        let Some(files) = javac(
            "host-registry-holder-bf5",
            &[
                (
                    "net/minecraft/world/item/Item.java",
                    "package net.minecraft.world.item; public class Item {}",
                ),
                (
                    "net/minecraft/world/item/PotionItem.java",
                    "package net.minecraft.world.item; public class PotionItem extends Item { public void use() {} }",
                ),
                (
                    "net/minecraft/world/item/Items.java",
                    "package net.minecraft.world.item; public class Items { public static final Item AIR = null; }",
                ),
                (
                    "demo/Bf5Mixins.java",
                    r#"package demo;
                    import org.spongepowered.asm.mixin.*;
                    import org.spongepowered.asm.mixin.injection.*;
                    import org.spongepowered.asm.mixin.injection.callback.*;
                    @Mixin(targets = "net.minecraft.world.item.PotionItem")
                    class CleanPotionUse {
                        @Inject(method = "use", at = @At("HEAD"))
                        private void h(CallbackInfo ci) {}
                    }
                    @Mixin(targets = "net.minecraft.world.item.Items")
                    class ItemsClinitAir {
                        @Shadow @Mutable @Final public static net.minecraft.world.item.Item AIR;
                        @Inject(method = "<clinit>", at = @At("TAIL"))
                        private static void h(CallbackInfo ci) { AIR = null; }
                    }"#,
                ),
            ],
        ) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = files
            .into_iter()
            .map(|(n, b)| (n, ClassFile::parse(&b).unwrap()))
            .collect();
        let select = |mixins: &[(&str, &str)]| {
            let rows: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(m, t)| ((*m).to_owned(), [(*t).to_owned()].into()))
                .collect();
            Selection::build(&rows, vec![], &|k| classes.get(k))
        };

        // Negative twin: complete selection with unrelated PotionItem hook keeps item_holder_kept.
        let mut clean = StdHost::new();
        clean.install_game_mixins(GameMixins::Selected(
            select(&[("demo/CleanPotionUse", POTION_ITEM)]).into(),
        ));
        assert!(clean.item_holder_kept());

        // Offending 1 (reviewer's smallest input): PotionItem in selection.incomplete must refuse.
        let mut incomplete_potion = select(&[]);
        incomplete_potion.mark_incomplete(&[POTION_ITEM.to_owned()].into());
        let mut host_inc = StdHost::new();
        host_inc.install_game_mixins(GameMixins::Selected(incomplete_potion.into()));
        assert!(
            !host_inc.item_holder_kept(),
            "incomplete net/minecraft/world/item/PotionItem must close item_holder_kept"
        );

        // Offending 2 (second of same kind): Mixin replacing Items.AIR must refuse.
        let mut host_air = StdHost::new();
        host_air.install_game_mixins(GameMixins::Selected(
            select(&[("demo/ItemsClinitAir", ITEMS)]).into(),
        ));
        assert!(
            !host_air.item_holder_kept(),
            "Mixin modifying Items.AIR must close item_holder_kept"
        );
    }
}
