//! The source of the one mod command that is running (`CommandSourceStack`), for
//! `embed::command_source`.
//!
//! It names an object, never a copy of vanilla's fields. One member is answered:
//! `sendFailure(Component)` with a bare literal, on the running command's own source
//! (`StdHost::send_command_failure`). Every other call that receives a source, as receiver or
//! argument, is counted and refused in `Backend::dispatch_answer`.
//!
//! **A run that was refused sends nothing more.** A mod may catch `Throwable` around its command
//! and report it (`/kiwi eval` does), and `decaf.rt.Refused` is one. Its text would then reach
//! the player as the mod's own error. So a message counts as the mod's only while nothing was
//! counted or refused since the command started, as the interpreter's strict runs have it.
use super::*;
use crate::runtime::brigadier::{CommandMessage, CommandSource, OpenCommand};
use crate::runtime::events::EventFacade;

pub(super) const COMMAND_SOURCE: &str = "net/minecraft/commands/CommandSourceStack";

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

impl State {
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
