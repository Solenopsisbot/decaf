//! `--fabric-hold-bootstrap-effects`: keep the bootstrap pass's file effects waiting through
//! Fabric's `preLaunch`. Off by default (docs/hotspot/fabric.md, "Holding bootstrap effects").
//!
//! Real Fabric runs selection, then `preLaunch`, then the launch class's `main`, which starts
//! `Bootstrap.bootStrap()`. Decaf's pass runs before selection, and its two file effects (the mark
//! its counted callbacks set, and its registrations' listener verdicts) are otherwise applied
//! right after selection, because `preLaunch` may itself start the game code they stand for.
//!
//! A held effect matters only to something that reads the files. So it need not be applied at the
//! moment game code may first run, only before the next file decision after that moment. The rule
//! fails closed: [`Backend::settle_registration_effects`], which every file decision passes
//! through, applies the held effects unless its caller brought a [`Permit::Keep`]. Only the
//! sandbox's file and count natives can get one, by asking both latches and then the JVM:
//!
//! - [`TOUCHED`], set here when Java enters a routed native, is refused, or has a call counted
//!   that may stand for game code. It takes no bridge lock, so a worker the bridge refuses sets it.
//! - `GameTouch.possible()` in Java, for what never crosses: enum constants, superclasses,
//!   lookups by name. It must be set before the request that sets it can return. An answer that
//!   cannot be had is a yes.
//! - `game_init_trace::possible_game_use`, for what neither sees. A mod that holds any class can
//!   walk its signatures to a game class without naming it, and `Class#getEnumConstants` then
//!   initializes that class. JVMTI reports it. The answer sets [`TOUCHED`].
//!
//! Both latches are sticky from before the mod loader exists and work without `--fabric-epoch-ladder`.
//! The file native asks before it borrows the state. A thread that learned of another's game use
//! through any synchronization asks after it, so it sees the latch. Without synchronization
//! either order is one real Java allows.
//!
//! Every way out of `preLaunch` releases too: the launch class's `main`, the end of the
//! entrypoints, a failed step, the host leaving the session and the session's end.

use super::{Backend, State};
use crate::runtime::cow_io::FilesChange;
use crate::runtime::{MethodRef, OperandTier, StdHost};
use jni::JNIEnv;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const GAME_TOUCH: &str = "decaf/rt/sandbox/GameTouch";

/// Game code may have run (or been skipped) since this session was installed.
static TOUCHED: AtomicBool = AtomicBool::new(false);
/// What set [`TOUCHED`], for the report.
static FIRST: Mutex<Option<String>> = Mutex::new(None);
/// Mirrors [`Hold::active`], so that natives skip the question once nothing is held.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// What the session holds.
#[derive(Default)]
pub(super) struct Hold {
    active: bool,
    /// Set only inside [`State::with_held_effects`] with [`Permit::Keep`].
    keep: bool,
    /// Whether this launch asked for the hold at all.
    asked: bool,
    not_held: Option<&'static str>,
    released_by: Option<String>,
}

/// Whether one use of the session may leave the held effects waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permit {
    Keep,
    Release,
}

/// What the interpreter's bootstrap pass left in the host, read right after it. Config plugins the
/// interpreter runs later must not be mistaken for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BootstrapPass {
    registrations: usize,
    root_build: bool,
    /// The pass changed no file, directory or stream, and marked nothing but the root. What a
    /// callback that really ran wrote is in the model already and cannot wait.
    only_root_mark: bool,
}

impl BootstrapPass {
    pub(crate) fn of(host: &StdHost, change: &FilesChange) -> Self {
        Self {
            registrations: host.registrations().len(),
            root_build: host.root_build_unaccounted(),
            only_root_mark: change.other_rows == 0
                && change
                    .paths
                    .iter()
                    .all(|(path, what)| path == "/" && *what == "path_unknown"),
        }
    }
}

/// A new session: nothing is known to have touched the game.
pub(super) fn reset() {
    ACTIVE.store(false, Ordering::Release);
    FIRST.lock().unwrap_or_else(|e| e.into_inner()).take();
    TOUCHED.store(false, Ordering::Release);
}

/// Game code may have run, or been skipped. Never undone in a session. Takes no bridge state.
#[inline]
pub(crate) fn touch(why: impl FnOnce() -> String) {
    // Reading first keeps the line shared: every routed call comes here.
    if !TOUCHED.load(Ordering::Relaxed) {
        first_touch(why());
    }
}

