//! The gate every game member passes before the bridge answers it.
//!
//! `horizon_native_java`'s `game_member_gate.rs` says what is asked and why. The bridge has many
//! ways to an answer that never reach the model session (block enums, holder references, root
//! walks, colors, the Java fast paths), so the question is asked where a call enters, before the
//! first of them:
//!
//! * every boxed call, `getStatic` and `getField` in [`State::enter_boxed_route`];
//! * every scalar lane in [`State::enter_scalar_lane`], and every object lane in
//!   [`State::enter_object_lane`];
//! * a call that a Java fast path answers in [`State::admits_fast_route`];
//! * a native that answers game members without a route in [`Backend::answers_for`], with the
//!   members its answer stands for.
//!
//! The first three hand out an [`Entry`], so a caller must say what it does with a member that is
//! not admitted. All of those calls go to [`Backend::dispatch_answer`], which asks again, with the
//! receiver now, and counts: it is the only place that does, and the one door for a call the
//! bridge makes itself. The model session asks a last time (`HostSession::dispatch`).
//!
//! `every_route_read_is_known` and `every_native_is_known` hold the bridge to that: a new reader of
//! the route table and a new native fail them until they are listed with how they meet the gate.
use super::lanes;
use super::{
    Backend, Fail, JNIEnv, JObject, JObjectArray, MethodRef, Produced, Route, RouteKind, State,
    Value, null_receiver, placeholder_value,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A call that entered the bridge: a model may answer it, or it is counted.
pub(super) enum Entry {
    Answer(Arc<Route>),
    Count(Arc<Route>),
}

/// What [`State::admits_fast_route`] last said about each route, for a fast call that comes while
/// the state is borrowed. Any other call asks again.
static FAST_ADMITTED: Mutex<Option<HashMap<i32, bool>>> = Mutex::new(None);

/// Forget it: a session was installed.
pub(super) fn forget_fast_routes() {
    *FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// What a fast call may do that cannot borrow the state.
pub(super) fn last_admitted(id: i32) -> bool {
    let admitted = FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner());
    admitted.as_ref().and_then(|a| a.get(&id)) == Some(&true)
}

impl Backend {
    /// Whether a model may answer the member of `route` for `receiver` in this launch.
    pub(super) fn admits(&mut self, route: &Route, receiver: Option<&Value>) -> bool {
        self.session
            .as_mut()
            .is_none_or(|session| session.host_mut().admits_game_call(&route.member, receiver))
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
    #[must_use]
    pub(super) fn admits_members(&mut self, members: &[(&str, &str, &str)]) -> bool {
        self.session.as_mut().is_none_or(|session| {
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

    /// Count a call of a member that is not admitted. A reference result is a placeholder, and a
    /// primitive is what any other counted call gives.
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
        let result = if route.reference_result() {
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
    pub(super) fn entry(&mut self, route: Arc<Route>) -> Entry {
        if self.backend.admits(&route, None) {
            Entry::Answer(route)
        } else {
            Entry::Count(route)
        }
    }

    /// Whether a Java fast path may answer route `id`.
    pub(super) fn admits_fast_route(&mut self, id: i32) -> bool {
        let Some(route) = self.routes.get(id).cloned() else {
            return false;
        };
        let admitted = self.backend.admits(&route, None);
        let mut known = FAST_ADMITTED.lock().unwrap_or_else(|e| e.into_inner());
        known.get_or_insert_default().insert(id, admitted);
        admitted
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
            let receiver = receiver.as_ref().and_then(|v| self.handles.id(v));
            self.install_constructor(route, receiver.unwrap_or(0), &answer)?;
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
        }
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "member_gate_tests.rs"]
mod tests;
