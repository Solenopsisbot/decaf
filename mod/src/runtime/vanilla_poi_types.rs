//! The game's own point of interest types: their keys, their references in the registry and the
//! one object each reference is bound to.
//!
//! Read with `javap -c -p` from the 26.3 client jar. Each `ResourceKey` field of `PoiTypes` is
//! `createKey(name)`, with the name of the field in lower case. `PoiTypes.bootstrap` registers a
//! `new PoiType` under each of the 21 keys, before any mod runs. `MappedRegistry.get(ResourceKey)`
//! is `Optional.ofNullable(byKey.get(key))`, and `register` puts the reference it returns there. So
//! after bootstrap the lookup answers that reference, and Fabric's hook has bound it to the type
//! registered ([`StdHost::register_binds`]).
//!
//! The Mixins the proof accepts leave that alone:
//!
//! * Fabric's aliases replace the key of a lookup, but `addAlias` throws for an id that the registry
//!   has. So no alias stands for one of these keys;
//! * `byKey` only gains entries. `remap` and `unmap`, and the two ways to bind a reference again, end
//!   the answer ([`StdHost::note_holder_rebinding`]);
//! * the ones on `PoiTypes` were read whole ([`StdHost::jvm_poi_writes_exact`]). Friends and Foes'
//!   registers another `PoiType` for the beehive. It is still the one object of that reference;
//! * the ones on `ResourceKey` keep one object for each key ([`StdHost::resource_keys_listed`]).
//!
//! What a type holds is not known here. A Mixin may have changed the states, and some mods write the
//! map beside it. So [`HostKind::VanillaPoiType`] stands for the object only: it equals itself, and
//! every read of it counts.
//!
//! Only `get(ResourceKey)` answers. Everything the proof does not cover counts, and no answer is ever
//! an empty `Optional`.
use crate::runtime::helper_mixins::{BINDER, BUILD_PINS, Pin};
use crate::runtime::{HostKind, HostRef, MethodRef, NativeError, StdHost, Value};

pub(crate) const REGISTRY: &str = "minecraft:point_of_interest_type";
pub(crate) const OWNER: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
pub(crate) const TYPE: &str = "net/minecraft/world/entity/ai/village/poi/PoiType";
const HOLDER: &str = "net/minecraft/core/Holder";
const REFERENCE: &str = "net/minecraft/core/Holder$Reference";

/// Every `ResourceKey` field of `PoiTypes`, in the order `bootstrap` registers them.
pub(crate) const FIELDS: [(&str, &str); 21] = [
    ("ARMORER", "minecraft:armorer"),
    ("BUTCHER", "minecraft:butcher"),
    ("CARTOGRAPHER", "minecraft:cartographer"),
    ("CLERIC", "minecraft:cleric"),
    ("FARMER", "minecraft:farmer"),
    ("FISHERMAN", "minecraft:fisherman"),
    ("FLETCHER", "minecraft:fletcher"),
    ("LEATHERWORKER", "minecraft:leatherworker"),
    ("LIBRARIAN", "minecraft:librarian"),
    ("MASON", "minecraft:mason"),
    ("SHEPHERD", "minecraft:shepherd"),
    ("TOOLSMITH", "minecraft:toolsmith"),
    ("WEAPONSMITH", "minecraft:weaponsmith"),
    ("HOME", "minecraft:home"),
    ("MEETING", "minecraft:meeting"),
    ("BEEHIVE", "minecraft:beehive"),
    ("BEE_NEST", "minecraft:bee_nest"),
    ("NETHER_PORTAL", "minecraft:nether_portal"),
    ("LODESTONE", "minecraft:lodestone"),
    ("TEST_INSTANCE", "minecraft:test_instance"),
    ("LIGHTNING_ROD", "minecraft:lightning_rod"),
];

fn is_vanilla_id(id: &str) -> bool {
    FIELDS.iter().any(|&(_, known)| known == id)
}

/// Whether the launch proves that the built-in registry still has its own bound reference for the
/// vanilla type `id`.
fn proven(host: &StdHost, id: &str, pins: &'static [Pin], binder: &str) -> bool {
    use crate::runtime::Host;
    is_vanilla_id(id)
        && !host.is_neoforge_game_classes()
        && host.real_fabric_selection_active()
        && !host.vanilla_holders_rebound()
        && host.observed_registry_entry(REGISTRY, id).is_none()
        // Before bootstrap the registry is empty.
        && !host.static_keys.pre_launch
        && host.key_owner_initialized(OWNER)
        && host.possible_mixins(OWNER).is_some()
        && host.jvm_poi_writes_exact()
        && host.resource_keys_listed(pins)
        && host.register_binds(pins, binder)
}