#[cold]
fn first_touch(why: String) {
    if !TOUCHED.swap(true, Ordering::AcqRel) {
        *FIRST.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
    }
}

/// Whether neither latch nor the JVM reports a possible game use. Never call it with the state
/// borrowed. It lists every loaded class, so ask only while something is or may be held.
fn untouched(env: &mut JNIEnv) -> bool {
    if TOUCHED.load(Ordering::Acquire) {
        return false;
    }
    let answer = super::set_aside_pending(env, |env| {
        let answer = env.with_local_frame(8, |env| {
            if !env
                .call_static_method(GAME_TOUCH, "possible", "()Z", &[])?
                .z()?
            {
                return Ok::<_, jni::errors::Error>(None);
            }
            // Only the boolean decides. A missing diagnostic leaves the hold closed.
            let cause = env
                .call_static_method(GAME_TOUCH, "cause", "()Ljava/lang/String;", &[])?
                .l()?;
            let reason = if cause.is_null() {
                "GameTouch.possible()".to_owned()
            } else {
                env.get_string(&jni::objects::JString::from(cause))?.into()
            };
            Ok(Some(reason))
        });
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        answer
    });
    match answer {
        // Neither hook fired. A class can still have been initialized without its name.
        Ok(None) => match crate::hotspot::game_init_trace::possible_game_use(env) {
            None => true,
            Some(reason) => {
                touch(|| reason);
                false
            }
        },
        Ok(Some(reason)) => {
            touch(|| reason);
            super::hold_causes::java_latch(true);
            false
        }
        // A runtime without the method, or one that failed, proves nothing.
        Err(error) => {
            touch(|| format!("GameTouch.possible() did not answer: {error}"));
            super::hold_causes::java_latch(false);
            false
        }
    }
}

/// JDK members that can name a class to load or run, whatever their operands' tier says.
fn may_load_classes(owner: &str) -> bool {
    owner == "java/lang/Class"
        || owner.contains("ClassLoader")
        || owner.starts_with("java/lang/invoke/")
        || owner.starts_with("java/lang/reflect/")
        || matches!(
            owner,
            "java/lang/ModuleLayer" | "java/util/ServiceLoader" | "java/util/ResourceBundle"
        )
}

/// Whether `call`'s own body, over JDK data, can start no game code.
fn plain_jdk(call: &MethodRef) -> bool {
    crate::runtime::is_jdk_owner(&call.owner) && !may_load_classes(&call.owner)
}

/// Whether a counted `call` can stand for no game code. A call with any other operand may have
/// skipped a mod's callback, and so may one Java argued file-inert (`tier` is `None`): that proof
/// is about files alone.
fn harmless_count(call: &MethodRef, tier: Option<OperandTier>) -> bool {
    plain_jdk(call) && matches!(tier, Some(OperandTier::Pure | OperandTier::JdkData))
}

fn keep_if_untouched(env: &mut JNIEnv) -> Permit {
    if ACTIVE.load(Ordering::Acquire) && untouched(env) {
        Permit::Keep
    } else {
        Permit::Release
    }
}

/// The resource model reads bytes from StdHost's index. Neither the
/// JVM's system class loader nor a mod's resource handler is invoked.
/// A counted call with the same name has no such guarantee.
fn indexed_resource(call: &MethodRef) -> bool {
    call.owner == "java/lang/ClassLoader"
        && call.name == "getSystemResourceAsStream"
        && call.descriptor == "(Ljava/lang/String;)Ljava/io/InputStream;"
}

/// The permit for a file member the sandbox models. Ask before borrowing the state.
pub(crate) fn file(env: &mut JNIEnv, call: &MethodRef) -> Permit {
    if !plain_jdk(call) && !indexed_resource(call) {
        touch(|| format!("model of {}#{}", call.owner, call.name));
        super::hold_causes::model(call);
    }
    keep_if_untouched(env)
}

/// The permit for a counted call. Ask before borrowing the state.
pub(crate) fn counted(env: &mut JNIEnv, call: &MethodRef, tier: Option<OperandTier>) -> Permit {
    if !harmless_count(call, tier) {
        crate::hotspot::game_init_trace::count_signal(|| {
            format!("{tier:?} {}#{}{}", call.owner, call.name, call.descriptor)
        });
        touch(|| format!("count of {}#{}", call.owner, call.name));
    }
    keep_if_untouched(env)
}

