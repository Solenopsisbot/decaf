//! wave-1220 P2: Fabric API's `FlammableBlockRegistry` for `Blocks.FIRE`, run as the real
//! `FlammableBlockRegistryImpl` would.
//!
//! What `fabric-content-registries-v0` 15.0.9+74ed1ea55d (Fabric API 0.168.0+26.3) does, read
//! from its bytecode with `javap -c -p`:
//!
//! * `FlammableBlockRegistry.getDefaultInstance()` is `getInstance(Blocks.FIRE)`, and that is
//!   `FlammableBlockRegistryImpl.getInstance(block)`. It throws a `RuntimeException` unless the
//!   block is a `FireBlockHooks`. The module's required `FireBlockMixin` adds that interface to
//!   every `FireBlock`, so `Blocks.FIRE` always has it. It then answers
//!   `REGISTRIES.computeIfAbsent(block, FlammableBlockRegistryImpl::new)`: the same object on
//!   every call. The constructor makes two `HashMap`s, sets `computedEntries` to null, keeps the
//!   block, and registers a listener on `CommonLifecycleEvents.TAGS_LOADED`. That listener only
//!   nulls the private `computedEntries` cache, so nothing a mod can read depends on it.
//!   (Reaching Fabric's handler array would take reflection into a shim, which the sandbox
//!   counts.)
//! * `add(Block, int, int)`, a default method of the interface, is
//!   `add(block, new Entry(ignite, burn))`. The impl's `add(Block, Entry)` is
//!   `registeredEntriesBlock.put(block, entry)` and then `computedEntries = null`. `remove(Block)`
//!   is `add(block, REMOVED)`, where `REMOVED` is `new Entry(0, 0)`. `clear(Block)` is
//!   `registeredEntriesBlock.remove(block)` and then `computedEntries = null`. Each returns
//!   `void` and throws nothing, whatever the block.
//! * `Block` overrides neither `equals` nor `hashCode`, so the `HashMap` keys on identity.
//!
//! The host answers the static call and those three writes only when all of these hold:
//!
//! * The launch places mods exactly (HotSpot's `fabric_exact`).
//! * The selected `fabric-content-registries-v0` is the version this was read from.
//! * The block is a jar object (a mod's block), whose handle is its Java identity.
//!
//! The registry is then a [`HostKind::FabricFlammableRegistry`] handle. The host keeps every
//! written entry in `put` order, as the impl's map would, rooted so the collector keeps the
//! block. The odds are kept as unknown once a counted call has answered a number in the session
//! (`StdHost::counted_numeric_answered`, docs/hotspot/README.md "Primitive placeholders carry no
//! counted mark"). HotSpot has no proof that an `int` argument was not made from one. The answer
//! (`void`, no throw) does not depend on them. Any other key keeps its call counted: a vanilla block the host holds only as a
//! handle, a tag (the tag `add`, `remove` and `clear` overloads), `null`, or a counted
//! placeholder.
//!
//! Reads stay counted: `get` and `getFabric`. Their answer comes from `getEntryMap`, which
//! expands tags through `BuiltInRegistries.BLOCK.getTagOrEmpty`, and from
//! `FireBlockHooks.fabric_getVanillaEntry`, the vanilla `FireBlock` odds. The host holds
//! neither. Their result is an `Entry` object, which the host does not build.
//!
//! The entries change the game only when fire spreads, through Fabric's `FireBlockMixin` hooks
//! on `FireBlock`. Sunrise runs fire, and neither engine binds that hook. A declared block takes
//! known odds from the vanilla block it copies, where one has them (`fire_twins.rs`). The in-game
//! start counts each other entry the host holds as a binding it does not make, at the same point
//! as every other unbound binding (`engine_hotspot::withhold`), and a launch without a game does
//! before its report. A mod's own write is exact; only the effect on the world is counted.
//!
//! **Writes after that count** (integration 1220a, review P2-1). Since P0+P7 the embedded
//! session outlives the start: the engine runs listener windows on the same host for the
//! game's lifetime, so a listener (or a `<clinit>` first reached in one) can write here after
//! `withhold` has counted the entries it saw. `withhold` therefore seals the registry
//! ([`crate::runtime::StdHost::seal_fabric_flammable`]): it counts each entry held at that point once,
//! and from then on every answered write (`add`, `remove`, `clear`) is still answered as the
//! impl would, and is also counted under the same key, since fire spread will not see it either.
//!
//! Mixins into these Fabric API classes are game-side targets (`Configs.isGame`), which
//! `engine_hotspot` counts as hooks, as for every other Fabric API model. None of the 198 pack
//! jars targets `FlammableBlockRegistry`, its `Entry` or its impl (a class-byte scan of every
//! jar).

