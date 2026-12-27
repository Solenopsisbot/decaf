//! Pure Minecraft 26.3 `SoundEvent` values.
//!
//! The factories allocate a record containing an Identifier and an optional
//! fixed range.  The value is represented as a GameValue handle so record
//! equality is by those fields while distinct factory calls remain distinct
//! for identity operations.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::helper_mixins::{BINDER, BUILD_PINS, Pin};
use crate::runtime::{Host, HostRef, MethodRef, NativeError, StdHost, Value, expect_float};

const PREFIX: &str = "sound-event/";
const VARIABLE: &str = "variable";
static NEXT_SOUND_EVENT: AtomicU64 = AtomicU64::new(0);

fn key(location: &str, fixed: Option<f32>) -> String {
    let range = fixed.map_or(VARIABLE.to_owned(), |value| {
        let bits = if value.is_nan() {
            f32::NAN.to_bits()
        } else {
            value.to_bits()
        };
        format!("fixed:{bits:08x}")
    });
    format!(
        "{PREFIX}{location}/{range}#{}",
        NEXT_SOUND_EVENT.fetch_add(1, Ordering::Relaxed)
    )
}

pub(crate) fn parse(key: &str) -> Option<(&str, Option<f32>)> {
    let rest = key.strip_prefix(PREFIX)?;
    let rest = rest.rsplit_once('#')?.0;
    let (location, range) = rest.rsplit_once('/')?;
    let fixed = if range == VARIABLE {
        None
    } else {
        let bits = u32::from_str_radix(range.strip_prefix("fixed:")?, 16).ok()?;
        Some(f32::from_bits(bits))
    };
    Some((location, fixed))
}

pub(crate) fn equals_keys(left: &str, right: &str) -> Option<bool> {
    let (left_location, left_range) = parse(left)?;
    let (right_location, right_range) = parse(right)?;
    Some(
        left_location == right_location
            && match (left_range, right_range) {
                (None, None) => true,
                (Some(a), Some(b)) => a.to_bits() == b.to_bits(),
                _ => false,
            },
    )
}

pub(crate) fn to_string(key: &str) -> Option<String> {
    let (location, fixed) = parse(key)?;
    Some(format!(
        "SoundEvent[location={location}, fixedRange={}]",
        fixed.map_or_else(
            || "Optional.empty".to_owned(),
            |value| format!("Optional[{}]", crate::runtime::format_java_float32(value as f64))
        )
    ))
}

pub(crate) fn hash_code(key: &str) -> Option<i32> {
    let (location, fixed) = parse(key)?;
    let location_hash = location.split_once(':').map_or_else(
        || crate::runtime::stable_hash(location),
        |(namespace, path)| {
            crate::runtime::stable_hash(namespace)
                .wrapping_mul(31)
                .wrapping_add(crate::runtime::stable_hash(path))
        },
    );
    let fixed_hash = fixed.map_or(0, |value| {
        let bits = if value.is_nan() {
            f32::NAN.to_bits()
        } else {
            value.to_bits()
        };
        bits as i32
    });
    Some(location_hash.wrapping_mul(31).wrapping_add(fixed_hash))
}

pub(crate) fn from_value(value: &Value) -> Option<(String, Option<f32>)> {
    let Value::Host(handle) = value else {
        return None;
    };
    if handle.kind() != crate::runtime::host_ref::HostKind::GameValue {
        return None;
    }
    let (location, fixed) = parse(handle.key())?;
    Some((location.to_owned(), fixed))
}

pub(crate) fn construct_record(host: &mut StdHost, r: &MethodRef, args: &[Value]) -> Option<Value> {
    if r.owner != "net/minecraft/sounds/SoundEvent"
        || r.name != "<init>"
        || r.descriptor != "(Lnet/minecraft/resources/Identifier;Ljava/util/Optional;)V"
    {
        return None;
    }
    let location = args
        .first()
        .and_then(|value| crate::runtime::java_identifier::id_text(host, value))?;
    let optional = args.get(1)?;
    if !crate::runtime::is_optional(optional) {
        return None;
    }
    let fixed = match crate::runtime::optional_present(optional) {
        None => None,
        Some(Value::Boxed(crate::runtime::Boxed::Float(bits))) => Some(f32::from_bits(bits)),
        Some(Value::Float(v)) => Some(v as f32),
        Some(_) => return None,
    };
    Some(game_value(key(&location, fixed)))
}

