//! w1220 P5 stage 1: the file effects of an answered registration, the bridge's part.
//!
//! Real Fabric runs registry-sync's entry-added listeners inside every `Registry.register`; the
//! host only records the registration. Which recorded registrations are proven file-inert, and
//! the rule that every other one sets the file epoch, live in horizon-native-java
//! (`fabric_registry.rs`, "Registration effects"). The runtime applies it after each call it
//! dispatches, before the next instruction. The bridge adds four things:
//!
//! - **the `BlockItem` proof.** Before a boxed `Registry.register` call is dispatched, each
//!   Java argument's own class hierarchy, as the JVM gives it, says whether it is a `BlockItem`
//!   ([`State::prove_registered_items`]); an item registration of an object that is not is
//!   `BlockItemTracker`-inert (its `instanceof` fails). Nothing else proves an item: a registration that arrives as
//!   handles (`lanes.rs`), or one a model makes of an object no argument names, marks.
//! - **accounting outside the interpreter.** A call the host answered without the
//!   interpreter (the host door, `register_simple`) is accounted when it returns
//!   ([`Backend::account_registration_effects`]), and anything recorded on a path no dispatch
//!   accounted is accounted before the next dispatch and before the session's files are lent
//!   to the sandbox ([`Backend::settle_registration_effects`]).
//! - **code cut short.** A part of the launch that failed leaves the rest of some mod's code out.
//!   That marks too ([`Backend::note_unfinished_code`]).
//! - **stage 1.2, [`Backend::omission_only_registration`].** The host counts a declaration
//!   omission (`StdHost::count_declaration_omission`) after it has modelled the registration,
//!   for what the typed declaration exported to the loader cannot carry. That is no Java this
//!   session skipped, so it no longer marks the root through the generic host-door rule in
//!   `Backend::dispatch_checked`. Whatever the registration itself runs in real Fabric is the
//!   listener question above, answered the same way whether omissions were counted or not.
//!
//! The P5 review's hooked-answer rule (horizon-native-java `game_mixin_hooks.rs`) lives here
//! too: [`Backend::note_game_mixin_hooked_answer`] after a dispatch, and, since the re-check
//! (R-P1-2), [`Backend::note_hooked_route_entry`] where every boxed, scalar and fast call enters.

use super::{
    Backend, Fail, JNIEnv, JObject, JObjectArray, JString, Route, RouteKind, State, Value,
    string_value,
};
use horizon_native_java::{HostKind, MethodRef};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const BLOCK_ITEM: &str = "net/minecraft/world/item/BlockItem";