use crate::runtime::host_ref::{HostKind, HostRef};
use crate::runtime::{MethodRef, NativeError, Value, jar_object};

/// The interface mods call.
pub(crate) const REGISTRY: &str = "net/fabricmc/fabric/api/registry/FlammableBlockRegistry";
/// The class `getInstance` returns: the handle's class.
pub(crate) const IMPL: &str =
    "net/fabricmc/fabric/impl/content/registry/FlammableBlockRegistryImpl";
/// The generic superinterface, whose erased `add(Block, Object)` a mod may name.
const BLOCK_MAP: &str = "net/fabricmc/fabric/api/util/Block2ObjectMap";
/// The module, and the exact version, this model was read from.
pub(crate) const MODULE: &str = "fabric-content-registries-v0";
pub(crate) const MODULE_VERSION: &str = "15.0.9+74ed1ea55d";

const DEFAULT_INSTANCE: &str = "()Lnet/fabricmc/fabric/api/registry/FlammableBlockRegistry;";
const ADD_ODDS: &str = "(Lnet/minecraft/world/level/block/Block;II)V";
const ONE_BLOCK: &str = "(Lnet/minecraft/world/level/block/Block;)V";
/// What the engine counts for a flammable entry fire spread will not read, under
/// [`crate::runtime::StdHost::note_unknown_game_hook`]: once per entry at the start, and once per write
/// after it ([`crate::runtime::StdHost::seal_fabric_flammable`]).
pub(crate) const NOT_APPLIED: &str = "hotspot: flammable block entry not applied to fire spread";
/// The handle key of `Blocks.FIRE`'s registry: there is one, and `getInstance` of any other
/// block stays counted.
const FIRE_KEY: &str = "flammable/minecraft:fire";

/// `Blocks.FIRE`'s `FlammableBlockRegistryImpl.registeredEntriesBlock`, as it stands after the
/// writes the host answered.
#[derive(Debug, Default, Clone)]
pub(crate) struct State {
    /// Whether `getDefaultInstance` has made the registry (`REGISTRIES.computeIfAbsent`).
    made: bool,
    /// `(block, (igniteOdds, burnOdds))` in first-`put` order, the odds `None` where they may
    /// come from a counted placeholder. A later `put` of the same block replaces its odds in
    /// place, as `HashMap.put` does. `clear` removes it.
    entries: Vec<(Value, Option<(i32, i32)>)>,
    /// Whether the engine has counted the entries ([`crate::runtime::StdHost::seal_fabric_flammable`]):
    /// every answered write after that is counted as well.
    sealed: bool,
}

impl State {
    /// The values the host holds: collector roots, so a block it keyed stays alive.
    pub(crate) fn values(&self) -> impl Iterator<Item = &Value> {
        self.entries.iter().map(|(block, _)| block)
    }

    /// The `(block, (igniteOdds, burnOdds))` entries mods wrote to `Blocks.FIRE`'s registry,
    /// in first-write order.
    pub(crate) fn entries(&self) -> &[(Value, Option<(i32, i32)>)] {
        &self.entries
    }

    fn put(&mut self, block: &Value, odds: Option<(i32, i32)>) {
        match self
            .entries
            .iter_mut()
            .find(|(held, _)| same_block(held, block))
        {
            Some((_, held)) => *held = odds,
            None => self.entries.push((block.clone(), odds)),
        }
    }