fn game_value(key: String) -> Value {
    crate::runtime::game_object::value(&key).expect("sound-event key is a GameValue")
}

pub(crate) fn static_call(
    host: &mut StdHost,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if r.owner != "net/minecraft/sounds/SoundEvent" {
        return None;
    }
    let location = args
        .first()
        .and_then(|value| crate::runtime::java_identifier::id_text(host, value))?;
    let fixed = match (r.name.as_str(), r.descriptor.as_str()) {
        (
            "createVariableRangeEvent",
            "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/sounds/SoundEvent;",
        ) => None,
        (
            "createFixedRangeEvent",
            "(Lnet/minecraft/resources/Identifier;F)Lnet/minecraft/sounds/SoundEvent;",
        ) => Some(
            match expect_float(r, args.get(1).unwrap_or(&Value::Float(0.0))) {
                Ok(value) => value as f32,
                Err(error) => return Some(Err(error)),
            },
        ),
        _ => return None,
    };
    Some(Ok(game_value(key(&location, fixed))))
}

pub(crate) fn instance_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != crate::runtime::host_ref::HostKind::GameValue {
        return None;
    }
    let (location, fixed) = parse(handle.key())?;
    if r.owner != "net/minecraft/sounds/SoundEvent" {
        return None;
    }
    Some(match (r.name.as_str(), r.descriptor.as_str()) {
        ("location", "()Lnet/minecraft/resources/Identifier;") => {
            Ok(crate::runtime::host_ids::identifier_of_text(location))
        }
        ("getRange", "(F)F") => {
            let distance = match expect_float(r, args.first().unwrap_or(&Value::Float(0.0))) {
                Ok(value) => value as f32,
                Err(error) => return Some(Err(error)),
            };
            Ok(Value::Float(f64::from(fixed.unwrap_or(
                if distance > 1.0 {
                    16.0 * distance
                } else {
                    16.0
                },
            ))))
        }
        ("fixedRange", "()Ljava/util/Optional;") => Ok(crate::runtime::optional_wrap(
            fixed.map_or(Value::Ref(None), |value| {
                Value::Boxed(crate::runtime::Boxed::float(f64::from(value)))
            }),
        )),
        _ => host.unknown_host_call(r),
    })
}

/// `SoundEvents`' `SoundEvent` fields with their ids, read from `server-26.3.jar`'s
/// `SoundEvents.<clinit>` (`javap -c`): each is `register(String)`, which is
/// `Registry.register(BuiltInRegistries.SOUND_EVENT, id, SoundEvent.createVariableRangeEvent(id))`
/// with `id = Identifier.withDefaultNamespace(name)`. The `Holder$Reference` fields
/// (`registerForHolder`) are not here.
const VANILLA_SOUND_EVENTS: &str = crate::runtime::vendored_vanilla_sound_events_26_3_tsv::VENDORED_DATA;

/// `getstatic SoundEvents.<NAME>:SoundEvent`: the one variable-range event the field holds,
/// the same object on every read (its key carries no allocation number).
pub(crate) fn vanilla_static(r: &MethodRef) -> Option<Value> {
    if r.owner != "net/minecraft/sounds/SoundEvents"
        || r.descriptor != "Lnet/minecraft/sounds/SoundEvent;"
    {
        return None;
    }
    let id = VANILLA_SOUND_EVENTS
        .lines()
        .find_map(|line| line.split_once('\t').filter(|(name, _)| *name == r.name))?
        .1;
    Some(game_value(format!("{PREFIX}{id}/{VARIABLE}#static")))
}

// Pinned vanilla 26.3, after SharedConstants.tryDetectVersion and Bootstrap.bootStrap.
// For each Holder field verify field == SOUND_EVENT.get(id).orElseThrow()
// == SOUND_EVENT.wrapAsHolder(field.value()) and id == value.location().
// Also check every direct field in VANILLA_SOUND_EVENTS against the same
// registry by identity. The captured binding phase does NOT transfer to a
// mod entrypoint. The handle carries only the reference identity and key;
// `bound_value` says when a launch proves what it is bound to.
const HOLDERS: &str = crate::runtime::vendored_vanilla_sound_holders_26_3_tsv::VENDORED_DATA;
pub(crate) const REGISTRY: &str = "minecraft:sound_event";