/// Whether `object`'s own class, or any superclass of it, is named `internal`. Walks the object's
/// own hierarchy, so the answer never depends on which loader the bridge would resolve `internal`
/// through: under Knot, JNI `FindClass` from the bridge may find another loader's class of the
/// same name (every real instance would then test `false`) or none. A class of that name from
/// any loader answers `true`, which only ever keeps a registration marking.
fn extends_named(env: &mut JNIEnv, object: &JObject, internal: &str) -> Result<bool, Fail> {
    let mut class = env.get_object_class(object)?;
    loop {
        let name = JString::from(
            env.call_method(&class, "getName", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        let named = string_value(env, &name)?.replace('.', "/") == internal;
        env.delete_local_ref(name)?;
        if named {
            env.delete_local_ref(class)?;
            return Ok(true);
        }
        let parent = env.get_superclass(&class)?;
        env.delete_local_ref(class)?;
        match parent {
            Some(parent) => class = parent,
            None => return Ok(false),
        }
    }
}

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
    /// `Route::returns_registered_object`, or the holder now bound to it,
    /// [`Self::returns_registered_holder`]) and every count it added was a declaration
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
        if !registration_route(route)
            || !(route.returns_registered_object(answer, args)
                || self.returns_registered_holder(route, answer, args))
        {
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

    /// Whether `Registry.registerForHolder` answered the holder bound to `args`' object, in the
    /// row it just recorded.
    fn returns_registered_holder(&mut self, route: &Route, answer: &Value, args: &[Value]) -> bool {
        let (Value::Host(holder), [_, _, Value::Host(object)]) = (answer, args) else {
            return false;
        };
        route.simple_registry_insertion()
            && route.member.name == "registerForHolder"
            && matches!(self.host().current_holder_registration(holder),
                Some(Value::Host(bound)) if bound.origin() == object.origin())
    }

    /// After `route` was answered: the file epoch, with `route` as its cause, for whatever it
    /// registered with unproven listener effects (module docs).
    pub(super) fn account_registration_effects(&mut self, route: &Route) {
        if let Some(session) = self.session.as_mut() {
            session.enter().account_registration_effects(&route.member);
        }
    }

    /// w1220 P5 review (P2-1): a game member the bridge answered (by the host door or the model)
    /// without the handlers of a selected game-target Mixin that may hook it sets the file
    /// epoch, with the member as its cause (horizon-native-java `game_mixin_hooks.rs`). A
    /// refused call ran nothing; a call that counted is the counted rule's, whose proofs veto
    /// on the same Mixin changes (`game_file_effects`, `Host::declaration_omissions_only`).
    ///
    /// The two calls that need no such note, a counted and a refused one, name their operands to
    /// the opt-in registry record here (horizon-native-java `registry_attempts.rs`), so an
    /// answered call pays nothing for it.
    pub(super) fn note_game_mixin_hooked_answer(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        result: &Result<Value, Fail>,
        counted_before: usize,
    ) {
        if field_read(route) {
            return;
        }
        if super::registry_views::writes_registry(&route.member) {
            self.registry_write_ends(receiver.or_else(|| args.first()));
        }
        if self.host().unknown_host_call_count() != counted_before {
            self.note_counted_operands(&route.member, args);
            self.host().note_counted_registry_operands(
                &route.member,
                receiver,
                args,
                counted_before,
            );
            return;
        }
        if let Err(fail) = result {
            self.note_refused_registry_call(route, receiver, args, fail);
            return;
        }
        if let Some(session) = self.session.as_mut() {
            session.enter().note_game_mixin_hooked_answer(&route.member);
        }
    }

    /// Tell the opt-in registry record of a call that failed with nothing counted.
    #[cold]
    #[inline(never)]
    pub(super) fn note_refused_registry_call(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
        fail: &Fail,
    ) {
        let threw = matches!(
            fail,
            Fail::Throw { .. } | Fail::NullRegistry | Fail::NullRegistryTest
        );
        self.host()
            .note_refused_registry_call(&route.member, receiver, args, threw);
    }

    /// w1220 P5 re-check (R-P1-2): the hooked-answer rule at route entry, before any answer
    /// path. The bridge answers game members on many paths before (or instead of)
    /// `dispatch_checked` (equipment, block enums and records, root walks, colors, transfer,
    /// attachments, the DFU codec cache, the Java fast paths) and every new answer path is one
    /// more. So the note is made once, where every boxed, scalar and fast call enters
    /// (`State::boxed_answer`, both lane entries in `lanes.rs`, `call`), for the route's member, whether
    /// the call is then answered, counted or refused: a refused or counted call gets a mark it
    /// may not have needed, which is allowed. The one exception is a member whose game-file
    /// proof is active (`game_file_effects::Active::permits`): its closure was checked against
    /// the same Mixin changes and pins, so the counted rule decides it, as at the tail note.
    /// Once the root is unknown this is one lookup.
    ///
    /// It is also a use of the game, whatever Mixins hook: what the bootstrap pass did to the
    /// files waits no longer (`bootstrap_hold.rs`).
    pub(super) fn note_hooked_route_entry(&mut self, route: &Route) {
        self.use_game(&route.member.owner, &route.member.name);
        self.note_poi_map_exposed(&route.member);
        self.note_holder_rebinding(&route.member, false);
        if field_read(route) {
            return;
        }
        self.note_hooked_member(&route.member);
    }

    /// `poi_types.rs`: a call that may write `PoiTypes`' map unseen ends what its entries say.
    /// `block_enums.rs`: so does one that writes `BlockFamilies`' map. `registry_keys.rs`: and one
    /// that may take an id out of a registry, `registry_views.rs`: or put one in. `dispenser.rs`: and one that may register the brush.
    /// `valid_blocks.rs`: and one that may change BEEHIVE's set. `beacon_effects.rs`: and one that
    /// may change the beacon's effect tables. `villager_gifts.rs`: or the villagers' gifts.
    pub(super) fn note_poi_map_exposed(&mut self, member: &MethodRef) {
        if super::poi_types::exposes(member) {
            self.poi_map_exposed = true;
        }
        if super::block_enums::adds_family(member) {
            self.block_family_added = true;
        }
        if super::registry_keys::exposes(member) {
            self.registry_keys_exposed = true;
        }
        if super::registry_views::writes_registry(member) {
            self.registry_write_begins();
        }
        if super::registry_views::adds_alias(member) {
            self.registry_writes.alias_added();
        }
        if super::dispenser::exposes(member) {
            self.brush_behavior_exposed = true;
        }
        if super::valid_blocks::changes(member) {
            self.valid_blocks_unseen = true;
        }
        if super::beacon_effects::changes(member) {
            self.beacon_effects_unseen = true;
        }
        if super::villager_gifts::changes(member) {
            self.villager_gifts_unseen = true;
        }
    }

    /// `StdHost::note_holder_rebinding`, for a call the host may never see. `counted` says that it
    /// was counted at the mod's own site, where the receiver is not known. A routed call shows the
    /// host its receiver.
    pub(super) fn note_holder_rebinding(&mut self, member: &MethodRef, counted: bool) {
        if let Some(session) = self.session.as_mut() {
            session.host_mut().note_holder_rebinding(member, counted);
        }
    }

    /// The hooked-answer note for one game member a native answers outside the routed calls
    /// (re-check 2, R1-P2-1: `pack_component`, `vanilla_item_key`), or the member a route
    /// enters ([`Self::note_hooked_route_entry`]). An active game-file proof permits it.
    pub(super) fn note_hooked_member(&mut self, member: &MethodRef) {
        use horizon_native_java::Host;
        self.use_game(&member.owner, &member.name);
        let Some(session) = self.session.as_mut() else {
            return;
        };
        // The cheap test first: most calls of a launch are of game members, but a Mixin-free
        // launch hooks none of them, and a proof lookup formats the member.
        if !session.host_mut().game_mixin_hooked(&member.owner) || self.game_effects.permits(member)
        {
            return;
        }
        session.enter().note_game_mixin_hooked_answer(member);
    }

    /// [`Self::note_hooked_member`] for every game member a native's answer stands for, each
    /// as `owner#name` with its descriptor (a woven handler may sit in any of them).
    pub(super) fn note_hooked_members(&mut self, members: &[(&str, &str, &str)]) {
        for (owner, name, descriptor) in members {
            self.note_hooked_member(&MethodRef {
                owner: (*owner).into(),
                name: (*name).into(),
                descriptor: (*descriptor).into(),
            });
        }
    }

    /// Before anything can observe the session's files: the file epoch for a registration
    /// recorded on a path no dispatch accounted (module docs). While the bootstrap pass's
    /// effects wait there is none, and this is where they end when the game was used
    /// (`bootstrap_hold.rs`).
    pub(super) fn settle_registration_effects(&mut self) {
        if self.bootstrap_effects_wait() {
            return;
        }
        if let Some(session) = self.session.as_mut() {
            session.enter().account_pending_registration_effects();
        }
    }

    /// Mod code that Decaf did not let run to its end: the rest of an entrypoint that failed. Real
    /// Fabric goes on with it, and nobody knows what it does to the files. Sets the file epoch,
    /// with `why` as its cause.
    ///
    /// Not covered: a refusal that a mod catches. What it skips is unknown as well, but the file
    /// model keeps its answers there (docs/hotspot/sandbox.md, "Declared files").
    pub(super) fn note_unfinished_code(&mut self, why: &str) {
        if let Some(session) = self.session.as_mut() {
            session.enter().note_unfinished_code(why);
        }
    }
}

impl State {
    /// The entry of every boxed call (`boxed_answer`: `call`, `get_static`, `get_field`): the
    /// models are bound, the route's kind matches the shim's, and the hooked-answer note runs
    /// before any answer path (w1220 P5 re-check, R-P1-2). Re-check 2 (R1-P2-2) moved it here
    /// from `boxed_answer` so its note has a revert proof without a JVM.
    pub(super) fn enter_boxed_route(
        &mut self,
        id: i32,
        kind: Option<RouteKind>,
    ) -> Result<Arc<Route>, Fail> {
        self.ensure_models_bound()?;
        let route = Arc::clone(self.route(id)?);
        self.translations.enter(&route.member);
        if kind.is_some_and(|kind| kind != route.kind)
            || (kind.is_none() && !matches!(route.kind, RouteKind::Static | RouteKind::Virtual))
        {
            return Err(Fail::Refuse("route kind does not match the shim".into()));
        }
        let unseen = self.backend.poi_map_exposed;
        let brush_unseen = self.backend.brush_behavior_exposed;
        let set_unseen = self.backend.valid_blocks_unseen;
        self.backend.note_hooked_route_entry(&route);
        if !set_unseen && super::valid_blocks::adds(&route.member) {
            // `boxed_answer` marks it, unless the receiver turns out to be another type.
            self.backend.valid_blocks_unseen = false;
            self.backend.valid_block_add_open = true;
        }
        if !brush_unseen && super::dispenser::registers(&route.member) {
            // `boxed_answer` marks it, unless the item turns out to be another one.
            self.backend.brush_behavior_exposed = false;
            self.backend.brush_register_open = true;
        }
        if !unseen && super::poi_types::registers(&route.member) {
            // Every write of an answered registration is kept. `boxed_answer` marks any other.
            self.backend.poi_map_exposed = false;
            self.backend.poi_register_open = true;
        }
        Ok(route)
    }

    /// The entry of every object-lane call (`lanes.rs`'s `$object`): the models are bound, the
    /// route has a reference result, and the hooked-answer note runs before any answer path.
    /// [`Self::enter_boxed_route`]'s twin, for the same reason.
    pub(super) fn enter_object_lane(&mut self, id: i32) -> Result<Arc<Route>, Fail> {
        self.ensure_models_bound()?;
        let route = Arc::clone(self.route(id)?);
        self.translations.close();
        if !route.reference_result() {
            return Err(Fail::Refuse(
                "scalar route through reference result entry point".into(),
            ));
        }
        self.backend.note_hooked_route_entry(&route);
        if super::entity_data::needs_boxed_route(&route.member) {
            return self.count_entity_call(&route.member);
        }
        Ok(route)
    }
}

/// w1220 P5 re-check 2 (R2-P2-1): the owner a firing's note names. Every firing is game code
/// the server runs (a tick, a join, a block break: whatever Fabric API's own Mixin fires the
/// event from), and the host hands its listeners objects it built without that code.
const FIRING_OWNER: &str = "net/minecraft/server/MinecraftServer";

impl State {
    /// w1220 P5 re-check 2 (R2-P2-1): the hooked-answer note for one firing of `event` whose
    /// listeners run (`embed.rs`, `run_batch`). Real Fabric reaches a firing through game code
    /// the selected Mixins may have woven (`PlayerList.placeNewPlayer` and the `ServerPlayer`
    /// constructor before a join), and the host runs none of it: the server, levels and
    /// players a listener gets are the host's. Stage 2 (a)'s first step made a field read of
    /// such an object no hooked answer, which left a listener that only reads fields and then
    /// touches a file unmarked; this note closes that. The cause is a synthetic member of
    /// [`FIRING_OWNER`] naming the event. That stands for every game member only while the
    /// hooked rule is per launch (`game_mixin_hooks.rs`: any game target hooks every game
    /// member). A narrower rule must name the members that really fire `event`.
    pub(crate) fn note_firing_hooks(&mut self, event: horizon_native_java::events::GameEvent) {
        self.translations.close();
        self.backend.note_hooked_member(&MethodRef {
            owner: FIRING_OWNER.into(),
            name: format!("<firing {event:?}>"),
            descriptor: "()V".into(),
        });
    }
}

/// w1220 P5 re-check 2 (R1-P2-1): what `pack_component` answers, `WorldVersion.packVersion`
/// (the 26.3 server's version is a `WorldVersion$Simple`) and the `PackFormat` component it
/// reads. Each is noted when the native answers ([`Backend::note_hooked_members`]).
pub(super) const PACK_COMPONENT_MEMBERS: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/WorldVersion",
        "packVersion",
        "(Lnet/minecraft/server/packs/PackType;)Lnet/minecraft/server/packs/metadata/pack/PackFormat;",
    ),
    (
        "net/minecraft/WorldVersion$Simple",
        "packVersion",
        "(Lnet/minecraft/server/packs/PackType;)Lnet/minecraft/server/packs/metadata/pack/PackFormat;",
    ),
    (
        "net/minecraft/server/packs/metadata/pack/PackFormat",
        "major",
        "()I",
    ),
    (
        "net/minecraft/server/packs/metadata/pack/PackFormat",
        "minor",
        "()I",
    ),
];