    fn clear(&mut self, block: &Value) {
        self.entries.retain(|(held, _)| !same_block(held, block));
    }
}

impl crate::runtime::StdHost {
    /// Hold `odds` for `block`, as a mod's `add` does.
    #[cfg(test)]
    pub(crate) fn hold_flammable(&mut self, block: Value, odds: Option<(i32, i32)>) {
        self.fabric_flammable.entries.push((block, odds));
    }

    /// Whether `FlammableBlockRegistry.getDefaultInstance()` may run as the real impl: an exact
    /// launch whose selected `fabric-content-registries-v0` is [`MODULE_VERSION`].
    pub(crate) fn fabric_flammable_exact(&self) -> bool {
        self.fabric_exact
            .as_ref()
            .and_then(|mods| mods.get(MODULE))
            .and_then(|module| module.document["version"].as_str())
            == Some(MODULE_VERSION)
    }

    /// The blocks mods wrote to `Blocks.FIRE`'s flammable registry, in first-write order, each
    /// with its `(igniteOdds, burnOdds)`, `None` where they may come from a counted placeholder.
    /// Fire spread would read them; the engine counts each one as a binding it does not make.
    pub fn fabric_flammable_entries(&self) -> &[(Value, Option<(i32, i32)>)] {
        self.fabric_flammable.entries()
    }

    /// The engine's count of the entries fire spread will not read: [`NOT_APPLIED`] once for
    /// each entry held now that no declaration delivers (`fire_twins.rs`), and, from now on, once
    /// for each write the host answers ([`Self::fabric_flammable_write`]). The in-game start calls this once, after the
    /// entrypoints (`engine_hotspot::withhold`); the session's listener windows come after it.
    ///
    /// The count of the entries already held is P2's own, unchanged (it was a loop in
    /// `withhold`): the mod's write was answered exactly, but the game diverges later. On real
    /// Fabric, `FireBlockMixin` makes every `FireBlock` consult this registry
    /// (`FireBlockHooks.fabric_getVanillaEntry` and the impl's `get`) each time fire ticks and
    /// spreads or burns a block, for the whole game. Sunrise runs fire without that hook, so an
    /// entry its declaration does not deliver is a world behaviour real Fabric has and this game
    /// does not. A write after the seal is the same divergence, which `withhold` could not see.
    /// A second seal counts nothing: the writes since the first are counted already.
    pub fn seal_fabric_flammable(&mut self) {
        if self.fabric_flammable.sealed {
            return;
        }
        for _ in 0..self.undelivered_fire_odds() {
            self.note_unknown_game_hook(NOT_APPLIED);
        }
        self.fabric_flammable.sealed = true;
    }

    /// [`instance_call`] on this host, counting [`NOT_APPLIED`] for an answered write once the
    /// registry is sealed. The write itself is answered as before.
    pub(crate) fn fabric_flammable_write(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let answer = instance_call(
            &mut self.fabric_flammable,
            !self.counted_numeric_answered,
            r,
            receiver,
            args,
        )?;
        if answer.is_ok() && self.fabric_flammable.sealed {
            self.note_unknown_game_hook(NOT_APPLIED);
        }
        Some(answer)
    }
}

/// Whether two jar-object keys are the same Java object. A jar object's handle has one
/// allocation serial per object ([`jar_object::object_key`]).
fn same_block(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Host(a), Value::Host(b)) if a.kind() == HostKind::JarObject && a == b
    )
}

/// A block the host can key by Java identity: a mod's jar object, never null or a placeholder.
fn keyed_block(value: &Value) -> Option<&Value> {
    match value {
        Value::Host(handle) if handle.kind() == HostKind::JarObject => {
            jar_object::object_key(value).map(|_| value)
        }
        _ => None,
    }
}

/// `FlammableBlockRegistry.getDefaultInstance()`, when `exact` (the selected
/// `fabric-content-registries-v0` is [`MODULE_VERSION`] in an exact launch). `None` leaves every
/// other call, and this one otherwise, to the rest of the host.
pub(crate) fn static_call(
    state: &mut State,
    exact: bool,
    r: &MethodRef,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    if (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str())
        != (REGISTRY, "getDefaultInstance", DEFAULT_INSTANCE)
        || !args.is_empty()
        || !exact
    {
        return None;
    }
    state.made = true;
    Some(Ok(registry()))
}