fn direct(id: &str) -> bool {
    VANILLA_SOUND_EVENTS
        .lines()
        .any(|line| line.split_once('\t').is_some_and(|(_, key)| key == id))
}

pub(crate) fn is_vanilla_sound(id: &str) -> bool {
    HOLDERS
        .lines()
        .any(|line| line.rsplit_once('\t').is_some_and(|(_, key)| key == id))
        || direct(id)
}

pub(crate) fn static_holder(r: &MethodRef) -> Option<Value> {
    if r.owner != "net/minecraft/sounds/SoundEvents" {
        return None;
    }
    HOLDERS.lines().find_map(|line| {
        let (field, rest) = line.split_once('\t')?;
        let (desc, id) = rest.split_once('\t')?;
        (field == r.name && desc == r.descriptor).then(|| reference(id))
    })
}

// MappedRegistry.byValue uses object identity. A fresh record at the
// same location, even with identical range, must not get this reference.
// The object behind a Holder field comes only from `bound_value`.
pub(crate) fn direct_id(value: &Value) -> Option<&str> {
    let Value::Host(h) = value else { return None };
    let id = h
        .key()
        .strip_prefix(PREFIX)?
        .strip_suffix("/variable#static")?;
    (h.kind() == crate::runtime::HostKind::GameValue && is_vanilla_sound(id)).then_some(id)
}

pub(crate) fn reference(id: &str) -> Value {
    let key = crate::runtime::host_ids::resource_key_named(REGISTRY, id);
    Value::Host(crate::runtime::HostRef::of_values(
        crate::runtime::HostKind::RegistryHolder,
        &[key],
    ))
}

const SOUND_EVENT: &str = "net/minecraft/sounds/SoundEvent";
const SOUND_EVENTS: &str = "net/minecraft/sounds/SoundEvents";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";

/// A read of a vanilla sound's reference, or `None` when the call has to count.
pub(crate) fn holder_call(
    host: &mut StdHost,
    r: &MethodRef,
    holder: &HostRef,
    args: &[Value],
) -> Option<Value> {
    host.note_holder_rebinding(r, true);
    if !matches!(r.owner.as_str(), "net/minecraft/core/Holder" | REFERENCE) || !args.is_empty() {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str()) {
        ("key", "()Lnet/minecraft/resources/ResourceKey;") => holder.held().first().cloned(),
        ("value", "()Ljava/lang/Object;") => bound_value(host, holder, BUILD_PINS, BINDER),
        ("isBound", "()Z") => bound_value(host, holder, BUILD_PINS, BINDER).map(|_| Value::Int(1)),
        _ => None,
    }
}

/// The one object the game registered for a vanilla sound's reference, once this launch proves
/// that the reference is bound to it.
///
/// Read with `javap -c -p` from the 26.3 client jar. Each field of [`HOLDERS`] is
/// `registerForHolder(name)`, which makes one variable-range event at the id it registers it under,
/// like the fields of [`VANILLA_SOUND_EVENTS`]. So the event has the id of the reference's key, and
/// the same handle on every read. A reference exists only after `SoundEvents.<clinit>` registered
/// its event, and Fabric's hook has bound it by then ([`StdHost::register_binds`]).
///
/// `None` when a Mixin may be on `SoundEvents` or in the code that makes the event, when this run
/// saw the id registered again, or when a reference may have been bound again.
fn bound_value(
    host: &StdHost,
    holder: &HostRef,
    pins: &'static [Pin],
    binder: &str,
) -> Option<Value> {
    if !holder.is_vanilla_sound_holder()
        || host.is_neoforge_game_classes()
        || !host.real_fabric_selection_active()
        || host.vanilla_holders_rebound
    {
        return None;
    }
    let (_, id) = crate::runtime::host_ids::resource_key_parts(holder.held().first()?)?;
    let made = [
        (
            "createVariableRangeEvent",
            "(Lnet/minecraft/resources/Identifier;)Lnet/minecraft/sounds/SoundEvent;",
        ),
        (
            "<init>",
            "(Lnet/minecraft/resources/Identifier;Ljava/util/Optional;)V",
        ),
    ];
    (host.observed_registry_entry(REGISTRY, &id).is_none()
        && host.register_binds(pins, binder)
        && host
            .possible_mixins(SOUND_EVENTS)
            .is_some_and(<[_]>::is_empty)
        && host.possible_mixins(SOUND_EVENT).is_some()
        && made.into_iter().all(|(name, descriptor)| {
            host.game_method_untouched(SOUND_EVENT, name, descriptor, &|_| false)
        }))
    .then(|| game_value(format!("{PREFIX}{id}/{VARIABLE}#static")))
}

