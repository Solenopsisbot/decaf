//! The stacks an attack or a break listener reads and provably keeps no reference to.
//!
//! An event stack ([`HostRef::event_stack_item`](horizon_native_java::HostRef)) is one object for
//! its firing. At the next attack the game may hold the same object or an equal new one, and the
//! host cannot tell. While Java may still hold the first, a second object for the same item would
//! answer `==` with a guess, so `encode_value` refuses it (`Handles::unproven_equals`). The handle
//! table holds its objects weakly, so it cannot tell a dropped stack from a kept one before a
//! collection.
//!
//! For one listener the answer is known without one: Kiwi's `KUtil.onAttackEntity`
//! (`decaf.rt.StackCallbacks`, by the class file's SHA-256) uses each stack only as the receiver
//! of `isEmpty()` or `is(Object)`. Once it returns, no Java code can reach the stacks made for
//! it, so none can compare them with a later one. Their handles are then released, as a stopped
//! server's are. No two objects are claimed to be the same, or different.
//!
//! FallingTree's `PlayerBlockBreakEvents.BEFORE` listener is the other one. Its whole use of a
//! stack was read (`decaf.rt.StackCallbacks`): it wraps it in locals and passes it to calls of the
//! game's. For a break the proof also opens the read itself: `getMainHandItem()` answers no
//! listener without a window ([`StdHost::admit_break_hand`](horizon_native_java::StdHost)).
//!
//! **Only what was made for that listener.** A stack that already had an object when the listener
//! started was handed to other code, which may hold it: it stays, and refuses as before.
//!
//! **Re-entry.** A nested [`mod_call`](super::mod_call) cancels release. So does handing a new
//! or existing event stack to Java in a callback from a native method. In either case, code
//! outside the proof could retain the stack. A panic or a poisoned session cancels release too.
//!
//! A shut window still belongs to its listener: no other opens before that one returns. It closes
//! before the listener's exception is formatted, which runs the exception's own code.
//!
//! Direct Java calls inside the listener share its identity here. The proofs in `StackCallbacks`
//! must cover those calls too.
//!
//! Were a released object to come back anyway, its handle has no value and the call refuses.

use super::live_translations::{called_by, running_mod_call};
use super::{State, check_thread, try_with, with_active_state_uncounted};
use horizon_native_java::Value;
use horizon_native_java::events::GameEvent;
use jni::JNIEnv;
use jni::objects::{JObject, JValue};
use std::cell::Cell;

/// The window of a [`StackWindow`] guard on this thread.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Watch {
    None,
    Open,
    /// Something happened in it that the proof does not cover.
    Shut,
}

thread_local! {
    /// Read without the state: mod code is entered, and panics are caught, where it can't be had.
    static WATCH: Cell<Watch> = const { Cell::new(Watch::None) };
}

/// The stacks made in a window ([`State::begin_stack_window`]).
pub(super) struct Made {
    /// The `mod_call` of the listener it was opened for.
    owner: u64,
    ids: Vec<i64>,
    /// Release nothing, note nothing more.
    shut: bool,
}

/// Mod code is about to be entered by a `mod_call`: an open window is not that code's.
#[inline]
pub(super) fn entering_mod_code() {
    if WATCH.get() == Watch::Open {
        shut_open_window();
    }
}

#[cold]
fn shut_open_window() {
    WATCH.set(Watch::Shut);
    // Counts nothing. Where the state can't be had, the mark above still stops the release.
    if check_thread().is_ok() {
        let _ = with_active_state_uncounted(|state| {
            state.shut_stack_window();
            Ok(())
        });
    }
}

/// A panic was caught at a native's boundary. Takes no lock: the state may be borrowed.
pub(crate) fn panicked() {
    if WATCH.get() == Watch::Open {
        WATCH.set(Watch::Shut);
    }
}

/// Open while a listener that keeps no stack runs; closes on every way out.
pub(crate) struct StackWindow(());

