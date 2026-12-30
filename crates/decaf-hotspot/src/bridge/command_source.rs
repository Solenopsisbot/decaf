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
use horizon_native_java::brigadier::{CommandMessage, CommandSource, OpenCommand};
use horizon_native_java::events::EventFacade;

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
    let sent = decaf_hotspot::native::boundary(env, false, |env| {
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
        let route = Arc::clone(self.route(id)?);
        if self.command.is_none() {
            return Ok(None);
        }
        let source = self.decode_value(env, receiver, SOURCE_DESC)?;
        let Value::Int(broadcast) = self.decode_value(env, broadcast, "Z")? else {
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
        let route = Arc::clone(self.route(id)?);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::command_source::CommandScope;
    use crate::vm::{Vm, VmConfig};
    use horizon_native_java::brigadier::MessageKind;
    use std::process::Command;

    const DESC: &str = "Lnet/minecraft/commands/CommandSourceStack;";
    const COMPONENT: &str = "net/minecraft/network/chat/Component";

    #[test]
    fn the_source_is_allow_listed_and_never_pinned() {
        let entry = exact_shim_entry(COMMAND_SOURCE).expect("allow-listed");
        assert!(matches!(entry.pin, PinPolicy::WhenHostStronglyReachable(_)));
        assert!(requires_exact_shim(HostKind::CommandSource));
    }

    fn console() -> CommandSource {
        CommandSource {
            name: "Server".into(),
            level: 4,
            player: None,
            dimension: Some("minecraft:overworld".into()),
        }
    }

    fn enter<'s>(env: &mut JNIEnv<'_>) -> Result<CommandScope<'s>, String> {
        CommandScope::open(env, active_session_id(), console(), Arc::default())
    }

    /// `source.sendFailure(Component.<factory>(text))`; `false` when it threw.
    fn fail(env: &mut JNIEnv<'_>, source: &JObject<'_>, factory: &str, text: &str) -> bool {
        let text = env.new_string(text).unwrap();
        let class = env.find_class(COMPONENT).unwrap();
        let message = env
            .call_static_method(
                class,
                factory,
                "(Ljava/lang/String;)Lnet/minecraft/network/chat/MutableComponent;",
                &[JValue::Object(&text)],
            )
            .unwrap()
            .l()
            .unwrap();
        let sent = env.call_method(
            source,
            "sendFailure",
            "(Lnet/minecraft/network/chat/Component;)V",
            &[JValue::Object(&message)],
        );
        returned(env, sent.is_ok())
    }

    fn returned(env: &mut JNIEnv<'_>, ok: bool) -> bool {
        if env.exception_check().unwrap() {
            env.exception_clear().unwrap();
            return false;
        }
        ok
    }

    #[test]
    #[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
    fn a_running_commands_source_is_exact_and_ends_with_it() {
        let (Ok(shims), Ok(cp)) = (
            std::env::var("DECAF_MODMETA_SHIMS"),
            std::env::var("DECAF_FABRIC_CP"),
        ) else {
            crate::test_skip::skip_missing(
                "a_running_commands_source_is_exact_and_ends_with_it",
                "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
                &["DECAF_REQUIRE_MODMETA"],
            );
            return;
        };
        if std::env::var_os("DECAF_COMMAND_SOURCE_CHILD").is_none() {
            let name = format!(
                "{}::a_running_commands_source_is_exact_and_ends_with_it",
                module_path!().split_once("::").unwrap().1
            );
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--include-ignored", "--nocapture"])
                .env("DECAF_COMMAND_SOURCE_CHILD", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
        let vm =
            Vm::create(&VmConfig::from_env(&format!("{shims}/shims.jar:{cp}")).unwrap()).unwrap();
        let mut attachment = vm.attach().unwrap();
        // SAFETY: all JNI references remain inside this attachment.
        let mut env = unsafe { attachment.raw_env() };
        let result = scope(&mut env, |env| {
            crate::sandbox::register(env)?;
            let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
            with(|s| s.start_server(false))?;

            // A clean run: the exact class, one object, the mod's text.
            let first = enter(env)?;
            let expected = env.find_class(COMMAND_SOURCE).unwrap();
            let actual = env.get_object_class(first.source()).unwrap();
            assert!(env.is_same_object(expected, actual).unwrap());
            let value = linked_value(env, first.source())?.unwrap();
            let again = java_for_or_why(env, value.clone(), DESC)?;
            assert!(env.is_same_object(&again, first.source()).unwrap());
            assert!(with(|s| s
                .handles
                .id(&value)
                .is_some_and(|id| !s.session_pins.contains_key(&id))));
            assert!(fail(env, first.source(), "literal", "Oops - %s"));
            let old = env.new_global_ref(first.source()).unwrap();
            let done = first.exit()?;
            assert!(done.clean);
            assert_eq!(done.messages.len(), 1);
            assert_eq!(done.messages[0].kind, MessageKind::Failure);
            assert_eq!(done.messages[0].text.text, "Oops - %s");

            // Its source is stale: no message, no second crossing.
            assert!(java_for_or_why(env, value, DESC).is_err());
            let before = with(|s| s.unknown_count());
            assert!(!fail(env, old.as_obj(), "literal", "late"));
            assert_eq!(with(|s| s.unknown_count()), before + 1);

            // Any other member is counted, and the mod's later text is not trusted.
            let second = enter(env)?;
            assert!(!env.is_same_object(old.as_obj(), second.source()).unwrap());
            let before = with(|s| s.unknown_count());
            let silent = env.call_method(second.source(), "isSilent", "()Z", &[]);
            assert!(!returned(env, silent.is_ok()));
            assert_eq!(with(|s| s.unknown_count()), before + 1);
            assert!(!fail(
                env,
                second.source(),
                "literal",
                "decaf.rt.Refused - .."
            ));
            let done = second.exit()?;
            assert!(!done.clean && done.messages.is_empty());

            // A translation is not a literal. Commands do not nest, and the refused one leaves
            // the first open.
            let third = enter(env)?;
            assert!(!fail(
                env,
                third.source(),
                "translatable",
                "commands.help.failed"
            ));
            assert!(enter(env).is_err());
            let done = third.exit()?;
            assert!(!done.clean && done.messages.is_empty());

            // Dropping a scope closes it. A run whose server was replaced ends in an error, and
            // only then can the next one start.
            drop(enter(env)?);
            let lost = enter(env)?;
            with(|s| s.start_server(false))?;
            assert!(!fail(env, lost.source(), "literal", "late"));
            assert!(enter(env).is_err());
            assert!(lost.exit().is_err());
            // A stop ends the run and allows no other.
            let last = enter(env)?;
            with(|s| s.end_server());
            assert!(!fail(env, last.source(), "literal", "late"));
            assert!(last.exit().is_err());
            assert!(enter(env).is_err());
            Ok(())
        });
        attachment.detach().unwrap();
        // SAFETY: the test's only attachment is gone.
        unsafe { vm.destroy() }.unwrap();
        result.unwrap();
    }
}
