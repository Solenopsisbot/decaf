//! w1220 P5 stage 1: the file effects of an answered registration, the bridge's part.
//!
//! Real Fabric runs registry-sync's entry-added listeners inside every `Registry.register`; the
//! host only records the registration. Which recorded registrations are proven file-inert, and
//! the rule that every other one sets the file epoch, live in horizon-native-java
//! (`fabric_registry.rs`, "Registration effects"). The runtime applies it after each call it
//! dispatches, before the next instruction. The bridge adds three things:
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
use crate::runtime::{HostKind, MethodRef};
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
        use crate::runtime::Host;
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
        self.enter_window(&route.member)?;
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
        self.enter_window(&route.member)?;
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
    pub(crate) fn note_firing_hooks(&mut self, event: crate::runtime::events::GameEvent) {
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
    ///
    /// An error sends the call to its route, which counts it (`bootstrap_window.rs`).
    pub(super) fn note_fast_route_entry(&mut self, id: i32) -> Result<(), Fail> {
        if let Some(route) = self.routes.get(id) {
            self.fast_in_window(&route.member)?;
            self.backend.note_hooked_route_entry(route);
        }
        // The runtime's view, which is the one the note reads: the host's own file table only
        // catches up when the runtime persists into it.
        if self
            .backend
            .session
            .as_mut()
            .is_some_and(|session| session.enter().file_epoch().0)
            && !self.backend.window.pending()
        {
            FAST_ROUTE_NOTES_DUE.store(false, Ordering::Release);
        }
        Ok(())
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
