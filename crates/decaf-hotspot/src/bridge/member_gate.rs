//! The gate every game member passes before the bridge answers it.
//!
//! `horizon_native_java`'s `game_member_gate.rs` says what is asked and why. The bridge has many
//! ways to an answer that never reach the model session (block enums, holder references, root
//! walks, colors, worker threads, Java fast paths), so the route table's `Routes::get_gated`
//! requires a private [`GateToken`] that ONLY this module can construct. No other production
//! module can obtain an `&Arc<Route>` without entering through one of the gated accessors below:
//!
//! * every boxed call, `getStatic` and `getField` in [`State::enter_boxed_route`];
//! * every scalar lane in [`State::enter_scalar_lane`], and every object lane in
//!   [`State::enter_object_lane`] (checking the receiver before any early return, N6);
//! * a call that a Java fast path answers in [`State::admits_fast_route`];
//! * a worker-thread game call in [`State::admits_worker_route`] (B-W1);
//! * an auxiliary bridge route lookup in [`State::admit_route`];
//! * a native that answers game members without a route in [`Backend::answers_for`].
//!
//! Unadmitted constructors (B-W5) count, install a [`Placeholder`] on the receiver so any later
//! use refuses, and throw `IllegalStateException: Registry is already frozen` when called
//! post-freeze on an intrusive-holder game class instead of swallowing real Fabric's exception.
use super::lanes;
use super::{
    Backend, Fail, JNIEnv, JObject, JObjectArray, MethodRef, Produced, Route, RouteKind, State,
    Value, null_receiver, placeholder_value,
};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// Zero-sized capability token with a private field: only `bridge/member_gate.rs` can construct
/// one, making an ungated read of `Routes::get_gated` a compile error everywhere else.
pub(super) struct GateToken(());

/// A call that entered the bridge: a model may answer it, or it is counted.
pub(super) enum Entry {
    Answer(Arc<Route>),
    Count(Arc<Route>),
}

/// What [`State::admits_fast_route`] last said about each static route, for a fast call that comes
/// while the state is borrowed. Virtual routes require checking the receiver and are never cached.
static FAST_ADMITTED: Mutex<Option<HashMap<i32, bool>>> = Mutex::new(None);

/// Forget it: a session was installed.
pub(super) fn forget_fast_routes() {
    *FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// What a static fast call may do that cannot borrow the state.
pub(super) fn last_admitted(id: i32) -> bool {
    let admitted = FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner());
    admitted.as_ref().and_then(|a| a.get(&id)) == Some(&true)
}

/// Game constructors whose 26.3 bytecode calls `BuiltInRegistries.*.createIntrusiveHolder(this)`,
/// which throws `IllegalStateException("Registry is already frozen")` after registry freeze.
pub(super) fn is_intrusive_holder_constructor(member: &MethodRef) -> bool {
    member.name == "<init>"
        && matches!(
            member.owner.as_str(),
            "net/minecraft/world/level/block/entity/BlockEntityType"
                | "net/minecraft/world/level/block/Block"
                | "net/minecraft/world/item/Item"
                | "net/minecraft/world/entity/EntityType"
                | "net/minecraft/world/level/material/Fluid"
                | "net/minecraft/world/level/gameevent/GameEvent"
        )
}

impl Backend {
    /// Whether a model may answer the member of `route` for `receiver` in this launch.
    /// Fails closed when no session is open (`None`).
    pub(super) fn admits(&mut self, route: &Route, receiver: Option<&Value>) -> bool {
        self.session
            .as_mut()
            .is_some_and(|session| session.host_mut().admits_game_call(&route.member, receiver))
    }

    /// For a native that answers `members` (`owner`, name, descriptor) without a route: whether it
    /// may. Then the hooked-answer note is made for each, as at a route's entry. When it may not,
    /// the native declines, and the calls it stands for run and count.
    #[must_use]
    pub(super) fn answers_for(&mut self, members: &[(&str, &str, &str)]) -> bool {
        let admitted = self.admits_members(members);
        if admitted {
            self.note_hooked_members(members);
        }
        admitted
    }