impl StdHost {
    /// Note a call that may store another object in one of the game's own references. How it ends
    /// does not matter, since a call Decaf refuses is one the game runs.
    ///
    /// These are the ways past the Mixins [`StdHost::register_binds`] accepts: Lithostitched's
    /// setter, Core Lib's replacement of a registered entry, and `bindValue` itself, which some
    /// mods widen. Fabric's `remap` and `unmap` of a registry are taken for one too: `unmap` puts back
    /// the entries from before a remap. Mods also run `bindValue` on references of their own class, so it counts only if
    /// `any_receiver` says that the receiver is, or may be, the game's.
    pub fn note_holder_rebinding(&mut self, r: &MethodRef, any_receiver: bool) {
        self.vanilla_holders_rebound |= match r.name.as_str() {
            "supermartijn642corelibOverride" | "supermartijn642corelibSetRegisterOverrides" => true,
            "setValue" => matches!(
                r.owner.as_str(),
                "dev/worldgen/lithostitched/mixin/common/HolderReferenceAccessor" | REFERENCE
            ),
            "bindValue" => any_receiver && r.owner == REFERENCE,
            "remap" | "unmap" => matches!(
                r.owner.as_str(),
                crate::runtime::host_registry::MAPPED_REGISTRY
                    | "net/minecraft/core/DefaultedMappedRegistry"
                    | "net/minecraft/core/DefaultedRegistry"
                    | "net/minecraft/core/WritableRegistry"
                    | "net/minecraft/core/Registry"
                    | "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry"
            ),
            _ => false,
        };
    }

    /// Whether [`Self::note_holder_rebinding`] saw such a call.
    pub fn vanilla_holders_rebound(&self) -> bool {
        self.vanilla_holders_rebound
    }
}

impl crate::runtime::HostRef {
    /// A key-only vanilla reference. By itself it authorizes no value or binding read
    /// ([`bound_value`]).
    pub fn is_vanilla_sound_holder(&self) -> bool {
        self.kind() == crate::runtime::HostKind::RegistryHolder
            && matches!(self.held(), [key] if crate::runtime::host_ids::resource_key_parts(key)
                .is_some_and(|(registry, id)| registry == "minecraft:sound_event" && is_vanilla_sound(&id)))
    }
}

#[test]
fn equipment_sound_holders_keep_keys_and_leave_binding_unknown() {
    use crate::runtime::Host;
    let mut host = StdHost::with_counted_history();
    let mut field = MethodRef {
        owner: "net/minecraft/sounds/SoundEvents".into(),
        name: String::new(),
        descriptor: "Lnet/minecraft/core/Holder;".into(),
    };
    let mut prior = vec![];
    for (name, id) in [
        ("IRON", "iron"),
        ("LEATHER", "leather"),
        ("NETHERITE", "netherite"),
    ] {
        field.name = format!("ARMOR_EQUIP_{name}");
        let holder = host.get_static(&field).unwrap();
        let Value::Host(h) = &holder else { panic!() };
        assert!(h.is_vanilla_sound_holder());
        assert!(host.is_strongly_reachable_handle(h));
        assert_eq!(host.get_static(&field).unwrap(), holder);
        assert!(!prior.contains(&holder));
        let mut getter = MethodRef {
            owner: "net/minecraft/core/Holder$Reference".into(),
            name: "key".into(),
            descriptor: "()Lnet/minecraft/resources/ResourceKey;".into(),
        };
        let key = host.invoke_instance(&getter, &holder, &[]).unwrap();
        assert_eq!(
            key,
            crate::runtime::host_ids::resource_key_named(
                "minecraft:sound_event",
                &format!("minecraft:item.armor.equip_{id}")
            )
        );
        assert_eq!(host.unknown_host_call_count(), prior.len());
        getter.name = "isBound".into();
        getter.descriptor = "()Z".into();
        let _ = host.invoke_instance(&getter, &holder, &[]);
        assert_eq!(host.unknown_host_call_count(), prior.len() + 1);
        prior.push(holder);
    }
    field.descriptor = "Lnet/minecraft/core/Holder$Reference;".into();
    assert!(static_holder(&field).is_none());
}