/// w1220 P5 re-check 2 (R1-P2-1): what `root_stream::vanilla_item_key` answers, the item
/// registry's `byNameCodec` encode: `wrapAsHolder` (declared by `Registry`, implemented by
/// `MappedRegistry`), the reference's `key()` and the key's `identifier()`.
pub(super) const VANILLA_ITEM_KEY_MEMBERS: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/Registry",
        "byNameCodec",
        "()Lcom/mojang/serialization/Codec;",
    ),
    (
        "net/minecraft/core/Registry",
        "wrapAsHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
    ),
    (
        "net/minecraft/core/MappedRegistry",
        "wrapAsHolder",
        "(Ljava/lang/Object;)Lnet/minecraft/core/Holder;",
    ),
    (
        "net/minecraft/core/Holder$Reference",
        "key",
        "()Lnet/minecraft/resources/ResourceKey;",
    ),
    (
        "net/minecraft/resources/ResourceKey",
        "identifier",
        "()Lnet/minecraft/resources/Identifier;",
    ),
];

/// What `root_stream::vanilla_item` answers, the same codec's decode: the registry's `get` and
/// the reference's `value()`.
pub(super) const VANILLA_ITEM_READ_MEMBERS: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/core/Registry",
        "byNameCodec",
        "()Lcom/mojang/serialization/Codec;",
    ),
    (
        "net/minecraft/core/Registry",
        "get",
        "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
    ),
    (
        "net/minecraft/core/MappedRegistry",
        "get",
        "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
    ),
    (
        "net/minecraft/core/DefaultedMappedRegistry",
        "get",
        "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
    ),
    (
        "net/minecraft/core/Holder$Reference",
        "value",
        "()Ljava/lang/Object;",
    ),
];