    /// [`Self::answers_for`] for a native that notes its answer elsewhere, or changes nothing.
    /// Fails closed when no session is open (`None`).
    #[must_use]
    pub(super) fn admits_members(&mut self, members: &[(&str, &str, &str)]) -> bool {
        self.session.as_mut().is_some_and(|session| {
            let host = session.host_mut();
            members.iter().all(|(owner, name, descriptor)| {
                host.admits_game_member(&MethodRef {
                    owner: (*owner).into(),
                    name: (*name).into(),
                    descriptor: (*descriptor).into(),
                })
            })
        })
    }

    /// Count a call of a member that is not admitted. A reference result or constructor produces a
    /// placeholder (installed on the receiver by `count_boxed`/`count_lane` for constructors), and
    /// a primitive is what any other counted call gives.
    #[cold]
    pub(super) fn count_unadmitted(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, Fail> {
        let r = &route.member;
        self.host_calls += 1;
        let before = self.host().unknown_host_call_count();
        self.record_counted_member(r)?;
        for value in receiver.into_iter().chain(args) {
            self.host().invalidate_food_operand(value);
        }
        self.account_registration_effects(route);
        let result = if route.reference_result() || route.is_constructor {
            Ok(placeholder_value(r))
        } else {
            Ok(match route.result_code {
                b'V' => Value::Void,
                b'J' => Value::Long(0),
                b'F' | b'D' => Value::Float(0.0),
                _ => Value::Int(0),
            })
        };
        self.note_game_mixin_hooked_answer(route, receiver, args, &result, before);
        if !route.reference_result() {
            super::Door::Host.refuse_placeholder_arguments(args)?;
            if route.result_code != b'V' && self.guards_primitives(r, receiver) {
                return Err(Fail::Counted);
            }
        }
        result
    }
}

impl State {
    fn gated_route(&self, id: i32) -> Result<Arc<Route>, Fail> {
        self.routes
            .get_gated(id, GateToken(()))
            .cloned()
            .ok_or_else(|| Fail::Refuse(format!("invalid route {id}")))
    }

    pub(super) fn entry_with(&mut self, route: Arc<Route>, receiver: Option<&Value>) -> Entry {
        if self.backend.admits(&route, receiver) {
            Entry::Answer(route)
        } else {
            Entry::Count(route)
        }
    }

    /// Gate-checked lookup for auxiliary bridge paths (`command_source`, `component_fields`,
    /// `chat_events`, `reload_listeners`, `map_or_default`, `set_component_codec`, `model_call`).
    /// Returns `Ok(None)` when the route is unadmitted by the member gate.
    pub(super) fn admit_route(
        &mut self,
        id: i32,
        receiver: Option<&Value>,
    ) -> Result<Option<Arc<Route>>, Fail> {
        let route = self.gated_route(id)?;
        Ok(self.backend.admits(&route, receiver).then_some(route))
    }

    /// Whether a worker thread (`worker_answers.rs`) may answer route `id` (B-W1).
    pub(super) fn admits_worker_route(&mut self, id: i32) -> bool {
        let Some(route) = self.routes.get_gated(id, GateToken(())).cloned() else {
            return false;
        };
        self.backend.admits(&route, None)
    }

    /// The entry of every boxed call (`boxed_answer`: `call`, `get_static`, `get_field`): the
    /// models are bound, the route's kind matches the shim's, and the hooked-answer note runs
    /// before any answer path.
    pub(super) fn enter_boxed_route(
        &mut self,
        id: i32,
        kind: Option<RouteKind>,
    ) -> Result<Entry, Fail> {
        self.ensure_models_bound()?;
        let route = self.gated_route(id)?;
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
            self.backend.valid_blocks_unseen = false;
            self.backend.valid_block_add_open = true;
        }
        if !brush_unseen && super::dispenser::registers(&route.member) {
            self.backend.brush_behavior_exposed = false;
            self.backend.brush_register_open = true;
        }
        if !unseen && super::poi_types::registers(&route.member) {
            self.backend.poi_map_exposed = false;
            self.backend.poi_register_open = true;
        }
        Ok(self.entry_with(route, None))
    }