#[test]
fn equipment_sound_registry_wrap_uses_registered_object_identity() {
    use crate::runtime::Host;
    let mut host = StdHost::with_counted_history();
    let registry = crate::runtime::host_registry::registry(REGISTRY);
    let method = |name: &str, desc: &str| MethodRef {
        owner: "net/minecraft/core/Registry".into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    let get = method(
        "get",
        "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;",
    );
    let wrap = method(
        "wrapAsHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
    );
    assert_eq!(HOLDERS.lines().count(), 215);
    for (name, desc, id) in [
        (
            "SHEARS_SNIP",
            "Lnet/minecraft/sounds/SoundEvent;",
            "minecraft:item.shears.snip",
        ),
        (
            "ARMOR_EQUIP_GENERIC",
            "Lnet/minecraft/core/Holder;",
            "minecraft:item.armor.equip_generic",
        ),
        (
            "AMBIENT_CAVE",
            "Lnet/minecraft/core/Holder$Reference;",
            "minecraft:ambient.cave",
        ),
    ] {
        let mut field = method(name, desc);
        field.owner = "net/minecraft/sounds/SoundEvents".into();
        let value = host.get_static(&field).unwrap();
        let key = crate::runtime::host_ids::resource_key_named(REGISTRY, id);
        let lookup = host.invoke_instance(&get, &registry, &[key]).unwrap();
        let holder = reference(id);
        assert_eq!(
            crate::runtime::host_optional::optional_present(&lookup),
            Some(holder.clone())
        );
        if name == "SHEARS_SNIP" {
            assert_eq!(
                host.invoke_instance(&wrap, &registry, &[value]).unwrap(),
                holder
            );
        } else {
            assert_eq!(value, holder);
        }
    }
    assert_eq!(host.unknown_host_call_count(), 0);
    let fresh = game_value(key("minecraft:item.shears.snip", None));
    let _ = host.invoke_instance(&wrap, &registry, &[fresh]);
    assert_eq!(host.unknown_host_call_count(), 1);
}

#[cfg(test)]
mod bound_value_tests {
    use super::*;
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{GameMixins, HostKind, Selection};
    use std::collections::BTreeMap;

    const REFERENCE_CLASS: &str = "net/minecraft/core/Holder$Reference";
    const REGISTRY_CLASS: &str = "net/minecraft/core/MappedRegistry";
    const ID: &str = "minecraft:item.crossbow.loading_middle";
    const BINDS: (&str, &str) = ("demo/Binds", REGISTRY_CLASS);
    const READS: (&str, &str) = ("demo/Reads", REFERENCE_CLASS);
    const RANGE: (&str, &str) = ("demo/Range", SOUND_EVENT);

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/resources/Identifier.java",
            "package net.minecraft.resources; public class Identifier {}",
        ),
        (
            "net/minecraft/core/Registry.java",
            "package net.minecraft.core; public interface Registry {}",
        ),
        (
            "net/minecraft/core/MappedRegistry.java",
            "package net.minecraft.core; public class MappedRegistry implements Registry { public Holder.Reference register(Object k, Object v, Object i) { return null; } }",
        ),
        (
            "net/minecraft/core/Holder.java",
            "package net.minecraft.core; public interface Holder { class Reference implements Holder { public Object value() { return null; } } }",
        ),
        (
            "net/minecraft/core/registries/BuiltInRegistries.java",
            "package net.minecraft.core.registries; public class BuiltInRegistries {}",
        ),
        (
            "net/minecraft/sounds/SoundEvent.java",
            r#"package net.minecraft.sounds;
            import net.minecraft.resources.Identifier;
            public class SoundEvent {
                public static SoundEvent createVariableRangeEvent(Identifier i) { return null; }
                public float getRange(float v) { return v; }
            }"#,
        ),
        (
            "net/minecraft/sounds/SoundEvents.java",
            "package net.minecraft.sounds; public class SoundEvents {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public R getReturnValue() { return null; } public void setReturnValue(R value) {} }",
        ),
        (
            "demo/Sources.java",
            r#"package demo;
            import net.minecraft.core.*;
            import net.minecraft.core.registries.BuiltInRegistries;
            import net.minecraft.resources.Identifier;
            import net.minecraft.sounds.*;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
            @Mixin(MappedRegistry.class) class Binds {
                @Inject(method="register", at=@At("RETURN"))
                private void bind(Object k, Object v, Object i, CallbackInfoReturnable<Object> c) {}
            }
            @Mixin(MappedRegistry.class) class Unlisted {}
            @Mixin(Holder.Reference.class) class Reads {}
            @Mixin(Holder.Reference.class) class Swaps {
                @Inject(method="value", at=@At("HEAD"), cancellable=true)
                private void swap(CallbackInfoReturnable<Object> c) { c.setReturnValue(null); }
            }
            @Mixin(Registry.class) interface Lookup {}
            @Mixin(BuiltInRegistries.class) class Roots {}
            @Mixin(SoundEvents.class) class Fields {}
            @Mixin(SoundEvent.class) class Range {
                @Inject(method="getRange", at=@At("HEAD"), cancellable=true)
                private void range(float v, CallbackInfoReturnable<Float> c) {}
            }
            @Mixin(SoundEvent.class) class Makes {
                @Inject(method="createVariableRangeEvent", at=@At("HEAD"), cancellable=true)
                private static void make(Identifier i, CallbackInfoReturnable<SoundEvent> c) { c.setReturnValue(null); }
            }"#,
        ),
    ];

    type Files = BTreeMap<String, Vec<u8>>;

    /// Pins for the fixture's `Binds` and `Reads`.
    fn pins(files: &Files) -> &'static [Pin] {
        Vec::from([BINDS, READS].map(|(mixin, target)| Pin {
            target,
            mixin,
            sha256: hex(&files[mixin]).leak(),
            declared: &[],
            used: &[],
            refmap: None,
            opened: None,
        }))
        .leak()
    }

    fn host(files: &Files, selected: &[(&str, &str)], rows: &[String]) -> StdHost {
        launch_with(files, selected, rows, |selection| {
            // The warm launch reads the same proof back.
            *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
        })
        .with_real_fabric_selection()
    }

    fn applied(files: &Files, selected: &[(&str, &str)]) -> StdHost {
        let rows: Vec<_> = selected.iter().map(|&edit| row("1", edit)).collect();
        host(files, selected, &rows)
    }

    fn event() -> Value {
        game_value(format!("{PREFIX}{ID}/{VARIABLE}#static"))
    }

    fn handle(value: &Value) -> &HostRef {
        let Value::Host(handle) = value else {
            panic!("{value:?}")
        };
        handle
    }

    fn answers(host: &StdHost, pins: &'static [Pin]) -> bool {
        let answer = bound_value(host, handle(&reference(ID)), pins, BINDS.0);
        assert!(answer.is_none() || answer == Some(event()));
        answer.is_some()
    }

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn a_reference_is_bound_only_under_listed_mixins_and_a_sure_binder() {
        let Some(files) = javac("sound-holder", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let cases: &[(&[(&str, &str)], bool)] = &[
            (&[BINDS], true),
            (&[BINDS, READS], true),
            // It changes another method of the event.
            (&[BINDS, READS, RANGE], true),
            // Nothing binds the reference before the freeze.
            (&[], false),
            (&[READS], false),
            (&[BINDS, ("demo/Unlisted", REGISTRY_CLASS)], false),
            (&[BINDS, ("demo/Swaps", REFERENCE_CLASS)], false),
            (
                &[BINDS, ("demo/Lookup", "net/minecraft/core/Registry")],
                false,
            ),
            (
                &[
                    BINDS,
                    (
                        "demo/Roots",
                        "net/minecraft/core/registries/BuiltInRegistries",
                    ),
                ],
                false,
            ),
            (&[BINDS, ("demo/Fields", SOUND_EVENTS)], false),
            (&[BINDS, ("demo/Makes", SOUND_EVENT)], false),
        ];
        for &(selected, expected) in cases {
            let host = applied(&files, selected);
            assert_eq!(answers(&host, pins), expected, "{selected:?}");
        }
        // A listed Mixin the launch is unsure of changes nothing. An unsure binder binds nothing.
        for vote in ["0", "early"] {
            let selected = [BINDS, READS];
            let unsure = host(&files, &selected, &[row("1", BINDS), row(vote, READS)]);
            assert!(answers(&unsure, pins), "{vote}");
            let unsure = host(&files, &selected, &[row(vote, BINDS), row("1", READS)]);
            assert!(!answers(&unsure, pins), "{vote}");
        }
    }

    #[test]
    fn changed_files_and_unknown_selections_leave_the_value_counted() {
        let Some(files) = javac("sound-holder-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [BINDS, READS];
        // Another file under a listed name. Only the SourceFile text differs.
        for name in [BINDS.0, READS.0] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            assert!(!answers(&applied(&changed, &selected), pins), "{name}");
        }
        // A class the launch cannot list the Mixins of.
        for owner in [REGISTRY_CLASS, REFERENCE_CLASS, SOUND_EVENTS, SOUND_EVENT] {
            let rows = [row("1", BINDS), row("1", READS), format!("?\t{owner}")];
            assert!(!answers(&host(&files, &selected, &rows), pins), "{owner}");
        }
        let mut late = applied(&files, &selected);
        assert!(answers(&late, pins));
        late.note_late_selection();
        assert!(!answers(&late, pins));
        for mixins in [GameMixins::Pending, GameMixins::Absent] {
            let mut host = applied(&files, &selected);
            host.install_game_mixins(mixins);
            assert!(!answers(&host, pins));
        }
        // Real Fabric did not select the launch, or the game's classes are NeoForge's.
        let rows = [row("1", BINDS), row("1", READS)];
        assert!(!answers(
            &launch_with(&files, &selected, &rows, |_| {}),
            pins
        ));
        let mut neoforge = applied(&files, &selected);
        neoforge.set_neoforge_game_classes_if_unset(true);
        assert!(!answers(&neoforge, pins));
    }

    #[test]
    fn another_registration_or_binding_ends_the_answer() {
        let Some(files) = javac("sound-holder-rebound", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let own = Value::Host(HostRef::new(
            HostKind::JarObject,
            "net/minecraft/sounds/SoundEvent#9101",
        ));
        let mut host = applied(&files, &[BINDS]);
        host.record_observed_registry(REGISTRY, "demo:ping".to_owned(), own.clone());
        assert!(answers(&host, pins));
        host.record_observed_registry(REGISTRY, ID.to_owned(), own.clone());
        assert!(!answers(&host, pins));

        for (owner, name, any_receiver, ends) in [
            (
                "dev/worldgen/lithostitched/mixin/common/HolderReferenceAccessor",
                "setValue",
                false,
                true,
            ),
            (
                "com/supermartijn642/core/extensions/CoreLibHolderReference",
                "supermartijn642corelibOverride",
                false,
                true,
            ),
            (
                "com/supermartijn642/core/extensions/CoreLibMappedRegistry",
                "supermartijn642corelibSetRegisterOverrides",
                false,
                true,
            ),
            (REFERENCE_CLASS, "bindValue", true, true),
            // On a reference of the mod's own class.
            (REFERENCE_CLASS, "bindValue", false, false),
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "unmap",
                false,
                true,
            ),
            ("demo/Setting", "setValue", true, false),
            ("demo/Setting", "remap", true, false),
            (REFERENCE_CLASS, "value", true, false),
        ] {
            let mut host = applied(&files, &[BINDS]);
            host.note_holder_rebinding(&method(owner, name, "()V"), any_receiver);
            assert_eq!(answers(&host, pins), !ends, "{owner}#{name}");
        }
        // The host sees the receiver of a call that reaches it, and counts the call.
        let mut host = applied(&files, &[BINDS]);
        let bind = method(REFERENCE_CLASS, "bindValue", "(Ljava/lang/Object;)V");
        let bound = host.invoke_instance(&bind, &reference(ID), &[own]);
        assert!(matches!(bound, Err(NativeError::UnknownHostCall(_))));
        assert!(!answers(&host, pins));
    }

    /// The call itself uses the real pins, which the fixture's files are not.
    #[test]
    fn an_unproven_value_is_counted_and_the_key_still_answers() {
        let Some(files) = javac("sound-holder-counted", SOURCES) else {
            return;
        };
        let mut host = applied(&files, &[BINDS]);
        let holder = reference(ID);
        for (count, owner, name, descriptor) in [
            (1, REFERENCE_CLASS, "value", "()Ljava/lang/Object;"),
            (
                2,
                "net/minecraft/core/Holder",
                "value",
                "()Ljava/lang/Object;",
            ),
            (3, REFERENCE_CLASS, "isBound", "()Z"),
        ] {
            let answer = host.invoke_instance(&method(owner, name, descriptor), &holder, &[]);
            assert!(matches!(answer, Err(NativeError::UnknownHostCall(_))));
            assert_eq!(host.unknown_host_call_count(), count);
        }
        let key = method(
            REFERENCE_CLASS,
            "key",
            "()Lnet/minecraft/resources/ResourceKey;",
        );
        assert_eq!(
            host.invoke_instance(&key, &holder, &[]).unwrap(),
            crate::runtime::host_ids::resource_key_named(REGISTRY, ID)
        );
        assert_eq!(host.unknown_host_call_count(), 3);
        // A mod's own sound has no such reference.
        assert!(!handle(&reference("demo:ping")).is_vanilla_sound_holder());
        assert_eq!(
            bound_value(&host, handle(&reference("demo:ping")), BUILD_PINS, BINDER),
            None
        );
    }

    /// `WorldSoundsConfig.<init>` of Sounds 2.6.0, with every Mixin the pack has on the classes.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_leave_the_crossbow_sound_bound() {
        const TARGETS: [&str; 4] = [
            REGISTRY_CLASS,
            REFERENCE_CLASS,
            "net/minecraft/core/Registry",
            "net/minecraft/core/registries/BuiltInRegistries",
        ];
        let selected: Vec<_> = BUILD_PINS
            .iter()
            .filter(|pin| TARGETS.contains(&pin.target))
            .map(|pin| (pin.mixin, pin.target))
            .collect();
        assert_eq!(selected.len(), 23);
        let files = pack_files(BUILD_PINS);
        // ModernFix's plugin leaves its Mixin undecided in the measured launch.
        let rows: Vec<_> = selected
            .iter()
            .map(|&edit| {
                let unsure = edit.0.starts_with("org/embeddedt/modernfix/");
                row(if unsure { "0" } else { "1" }, edit)
            })
            .collect();
        let mut host = host(&files, &selected, &rows);
        let field = method(
            SOUND_EVENTS,
            "CROSSBOW_LOADING_MIDDLE",
            "Lnet/minecraft/core/Holder;",
        );
        let holder = host.get_static(&field).unwrap();
        for owner in ["net/minecraft/core/Holder", REFERENCE_CLASS] {
            let value = method(owner, "value", "()Ljava/lang/Object;");
            for _ in 0..2 {
                let answer = host.invoke_instance(&value, &holder, &[]).unwrap();
                assert_eq!(answer, event());
            }
            let bound = method(owner, "isBound", "()Z");
            assert_eq!(
                host.invoke_instance(&bound, &holder, &[]).unwrap(),
                Value::Int(1)
            );
        }
        let location = method(
            SOUND_EVENT,
            "location",
            "()Lnet/minecraft/resources/Identifier;",
        );
        assert_eq!(
            host.invoke_instance(&location, &event(), &[]).unwrap(),
            crate::runtime::host_ids::identifier_of_text(ID)
        );
        let wrap = method(
            "net/minecraft/core/Registry",
            "wrapAsHolder",
            "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
        );
        let registry = crate::runtime::host_registry::registry(REGISTRY);
        assert_eq!(
            host.invoke_instance(&wrap, &registry, &[event()]).unwrap(),
            holder
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}