/// What `note_enum_read` accounts for: a `StringRepresentable.fromEnum` codec's `decode`, the
/// `ExtraCodecs.orCompressed` codec it holds, and the lookup by name.
pub(super) const ENUM_READ_MEMBERS: &[(&str, &str, &str)] = &[
    (
        "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
        "decode",
        "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;",
    ),
    (
        "net/minecraft/util/ExtraCodecs$2",
        "decode",
        "(Lcom/mojang/serialization/DynamicOps;Ljava/lang/Object;)Lcom/mojang/serialization/DataResult;",
    ),
    (
        "net/minecraft/util/StringRepresentable",
        "createNameLookup",
        "([Ljava/lang/Object;Ljava/util/function/Function;)Ljava/util/function/Function;",
    ),
];

/// w1220 P5 stage 2 (a), step 1 (horizon-native-java `game_mixin_hooks.rs`): a read of an
/// existing object's field runs no code, woven or not, so it is never a hooked answer.
fn field_read(route: &Route) -> bool {
    route.kind == RouteKind::InstanceField
}

/// w1220 P5 re-check (R-P1-2): whether the `call` native's Java fast paths (`Util.make`,
/// `ListTag`'s one-call members, `mapOrDefault`), which answer with no bridge state borrowed,
/// must still borrow it once to note their route ([`State::note_fast_route_entry`]). True from
/// `install` until the session's file root is unknown; after that no note can add anything,
/// because the epoch is never reset. A launch whose hooks settle Mixin-free keeps borrowing:
/// a later reselection could hook its members again.
pub(super) static FAST_ROUTE_NOTES_DUE: AtomicBool = AtomicBool::new(true);

impl State {
    /// [`Backend::note_hooked_route_entry`] for a route the `call` native answers in Java.
    pub(super) fn note_fast_route_entry(&mut self, id: i32) {
        if let Some(route) = self.routes.get(id) {
            self.backend.note_hooked_route_entry(route);
        }
        // The runtime's view, which is the one the note reads: the host's own file table only
        // catches up when the runtime persists into it.
        if self
            .backend
            .session
            .as_mut()
            .is_some_and(|session| session.enter().file_epoch().0)
        {
            FAST_ROUTE_NOTES_DUE.store(false, Ordering::Release);
        }
    }
    /// Before a boxed `route` is dispatched: proves to the host which of its Java arguments
    /// (`raw`, converted to `args`) are objects whose class hierarchy, as the JVM gives it, holds
    /// no `BlockItem` ([`extends_named`]). Only
    /// per-object handles (`HostKind::JarObject`, one per Java object) are proven: a value
    /// equal to another object's could not name the object the JVM checked. The caller
    /// clears the proof when the call returns (`StdHost::clear_non_block_items`).
    pub(super) fn prove_registered_items(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        raw: Option<&JObjectArray>,
        args: &[Value],
    ) -> Result<(), Fail> {
        let Some(raw) = raw.filter(|array| !array.is_null()) else {
            return Ok(());
        };
        if !registration_route(route)
            || usize::try_from(env.get_array_length(raw)?).ok() != Some(args.len())
        {
            return Ok(());
        }
        let mut proven = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            if !matches!(arg, Value::Host(handle) if handle.kind() == HostKind::JarObject) {
                continue;
            }
            let Ok(at) = i32::try_from(index) else {
                break;
            };
            let object = env.get_object_array_element(raw, at)?;
            if object.is_null() {
                continue;
            }
            let block_item = extends_named(env, &object, BLOCK_ITEM)?;
            env.delete_local_ref(object)?;
            if !block_item {
                proven.push(arg.clone());
            }
        }
        self.backend.host().prove_non_block_items(proven);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! No JVM: the routes are pure, and the omission rule and the runtime's registration
    //! accounting need only the host (the listener table's own tests are horizon-native-java's
    //! `p5_registration_effects_*`). Each assertion fails on its own when the rule it covers is
    //! reverted.
    use super::*;
    use crate::bridge::{RouteKind, RouteSpec};
    use crate::facts::Facts;
    use horizon_native_java::{HostKind, HostRef, MethodRef, StdHost};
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

    /// The cause a file decision finds for the unknown root, if it is unknown.
    fn cause(state: &mut State) -> Option<String> {
        let context = state.backend.model_context();
        let (unknown, cause) = context.file_epoch();
        unknown.then(|| cause.map_or_else(String::new, |(m, _)| m.name.clone()))
    }