fn registry() -> Value {
    Value::Host(HostRef::new(HostKind::FabricFlammableRegistry, FIRE_KEY))
}

/// The writes on `Blocks.FIRE`'s registry: `add(Block, int, int)`, `remove(Block)` and
/// `clear(Block)`, through the interface, the impl or the generic superinterface. `None` leaves
/// the call counted. `numbers_known` is false once a counted call has answered a number.
pub(crate) fn instance_call(
    state: &mut State,
    numbers_known: bool,
    r: &MethodRef,
    receiver: &Value,
    args: &[Value],
) -> Option<Result<Value, NativeError>> {
    let Value::Host(handle) = receiver else {
        return None;
    };
    if handle.kind() != HostKind::FabricFlammableRegistry
        || handle.key() != FIRE_KEY
        || !state.made
        || !matches!(r.owner.as_str(), REGISTRY | IMPL | BLOCK_MAP)
    {
        return None;
    }
    match (r.name.as_str(), r.descriptor.as_str(), args) {
        ("add", ADD_ODDS, [block, Value::Int(ignite), Value::Int(burn)]) => {
            let odds = numbers_known.then_some((*ignite, *burn));
            state.put(keyed_block(block)?, odds);
        }
        // `REMOVED` is the constant `new Entry(0, 0)`: known whatever was counted.
        ("remove", ONE_BLOCK, [block]) => state.put(keyed_block(block)?, Some((0, 0))),
        ("clear", ONE_BLOCK, [block]) => state.clear(keyed_block(block)?),
        _ => return None,
    }
    Some(Ok(Value::Void))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    fn block(n: u32) -> Value {
        Value::Host(HostRef::new(
            HostKind::JarObject,
            format!("demo/StrawBale#{n}"),
        ))
    }

    fn default_instance(state: &mut State, exact: bool) -> Option<Value> {
        static_call(
            state,
            exact,
            &method(REGISTRY, "getDefaultInstance", DEFAULT_INSTANCE),
            &[],
        )
        .map(|answer| answer.unwrap())
    }

    fn call(state: &mut State, name: &str, descriptor: &str, args: &[Value]) -> Option<Value> {
        instance_call(
            state,
            true,
            &method(REGISTRY, name, descriptor),
            &registry(),
            args,
        )
        .map(|answer| answer.unwrap())
    }

    #[test]
    fn the_default_instance_is_one_object_and_only_in_an_exact_launch() {
        let mut state = State::default();
        assert_eq!(default_instance(&mut state, false), None);
        assert!(!state.made);
        let first = default_instance(&mut state, true).unwrap();
        let second = default_instance(&mut state, true).unwrap();
        assert_eq!(first, second);
        let Value::Host(handle) = &first else {
            panic!("{first:?}")
        };
        assert_eq!(handle.kind(), HostKind::FabricFlammableRegistry);
        // `getInstance(Block)` names a block the host would have to prove is `Blocks.FIRE`.
        assert!(
            static_call(
                &mut state,
                true,
                &method(
                    REGISTRY,
                    "getInstance",
                    "(Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/registry/FlammableBlockRegistry;",
                ),
                &[block(1)],
            )
            .is_none()
        );
    }

    #[test]
    fn writes_follow_the_impls_hash_map() {
        let mut state = State::default();
        // Before the host made the registry, no handle of it is the real one.
        assert_eq!(
            call(
                &mut state,
                "add",
                ADD_ODDS,
                &[block(1), Value::Int(60), Value::Int(20)]
            ),
            None
        );
        default_instance(&mut state, true).unwrap();
        for (b, ignite, burn) in [(1, 60, 20), (2, 5, 5), (1, 30, 60)] {
            assert_eq!(
                call(
                    &mut state,
                    "add",
                    ADD_ODDS,
                    &[block(b), Value::Int(ignite), Value::Int(burn)]
                ),
                Some(Value::Void)
            );
        }
        // `put` of a key already there replaces its value and keeps its place.
        assert_eq!(
            state.entries(),
            &[(block(1), Some((30, 60))), (block(2), Some((5, 5)))]
        );
        assert_eq!(
            call(&mut state, "remove", ONE_BLOCK, &[block(2)]),
            Some(Value::Void)
        );
        assert_eq!(state.entries()[1], (block(2), Some((0, 0))));
        assert_eq!(
            call(&mut state, "clear", ONE_BLOCK, &[block(1)]),
            Some(Value::Void)
        );
        assert_eq!(state.entries(), &[(block(2), Some((0, 0)))]);
        // Clearing a block that has no entry is still a `HashMap.remove`: nothing changes.
        assert_eq!(
            call(&mut state, "clear", ONE_BLOCK, &[block(9)]),
            Some(Value::Void)
        );
        assert_eq!(state.entries().len(), 1);
        // The impl's own descriptor and the erased superinterface's are the same write.
        let through_impl = instance_call(
            &mut state,
            true,
            &method(IMPL, "add", ADD_ODDS),
            &registry(),
            &[block(3), Value::Int(1), Value::Int(2)],
        );
        assert_eq!(through_impl.map(Result::unwrap), Some(Value::Void));
        assert_eq!(state.entries().len(), 2);
        // After a counted number, the write is still answered, but its odds are unknown.
        let after_counted = instance_call(
            &mut state,
            false,
            &method(REGISTRY, "add", ADD_ODDS),
            &registry(),
            &[block(4), Value::Int(0), Value::Int(0)],
        );
        assert_eq!(after_counted.map(Result::unwrap), Some(Value::Void));
        assert_eq!(state.entries()[2], (block(4), None));
    }

    /// The host answers only for the module version this was read from, in an exact launch;
    /// with any other, or none, the static call is counted as before.
    #[test]
    fn the_host_answers_only_for_the_pinned_module() {
        use crate::runtime::{FabricExactMod, Host, StdHost};
        use std::collections::BTreeMap;
        let module = |version: &str| {
            let json = format!(r#"{{"schemaVersion":1,"id":"{MODULE}","version":"{version}"}}"#);
            FabricExactMod::from_bytes(MODULE, json.as_bytes(), None).unwrap()
        };
        let get = method(REGISTRY, "getDefaultInstance", DEFAULT_INSTANCE);
        let add = method(REGISTRY, "add", ADD_ODDS);
        for (mods, answered) in [
            (None, false),
            (Some(BTreeMap::new()), false),
            (
                Some(BTreeMap::from([(
                    MODULE.to_owned(),
                    module("15.0.8+74ed1ea55d"),
                )])),
                false,
            ),
            (
                Some(BTreeMap::from([(
                    MODULE.to_owned(),
                    module(MODULE_VERSION),
                )])),
                true,
            ),
        ] {
            let mut host = StdHost::default();
            if let Some(mods) = mods {
                host.set_exact_fabric_mods(mods);
            }
            let before = host.unknown_host_call_count();
            let registry = host.invoke(&get, &[]).unwrap();
            assert_eq!(
                host.unknown_host_call_count() - before,
                usize::from(!answered)
            );
            if !answered {
                continue;
            }
            assert_eq!(registry, super::registry());
            let before = host.unknown_host_call_count();
            assert_eq!(
                host.invoke_instance(&add, &registry, &[block(7), Value::Int(60), Value::Int(20)])
                    .unwrap(),
                Value::Void
            );
            assert_eq!(host.unknown_host_call_count(), before);
            assert_eq!(
                host.fabric_flammable_entries(),
                &[(block(7), Some((60, 20)))]
            );
        }
    }

    /// Review P2-1: the entries held when the engine seals the registry count once each, and
    /// every write answered after that counts too (a listener window's write), while the write
    /// itself stays answered as the impl would.
    #[test]
    fn writes_after_the_seal_are_counted() {
        use crate::runtime::{FabricExactMod, Host, StdHost};
        use std::collections::BTreeMap;
        let json = format!(r#"{{"schemaVersion":1,"id":"{MODULE}","version":"{MODULE_VERSION}"}}"#);
        let mut host = StdHost::default();
        host.set_exact_fabric_mods(BTreeMap::from([(
            MODULE.to_owned(),
            FabricExactMod::from_bytes(MODULE, json.as_bytes(), None).unwrap(),
        )]));
        let registry = host
            .invoke(
                &method(REGISTRY, "getDefaultInstance", DEFAULT_INSTANCE),
                &[],
            )
            .unwrap();
        let add = method(REGISTRY, "add", ADD_ODDS);
        let not_applied = |host: &StdHost| {
            host.unknown_host_calls()
                .iter()
                .filter(|(key, _)| key.as_str() == format!("bridge: {NOT_APPLIED}"))
                .map(|(_, n)| *n)
                .sum::<usize>()
        };
        // During the start: answered, not counted.
        let args = [block(1), Value::Int(60), Value::Int(20)];
        assert_eq!(
            host.invoke_instance(&add, &registry, &args).unwrap(),
            Value::Void
        );
        assert_eq!(not_applied(&host), 0);
        // The engine seals: the one entry held counts once.
        host.seal_fabric_flammable();
        assert_eq!(not_applied(&host), 1);
        // After it, each answered write counts: add, remove and clear.
        let args = [block(2), Value::Int(5), Value::Int(5)];
        assert_eq!(
            host.invoke_instance(&add, &registry, &args).unwrap(),
            Value::Void
        );
        assert_eq!(not_applied(&host), 2);
        let remove = method(REGISTRY, "remove", ONE_BLOCK);
        assert_eq!(
            host.invoke_instance(&remove, &registry, &[block(1)])
                .unwrap(),
            Value::Void
        );
        let clear = method(REGISTRY, "clear", ONE_BLOCK);
        assert_eq!(
            host.invoke_instance(&clear, &registry, &[block(2)])
                .unwrap(),
            Value::Void
        );
        assert_eq!(not_applied(&host), 4);
        // The writes were still applied as the impl's map would.
        assert_eq!(host.fabric_flammable_entries(), &[(block(1), Some((0, 0)))]);
    }

    #[test]
    fn keys_and_reads_it_cannot_prove_stay_counted() {
        let mut state = State::default();
        default_instance(&mut state, true).unwrap();
        let tag = Value::Host(HostRef::new(
            HostKind::TagKey,
            "minecraft:block|minecraft:logs",
        ));
        let vanilla = Value::Host(HostRef::new(
            HostKind::GameRegistryObject,
            "block/minecraft:oak_log",
        ));
        for key in [Value::Ref(None), vanilla] {
            assert_eq!(
                call(
                    &mut state,
                    "add",
                    ADD_ODDS,
                    &[key.clone(), Value::Int(5), Value::Int(5)]
                ),
                None
            );
            assert_eq!(
                call(&mut state, "remove", ONE_BLOCK, std::slice::from_ref(&key)),
                None
            );
            assert_eq!(call(&mut state, "clear", ONE_BLOCK, &[key]), None);
        }
        assert_eq!(
            call(
                &mut state,
                "add",
                "(Lnet/minecraft/tags/TagKey;II)V",
                &[tag, Value::Int(5), Value::Int(5)]
            ),
            None
        );
        // An `Entry` object the mod built is a counted shim constructor's result.
        assert_eq!(
            call(
                &mut state,
                "add",
                "(Lnet/minecraft/world/level/block/Block;Ljava/lang/Object;)V",
                &[block(1), Value::Ref(None)]
            ),
            None
        );
        for read in ["get", "getFabric"] {
            assert_eq!(
                call(
                    &mut state,
                    read,
                    "(Lnet/minecraft/world/level/block/Block;)Lnet/fabricmc/fabric/api/registry/FlammableBlockRegistry$Entry;",
                    &[block(1)]
                ),
                None
            );
        }
        assert!(state.entries().is_empty());
    }
}
