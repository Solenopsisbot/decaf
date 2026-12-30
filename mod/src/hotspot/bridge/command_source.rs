//! The source of the one mod command that is running (`CommandSourceStack`), for
//! `embed::command_source`.
//!
//! It names an object, never a copy of vanilla's fields. Two members are answered, on the running
//! command's own source, for a literal with no siblings. They are `sendFailure(Component)`
//! (`StdHost::send_command_failure`) and `sendSuccess(Supplier, false)` ([`send_success`]). Every
//! other call that receives a source, as receiver or argument, is counted and refused in
//! `Backend::dispatch_answer`.
//!
//! **Only Kiwi's supplier runs.** 26.3 runs a `sendSuccess` supplier only when its text goes
//! somewhere, and the source here doesn't say (it may be silent, or a command block that keeps no
//! output). `decaf.rt.KiwiEval.supplied` therefore accepts the one supplier whose run can't be
//! noticed, the one `/kiwi eval` makes, and the game decides where the text goes when it is
//! delivered.
//!
//! **A run that was refused sends nothing more.** A mod may catch `Throwable` around its command
//! and report it (`/kiwi eval` does), and `decaf.rt.Refused` is one. Its text would then reach
//! the player as the mod's own error. So a message counts as the mod's only while nothing was
//! counted or refused since the command started, as the interpreter's strict runs have it.
use super::*;
use crate::runtime::brigadier::{CommandMessage, CommandSource, OpenCommand};
use crate::runtime::events::EventFacade;

pub(super) const COMMAND_SOURCE: &str = "net/minecraft/commands/CommandSourceStack";
const SOURCE_DESC: &str = "Lnet/minecraft/commands/CommandSourceStack;";
const COMPONENT_DESC: &str = "Lnet/minecraft/network/chat/Component;";

/// Everything counted or refused so far, by each of the places that keep it.
type Marks = (usize, usize, usize, usize);

pub(super) struct Open {
    run: OpenCommand,
    before: Marks,
}

/// What [`State::close_command`] answers.
pub(crate) struct Closed {
    pub messages: Vec<CommandMessage>,
    pub clean: bool,
}

pub(super) fn is_source(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::CommandSource)
}

/// `source.sendSuccess(supplier, false)` for `/kiwi eval`. `true` when it was answered (or a panic
/// left its exception pending); `false` when no message was queued and no exception is pending:
/// the route then counts and refuses the call.
///
/// The supplier runs on the calling thread with no bridge state borrowed. What was checked before
/// is checked again after it.
pub(super) fn send_success<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    receiver: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> bool {
    let sent = crate::hotspot::native::boundary(env, false, |env| {
        run_send_success(env, id, receiver, args).unwrap_or_else(|_| {
            // `KiwiEval$NotRun`, or no such class in a runtime without Brigadier.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            false
        })
    });
    sent || env.exception_check().unwrap_or(true)
}

fn run_send_success<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    receiver: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<bool, Fail> {
    if receiver.is_null() || args.is_null() || env.get_array_length(args)? != 2 {
        return Ok(false);
    }
    let supplier = env.get_object_array_element(args, 0)?;
    let broadcast = env.get_object_array_element(args, 1)?;
    let admitted = retrying(env, |state, env| {
        state.admit_success(env, id, receiver, &broadcast)
    })?;
    let Some((session, source)) = admitted else {
        return Ok(false);
    };
    let message = mod_call(|| {
        env.call_static_method(
            "decaf/rt/KiwiEval",
            "supplied",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            &[JValue::Object(&supplier)],
        )
    })?
    .l()?;
    retrying(env, |state, env| {
        state.finish_success(env, id, session, &source, &message)
    })
}

