//! w1220 P5 stage 1: the file effects of an answered registration.
//!
//! In real Fabric 0.168 (registry-sync 8.0.7) `MappedRegistry.register` does more than write the
//! registry. `MappedRegistryMixin.set` binds the holder, calls every entry-added listener of that
//! registry synchronously (`fabric_addObjectEvent.invoker().onEntryAdded(..)`), then `onChange`.
//! The listeners present before the first mod entrypoint (all five classes are initialized
//! before the first Fabric API `main` entrypoint, `data/fabric-api-preinit-26.3.txt`) are:
//!
//! | Registry | Listener | What it runs (javap, registry-sync 8.0.7 and the 26.3 server) |
//! |---|---|---|
//! | every one | `MappedRegistryMixin.init`'s alias check | `aliases.containsKey(id)`, an IAE when it is an alias. In memory. |
//! | `minecraft:block` | `BlocksMixin.initShapeCache` (`Blocks.<clinit>` TAIL) | `BlockState.initCache()` on every state: `getFluidState`, `isRandomlyTicking`, `hasDynamicShape`, `getOcclusionShape`, `propagatesSkylightDown`, `getLightDampening` and the shape cache, dispatched on the block's own class, which a mod can override. |
//! | `minecraft:block`, `minecraft:fluid` | `StateIdTracker` (`BootstrapMixin`) | adds the states to `BLOCK_STATE_REGISTRY` / `FLUID_STATE_REGISTRY` through the state definition. |
//! | `minecraft:item` | `BlockItemTracker` (`BootstrapMixin`) | `if (item instanceof BlockItem) item.registerBlocks(Item.BY_BLOCK, item)`, a public method a mod can override. |
//!
//! `onChange` reads `RegistrySyncManager.postBootstrap`, `RegistryAttributeHolder` and writes a
//! debug line, in memory. A mod can add listeners through `RegistryEntryAddedCallback.event` or
//! `allEntries`; the host notes when that event escapes (`StdHost::registry_add_hooks_exposed`).
//!
//! The host answers a registration by recording it. It never runs these listeners. That was
//! harmless while the file root was unknown from JVM opening; with the declared launch it is
//! known, so a registration whose listener effects are not proven file-inert marks it here
//! (`HostContext::note_unproven_effect`, cause `Registry#register`, nothing counted). Proven:
//!
//! - a registry other than block, fluid and item whose event never escaped: only the alias
//!   check and `onChange` run;
//! - an item that is not a `BlockItem` (the real JVM's `instanceof`), in an item registry whose
//!   event never escaped: `BlockItemTracker` returns at its `instanceof`.
//!
//! Every block and fluid registration, every `BlockItem`, every registration into a registry
//! whose event escaped, every item registration whose value is not the call's own Java
//! argument, and every registration on a launch the real Fabric Loader did not select (the
//! table above is registry-sync's; NeoForge's registry callbacks are another set) marks.
//! Narrowing those is stage 2 (class-hierarchy dispatch over the declared jars).
//!
//! Stage 1.2 lives here too: [`Backend::omission_only_registration`]. The host counts a
//! declaration omission (`StdHost::count_declaration_omission`) after it has modelled the
//! registration, for what the typed declaration exported to the loader cannot carry. That is no
//! Java this session skipped, so it no longer marks the root through the generic host-door rule
//! in `Backend::dispatch_checked`. Whatever the registration itself runs in real Fabric is the
//! listener question above, answered the same way whether omissions were counted or not.

use super::{Backend, Fail, JNIEnv, JObjectArray, Route, State, StdHost, Value};

const BLOCK: &str = "minecraft:block";
const FLUID: &str = "minecraft:fluid";
const ITEM: &str = "minecraft:item";
const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";

/// `Registry.register` / `registerForHolder` in the forms the host records
/// (`StdHost::registry_register`).
pub(super) fn registration_route(route: &Route) -> bool {
    matches!(
        route.member.owner.as_str(),
        "net/minecraft/core/Registry"
            | "net/minecraft/core/MappedRegistry"
            | "net/minecraft/core/DefaultedMappedRegistry"
    ) && matches!(route.member.name.as_str(), "register" | "registerForHolder")
}