    #[test]
    fn what_a_failed_entrypoint_left_out_makes_the_files_unknown() {
        let mut state = State::new(StdHost::new(), Facts::default());
        state.ensure_models_bound().unwrap();
        state.note_launch_failures(&[]);
        assert_eq!(cause(&mut state), None);
        state.note_launch_failures(&["main demo.Mod: thrown".into()]);
        assert_eq!(
            cause(&mut state).as_deref(),
            Some("what a failed part of the launch left out")
        );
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

    /// Registers `demo:worn`, an item whose builder set `durability(32)`, through a static
    /// `Registry.register` route on a host built by `host`. The registration is modelled and
    /// its declaration recorded; the declaration cannot carry `minecraft:max_damage`, the
    /// registration's only count. `proven`: the item is proven no `BlockItem` for the call, as
    /// [`State::prove_registered_items`] proves it on the boxed path. Answers the counts and
    /// the file epoch's cause, if any. The selected Mixins are settled to none
    /// (`HostContext::settle_game_mixin_hooks`), so only the registration rules answer.
    fn register_worn(host: StdHost, proven: bool) -> (Vec<(String, usize)>, Option<String>) {
        register_worn_by(host, proven, "register", "Ljava/lang/Object;")
    }

    /// [`register_worn`] through `name`, which returns `result`: the item, or its holder.
    fn register_worn_by(
        host: StdHost,
        proven: bool,
        name: &str,
        result: &str,
    ) -> (Vec<(String, usize)>, Option<String>) {
        use horizon_native_java::Host;
        const PROPS: &str = "net/minecraft/world/item/Item$Properties";
        let keyed = format!(
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;){result}"
        );
        const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
        let mut state = State::new(host, Facts::default())
            .with_routes([RouteSpec {
                kind: RouteKind::Static,
                member: member("net/minecraft/core/Registry", name, &keyed),
            }])
            .unwrap();
        state.ensure_models_bound().unwrap();
        state
            .backend
            .model_context()
            .settle_game_mixin_hooks(Some(Vec::new()));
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
        if proven {
            state.host().prove_non_block_items(vec![item.clone()]);
        }
        let args = [registry, key, item.clone()];
        let answer = state.backend.dispatch(&route, None, &args, &[]).unwrap();
        state.host().clear_non_block_items();
        if name == "register" {
            assert_eq!(answer, item);
        } else {
            let Value::Host(holder) = &answer else {
                panic!("{answer:?}");
            };
            assert_eq!(
                state.host().current_holder_registration(holder),
                Some(&item)
            );
            // Not for a count that is no omission, nor for a holder of another object.
            let answered = Ok(answer.clone());
            let backend = &mut state.backend;
            assert!(backend.omission_only_registration(&route, &args, &answered, 0, 0));
            assert!(!backend.omission_only_registration(&route, &args, &answered, 0, 1));
            let mut other = args.clone();
            other[2] = state.java_object("demo/Item").unwrap();
            let backend = &mut state.backend;
            assert!(!backend.omission_only_registration(&route, &other, &answered, 0, 0));
        }
        assert_eq!(state.host().registrations().len(), 1);
        assert!(state.host().registrations()[0].declaration.is_some());
        let counts = state.host().unknown_host_calls();
        (counts, epoch_cause(&mut state))
    }

    /// The file epoch's cause as `owner#name`, `<direct>` without one, `None` while the root
    /// is known.
    fn epoch_cause(state: &mut State) -> Option<String> {
        match state.backend.model_context().file_epoch() {
            (false, _) => None,
            (true, cause) => Some(cause.map_or_else(
                || "<direct>".to_owned(),
                |(m, _)| format!("{}#{}", m.owner, m.name),
            )),
        }
    }

    /// w1220 P5 review (P2-1): one game answer with nothing counted, after the selected Mixins
    /// were settled to `changes` (`None`: never settled): `ResourceKey.create` through a static
    /// route (the model session's runtime answers it), or, with `field`, `Registries.ITEM`
    /// through a static-field route (the host door: no runtime frame). Answers the file epoch's
    /// cause.
    fn answer(field: bool, changes: Option<Option<Vec<String>>>) -> Option<String> {
        use horizon_native_java::Host;
        const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
        const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
        let spec = if field {
            RouteSpec {
                kind: RouteKind::StaticField,
                member: member("net/minecraft/core/registries/Registries", "ITEM", KEY),
            }
        } else {
            RouteSpec {
                kind: RouteKind::Static,
                member: member("net/minecraft/resources/ResourceKey", "create", CREATE),
            }
        };
        let mut state = State::new(
            StdHost::new().with_real_fabric_selection(),
            Facts::default(),
        )
        .with_routes([spec])
        .unwrap();
        state.ensure_models_bound().unwrap();
        if let Some(changes) = changes {
            state
                .backend
                .model_context()
                .settle_game_mixin_hooks(changes);
        }
        let route = Arc::clone(state.route(0).unwrap());
        let args = if field {
            vec![]
        } else {
            let items = state
                .host()
                .get_static(&member(
                    "net/minecraft/core/registries/Registries",
                    "ITEM",
                    KEY,
                ))
                .unwrap();
            vec![
                items,
                Value::Host(HostRef::new(HostKind::Identifier, "demo:key")),
            ]
        };
        state.backend.dispatch(&route, None, &args, &[]).unwrap();
        assert_eq!(state.host().unknown_host_call_count(), 0);
        epoch_cause(&mut state)
    }

