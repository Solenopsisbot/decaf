//! The `CommandSourceStack` of one mod command, for the embedder that runs it.
//!
//! ```text
//! let scope = CommandScope::enter(&session, env, source, facade)?;   // one dispatch window
//! // build Brigadier's real CommandContext around scope.source(), call Command.run
//! let reply = scope.exit()?;                                         // same window
//! // deliver reply.messages; if !reply.clean, the command was refused
//! ```
//!
//! [`CommandScope::source`] is the exact shim object, the same one for the whole run, so
//! Brigadier's own `CommandContext.getSource()` hands it to the mod. This module does not parse a
//! line, check a permission, evaluate a `requires`, build the context or deliver a message.
//!
//! What the source answers, and why an unclean run sends no more text: `bridge::command_source`.
use super::Session;
use crate::bridge;
use horizon_native_java::brigadier::{CommandMessage, CommandSource};
use horizon_native_java::events::EventFacade;
use jni::JNIEnv;
use jni::objects::{GlobalRef, JObject};
use std::marker::PhantomData;
use std::sync::Arc;

/// What a command did ([`CommandScope::exit`]).
#[derive(Debug)]
pub struct CommandReply {
    /// What it sent, in order: [`MessageKind::Failure`] or [`MessageKind::Success`] without the
    /// broadcast, each with a plain literal only.
    ///
    /// [`MessageKind::Success`]: horizon_native_java::brigadier::MessageKind::Success
    /// [`MessageKind::Failure`]: horizon_native_java::brigadier::MessageKind::Failure
    pub messages: Vec<CommandMessage>,
    /// Whether nothing was counted or refused during the run. If not, treat the command as
    /// refused whatever it returned: it may have caught the refusal. The messages were all sent
    /// before the first one.
    pub clean: bool,
}

/// One running command. It borrows the [`Session`], so the host cannot be handed over
/// ([`Session::hand_over`]) while it is open, and it stays on the session's thread. Dropping it
/// closes the command and discards its messages.
#[must_use = "dropping the scope ends the command"]
pub struct CommandScope<'s> {
    session_id: u64,
    source: GlobalRef,
    open: bool,
    owner: PhantomData<(&'s (), *const ())>,
}

impl<'s> CommandScope<'s> {
    /// Start a command as `source`. `facade` is the server's state at this dispatch, as for a
    /// listener. Every `Err` but a closed session is already counted.
    pub fn enter(
        session: &'s Session,
        env: &mut JNIEnv<'_>,
        source: CommandSource,
        facade: Arc<EventFacade>,
    ) -> Result<Self, String> {
        Self::open(env, session.session_id, source, facade)
    }

    /// Start a command on a direct-attached play window ([`super::DirectPlay`]).
    pub fn enter_direct(
        direct: &'s super::DirectPlay,
        env: &mut JNIEnv<'_>,
        source: CommandSource,
        facade: Arc<EventFacade>,
    ) -> Result<Self, String> {
        Self::open(env, direct.session_id(), source, facade)
    }

    pub(crate) fn open(
        env: &mut JNIEnv<'_>,
        session_id: u64,
        source: CommandSource,
        facade: Arc<EventFacade>,
    ) -> Result<Self, String> {
        if session_id == 0 || bridge::active_session_id() != session_id {
            return Err("command run: closed bridge session".into());
        }
        let value = bridge::try_with_model(|state| state.open_command(source, facade))
            .map_err(|fail| format!("bridge session: {fail:?}"))??;
        match bridge::java_for_or_why(env, value, "Lnet/minecraft/commands/CommandSourceStack;") {
            Ok(source) => Ok(Self {
                session_id,
                source,
                open: true,
                owner: PhantomData,
            }),
            Err(why) => {
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                let _ = bridge::try_with(|state| state.close_command());
                let what = super::count("command run: no CommandSourceStack to hand it".into());
                Err(format!("{what} ({why})"))
            }
        }
    }

    /// The Java `CommandSourceStack`, for the real `CommandContext`.
    pub fn source(&self) -> &JObject<'static> {
        self.source.as_obj()
    }

    /// End the command. `Err` when its server or session ended first: its messages are gone.
    pub fn exit(mut self) -> Result<CommandReply, String> {
        self.close()
    }

    fn close(&mut self) -> Result<CommandReply, String> {
        self.open = false;
        if bridge::active_session_id() != self.session_id {
            return Err("command run: its bridge session is closed".into());
        }
        let closed = bridge::try_with(|state| state.close_command())
            .map_err(|fail| format!("bridge session: {fail:?}"))??;
        Ok(CommandReply {
            messages: closed.messages,
            clean: closed.clean,
        })
    }
}

impl Drop for CommandScope<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.close();
        }
    }
}