impl Backend {
    /// Stage 1.2: the call registered `args`' object (the host answered that very object,
    /// `Route::returns_registered_object`) and every count it added was a declaration
    /// omission. Such a count names a value missing from the typed declaration, not an
    /// effect: the generic host-door rule must not mark the root for it.
    pub(super) fn omission_only_registration(
        &mut self,
        route: &Route,
        args: &[Value],
        result: &Result<Value, Fail>,
        counted_before: usize,
        omissions_before: u64,
    ) -> bool {
        let Ok(answer) = result else {
            return false;
        };
        if !registration_route(route) || !route.returns_registered_object(answer, args) {
            return false;
        }
        let host = self.host();
        let counted = host
            .unknown_host_call_count()
            .saturating_sub(counted_before);
        let omitted = host
            .declaration_omission_count()
            .saturating_sub(omissions_before);
        counted > 0 && u64::try_from(counted).is_ok_and(|counted| counted == omitted)
    }
}

/// What stage 1 can say about one recorded registration's Fabric listener effects
/// ([`listener_verdict`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Only in-memory listeners run (module docs).
    Inert,
    /// Some listener's effects are not proven: the root is marked.
    Unproven,
    /// An item, the call's own Java argument at this index: inert unless the real object is a
    /// `BlockItem` (`BlockItemTracker`'s `instanceof`), which only the JVM can answer.
    InertUnlessBlockItem(usize),
}

/// The verdict for a registration the host recorded into `registry` (a registry id as
/// `StdHost::registrations` gives it) with value `value`, during `route` with operands `args`.
/// `exposed`: whether that registry's entry-added event escaped to Java
/// (`StdHost::registry_add_hooks_exposed`); `real_fabric`: whether the real Fabric Loader
/// selected this launch (`StdHost::real_fabric_selection_active`). The listener table in the
/// module docs is registry-sync's; any other loader's registration callbacks are unproven.
pub(super) fn listener_verdict(
    route: &Route,
    args: &[Value],
    registry: &str,
    value: &Value,
    exposed: bool,
    real_fabric: bool,
) -> Verdict {
    if !real_fabric || exposed {
        return Verdict::Unproven;
    }
    match registry {
        BLOCK | FLUID => Verdict::Unproven,
        // Only the call's own argument is known to be the registered Java object. A
        // registration made inside a model (no argument holds it) stays unproven.
        ITEM if registration_route(route) => args
            .iter()
            .rposition(|arg| arg == value)
            .map_or(Verdict::Unproven, Verdict::InertUnlessBlockItem),
        ITEM => Verdict::Unproven,
        _ => Verdict::Inert,
    }
}

impl State {
    /// After `route` was answered: mark the root once if any registration the host recorded
    /// during the call ([`StdHost::registrations`] past `rows_before`) has Fabric listener
    /// effects nobody proved file-inert (module docs).
    pub(super) fn registration_effects(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        raw: Option<&JObjectArray>,
        args: &[Value],
        rows_before: usize,
    ) -> Result<(), Fail> {
        let verdicts: Vec<Verdict> = {
            let host: &StdHost = self.backend.host();
            let real_fabric = host.real_fabric_selection_active();
            let all = host.registrations();
            all[rows_before.min(all.len())..]
                .iter()
                .map(|row| {
                    listener_verdict(
                        route,
                        args,
                        &row.registry,
                        &row.value,
                        host.registry_add_hooks_exposed(&row.registry),
                        real_fabric,
                    )
                })
                .collect()
        };
        for verdict in verdicts {
            let inert = match verdict {
                Verdict::Inert => true,
                Verdict::Unproven => false,
                Verdict::InertUnlessBlockItem(index) => {
                    !self.argument_is(env, raw, index, BLOCK_ITEM)?
                }
            };
            if !inert {
                self.backend
                    .model_context()
                    .note_unproven_effect(&route.member);
                return Ok(());
            }
        }
        Ok(())
    }

    /// Whether Java argument `index` of the call is an instance of `class`. No readable
    /// argument answers `true`: the caller then keeps marking.
    fn argument_is(
        &mut self,
        env: &mut JNIEnv,
        raw: Option<&JObjectArray>,
        index: usize,
        class: &str,
    ) -> Result<bool, Fail> {
        let Some(raw) = raw.filter(|array| !array.is_null()) else {
            return Ok(true);
        };
        let Ok(at) = i32::try_from(index) else {
            return Ok(true);
        };
        if at >= env.get_array_length(raw)? {
            return Ok(true);
        }
        let object = env.get_object_array_element(raw, at)?;
        if object.is_null() {
            return Ok(true);
        }
        let instance = self.is_instance_of(env, &object, class)?;
        env.delete_local_ref(object)?;
        Ok(instance)
    }
}