    /// w1220 P5 review (P2-1): a game member the bridge answered while a selected Mixin may
    /// hook it marks the root, with the member as the cause; nothing was counted. Each
    /// assertion fails on its own when the arm it covers is reverted.
    #[test]
    fn a_hooked_answer_marks_the_root() {
        const CREATE: Option<&str> = Some("net/minecraft/resources/ResourceKey#create");
        const ITEM: Option<&str> = Some("net/minecraft/core/registries/Registries#ITEM");
        let create_key = |changes| answer(false, changes);
        assert_eq!(create_key(None).as_deref(), CREATE, "never settled");
        assert_eq!(create_key(Some(None)).as_deref(), CREATE, "unknown changes");
        assert_eq!(
            create_key(Some(Some(vec!["?".into()]))).as_deref(),
            CREATE,
            "an unresolved target"
        );
        assert_eq!(
            create_key(Some(Some(vec![
                "net/minecraft/world/level/block/Block#<init>".into()
            ])))
            .as_deref(),
            CREATE,
            "any game target"
        );
        assert_eq!(create_key(Some(Some(Vec::new()))), None, "no target at all");
        assert_eq!(
            create_key(Some(Some(vec!["demo/ModClass#tick".into()]))),
            None,
            "a mod target only"
        );
        // The host door answers without a runtime frame: the bridge's own note marks it.
        assert_eq!(answer(true, None).as_deref(), ITEM, "a host-door answer");
        assert_eq!(
            answer(true, Some(Some(Vec::new()))),
            None,
            "no target at all"
        );
    }

    /// w1220 P5 re-check (R-P1-2): the hooked-answer note is made where a call enters, before
    /// any answer path, so a path that answers (or refuses) without reaching the dispatch's
    /// tail is marked too. A scalar lane call of a reference route is refused before anything
    /// answers it, and still marks while a selected Mixin may hook the member; the Java fast
    /// paths' note marks once, and stops borrowing the state when the root is unknown. Each
    /// assertion fails when its entry note is reverted.
    #[test]
    fn a_hooked_route_is_marked_where_it_enters() {
        const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
        let state = |changes: Option<Vec<String>>| {
            let mut state = State::new(
                StdHost::new().with_real_fabric_selection(),
                Facts::default(),
            )
            .with_routes([RouteSpec {
                kind: RouteKind::Static,
                member: member("net/minecraft/resources/ResourceKey", "create", CREATE),
            }])
            .unwrap();
            state.ensure_models_bound().unwrap();
            state
                .backend
                .model_context()
                .settle_game_mixin_hooks(changes);
            state
        };
        let lane = |changes: Option<Vec<String>>| {
            let mut state = state(changes);
            let refused = super::super::lanes::invoke(&mut state, None, 0, 0, [0, 0]);
            assert!(matches!(refused, Err(Fail::Refuse(_))), "{refused:?}");
            assert_eq!(state.host().unknown_host_call_count(), 0);
            epoch_cause(&mut state)
        };
        const CAUSE: Option<&str> = Some("net/minecraft/resources/ResourceKey#create");
        assert_eq!(lane(None).as_deref(), CAUSE, "unknown changes");
        assert_eq!(lane(Some(Vec::new())), None, "no target at all");
        // Re-check 2 (R1-P2-2), revert proofs each on its own: dropping the note from
        // `enter_boxed_route` or `enter_object_lane` leaves that entry's root known.
        let boxed = |changes: Option<Vec<String>>| {
            let mut state = state(changes);
            state.enter_boxed_route(0, None).unwrap();
            epoch_cause(&mut state)
        };
        assert_eq!(boxed(None).as_deref(), CAUSE, "a boxed call");
        assert_eq!(boxed(Some(Vec::new())), None, "a boxed call, no target");
        let object = |changes: Option<Vec<String>>| {
            let mut state = state(changes);
            state.enter_object_lane(0).unwrap();
            epoch_cause(&mut state)
        };
        assert_eq!(object(None).as_deref(), CAUSE, "an object lane");
        assert_eq!(object(Some(Vec::new())), None, "an object lane, no target");
        let mut fast = state(None);
        FAST_ROUTE_NOTES_DUE.store(true, Ordering::Release);
        fast.note_fast_route_entry(0);
        assert_eq!(epoch_cause(&mut fast).as_deref(), CAUSE, "a fast path");
        assert!(!FAST_ROUTE_NOTES_DUE.load(Ordering::Acquire));
    }

    /// A registration `poi_types.rs` may answer leaves the map seen until its answer is known, on
    /// the boxed entry alone. A map with unseen states stays so.
    #[test]
    fn a_poi_registration_exposes_the_map_only_when_not_answered() {
        const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
        const HELPER: &str = "net/fabricmc/fabric/api/object/builder/v1/world/poi/PoiHelper";
        const TYPE: &str = "Lnet/minecraft/world/entity/ai/village/poi/PoiType;";
        let key = format!(
            "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/util/Set;II){TYPE}"
        );
        let blocks = format!(
            "(Lnet/minecraft/resources/Identifier;II[Lnet/minecraft/world/level/block/Block;){TYPE}"
        );
        let iterable =
            format!("(Lnet/minecraft/resources/Identifier;IILjava/lang/Iterable;){TYPE}");
        let unknown = format!("(Lnet/minecraft/resources/Identifier;IILjava/util/Set;){TYPE}");
        for (owner, name, desc, waits) in [
            (POI, "register", key.as_str(), true),
            (HELPER, "register", blocks.as_str(), true),
            (HELPER, "register", iterable.as_str(), true),
            (HELPER, "register", unknown.as_str(), false),
            (
                POI,
                "registerBlockStates",
                "(Lnet/minecraft/core/Holder;Ljava/util/Set;)V",
                false,
            ),
        ] {
            let state = || {
                let mut state = State::new(StdHost::new(), Facts::default())
                    .with_routes([RouteSpec {
                        kind: RouteKind::Static,
                        member: member(owner, name, desc),
                    }])
                    .unwrap();
                state.ensure_models_bound().unwrap();
                state
            };
            let mut boxed = state();
            boxed.enter_boxed_route(0, None).unwrap();
            assert_eq!(
                (
                    boxed.backend.poi_map_exposed,
                    boxed.backend.poi_register_open
                ),
                (!waits, waits),
                "{owner}#{name}{desc}"
            );
            let mut unseen = state();
            unseen.backend.poi_map_exposed = true;
            unseen.enter_boxed_route(0, None).unwrap();
            assert!(unseen.backend.poi_map_exposed);
            assert!(!unseen.backend.poi_register_open);
            // No lane answers one.
            let mut lane = state();
            let route = Arc::clone(lane.route(0).unwrap());
            lane.backend.note_hooked_route_entry(&route);
            assert!(lane.backend.poi_map_exposed);
        }
    }