fn object(id: &str) -> Value {
    Value::Host(HostRef::new(HostKind::VanillaPoiType, id))
}

fn reference(host: &StdHost, id: &str, pins: &'static [Pin], binder: &str) -> Option<Value> {
    proven(host, id, pins, binder)
        .then(|| crate::runtime::host_registry_holder::vanilla(REGISTRY, id, object(id)))
}

/// `get(key)` of the built-in registry for a vanilla key, or `None` when the call has to count.
pub(crate) fn lookup(
    host: &StdHost,
    r: &MethodRef,
    registry: &Value,
    args: &[Value],
) -> Option<Value> {
    if !matches!(
        r.owner.as_str(),
        crate::runtime::host_registry::MAPPED_REGISTRY
            | "net/minecraft/core/Registry"
            | "net/minecraft/core/HolderGetter"
    ) || r.name != "get"
        || r.descriptor != "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;"
        || *registry != crate::runtime::host_registry::registry(REGISTRY)
    {
        return None;
    }
    let [key] = args else { return None };
    let (of, id) = crate::runtime::host_ids::resource_key_parts(key)?;
    if of != REGISTRY {
        return None;
    }
    reference(host, &id, BUILD_PINS, BINDER).map(crate::runtime::host_optional::optional_wrap)
}

/// The calls on a reference from [`lookup`] that ask what it is bound to. The proof has to hold at
/// each of them. `None` leaves the call to the rules for every reference.
pub(crate) fn holder_call(
    host: &mut StdHost,
    r: &MethodRef,
    holder: &HostRef,
) -> Option<Result<Value, NativeError>> {
    let id = holder.vanilla_poi_holder_id()?;
    host.note_holder_rebinding(r, true);
    if !matches!(r.owner.as_str(), HOLDER | REFERENCE) {
        return None;
    }
    let answer = match (r.name.as_str(), r.descriptor.as_str()) {
        ("value", "()Ljava/lang/Object;") => object(&id),
        ("isBound", "()Z") => Value::Int(1),
        // Nothing here says when the game binds components.
        ("areComponentsBound", "()Z") => return Some(host.unknown_host_call(r)),
        _ => return None,
    };
    Some(if proven(host, &id, BUILD_PINS, BINDER) {
        Ok(answer)
    } else {
        host.unknown_host_call(r)
    })
}

/// A call on a type itself. Only the methods of `Object` have an answer elsewhere
/// (`HostKind::VanillaPoiType`).
pub(crate) fn type_call(
    host: &mut StdHost,
    r: &MethodRef,
    receiver: &Value,
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if !handle.is_vanilla_poi_type()
        || matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("getClass", "()Ljava/lang/Class;")
                | ("equals", "(Ljava/lang/Object;)Z")
                | ("hashCode", "()I")
                | ("toString", "()Ljava/lang/String;")
        )
    {
        return None;
    }
    Some(host.unknown_host_call(r))
}

impl HostRef {
    /// The object the game registered for one of the vanilla point of interest types. It says
    /// nothing about what the type holds.
    pub fn is_vanilla_poi_type(&self) -> bool {
        self.kind() == HostKind::VanillaPoiType && is_vanilla_id(self.key())
    }

    /// The registry's own reference to such a type. By itself it authorizes no value or binding
    /// read.
    pub fn is_vanilla_poi_holder(&self) -> bool {
        self.vanilla_poi_holder_id().is_some()
    }