    /// The entry of every scalar lane call (`lanes.rs`'s `$scalar`). Checks the gate WITH the
    /// receiver before any early return (N6).
    pub(super) fn enter_scalar_lane(&mut self, id: i32, recv: i64) -> Result<Entry, Fail> {
        self.ensure_models_bound()?;
        self.translations.close();
        let route = self.gated_route(id)?;
        self.backend.note_hooked_route_entry(&route);
        let receiver = if recv == 0 {
            None
        } else {
            self.handles.get(recv).cloned()
        };
        Ok(self.entry_with(route, receiver.as_ref()))
    }

    /// The entry of every object-lane call (`lanes.rs`'s `$object`). Checks the gate WITH the
    /// receiver before any early return (N6).
    pub(super) fn enter_object_lane(&mut self, id: i32, recv: i64) -> Result<Entry, Fail> {
        self.ensure_models_bound()?;
        let route = self.gated_route(id)?;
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
        let receiver = if recv == 0 {
            None
        } else {
            self.handles.get(recv).cloned()
        };
        Ok(self.entry_with(route, receiver.as_ref()))
    }

    /// Record the hooked-answer note for a fast route entry.
    pub(super) fn note_fast_route_entry(&mut self, id: i32) {
        if let Some(route) = self.routes.get_gated(id, GateToken(())).cloned() {
            self.backend.note_hooked_route_entry(&route);
        }
        if self
            .backend
            .session
            .as_mut()
            .is_some_and(|session| session.enter().file_epoch().0)
        {
            super::registration_effects::FAST_ROUTE_NOTES_DUE.store(false, Ordering::Release);
        }
    }

    /// Whether a Java fast path may answer route `id` with optional `receiver` (N6).
    pub(super) fn admits_fast_route(&mut self, id: i32, receiver: Option<&Value>) -> bool {
        let Some(route) = self.routes.get_gated(id, GateToken(())).cloned() else {
            return false;
        };
        let admitted = self.backend.admits(&route, receiver);
        if route.kind == RouteKind::Static && receiver.is_none() {
            let mut known = FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner());
            known.get_or_insert_default().insert(id, admitted);
        }
        admitted
    }

    /// Check if an unadmitted constructor would throw real Fabric's post-freeze exception (B-W5).
    fn check_post_freeze_constructor(&self, route: &Route) -> Result<(), Fail> {
        if route.is_constructor
            && is_intrusive_holder_constructor(&route.member)
            && !self.before_freeze
            && self.facts.pinned_fabric_surface()
        {
            return Err(Fail::Throw {
                class: "java/lang/IllegalStateException".into(),
                message: Some("Registry is already frozen".into()),
            });
        }
        Ok(())
    }

    /// A boxed call of a member that is not admitted: its operands are read, and it is counted.
    #[cold]
    pub(super) fn count_boxed<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Arc<Route>,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Produced<'l>, Fail> {
        let receiver = match route.kind {
            RouteKind::Virtual | RouteKind::InstanceField => {
                if recv.is_null() {
                    return Err(null_receiver());
                }
                Some(if route.is_constructor {
                    self.decode_constructor_receiver(env, recv)?
                } else {
                    self.decode_value(env, recv, "Ljava/lang/Object;")?
                })
            }
            _ => None,
        };
        let args = match args {
            Some(args) => self.args(env, args, &route.params, None)?,
            None => Vec::new(),
        };
        let answer = self
            .backend
            .dispatch_checked(route, receiver.as_ref(), &args, &[], false)?;
        if route.is_constructor {
            let receiver_id = receiver.as_ref().and_then(|v| self.handles.id(v));
            self.install_constructor(route, receiver_id.unwrap_or(0), &answer)?;
            self.check_post_freeze_constructor(route)?;
            return Ok(Produced::Value(Value::Void, Arc::clone(&route.result)));
        }
        Ok(Produced::Value(answer, Arc::clone(&route.result)))
    }

    /// The same for a lane.
    #[cold]
    pub(super) fn count_lane<const N: usize>(
        &mut self,
        route: &Arc<Route>,
        recv: i64,
        args: [i64; N],
    ) -> Result<Value, Fail> {
        let answer = lanes::dispatch(&mut self.backend, &self.handles, route, recv, args, &[])?;
        if route.is_constructor {
            self.install_constructor(route, recv, &answer)?;
            self.check_post_freeze_constructor(route)?;
            return Ok(Value::Void);
        }
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "member_gate_tests.rs"]
mod tests;