#[cfg(test)]
mod tests {
    //! No JVM: the verdict is pure, and the omission rule needs only the host. Each assertion
    //! fails on its own when the rule it covers is reverted.
    use super::*;
    use crate::bridge::{RouteKind, RouteSpec};
    use crate::facts::Facts;
    use horizon_native_java::{HostKind, HostRef, MethodRef};
    use std::sync::Arc;

    const REGISTER: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Ljava/lang/Object;";

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn route(owner: &str, name: &str, descriptor: &str) -> Arc<Route> {
        let state = State::new(StdHost::new(), Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::Static,
                member: member(owner, name, descriptor),
            }])
            .unwrap();
        Arc::clone(state.route(0).unwrap())
    }

    fn register() -> Arc<Route> {
        route("net/minecraft/core/Registry", "register", REGISTER)
    }

    fn object(name: &str) -> Value {
        Value::Host(HostRef::new(HostKind::JarObject, name))
    }

    #[test]
    fn only_register_members_are_registration_routes() {
        assert!(registration_route(&register()));
        assert!(registration_route(&route(
            "net/minecraft/core/MappedRegistry",
            "registerForHolder",
            "()V"
        )));
        assert!(!registration_route(&route(
            "net/minecraft/core/Registry",
            "get",
            "()V"
        )));
        assert!(!registration_route(&route(
            "net/minecraft/world/item/Items",
            "register",
            "()V"
        )));
    }

    /// Revert proof: dropping the block/fluid arm makes a block registration `Inert`.
    #[test]
    fn block_and_fluid_registrations_are_unproven() {
        let block = object("demo/MyBlock#1");
        let args = [object("registry"), object("id"), block.clone()];
        for registry in [BLOCK, FLUID] {
            assert_eq!(
                listener_verdict(&register(), &args, registry, &block, false, true),
                Verdict::Unproven,
                "{registry}: initShapeCache / StateIdTracker run mod-overridable code"
            );
        }
    }

    /// Revert proof: dropping the `exposed` check makes a sound-event registration `Inert`.
    #[test]
    fn a_registry_whose_event_escaped_is_unproven() {
        let sound = object("demo/Sound#1");
        let args = [object("registry"), object("id"), sound.clone()];
        let verdict = |exposed| {
            listener_verdict(
                &register(),
                &args,
                "minecraft:sound_event",
                &sound,
                exposed,
                true,
            )
        };
        assert_eq!(verdict(false), Verdict::Inert);
        assert_eq!(verdict(true), Verdict::Unproven);
        let item = object("demo/MyItem#1");
        let args = [object("registry"), object("id"), item.clone()];
        assert_eq!(
            listener_verdict(&register(), &args, ITEM, &item, true, true),
            Verdict::Unproven
        );
    }

    /// Revert proof: dropping the `real_fabric` check makes a NeoForge-side registration
    /// `Inert` on Fabric's listener table.
    #[test]
    fn a_launch_real_fabric_did_not_select_is_unproven() {
        let sound = object("demo/Sound#1");
        let args = [object("registry"), object("id"), sound.clone()];
        assert_eq!(
            listener_verdict(
                &register(),
                &args,
                "minecraft:sound_event",
                &sound,
                false,
                false
            ),
            Verdict::Unproven
        );
    }

    /// An item is the call's own argument, checked against `BlockItem` by the JVM; an item
    /// no argument holds, or one a non-registration route recorded, is unproven.
    #[test]
    fn an_item_needs_its_own_argument() {
        let item = object("demo/MyItem#1");
        let args = [object("registry"), object("id"), item.clone()];
        assert_eq!(
            listener_verdict(&register(), &args, ITEM, &item, false, true),
            Verdict::InertUnlessBlockItem(2)
        );
        assert_eq!(
            listener_verdict(&register(), &args[..2], ITEM, &item, false, true),
            Verdict::Unproven,
            "a value no argument holds"
        );
        let helper = route(
            "demo/ModItems",
            "register",
            "(Ljava/lang/String;Lnet/minecraft/world/item/Item;)Lnet/minecraft/world/item/Item;",
        );
        assert_eq!(
            listener_verdict(&helper, &args[1..], ITEM, &item, false, true),
            Verdict::Unproven,
            "a registration recorded inside another route"
        );
    }

    /// Registers `demo:worn`, an item whose builder set `durability(32)`, through a static
    /// `Registry.register` route on a host built by `host`. The registration is modelled and
    /// its declaration recorded; the declaration cannot carry `minecraft:max_damage`, the
    /// registration's only count. Answers the counts and the file epoch's cause, if any.
    fn register_worn(host: StdHost) -> (Vec<(String, usize)>, Option<String>) {
        use horizon_native_java::Host;
        const PROPS: &str = "net/minecraft/world/item/Item$Properties";
        const KEYED: &str = "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;";
        const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
        let mut state = State::new(host, Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::Static,
                member: member("net/minecraft/core/Registry", "register", KEYED),
            }])
            .unwrap();
        state.ensure_models_bound().unwrap();
        let route = Arc::clone(state.route(0).unwrap());
        let item = state.java_object("demo/Item").unwrap();
        let props = state.java_object(PROPS).unwrap();
        let host = state.host();
        let registry = host
            .get_static(&member(
                "net/minecraft/core/registries/BuiltInRegistries",
                "ITEM",
                "Lnet/minecraft/core/DefaultedRegistry;",
            ))
            .unwrap();
        let items = host
            .get_static(&member(
                "net/minecraft/core/registries/Registries",
                "ITEM",
                "Lnet/minecraft/resources/ResourceKey;",
            ))
            .unwrap();
        let id = Value::Host(HostRef::new(HostKind::Identifier, "demo:worn"));
        let key = host
            .invoke(
                &member("net/minecraft/resources/ResourceKey", "create", CREATE),
                &[items, id],
            )
            .unwrap();
        host.invoke_instance(&member(PROPS, "<init>", "()V"), &props, &[])
            .unwrap();
        for (name, descriptor, args) in [
            (
                "setId",
                "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/item/Item$Properties;",
                vec![key.clone()],
            ),
            (
                "durability",
                "(I)Lnet/minecraft/world/item/Item$Properties;",
                vec![Value::Int(32)],
            ),
        ] {
            host.invoke_instance(&member(PROPS, name, descriptor), &props, &args)
                .unwrap();
        }
        host.invoke_instance(
            &member(
                "net/minecraft/world/item/Item",
                "<init>",
                "(Lnet/minecraft/world/item/Item$Properties;)V",
            ),
            &item,
            &[props],
        )
        .unwrap();
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{:?}",
            host.unknown_host_calls()
        );
        let answer = state
            .backend
            .dispatch(&route, None, &[registry, key, item.clone()], &[])
            .unwrap();
        assert_eq!(answer, item);
        assert_eq!(state.host().registrations().len(), 1);
        assert!(state.host().registrations()[0].declaration.is_some());
        let counts = state.host().unknown_host_calls();
        let ctx = state.backend.model_context();
        let cause = match ctx.file_epoch() {
            (false, _) => None,
            (true, cause) => Some(cause.map_or_else(
                || "<direct>".to_owned(),
                |(m, _)| format!("{}#{}", m.owner, m.name),
            )),
        };
        (counts, cause)
    }

    /// Stage 1.2's revert proof: on a real-Fabric launch the omission-only registration
    /// leaves the root known. Reverting `Host::declaration_omissions_only` (or the bridge's
    /// `omission_only_registration`) marks it with cause `Registry#register`.
    #[test]
    fn an_omission_only_registration_keeps_the_root_known() {
        let (counts, cause) = register_worn(StdHost::new().with_real_fabric_selection());
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert!(
            counts[0]
                .0
                .contains("the declaration cannot carry minecraft:max_damage"),
            "{counts:?}"
        );
        assert_eq!(cause, None);
    }

    /// The control: the same registration where the host keeps marking (no real Fabric
    /// selection, so `declaration_omissions_only` answers false) marks the root through the
    /// session, so the test above does reach the rule it proves.
    #[test]
    fn the_same_registration_marks_without_the_rule() {
        let (counts, cause) = register_worn(StdHost::new());
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert_eq!(
            cause.as_deref(),
            Some("net/minecraft/core/Registry#register")
        );
    }
}