/// Open a window for the call of `callback`, a listener of `event`, if it is known to keep none
/// of the stacks it reads. Call it once the arguments have crossed.
pub(crate) fn open(
    env: &mut JNIEnv<'_>,
    event: GameEvent,
    callback: &JObject<'_>,
) -> Option<StackWindow> {
    // Zero means no enclosing mod call. It cannot distinguish callbacks from direct calls.
    if running_mod_call() == 0 {
        return None;
    }
    let proof = match event {
        GameEvent::AttackEntity => "keepsNoStack",
        GameEvent::BlockBreakBefore => "breakKeepsNoStack",
        _ => return None,
    };
    let keeps_none = env
        .call_static_method(
            "decaf/rt/StackCallbacks",
            proof,
            "(Ljava/lang/Object;)Z",
            &[JValue::Object(callback)],
        )
        .and_then(|answer| answer.z());
    let Ok(keeps_none) = keeps_none else {
        let _ = env.exception_clear();
        return None;
    };
    let window = begin_if_verified(keeps_none)?;
    if event == GameEvent::BlockBreakBefore {
        window.admit_break_hand();
    }
    Some(window)
}

pub(super) fn begin_if_verified(keeps_none: bool) -> Option<StackWindow> {
    // Construct a guard only if this call opened the window. Dropping an
    // unused guard would close a window owned by an outer listener.
    if keeps_none && try_with(State::begin_stack_window).unwrap_or(false) {
        WATCH.set(Watch::Open);
        Some(StackWindow(()))
    } else {
        None
    }
}

impl StackWindow {
    /// Let the listener read the breaking player's main hand until the window closes.
    pub(super) fn admit_break_hand(&self) {
        let _ = try_with(|state| state.backend.host().admit_break_hand(true));
    }
}

impl Drop for StackWindow {
    fn drop(&mut self) {
        // A panic in Decaf may have come from anywhere: leave the stacks as they are.
        let proven = WATCH.replace(Watch::None) == Watch::Open && !std::thread::panicking();
        let _ = try_with(|state| state.end_stack_window(proven));
    }
}

impl State {
    /// Start noting the event stacks made from here on. False when a window is already open.
    pub(super) fn begin_stack_window(&mut self) -> bool {
        let free = self.stack_window.is_none();
        if free {
            self.stack_window = Some(Made {
                owner: running_mod_call(),
                ids: Vec::new(),
                shut: false,
            });
        }
        free
    }

    /// End the window, releasing the handles of the stacks made in it when `release`, unless it
    /// was shut or the session is poisoned.
    pub(super) fn end_stack_window(&mut self, release: bool) {
        let Some(made) = self.stack_window.take() else {
            return;
        };
        if self.backend.host_ref().is_some() {
            self.backend.host().admit_break_hand(false);
        }
        if release && !made.shut && self.poisoned.is_none() {
            self.release_server_handles(&made.ids);
        }
    }

    /// Keep every stack made in the open window, and take the main hand back. The window stays
    /// its listener's until that returns.
    fn shut_stack_window(&mut self) {
        let Some(made) = &mut self.stack_window else {
            return;
        };
        made.shut = true;
        if self.backend.host_ref().is_some() {
            self.backend.host().admit_break_hand(false);
        }
    }

    /// `value` is about to cross to Java, as a new object or the one it has: shut the window when
    /// it is an event stack and the listener's own code did not ask for it.
    #[inline]
    pub(super) fn stack_crosses(&mut self, value: &Value) {
        if let Some(made) = &self.stack_window
            && !made.shut
            && matches!(value, Value::Host(h) if h.event_stack_item().is_some())
            && !called_by(made.owner)
        {
            self.shut_stack_window();
        }
    }

