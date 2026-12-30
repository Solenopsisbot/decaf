//! A command runs in a window on the same attached thread as the registration walk.
//! Only owned Rust data crosses threads. The result is not used until the host is back.
use super::*;
use crate::runtime::brigadier::{CommandOutcome, CommandRun, CommandSource};
use embed::commands::{CommandEnd, CommandRan, EvalRequest, JvmCommands};

pub(super) struct CommandJob {
    request: EvalRequest,
    source: CommandSource,
    reply: Sender<Result<CommandRun, String>>,
}

impl CommandJob {
    pub(super) fn execute(
        self,
        session: &embed::Session,
        env: &mut jni::JNIEnv<'_>,
        tree: Option<&JvmCommands>,
        facade: Arc<runtime::events::EventFacade>,
    ) {
        let result = crate::caught("the HotSpot command", || {
            let tree = tree.ok_or("no current command tree")?;
            let scope =
                embed::command_source::CommandScope::enter(session, env, self.source, facade)?;
            let ran = tree.run_eval(env, scope.source(), &self.request);
            let reply = scope.exit()?;
            Ok::<_, String>(finish(ran, reply))
        })
        .and_then(|r| r);
        let _ = self.reply.send(result);
    }

    pub(super) fn execute_direct(
        self,
        direct: &embed::DirectPlay,
        env: &mut jni::JNIEnv<'_>,
        tree: Option<&JvmCommands>,
        facade: Arc<runtime::events::EventFacade>,
    ) {
        let result = crate::caught("the HotSpot command", || {
            let tree = tree.ok_or("no current command tree")?;
            let scope = embed::command_source::CommandScope::enter_direct(
                direct,
                env,
                self.source,
                facade,
            )?;
            let ran = tree.run_eval(env, scope.source(), &self.request);
            let reply = scope.exit()?;
            Ok::<_, String>(finish(ran, reply))
        })
        .and_then(|r| r);
        let _ = self.reply.send(result);
    }
}

fn finish(ran: CommandRan, reply: embed::command_source::CommandReply) -> CommandRun {
    let outcome = match ran.end {
        CommandEnd::Returned(n) if reply.clean && ran.counted == 0 => CommandOutcome::Returned(n),
        CommandEnd::NotRun(why) | CommandEnd::Failed(why) => CommandOutcome::Refused(why),
        CommandEnd::Syntax { .. } => {
            CommandOutcome::Refused("the command threw an untranslated syntax exception".into())
        }
        _ => CommandOutcome::Refused("a game call in the command was not answered".into()),
    };
    // The source only records messages from before any missing answer.
    CommandRun {
        outcome,
        messages: reply.messages,
    }
}

fn available() -> bool {
    owner_slot()
        .as_ref()
        .is_some_and(|owner| owner.lost.is_none() && owner.blocked.is_none())
}

fn submit(
    loaded: &mut LoadedJar,
    facade: Arc<runtime::events::EventFacade>,
    source: CommandSource,
    request: EvalRequest,
) -> Result<CommandRun, String> {
    if !available() {
        return Err("the HotSpot command owner is unavailable".into());
    }
    let (reply, result) = mpsc::channel();
    let job = CommandJob {
        request,
        source,
        reply,
    };
    // This carries the facade only. No registration listener or tree walk runs.
    let mut firing = EventFiring::new(
        GameEvent::RegisterCommands,
        facade,
        runtime::events::EventContext::default(),
    );
    window_kind(
        loaded,
        &[],
        &mut firing,
        true,
        crate::JAR_BUDGET,
        None,
        Some(Box::new(job)),
        None,
    );
    if !available() {
        return Err("the HotSpot command window failed".into());
    }
    result
        .try_recv()
        .map_err(|_| "the command owner gave no result")?
}

fn request(
    usage: &str,
    invocation: &crate::CommandInvocation,
    level: u8,
) -> Result<EvalRequest, String> {
    let expression = match invocation.arguments.as_slice() {
        [] => None,
        [arg] if arg.name == "expression" => match &arg.value {
            crate::CommandArgumentValue::String(value) => Some(value.as_str()),
            _ => return Err("expected a string expression".into()),
        },
        _ => return Err("the parsed arguments cannot be delivered".into()),
    };
    EvalRequest::checked(usage, &invocation.literals, expression, level)
}

pub(super) fn account(
    loaded: &mut LoadedJar,
    before: usize,
    result: Result<CommandRun, String>,
) -> CommandRun {
    let run = result.unwrap_or_else(|why| CommandRun {
        outcome: CommandOutcome::Refused(why),
        messages: Vec::new(),
    });
    if matches!(run.outcome, CommandOutcome::Refused(_)) {
        loaded.row.commands_refused += 1;
        if loaded.host.unknown_host_call_count() == before {
            loaded
                .host
                .note_unknown_game_hook("hotspot: command run refused");
        }
    } else {
        loaded.row.commands_ran += 1;
    }
    loaded.row.command_unknown_host_calls +=
        loaded.host.unknown_host_call_count().saturating_sub(before);
    run
}

pub(crate) fn run_command(
    loaded: &mut LoadedJar,
    usage: &str,
    facade: Arc<runtime::events::EventFacade>,
    host: &mut dyn crate::ServerHost,
    source: &crate::CommandSource,
    invocation: &crate::CommandInvocation,
) -> Result<i32, Box<mod_api::Text>> {
    let before = loaded.host.unknown_host_call_count();
    let result = request(usage, invocation, source.permission().level())
        .and_then(|request| submit(loaded, facade, crate::runtime_source(source, host), request));
    let run = account(loaded, before, result);
    crate::log_stdout(&loaded.row.id, &mut loaded.host);
    crate::deliver(
        host,
        &loaded.row.id,
        usage,
        crate::system_message_route(source, invocation),
        run.outcome,
        &run.messages,
        |reason| {
            loaded.host.note_unknown_game_hook(reason);
            loaded.row.command_unknown_host_calls += 1;
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_caught_or_counted_command_never_returns_success() {
        for (clean, counted) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
            let reply = embed::command_source::CommandReply {
                messages: vec![],
                clean,
            };
            let run = finish(
                CommandRan {
                    end: CommandEnd::Returned(42),
                    counted,
                },
                reply,
            );
            assert_eq!(
                run.outcome == CommandOutcome::Returned(42),
                clean && counted == 0
            );
        }
    }
}