impl State {
    /// The session and the source of a `sendSuccess` whose supplier may be asked for its text.
    fn admit_success(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        receiver: &JObject,
        broadcast: &JObject,
    ) -> Result<Option<(u64, Value)>, Fail> {
        self.ensure_models_bound()?;
        if self.command.is_none() {
            return Ok(None);
        }
        let source = self.decode_value(env, receiver, SOURCE_DESC)?;
        let Value::Int(broadcast) = self.decode_value(env, broadcast, "Z")? else {
            return Ok(None);
        };
        let Some(route) = self.admit_route(id, Some(&source))? else {
            return Ok(None);
        };
        let admitted = route.kind == RouteKind::Virtual
            && is_source(&source)
            && self.command_clean()
            && self
                .backend
                .host()
                .admits_command_success(&route.member, &source, broadcast != 0);
        Ok(admitted.then_some((self.session_id, source)))
    }

    fn finish_success(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        session: u64,
        source: &Value,
        message: &JObject,
    ) -> Result<bool, Fail> {
        if session != self.session_id {
            return Ok(false);
        }
        let Some(route) = self.admit_route(id, Some(source))? else {
            return Ok(false);
        };
        let message = self.decode_value(env, message, COMPONENT_DESC)?;
        let sent = self.command_clean()
            && self
                .backend
                .host()
                .send_command_success(&route.member, source, &message);
        if sent {
            self.backend.host_calls += 1;
        }
        Ok(sent)
    }

    fn command_marks(&mut self) -> Marks {
        (
            self.unknown_count(),
            self.refusals.len(),
            self.raised.len(),
            self.context_refusal_count(current_exec_context()),
        )
    }

    /// Open a command and answer its source's handle. Refusals are counted here.
    pub(crate) fn open_command(
        &mut self,
        source: CommandSource,
        facade: Arc<EventFacade>,
    ) -> Result<Value, String> {
        if self.server_stopped {
            return Err(self.counted_refusal("command run: no server runs".into()));
        }
        if !self.pinned_fabric_surface() {
            return Err(self.counted_refusal("command run: not the audited Fabric shims".into()));
        }
        if let Err(why) = self.set_server_class(facade.dedicated) {
            return Err(self.counted_refusal(format!("command run: {why}")));
        }
        // Also a run whose server ended: its scope must end first, or it would close this one.
        if self.command.is_some() {
            return Err(self.counted_refusal("command run: another command is open".into()));
        }
        match self.backend.host().open_command_source(source, facade) {
            Ok((run, value)) => {
                let before = self.command_marks();
                self.command = Some(Open { run, before });
                Ok(value)
            }
            Err(error) => Err(self.counted_refusal(format!("command run: {error}"))),
        }
    }

    /// Close the command. `Err` (counted) when its server ended before it did.
    pub(crate) fn close_command(&mut self) -> Result<Closed, String> {
        let clean = self.command_clean();
        let Some(open) = self.command.take() else {
            return Err(self.counted_refusal("command run: none is open".into()));
        };
        match self.backend.host().close_command_source(open.run) {
            Ok(messages) => Ok(Closed { messages, clean }),
            Err(error) => Err(self.counted_refusal(format!("command run: {error}"))),
        }
    }

    /// Whether nothing was counted or refused since the open command started.
    fn command_clean(&mut self) -> bool {
        let now = self.command_marks();
        self.poisoned.is_none() && self.command.as_ref().is_some_and(|open| open.before == now)
    }

    /// The exact class of the running command's source. A finished one's has none, so it can
    /// neither be made nor handed out again.
    pub(super) fn command_source_class(&mut self, handle: &HostRef) -> Option<&'static str> {
        (self.pinned_fabric_surface()
            && !self.server_stopped
            && self.command.is_some()
            && self.backend.host().owns_command_source(handle)
            && self
                .facts
                .class(COMMAND_SOURCE)
                .is_some_and(|shim| !shim.needs_adapter))
        .then_some(COMMAND_SOURCE)
    }

    /// Answer `sendFailure` if this call is the supported one. `false` changed nothing: the
    /// dispatch then counts and refuses it.
    pub(super) fn command_source_call(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        let Some(source) = receiver.filter(|value| is_source(value)) else {
            return false;
        };
        let sent = route.kind == RouteKind::Virtual
            && self.command_clean()
            && self
                .backend
                .host()
                .send_command_failure(&route.member, source, args);
        if sent {
            self.backend.host_calls += 1;
        }
        sent
    }
}