    /// `value` is about to be bound to handle `id`: note a new event stack.
    pub(super) fn note_window_stack(&mut self, id: i64, value: &Value, java_origin: bool) {
        if self.stack_window.is_none()
            || java_origin
            || self.handles.get(id).is_some()
            || !matches!(value, Value::Host(h) if h.event_stack_item().is_some())
        {
            return;
        }
        if let Some(made) = &mut self.stack_window
            && !made.shut
        {
            made.ids.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Facts;
    use horizon_native_java::events::{
        EventContext, EventFacade, EventFiring, FacadeEntity, FacadeFrame, FacadeStack,
    };
    use horizon_native_java::{Host, HostKind, HostRef, MethodRef, StdHost};

    /// What frame 9 holds at a new attack.
    fn attacked(host: &mut StdHost) -> Value {
        let facade = EventFacade {
            entity_incarnations: [(9, 1)].into(),
            ..EventFacade::default()
        };
        let context = EventContext {
            entity: Some(FacadeEntity {
                id: 9,
                kind: "minecraft:item_frame".into(),
                level: None,
            }),
            frame: Some(FacadeFrame {
                item: Some(Some(FacadeStack {
                    item: "minecraft:map".into(),
                    count: 1,
                })),
                ..FacadeFrame::default()
            }),
            ..EventContext::default()
        };
        let firing = EventFiring::new(GameEvent::AttackEntity, facade.into(), context);
        host.set_game_event_firing(Some(firing));
        let get = MethodRef {
            owner: "net/minecraft/world/entity/decoration/ItemFrame".into(),
            name: "getItem".into(),
            descriptor: "()Lnet/minecraft/world/item/ItemStack;".into(),
        };
        let frame = Value::Host(HostRef::new(HostKind::GameEntity, "game/entity/9/1"));
        host.invoke_instance(&get, &frame, &[]).unwrap()
    }

    #[test]
    fn a_window_releases_only_the_stacks_made_in_it() {
        let mut host = StdHost::new();
        let [kept, made, later] = [(); 3].map(|()| attacked(&mut host));
        let other = Value::Host(HostRef::new(HostKind::GameTransient, "game/damage/1"));
        let mut state = State::new(StdHost::new(), Facts::default());

        state.remember(7, made.clone(), false);
        assert_eq!(state.handles.unproven_equals(&later), [7], "no window");
        assert!(state.handles.remove(7).is_some());

        state.remember(8, kept.clone(), false);
        assert!(state.begin_stack_window());
        assert!(!state.begin_stack_window(), "one window at a time");
        state.remember(9, made.clone(), false);
        state.remember(10, other.clone(), false);
        // The one handed out before is bound again: still not this window's.
        state.remember(8, kept.clone(), false);
        assert_eq!(state.handles.unproven_equals(&later), [9, 8]);
        state.end_stack_window(true);
        assert_eq!(state.handles.unproven_equals(&later), [8]);
        assert_eq!(state.handles.get(9), None);
        assert_eq!(state.handles.get(10), Some(&other));

        // Closed: nothing more is noted.
        state.remember(11, made, false);
        state.end_stack_window(true);
        assert_eq!(state.handles.unproven_equals(&later), [8, 11]);
    }

    #[test]
    fn a_window_ended_by_a_panic_releases_nothing() {
        let mut host = StdHost::new();
        let [made, later] = [(); 2].map(|()| attacked(&mut host));
        let mut state = State::new(StdHost::new(), Facts::default());
        assert!(state.begin_stack_window());
        state.remember(7, made, false);
        state.end_stack_window(false);
        assert_eq!(state.handles.unproven_equals(&later), [7]);
        assert!(state.begin_stack_window(), "the window is closed");
    }

    /// A listener reads a stack, then `other` runs inside it. Whether the stack was released.
    fn released_after(other: impl FnOnce(&mut State, &Value)) -> bool {
        use crate::bridge::{mod_call, native_body};
        let mut host = StdHost::new();
        let [made, later] = [(); 2].map(|()| attacked(&mut host));
        let mut state = State::new(StdHost::new(), Facts::default());
        mod_call(|| {
            assert!(state.begin_stack_window());
            native_body(|| state.stack_crosses(&made));
            state.remember(7, made.clone(), false);
            other(&mut state, &made);
            assert!(!state.begin_stack_window(), "shut or not, it is taken");
            state.end_stack_window(true);
        });
        assert!(state.begin_stack_window(), "the next listener's");
        state.handles.unproven_equals(&later).is_empty()
    }

    #[test]
    fn a_stack_other_code_read_is_not_released() {
        use crate::bridge::{mod_call, native_body};
        assert!(released_after(|_, _| {}));
        assert!(released_after(|state, made| {
            native_body(|| state.stack_crosses(made));
        }));
        // Another run of mod code, and what a native calls back, read the one already made.
        assert!(!released_after(|state, made| {
            mod_call(|| native_body(|| state.stack_crosses(made)));
        }));
        assert!(!released_after(|state, made| {
            native_body(|| native_body(|| state.stack_crosses(made)));
        }));
        // Anything but an event stack is nobody's business.
        let other = Value::Host(HostRef::new(HostKind::GameTransient, "game/damage/1"));
        assert!(released_after(|state, _| {
            mod_call(|| native_body(|| state.stack_crosses(&other)));
        }));
    }

    #[test]
    fn a_poisoned_session_releases_nothing() {
        assert!(!released_after(|state, _| {
            state.poisoned = Some("a caught panic".into());
        }));
    }
}