    /// `sound_event.rs` in the host stops answering what a game reference holds after one of these.
    #[test]
    fn a_call_that_may_bind_a_game_reference_again_is_noted() {
        const REFERENCE: &str = "net/minecraft/core/Holder$Reference";
        for (owner, name, routed, counted) in [
            (
                "dev/worldgen/lithostitched/mixin/common/HolderReferenceAccessor",
                "setValue",
                true,
                true,
            ),
            (
                "com/supermartijn642/core/extensions/CoreLibMappedRegistry",
                "supermartijn642corelibSetRegisterOverrides",
                true,
                true,
            ),
            // A mod's own subclass runs this through a route.
            (REFERENCE, "bindValue", false, true),
            (REFERENCE, "value", false, false),
            ("demo/Setting", "setValue", false, false),
        ] {
            let desc = "(Ljava/lang/Object;)V";
            let state = || {
                let mut state = State::new(StdHost::new(), Facts::default())
                    .with_routes([RouteSpec {
                        kind: RouteKind::Static,
                        member: member(owner, name, desc),
                    }])
                    .unwrap();
                state.ensure_models_bound().unwrap();
                state
            };
            let mut entered = state();
            let route = Arc::clone(entered.route(0).unwrap());
            entered.backend.note_hooked_route_entry(&route);
            let seen = entered.backend.host().vanilla_holders_rebound();
            assert_eq!(seen, routed, "{owner}#{name}");
            let mut site = state();
            site.note_counted_poi_write(&member(owner, name, desc));
            let seen = site.backend.host().vanilla_holders_rebound();
            assert_eq!(seen, counted, "{owner}#{name}");
        }
    }

    /// w1220 P5 stage 2 (a), step 1: a read of an existing object's field runs no code, woven
    /// or not, so the bridge never marks it as a hooked answer, at entry or after it, while
    /// a static read under the same unsettled hooks marks. Revert: dropping `field_read` from
    /// either note marks the field read.
    #[test]
    fn a_field_read_is_never_a_hooked_answer() {
        const VEC2: &str = "net/minecraft/world/phys/Vec2";
        let mut state = State::new(
            StdHost::new().with_real_fabric_selection(),
            Facts::default(),
        )
        .with_routes([
            RouteSpec {
                kind: RouteKind::StaticField,
                member: member(VEC2, "ZERO", "Lnet/minecraft/world/phys/Vec2;"),
            },
            RouteSpec {
                kind: RouteKind::InstanceField,
                member: member(VEC2, "x", "F"),
            },
            RouteSpec {
                kind: RouteKind::StaticField,
                member: member(VEC2, "ONE", "Lnet/minecraft/world/phys/Vec2;"),
            },
        ])
        .unwrap();
        state.ensure_models_bound().unwrap();
        let [zero, x, one] = [0, 1, 2].map(|id| Arc::clone(state.route(id).unwrap()));
        // The receiver, made while no selected Mixin hooks anything.
        state
            .backend
            .model_context()
            .settle_game_mixin_hooks(Some(Vec::new()));
        let vector = state.backend.dispatch(&zero, None, &[], &[]).unwrap();
        assert_eq!(epoch_cause(&mut state), None);
        state.backend.model_context().settle_game_mixin_hooks(None);
        state.backend.note_hooked_route_entry(&x);
        let answer = state.backend.dispatch(&x, Some(&vector), &[], &[]).unwrap();
        assert_eq!(answer, Value::Float(0.0));
        assert_eq!(state.host().unknown_host_call_count(), 0);
        assert_eq!(epoch_cause(&mut state), None, "a field read");
        state.backend.note_hooked_route_entry(&one);
        state.backend.dispatch(&one, None, &[], &[]).unwrap();
        assert_eq!(
            epoch_cause(&mut state).as_deref(),
            Some("net/minecraft/world/phys/Vec2#ONE"),
            "a static read"
        );
    }

    type RegistryCallResults = (
        Vec<String>,
        Vec<(String, usize)>,
        Option<String>,
        Option<Box<horizon_native_java::registry_attempts::RegistryAttempts>>,
    );