    fn vanilla_poi_holder_id(&self) -> Option<String> {
        if self.kind() != HostKind::RegistryHolder {
            return None;
        }
        match self.values()?.as_slice() {
            [registry, _, Value::Host(object), ..]
                if object.is_vanilla_poi_type()
                    && crate::runtime::host_ids::registry_name(registry).as_deref() == Some(REGISTRY) =>
            {
                Some(object.key().to_owned())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::helper_mixins::tests::{hex, launch_with, pack_files, row};
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{GameMixins, Host, Selection};
    use std::collections::BTreeMap;

    const REGISTRY_CLASS: &str = "net/minecraft/core/MappedRegistry";
    const REGISTRY_INTERFACE: &str = "net/minecraft/core/Registry";
    const ROOTS: &str = "net/minecraft/core/registries/BuiltInRegistries";
    const KEY_CLASS: &str = "net/minecraft/resources/ResourceKey";
    const ID: &str = "minecraft:armorer";
    const BINDS: (&str, &str) = ("demo/Binds", REGISTRY_CLASS);
    const READS: (&str, &str) = ("demo/Reads", REFERENCE);
    const KEYS: (&str, &str) = ("demo/Keys", KEY_CLASS);

    const SOURCES: &[(&str, &str)] = &[
        (
            "net/minecraft/resources/ResourceKey.java",
            "package net.minecraft.resources; public class ResourceKey {}",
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
            "package net.minecraft.core; public interface Holder { class Reference implements Holder {} }",
        ),
        (
            "net/minecraft/core/registries/BuiltInRegistries.java",
            "package net.minecraft.core.registries; public class BuiltInRegistries {}",
        ),
        (
            "net/minecraft/world/entity/ai/village/poi/PoiTypes.java",
            "package net.minecraft.world.entity.ai.village.poi; public class PoiTypes {}",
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
            import net.minecraft.resources.ResourceKey;
            import net.minecraft.world.entity.ai.village.poi.PoiTypes;
            import org.spongepowered.asm.mixin.Mixin;
            import org.spongepowered.asm.mixin.injection.*;
            import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
            @Mixin(MappedRegistry.class) class Binds {
                @Inject(method="register", at=@At("RETURN"))
                private void bind(Object k, Object v, Object i, CallbackInfoReturnable<Object> c) {}
            }
            @Mixin(MappedRegistry.class) class Unlisted {}
            @Mixin(Holder.Reference.class) class Reads {}
            @Mixin(Holder.Reference.class) class Held {}
            @Mixin(Registry.class) interface Lookup {}
            @Mixin(BuiltInRegistries.class) class Roots {}
            @Mixin(ResourceKey.class) class Keys {}
            @Mixin(ResourceKey.class) class OtherKeys {}
            @Mixin(PoiTypes.class) class Types {}"#,
        ),
    ];

    type Files = BTreeMap<String, Vec<u8>>;

    fn pins(files: &Files) -> &'static [Pin] {
        Vec::from([BINDS, READS, KEYS].map(|(mixin, target)| Pin {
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

    fn answers(host: &StdHost, pins: &'static [Pin]) -> bool {
        reference(host, ID, pins, BINDS.0).is_some()
    }

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn get(owner: &str, key: &str) -> MethodRef {
        method(owner, "get", &format!("(L{key};)Ljava/util/Optional;"))
    }

    fn handle(value: &Value) -> &HostRef {
        let Value::Host(handle) = value else {
            panic!("{value:?}")
        };
        handle
    }

    fn key(id: &str) -> Value {
        crate::runtime::host_ids::resource_key_named(REGISTRY, id)
    }

    #[test]
    fn each_field_has_the_key_its_name_spells() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        for (index, (field, id)) in FIELDS.into_iter().enumerate() {
            assert_eq!(id, format!("minecraft:{}", field.to_lowercase()));
            assert!(!FIELDS[index + 1..].iter().any(|row| row.1 == id), "{id}");
            let read = method(OWNER, field, "Lnet/minecraft/resources/ResourceKey;");
            let value = host.get_static(&read).unwrap();
            assert_eq!(value, key(id));
            assert!(host.is_strongly_reachable_handle(handle(&value)), "{id}");
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        let other = method(
            OWNER,
            "TYPE_BY_STATE",
            "Lnet/minecraft/resources/ResourceKey;",
        );
        assert!(host.get_static(&other).is_err());
        assert!(!host.is_strongly_reachable_handle(handle(&key("demo:armorer"))));
    }

    #[test]
    fn a_reference_needs_listed_mixins_and_a_sure_binder() {
        let Some(files) = javac("poi-holder", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let cases: &[(&[(&str, &str)], bool)] = &[
            (&[BINDS], true),
            (&[BINDS, READS, KEYS], true),
            // Nothing binds the reference before the freeze.
            (&[], false),
            (&[READS, KEYS], false),
            (&[BINDS, ("demo/Unlisted", REGISTRY_CLASS)], false),
            (&[BINDS, ("demo/Held", REFERENCE)], false),
            (&[BINDS, ("demo/Lookup", REGISTRY_INTERFACE)], false),
            (&[BINDS, ("demo/Roots", ROOTS)], false),
            (&[BINDS, ("demo/OtherKeys", KEY_CLASS)], false),
            (&[BINDS, ("demo/Types", OWNER)], false),
        ];
        for &(selected, expected) in cases {
            let host = applied(&files, selected);
            assert_eq!(answers(&host, pins), expected, "{selected:?}");
        }
        // A listed Mixin the launch is unsure of changes nothing. An unsure binder binds nothing.
        for vote in ["0", "early"] {
            let selected = [BINDS, KEYS];
            let unsure = host(&files, &selected, &[row("1", BINDS), row(vote, KEYS)]);
            assert!(answers(&unsure, pins), "{vote}");
            let unsure = host(&files, &selected, &[row(vote, BINDS), row("1", KEYS)]);
            assert!(!answers(&unsure, pins), "{vote}");
        }
        // Each id has one reference and one object of its own.
        let host = applied(&files, &[BINDS]);
        let mut seen = Vec::new();
        for (_, id) in FIELDS {
            let holder = reference(&host, id, pins, BINDS.0).unwrap();
            assert_eq!(reference(&host, id, pins, BINDS.0), Some(holder.clone()));
            assert!(handle(&holder).is_vanilla_poi_holder());
            assert!(host.is_strongly_reachable_handle(handle(&holder)));
            assert!(!seen.contains(&holder), "{id}");
            seen.push(holder);
        }
        for id in ["demo:armorer", "minecraft:nitwit", "minecraft:unemployed"] {
            assert_eq!(reference(&host, id, pins, BINDS.0), None, "{id}");
        }
    }

    #[test]
    fn changed_files_and_unknown_launches_leave_the_lookup_counted() {
        let Some(files) = javac("poi-holder-refusals", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let selected = [BINDS, READS, KEYS];
        let rows = selected.map(|edit| row("1", edit));
        assert!(answers(&applied(&files, &selected), pins));
        // Another file under a listed name. Only the SourceFile text differs.
        for (name, _) in selected {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            assert!(!answers(&applied(&changed, &selected), pins), "{name}");
        }
        // A class the launch cannot list the Mixins of.
        for owner in [REGISTRY_CLASS, REFERENCE, KEY_CLASS, OWNER] {
            let mut rows = rows.to_vec();
            rows.push(format!("?\t{owner}"));
            assert!(!answers(&host(&files, &selected, &rows), pins), "{owner}");
        }
        for mixins in [GameMixins::Pending, GameMixins::Absent] {
            let mut host = applied(&files, &selected);
            host.install_game_mixins(mixins);
            assert!(!answers(&host, pins));
        }
        // Real Fabric did not select the launch, or the game's classes are NeoForge's.
        assert!(!answers(
            &launch_with(&files, &selected, &rows, |_| {}),
            pins
        ));
        let mut neoforge = applied(&files, &selected);
        neoforge.set_neoforge_game_classes_if_unset(true);
        assert!(!answers(&neoforge, pins));
        // `preLaunch` runs before bootstrap fills the registry.
        let mut early = applied(&files, &selected);
        early.set_resource_key_pre_launch(true);
        assert!(!answers(&early, pins));
        early.set_resource_key_pre_launch(false);
        assert!(answers(&early, pins));
    }

    #[test]
    fn another_registration_or_binding_ends_the_answer() {
        let Some(files) = javac("poi-holder-rebound", SOURCES) else {
            return;
        };
        let pins = pins(&files);
        let own = Value::Host(HostRef::new(HostKind::JarObject, format!("{TYPE}#9101")));
        assert!(!handle(&own).is_vanilla_poi_type());
        let mut host = applied(&files, &[BINDS]);
        host.record_observed_registry(REGISTRY, "demo:desk".to_owned(), own.clone());
        assert!(answers(&host, pins));
        host.record_observed_registry(REGISTRY, ID.to_owned(), own.clone());
        assert!(!answers(&host, pins));

        for (owner, name) in [
            (REFERENCE, "bindValue"),
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "remap",
            ),
            (
                "net/fabricmc/fabric/impl/registry/sync/RemappableRegistry",
                "unmap",
            ),
        ] {
            let mut host = applied(&files, &[BINDS]);
            host.note_holder_rebinding(&method(owner, name, "()V"), true);
            assert!(!answers(&host, pins), "{owner}#{name}");
        }
        // A call that reaches the host with such a reference is seen there, and counted.
        let mut host = applied(&files, &[BINDS]);
        let holder = reference(&host, ID, pins, BINDS.0).unwrap();
        let bind = method(REFERENCE, "bindValue", "(Ljava/lang/Object;)V");
        let bound = host.invoke_instance(&bind, &holder, &[own]);
        assert!(matches!(bound, Err(NativeError::UnknownHostCall(_))));
        assert!(!answers(&host, pins));
    }

    /// The calls themselves use the real pins, which the fixture's files are not.
    #[test]
    fn unproven_calls_are_counted_and_never_empty() {
        let Some(files) = javac("poi-holder-counted", SOURCES) else {
            return;
        };
        let mut host = applied(&files, &[BINDS]);
        let holder = reference(&host, ID, pins(&files), BINDS.0).unwrap();
        let object = object(ID);
        let registry = crate::runtime::host_registry::registry(REGISTRY);
        let counted = [
            (get(REGISTRY_CLASS, KEY_CLASS), &registry, vec![key(ID)]),
            (
                get(REGISTRY_CLASS, KEY_CLASS),
                &registry,
                vec![key("demo:desk")],
            ),
            (
                get(REGISTRY_CLASS, "net/minecraft/resources/Identifier"),
                &registry,
                vec![crate::runtime::host_ids::identifier_of_text(ID)],
            ),
            (
                method(REFERENCE, "value", "()Ljava/lang/Object;"),
                &holder,
                vec![],
            ),
            (
                method(HOLDER, "value", "()Ljava/lang/Object;"),
                &holder,
                vec![],
            ),
            (method(REFERENCE, "isBound", "()Z"), &holder, vec![]),
            (
                method(REFERENCE, "areComponentsBound", "()Z"),
                &holder,
                vec![],
            ),
            (
                method(TYPE, "matchingStates", "()Ljava/util/Set;"),
                &object,
                vec![],
            ),
            (method(TYPE, "maxTickets", "()I"), &object, vec![]),
            (method(TYPE, "validRange", "()I"), &object, vec![]),
        ];
        for (index, (call, receiver, args)) in counted.into_iter().enumerate() {
            let answer = host.invoke_instance(&call, receiver, &args);
            assert!(
                matches!(answer, Err(NativeError::UnknownHostCall(_))),
                "{call:?}: {answer:?}"
            );
            assert_eq!(host.unknown_host_call_count(), index + 1, "{call:?}");
        }
        // The key does not depend on the binding.
        let before = host.unknown_host_call_count();
        let read = method(REFERENCE, "key", "()Lnet/minecraft/resources/ResourceKey;");
        assert_eq!(host.invoke_instance(&read, &holder, &[]).unwrap(), key(ID));
        assert_eq!(host.unknown_host_call_count(), before);
    }

    /// `PoiManagerImpl.registerAll` of WorldWeaver, with every Mixin of the pack on the classes of
    /// the proof but those on `PoiTypes`, which `poi_states.rs` checks.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_leave_the_vanilla_types_registered() {
        const TARGETS: [&str; 5] = [
            REGISTRY_CLASS,
            REFERENCE,
            REGISTRY_INTERFACE,
            ROOTS,
            KEY_CLASS,
        ];
        let selected: Vec<_> = BUILD_PINS
            .iter()
            .filter(|pin| TARGETS.contains(&pin.target))
            .map(|pin| (pin.mixin, pin.target))
            .collect();
        for target in TARGETS {
            assert!(selected.iter().any(|edit| edit.1 == target), "{target}");
        }
        let files = pack_files(BUILD_PINS);
        // ModernFix's plugin leaves its Mixins undecided in the measured launch.
        let rows: Vec<_> = selected
            .iter()
            .map(|&edit| {
                let unsure = edit.0.starts_with("org/embeddedt/modernfix/");
                row(if unsure { "0" } else { "1" }, edit)
            })
            .collect();
        let mut host = host(&files, &selected, &rows);
        let registry = crate::runtime::host_registry::registry(REGISTRY);
        for (field, id) in FIELDS {
            let read = method(OWNER, field, "Lnet/minecraft/resources/ResourceKey;");
            let key = host.get_static(&read).unwrap();
            for owner in [REGISTRY_CLASS, REGISTRY_INTERFACE] {
                let found = host
                    .invoke_instance(
                        &get(owner, KEY_CLASS),
                        &registry,
                        std::slice::from_ref(&key),
                    )
                    .unwrap();
                let holder = crate::runtime::host_optional::optional_present(&found).unwrap();
                for owner in [HOLDER, REFERENCE] {
                    let value = method(owner, "value", "()Ljava/lang/Object;");
                    let value = host.invoke_instance(&value, &holder, &[]).unwrap();
                    assert_eq!(value, object(id));
                    assert!(host.is_strongly_reachable_handle(handle(&value)));
                    let bound = method(owner, "isBound", "()Z");
                    let bound = host.invoke_instance(&bound, &holder, &[]).unwrap();
                    assert_eq!(bound, Value::Int(1));
                }
            }
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}