/// Record a count for the report if [`counted`] would call it a possible game use. Decides nothing.
pub(crate) fn count_seen(call: &MethodRef, tier: Option<OperandTier>) -> super::hold_causes::Seen {
    if harmless_count(call, tier) {
        super::hold_causes::Seen::default()
    } else {
        super::hold_causes::count(call, tier)
    }
}

/// Selection is done (`opened`) or failed. Hold the bootstrap pass's effects if `pass` says the
/// launch asks for it and nothing speaks against it. Otherwise apply them now.
pub(crate) fn settle(
    env: &mut JNIEnv,
    pass: Option<BootstrapPass>,
    opened: bool,
) -> Result<(), String> {
    let untouched = pass.is_some() && opened && untouched(env);
    super::try_with(|s| s.settle_bootstrap_effects(pass, opened, untouched))
        .map_err(|e| format!("{e:?}"))
}

/// A way out of `preLaunch`. Does nothing, not even borrow the state, unless effects are held.
pub(crate) fn release(why: &str) -> Result<(), String> {
    if !ACTIVE.load(Ordering::Acquire) {
        return Ok(());
    }
    super::try_with(|s| s.backend.release_held_effects(why)).map_err(|e| format!("{e:?}"))
}

impl Backend {
    /// Apply the held effects, in the order they always had: the pass's mark with its cause, then
    /// its registrations. The first ends the wait the second needs over.
    pub(super) fn release_held_effects(&mut self, why: &str) {
        if !std::mem::take(&mut self.hold.active) {
            return;
        }
        self.hold.keep = false;
        self.hold.released_by = Some(why.to_owned());
        ACTIVE.store(false, Ordering::Release);
        self.apply_bootstrap_effects();
    }

    fn apply_bootstrap_effects(&mut self) {
        if let Some(session) = self.session.as_mut() {
            let mut context = session.enter();
            context.apply_deferred_file_epoch();
            context.account_pending_registration_effects();
        }
    }

    /// Before anything reads the session's files. Whoever did not ask the latches releases.
    pub(super) fn release_unless_kept(&mut self) {
        if self.hold.active && !self.hold.keep {
            self.release_held_effects("files used without a permit");
        }
    }

    /// The report's `fabric_bootstrap_hold`.
    pub(crate) fn hold_report(&self) -> Value {
        json!({
            "held": self.hold.asked && self.hold.not_held.is_none(),
            "not_held": self.hold.not_held,
            "released_by": self.hold.released_by,
            "first_possible_game_use": *FIRST.lock().unwrap_or_else(|e| e.into_inner()),
        })
    }
}

impl State {
    /// [`settle`] with both latches already asked.
    fn settle_bootstrap_effects(
        &mut self,
        pass: Option<BootstrapPass>,
        opened: bool,
        untouched: bool,
    ) {
        let hold = &mut self.backend.hold;
        hold.asked = pass.is_some();
        let Some(pass) = pass else {
            self.backend.apply_bootstrap_effects();
            return;
        };
        let host = self.backend.host();
        let rows = host.registrations().len();
        let root_build = host.root_build_unaccounted();
        let not_held = if !opened {
            Some("the loader or Mixin selection failed")
        } else if !untouched {
            Some("the game may have been used by the end of selection")
        } else if !pass.only_root_mark {
            Some("a bootstrap callback changed the files")
        } else if rows != pass.registrations || root_build || pass.root_build {
            // One wait covers every row, and a plugin's rows are due now.
            Some("not every registration is the bootstrap pass's")
        } else if self.backend.model_context().file_epoch().0 {
            Some("the files are unknown for another reason")
        } else {
            None
        };
        self.backend.hold.not_held = not_held;
        if not_held.is_some() {
            self.backend.apply_bootstrap_effects();
        } else {
            self.backend.hold.active = true;
            ACTIVE.store(true, Ordering::Release);
        }
    }

    /// Run `f`, whose file decisions may leave the held effects waiting if `permit` says so.
    /// Otherwise they are applied first. A panic in `f` poisons the session, which answers no file
    /// after it.
    pub(crate) fn with_held_effects<R>(
        &mut self,
        permit: Permit,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if permit == Permit::Release {
            self.backend
                .release_held_effects("a file or counted call after a possible game use");
            return f(self);
        }
        self.backend.hold.keep = true;
        let answer = f(self);
        self.backend.hold.keep = false;
        answer
    }
}