    /// Dispatches the recorded registry members, each counted by the host, then a lookup on a
    /// placeholder registry, which counts nothing. Answers what the bridge answered, the counts,
    /// the epoch's cause and the record.
    fn registry_calls(record: bool) -> RegistryCallResults {
        use horizon_native_java::Host;
        const REGISTRY: &str = "net/minecraft/core/Registry";
        const CREATE: &str = "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/resources/ResourceKey;";
        let spec = |kind, name: &str, descriptor: &str| RouteSpec {
            kind,
            member: member(REGISTRY, name, descriptor),
        };
        let mut state = State::new(
            StdHost::new().with_real_fabric_selection(),
            Facts::default(),
        )
        .with_routes([
            spec(
                RouteKind::Virtual,
                "addAlias",
                "(Lnet/minecraft/resources/Identifier;Lnet/minecraft/resources/Identifier;)V",
            ),
            spec(
                RouteKind::Virtual,
                "getOptional",
                "(Lnet/minecraft/resources/Identifier;)Ljava/util/Optional;",
            ),
            spec(
                RouteKind::Virtual,
                "get",
                "(Lnet/minecraft/resources/ResourceKey;)Ljava/util/Optional;",
            ),
            spec(
                RouteKind::Static,
                "register",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            spec(
                RouteKind::Static,
                "registerForHolder",
                "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/Identifier;Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
            ),
        ])
        .unwrap();
        state.ensure_models_bound().unwrap();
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
        let id = |text: &str| Value::Host(HostRef::new(HostKind::Identifier, text));
        let key = host
            .invoke(
                &member("net/minecraft/resources/ResourceKey", "create", CREATE),
                &[items, id("demo:absent")],
            )
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), 0);
        if record {
            host.record_registry_attempts("7");
        }
        let placeholder =
            crate::bridge::placeholder_value(&member("demo/A", "registry", "()Ldemo/B;"));
        let null = Value::Ref(None);
        let calls = [
            (0, Some(&registry), vec![id("demo:old"), id("demo:new")]),
            (1, Some(&registry), vec![id("demo:absent")]),
            (2, Some(&registry), vec![key.clone()]),
            // The game throws for a null value, so the host counts both.
            (3, None, vec![registry.clone(), key.clone(), null.clone()]),
            (4, None, vec![registry.clone(), id("demo:held"), null]),
            (2, Some(&placeholder), vec![key]),
        ];
        let answers = calls
            .into_iter()
            .map(|(at, receiver, args)| {
                let route = Arc::clone(state.route(at).unwrap());
                let answer = state.backend.dispatch(&route, receiver, &args, &[]);
                format!("{answer:?}")
            })
            .collect();
        let counts = state.host().unknown_host_calls();
        let attempts = state.host().take_registry_attempts();
        (answers, counts, epoch_cause(&mut state), attempts)
    }

    /// The registry record names what each counted or refused call was about, and changes no
    /// answer, count or mark. Revert: without the operands noted after a dispatch every counted
    /// row is unnamed.
    #[test]
    fn the_registry_record_names_each_counted_call_and_changes_nothing() {
        use horizon_native_java::registry_attempts::{Operand, Status};
        let (plain, plain_counts, plain_cause, none) = registry_calls(false);
        let (answers, counts, cause, attempts) = registry_calls(true);
        assert!(none.is_none());
        assert_eq!(answers, plain);
        assert_eq!(counts, plain_counts);
        assert_eq!(cause, plain_cause);
        let attempts = attempts.unwrap();
        assert_eq!((attempts.counted, attempts.refused), (5, 1), "{attempts:?}");
        for (member, times) in &counts {
            // The placeholder receiver below is refused under the same get signature,
            // without a host count. Check it separately from the counted dispatch.
            let rows = attempts
                .rows
                .iter()
                .filter(|row| row.status == Status::Counted && row.member == *member);
            assert_eq!(rows.count(), *times, "{member}");
        }
        let item = Operand::Registry("minecraft:item".into());
        let id = |text: &str| Operand::Id(text.into());
        let key = Operand::Key {
            registry: Some("minecraft:item".into()),
            id: Some("demo:absent".into()),
        };
        let wanted = [
            (&item, vec![id("demo:old"), id("demo:new")]),
            (&item, vec![id("demo:absent")]),
            (&item, vec![key.clone()]),
            (&item, vec![key.clone()]),
            (&item, vec![id("demo:held")]),
            (
                &Operand::Placeholder("demo/A#registry()Ldemo/B;".into()),
                vec![key],
            ),
        ];
        assert_eq!(attempts.rows.len(), wanted.len());
        for (index, (row, (registry, ids))) in attempts.rows.iter().zip(wanted).enumerate() {
            let operands = row.operands.as_ref().unwrap_or_else(|| panic!("{row:?}"));
            assert_eq!((&operands.registry, &operands.ids), (registry, &ids));
            assert_eq!((row.seq, row.slot.as_str()), (index as u64, "7"));
            let refused = index == 5;
            let status = if refused {
                Status::Refused
            } else {
                Status::Counted
            };
            assert_eq!(row.status, status, "{row:?}");
            assert_eq!(row.host_total, if refused { 5 } else { index + 1 });
        }
    }

    /// Stage 1.2's revert proof: on a real-Fabric launch the omission-only registration of an
    /// item the JVM proved no `BlockItem` leaves the root known. Reverting
    /// `Host::declaration_omissions_only` (or the bridge's `omission_only_registration`) marks
    /// it with cause `Registry#register` through the counted omission.
    #[test]
    fn an_omission_only_registration_keeps_the_root_known() {
        let (counts, cause) = register_worn(StdHost::new().with_real_fabric_selection(), true);
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert!(
            counts[0]
                .0
                .contains("the declaration cannot carry minecraft:max_damage"),
            "{counts:?}"
        );
        assert_eq!(cause, None);
    }

    /// `registerForHolder` counts the same omission and still answers the holder: Puzzles Lib
    /// keeps it. Without the holder rule the dispatch is refused as a counted call.
    #[test]
    fn an_omission_only_holder_registration_answers_its_holder() {
        let (counts, cause) = register_worn_by(
            StdHost::new().with_real_fabric_selection(),
            true,
            "registerForHolder",
            "Lnet/minecraft/core/Holder$Reference;",
        );
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert!(
            counts[0]
                .0
                .contains("the declaration cannot carry minecraft:max_damage"),
            "{counts:?}"
        );
        assert_eq!(cause, None);
    }

    /// The item proof's revert test: the same registration without the JVM's hierarchy
    /// answer may be a `BlockItem` (`BlockItemTracker` runs mod code), so the runtime marks
    /// the root for the registration itself, after the call it dispatched.
    #[test]
    fn an_unproven_item_marks_the_root() {
        let (counts, cause) = register_worn(StdHost::new().with_real_fabric_selection(), false);
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert_eq!(
            cause.as_deref(),
            Some("net/minecraft/core/Registry#register")
        );
    }

    /// A launch the real Fabric Loader did not select marks the root even for a proven item:
    /// both the listener table and the omission rule are Fabric's.
    #[test]
    fn the_same_registration_marks_without_real_fabric() {
        let (counts, cause) = register_worn(StdHost::new(), true);
        assert_eq!(counts.len(), 1, "{counts:?}");
        assert_eq!(
            cause.as_deref(),
            Some("net/minecraft/core/Registry#register")
        );
    }
}
