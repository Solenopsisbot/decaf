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
//!   The one exception is [`exact_call`]: a crossing shown beforehand to be Fabric Loader's own
//!   answer over its own objects.
//! - `GameTouch.possible()` in Java, for what never crosses: enum constants, superclasses,
//!   lookups by name. It must be set before the request that sets it can return. An answer that
//!   cannot be had is a yes.
//! - `game_init_trace::possible_game_use`, for what neither sees. A mod that holds any class can
//!   walk its signatures to a game class without naming it, and `Class#getEnumConstants` then
//!   initializes that class. JVMTI reports it. The answer sets [`TOUCHED`].
//!
//! One count can wait before it sets the first: that of a delayed task Mixin's selection waits for.
//! Its body runs for real, under both latches, so only a body that has not ended is unknown. Until
//! `ModThreads.closeSelection` proves its end ([`settle_awaited`]) it is as good as a touch, and
//! without a proof it becomes one. The count itself, and all the body does, stay as they are.
//!
//! The other count that can wait is that of a class-file lookup whose caller uses only whether the
//! file exists (`KsyxisLookups.java` proves the caller, the name and what supplies it). It waits
//! only while the lookup runs. [`settle_lookup`] then says whether it ended as in the real game,
//! before the caller sees the outcome.
//!
//! One resource URL request need not set the first either: that of a config plugin for a class file
//! the launch does not have (`FoesLookup.java`). The model answers it from its index within one native
//! call, so nothing waits. [`missing_resource`] sets the latch before Java sees any other answer.
//!
//! Both latches are sticky from before the mod loader exists and work without `--fabric-epoch-ladder`.
//! The file native asks before it borrows the state. A thread that learned of another's game use
//! through any synchronization asks after it, so it sees the latch. Without synchronization
//! either order is one real Java allows.
//!
//! Every way out of `preLaunch` releases too: the launch class's `main`, the end of the
//! entrypoints, a failed step, the host leaving the session and the session's end.

use super::hold_causes::{self, Door};
use super::{Answer, Backend, Fail, Produced, Route, RouteKind, State, ThreadContext, Upcall};
use crate::hotspot::loader::exact::{LOADER_EXACT_SHIMS, loader_exact_class};
use crate::runtime::cow_io::FilesChange;
use crate::runtime::{
    FabricContainerLists, FabricExactCrossing, Host, HostKind, HostRef, MethodRef, OperandTier,
    StdHost, Value as JavaValue,
};
use jni::JNIEnv;
use jni::objects::{JObject, JObjectArray, JString, JValue};
use jni::sys::jobject;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const GAME_TOUCH: &str = "decaf/rt/sandbox/GameTouch";

/// Game code may have run (or been skipped) since this session was installed.
static TOUCHED: AtomicBool = AtomicBool::new(false);
/// What set [`TOUCHED`], for the report.
static FIRST: Mutex<Option<String>> = Mutex::new(None);
/// Mirrors [`Hold::active`], so that natives skip the question once nothing is held.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// This launch asked for the hold, so [`exact_call`] may prove a crossing. Never set otherwise.
static ARMED: AtomicBool = AtomicBool::new(false);
// Only a declared standalone server has the reference class path for Ksyxis.
static DECLARED_SERVER: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This thread is inside a crossing [`exact_call`] permitted.
    static EXACT: Cell<bool> = const { Cell::new(false) };
}

/// The count of a delayed or periodic task: owner, name, descriptor.
pub(super) const DELAYED_TASK: [&str; 3] = ["hotspot", "scheduled delayed/periodic task", "()V"];

/// The lookup whose count can wait: owner, name, descriptor.
const LOOKUP: [&str; 3] = [
    "org/spongepowered/asm/service/IClassBytecodeProvider",
    "getClassNode",
    "(Ljava/lang/String;ZI)Lorg/objectweb/asm/tree/ClassNode;",
];

/// The resource request that is no game use when nothing is found: owner, name, descriptor, path.
const MISSING: [&str; 4] = [
    "java/lang/ClassLoader",
    "getSystemResource",
    "(Ljava/lang/String;)Ljava/net/URL;",
    "me/earth/mc_runtime_test/McRuntimeTest.class",
];

/// The one lookup that waits. The dispatch thread runs it to its end before anything else.
static LOOKING: Mutex<Lookup> = Mutex::new(Lookup(false));

/// Whether a lookup was counted and has not ended.
struct Lookup(bool);

impl Lookup {
    /// False if one waits already, which must then have been lost.
    fn begin(&mut self) -> bool {
        !std::mem::replace(&mut self.0, true)
    }

    /// `unproven` runs before the lookup leaves, as in [`Awaited::settle`]. With none waiting there
    /// is nothing to prove: such a count was a touch when it was made.
    fn settle(&mut self, proven: bool, unproven: impl FnOnce()) {
        if self.0 && !proven {
            unproven();
        }
        self.0 = false;
    }
}

/// The counts that wait.
static AWAITED: Mutex<Awaited> = Mutex::new(Awaited(BTreeSet::new()));

/// Tasks whose counts wait for a proof.
struct Awaited(BTreeSet<u64>);

impl Awaited {
    /// False if `task` waits already, which proves nothing about either count.
    fn add(&mut self, task: u64) -> bool {
        self.0.insert(task)
    }

    /// Whether the count of `task` is accounted for. `unproven` runs before the task leaves, so
    /// nobody finds the list empty and [`TOUCHED`] clear in between.
    fn settle(&mut self, task: u64, proven: bool, unproven: impl FnOnce()) -> bool {
        let accounted = proven && self.0.contains(&task);
        if !accounted {
            unproven();
        }
        self.0.remove(&task);
        accounted
    }
}

/// What the session holds.
#[derive(Default)]
pub(super) struct Hold {
    active: bool,
    /// Set only inside [`State::with_held_effects`] with [`Permit::Keep`].
    keep: bool,
    /// Set only inside [`State::with_exact_crossing`]: the routed member is no game use.
    exact: bool,
    /// Whether this launch asked for the hold at all.
    asked: bool,
    /// Loader's entrypoint container lists, as proven crossings answered them.
    lists: FabricContainerLists,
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
    ARMED.store(false, Ordering::Release);
    DECLARED_SERVER.store(false, Ordering::Release);
    awaited().0.clear();
    looking().0 = false;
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

/// Say, before the loader opens, whether this launch asked for the hold.
pub(crate) fn arm(asked: bool, declared_server: bool) {
    DECLARED_SERVER.store(asked && declared_server, Ordering::Release);
    ARMED.store(asked, Ordering::Release);
}

const API: &str = "net/fabricmc/loader/api/FabricLoader";
const LEGACY_API: &str = "net/fabricmc/loader/FabricLoader";
const CONTAINER: &str = "net/fabricmc/loader/impl/ModContainerImpl";
const V1: &str = "net/fabricmc/loader/impl/metadata/V1ModMetadata";
const ABSTRACT: &str = "net/fabricmc/loader/impl/metadata/AbstractModMetadata";
const BUILTIN: &str = "net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper";
const ORIGIN: &str = "net/fabricmc/loader/impl/metadata/ModOriginImpl";
const SEMANTIC: &str = "net/fabricmc/loader/impl/util/version/SemanticVersionImpl";
const STRING_VERSION: &str = "net/fabricmc/loader/impl/util/version/StringVersion";
const CUSTOM: &str = "net/fabricmc/loader/impl/metadata/CustomValueImpl";
const CUSTOM_OBJECT: &str = "net/fabricmc/loader/impl/metadata/CustomValueImpl$ObjectImpl";
const PREDICATE: &str = "net/fabricmc/loader/api/metadata/version/VersionPredicate";
const ENTRYPOINT: &str = "net/fabricmc/loader/api/entrypoint/EntrypointContainer";
const API_CONTAINER: &str = "net/fabricmc/loader/api/ModContainer";
const LIST: &str = "java/util/List";
const ITERATOR: &str = "java/util/Iterator";
const ANY_PREDICATE: &str =
    "net/fabricmc/loader/impl/util/version/VersionPredicateParser$AnyVersionPredicate";

/// The members [`exact_call`] may prove, each read in Fabric Loader 0.20.1: its body runs Loader
/// and JDK code only, given the receiver and arguments [`State::exact_crossing`] asks for. A
/// member is not proven by being here, and one that is not here is never asked about.
///
/// Two sorts need more than a receiver of the right kind:
///
/// - `getEntrypointContainers` can construct a schema-0 mod's class, so every mod must be schema 1
///   and the storage unseen by mods. Its list, that list's iterators and the containers in it are
///   then known by origin ([`Hold::lists`]). Any other list, iterator or container is not proven.
/// - `ModContainer.findPath` opens the jar after the host's answer, with the JDK alone. If that
///   fails, the crossing is one that was not answered as said.
///
/// `getEntrypoint` and `getEntrypoints` run a mod's constructor and are not here.
#[rustfmt::skip]
const ROUTES: &[(RouteKind, &str, &str, &str)] = {
    use RouteKind::{Static, StaticField, Virtual};
    &[
        (Static, API, "getInstance", "()Lnet/fabricmc/loader/api/FabricLoader;"),
        (Virtual, API, "isDevelopmentEnvironment", "()Z"),
        (Virtual, API, "isModLoaded", "(Ljava/lang/String;)Z"),
        (Virtual, API, "getModContainer", "(Ljava/lang/String;)Ljava/util/Optional;"),
        (Virtual, API, "getAllMods", "()Ljava/util/Collection;"),
        (Virtual, API, "getEnvironmentType", "()Lnet/fabricmc/api/EnvType;"),
        (Virtual, API, "getConfigDir", "()Ljava/nio/file/Path;"),
        (Virtual, API, "getGameDir", "()Ljava/nio/file/Path;"),
        (StaticField, LEGACY_API, "INSTANCE", "Lnet/fabricmc/loader/FabricLoader;"),
        (Virtual, API, "getEntrypointContainers", "(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;"),
        (Virtual, LIST, "iterator", "()Ljava/util/Iterator;"),
        (Virtual, ITERATOR, "hasNext", "()Z"),
        (Virtual, ITERATOR, "next", "()Ljava/lang/Object;"),
        (Virtual, ENTRYPOINT, "getProvider", "()Lnet/fabricmc/loader/api/ModContainer;"),
        (Virtual, API_CONTAINER, "findPath", "(Ljava/lang/String;)Ljava/util/Optional;"),
        (Virtual, CONTAINER, "getMetadata", "()Lnet/fabricmc/loader/api/metadata/ModMetadata;"),
        (Virtual, CONTAINER, "getOrigin", "()Lnet/fabricmc/loader/api/metadata/ModOrigin;"),
        (Virtual, V1, "getId", "()Ljava/lang/String;"),
        (Virtual, V1, "getVersion", "()Lnet/fabricmc/loader/api/Version;"),
        (Virtual, V1, "getProvides", "()Ljava/util/Collection;"),
        (Virtual, V1, "getCustomValues", "()Ljava/util/Map;"),
        (Virtual, ABSTRACT, "containsCustomValue", "(Ljava/lang/String;)Z"),
        (Virtual, ABSTRACT, "getCustomValue", "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;"),
        (Virtual, BUILTIN, "containsCustomValue", "(Ljava/lang/String;)Z"),
        (Virtual, BUILTIN, "getCustomValue", "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;"),
        (Virtual, BUILTIN, "getCustomValues", "()Ljava/util/Map;"),
        (Virtual, ORIGIN, "toString", "()Ljava/lang/String;"),
        (Virtual, SEMANTIC, "getFriendlyString", "()Ljava/lang/String;"),
        (Virtual, CUSTOM_OBJECT, "getType", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvType;"),
        (Virtual, CUSTOM_OBJECT, "iterator", "()Ljava/util/Iterator;"),
        (Virtual, CUSTOM, "getAsObject", "()Lnet/fabricmc/loader/api/metadata/CustomValue$CvObject;"),
        (Static, PREDICATE, "parse", "(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/version/VersionPredicate;"),
        (Virtual, ANY_PREDICATE, "test", "(Ljava/lang/Object;)Z"),
    ]
};

fn listed(kind: RouteKind, member: &MethodRef) -> bool {
    ROUTES.iter().any(|(k, owner, name, descriptor)| {
        *k == kind
            && *owner == member.owner
            && *name == member.name
            && *descriptor == member.descriptor
    })
}

/// Classes whose initializers a permitted answer may run: Loader's own, whose shims' run no code
/// of a mod's or the game's.
fn loader_initializer(class: &str) -> bool {
    LOADER_EXACT_SHIMS.iter().any(|shim| shim.class == class)
        || matches!(
            class,
            "net/fabricmc/api/EnvType"
                | "net/fabricmc/loader/api/metadata/CustomValue$CvType"
                | SEMANTIC
                | STRING_VERSION
                | ANY_PREDICATE
                | ENTRYPOINT
        )
}

/// Before the bridge runs `class`'s initializer, with no state borrowed. Every crossing but a
/// permitted one has set the latch already.
pub(super) fn initializing(class: &str) {
    if EXACT.get() && !loader_initializer(class) {
        possible_use(|| format!("initializer of {class}"));
        hold_causes::initializer(class);
    }
}

/// Set the latch, then apply what is held before any Java code runs. If the state cannot be had
/// the latch alone makes the next file decision apply it.
fn possible_use(why: impl FnOnce() -> String) {
    touch(why);
    let _ = release("a crossing that was not only the loader's");
}

/// Puts [`EXACT`] back, whatever happens in between.
struct Permitted(bool);

impl Permitted {
    fn enter() -> Self {
        Self(EXACT.replace(true))
    }
}

impl Drop for Permitted {
    fn drop(&mut self) {
        EXACT.set(self.0);
    }
}

/// What [`exact_call`] knows before the call.
struct Proof {
    /// The unknown calls so far.
    counted: usize,
    said: FabricExactCrossing,
}

/// Answer route `id` without calling it a possible game use, if everything about it is known
/// first: the member ([`ROUTES`]), the receiver and arguments ([`State::exact_operands`]) and the
/// answer (`StdHost::fabric_exact_crossing`). `None` ran nothing: the caller sets the latch and
/// makes the call as it always did.
///
/// This clears no latch. An answer that turns out counted, refused, thrown or another than was
/// said sets it and applies the held effects before Java sees the outcome. So does a class
/// initializer that is not Loader's, before it runs. Both are causes in the report, like the
/// crossings this declines. A crossing answered as said is none.
pub(super) fn exact_call<'l>(
    env: &mut JNIEnv<'l>,
    id: i32,
    kind: Option<RouteKind>,
    recv: &JObject<'l>,
    args: Option<&JObjectArray<'l>>,
) -> Option<jobject> {
    if !ARMED.load(Ordering::Acquire)
        || TOUCHED.load(Ordering::Acquire)
        // A worker, a task of one, and a call from inside the bridge are never proven.
        || super::in_task_window()
        || super::THREAD_CONTEXT.get() != ThreadContext::Ready
        || env.exception_check().unwrap_or(true)
        || !super::with_active_state_uncounted(|s| Ok(s.may_be_exact(id, kind))).unwrap_or(false)
    {
        return None;
    }
    let proven = super::access(|s| s.exact_crossing(env, id, recv, args));
    if env.exception_check().unwrap_or(true) {
        // Only this question's own JNI calls can have thrown: nothing was pending before.
        let _ = env.exception_clear();
        return None;
    }
    let Ok(Some(proof)) = proven else {
        return None;
    };
    if ACTIVE.load(Ordering::Acquire) && !untouched(env) {
        return None;
    }
    let (entered, unsaid) = (Cell::new(false), Cell::new(false));
    let permitted = Permitted::enter();
    let answer = super::native_object(
        env,
        |s| s.member_text(id),
        |s, env| {
            entered.set(true);
            let (answer, as_said) =
                s.answer_as_said(&proof, |s| s.boxed_answer(env, id, kind, recv, args));
            if !as_said {
                unsaid.set(true);
            }
            answer
        },
    );
    drop(permitted);
    if !entered.get() && kind.is_none() {
        super::note_missed_call(id);
    }
    // Encoding the answer can fail or count too, and `findPath` opens its jar there.
    let as_said = !unsaid.get()
        && !env.exception_check().unwrap_or(true)
        && super::access(|s| Ok(s.unknown_count())).is_ok_and(|now| now == proof.counted);
    if !as_said {
        possible_use(|| format!("bridge call {id}, not answered as the loader does"));
        let door = match kind {
            Some(RouteKind::StaticField) => Door::StaticRead,
            _ => Door::Call,
        };
        hold_causes::crossing(door, id);
    }
    Some(answer)
}

/// Whether a proof about an awaited task would be used.
pub(crate) fn asks_awaited() -> bool {
    ARMED.load(Ordering::Acquire)
}

fn awaited() -> std::sync::MutexGuard<'static, Awaited> {
    AWAITED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Let the count of `task` wait. False if it may not: count it as any other.
pub(super) fn await_task(task: u64) -> bool {
    asks_awaited() && awaited().add(task)
}

/// Java's word on a count that waits: whether its task ended, alone and for certain.
pub(crate) fn settle_awaited(task: u64, proven: bool) {
    awaited().settle(task, proven, unproven);
}

fn looking() -> std::sync::MutexGuard<'static, Lookup> {
    LOOKING.lock().unwrap_or_else(|e| e.into_inner())
}

fn is_lookup(call: &MethodRef) -> bool {
    [&call.owner, &call.name, &call.descriptor]
        .into_iter()
        .eq(LOOKUP)
}

/// Check eligibility before Java examines the provider or opens any manifests.
pub(crate) fn asks_lookup() -> bool {
    asks_awaited() && DECLARED_SERVER.load(Ordering::Acquire)
}

/// Let the count of the lookup `call`, which is about to run, wait for its end. False if it may
/// not: count it as any other. Like every proof here it is the dispatch thread's alone, and it
/// comes during selection, when nothing is held.
pub(crate) fn await_lookup(call: &MethodRef) -> bool {
    let waits = asks_lookup()
        && !ACTIVE.load(Ordering::Acquire)
        && !super::in_task_window()
        && super::THREAD_CONTEXT.get() == ThreadContext::Ready
        && is_lookup(call)
        && looking().begin();
    if waits {
        signal(call, None);
    }
    waits
}

/// Java's word on the lookup that waits: whether it ended as in the real game.
pub(crate) fn settle_lookup(proven: bool) {
    looking().settle(proven, || {
        let call = MethodRef {
            owner: LOOKUP[0].into(),
            name: LOOKUP[1].into(),
            descriptor: LOOKUP[2].into(),
        };
        touch(|| format!("count of {}#{}", call.owner, call.name));
        hold_causes::count(&call, None);
    });
}

/// Whether a count waits, and the latch's first cause, for `threads_test_support`.
pub(crate) fn state_for_tests() -> (bool, Option<String>) {
    let waiting = !awaited().0.is_empty() || looking().0;
    (
        waiting,
        FIRST.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    )
}

/// The count sets the latch after all.
fn unproven() {
    let [owner, name, descriptor] = DELAYED_TASK;
    super::thread_count_touches(owner, name, descriptor, true);
}

/// Whether neither latch nor the JVM reports a possible game use. Never call it with the state
/// borrowed. It lists every loaded class, so ask only while something is or may be held.
fn untouched(env: &mut JNIEnv) -> bool {
    // Before the latch: a count without a proof sets it, and only then leaves the list.
    if !awaited().0.is_empty() {
        unproven();
        return false;
    }
    if looking().0 {
        settle_lookup(false);
        return false;
    }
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

/// Runs `F` when it goes, also in an unwind, unless told that the request ended as reviewed.
pub(crate) struct Unproven<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Unproven<F> {
    pub(crate) fn ended(mut self, proven: bool) {
        if proven {
            self.0 = None;
        }
    }
}

impl<F: FnOnce()> Drop for Unproven<F> {
    fn drop(&mut self) {
        if let Some(unproven) = self.0.take() {
            unproven();
        }
    }
}

/// A JNI failure before the model even receives the request must also close the hold.
pub(crate) fn decoding_resource() -> Unproven<impl FnOnce()> {
    Unproven(Some(|| {
        let [owner, name, descriptor, _] = MISSING;
        model_touch(&MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        });
    }))
}

fn is_missing_resource(call: &MethodRef, args: &[JavaValue]) -> bool {
    let [owner, name, descriptor, wanted] = MISSING;
    call.owner == owner
        && call.name == name
        && call.descriptor == descriptor
        && matches!(args, [JavaValue::Ref(Some(path))] if &**path == wanted)
}

/// Whether the modeled `call`, which `Boundary.modelMissing` proved so far, may be no game use. Then
/// the result must hear how it ended before Java does, or it is the use [`file`] would have made it.
/// `None` if it may not: ask [`file`]. The dispatch thread's alone, and during selection, when nothing
/// is held, so there is no permit to ask for.
pub(crate) fn missing_resource(
    call: &MethodRef,
    args: &[JavaValue],
) -> Option<Unproven<impl FnOnce() + use<>>> {
    let may = asks_lookup()
        && !ACTIVE.load(Ordering::Acquire)
        && !super::in_task_window()
        && super::THREAD_CONTEXT.get() == ThreadContext::Ready
        && is_missing_resource(call, args);
    may.then(|| {
        let call = call.clone();
        Unproven(Some(move || model_touch(&call)))
    })
}

fn model_touch(call: &MethodRef) {
    touch(|| format!("model of {}#{}", call.owner, call.name));
    super::hold_causes::model(call);
}

/// The permit for a file member the sandbox models. Ask before borrowing the state.
pub(crate) fn file(env: &mut JNIEnv, call: &MethodRef) -> Permit {
    if !plain_jdk(call) && !indexed_resource(call) {
        model_touch(call);
    }
    keep_if_untouched(env)
}

/// The report's row for a count that is not harmless, whether or not it can wait.
fn signal(call: &MethodRef, tier: Option<OperandTier>) {
    crate::hotspot::game_init_trace::count_signal(|| {
        format!("{tier:?} {}#{}{}", call.owner, call.name, call.descriptor)
    });
}

/// The permit for a counted call. Ask before borrowing the state.
pub(crate) fn counted(env: &mut JNIEnv, call: &MethodRef, tier: Option<OperandTier>) -> Permit {
    if !harmless_count(call, tier) {
        signal(call, tier);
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
        self.hold.exact = false;
        self.hold.released_by = Some(why.to_owned());
        ACTIVE.store(false, Ordering::Release);
        self.apply_bootstrap_effects();
    }

    /// A routed or answered member is a possible game use, unless [`exact_call`] proved the one
    /// being answered is not.
    pub(super) fn release_for_member(&mut self, why: &str) {
        if !self.hold.exact {
            self.release_held_effects(why);
        }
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
    /// The cheap half of [`exact_call`]'s question: no JNI, and nothing changes.
    fn may_be_exact(&self, id: i32, kind: Option<RouteKind>) -> bool {
        self.loader_exact
            && self.poisoned.is_none()
            && self.backend.session.is_some()
            && self.routes.get(id).is_some_and(|route| {
                kind.map_or(route.kind != RouteKind::StaticField, |k| k == route.kind)
                    && listed(route.kind, &route.member)
            })
    }

    /// The other half: what the exact loader answers route `id` on these operands, if it does.
    /// Decoding them here makes no handle and runs no method of theirs.
    fn exact_crossing(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Proof>, Fail> {
        let route = std::sync::Arc::clone(self.route(id)?);
        let Some((receiver, args)) = self.exact_operands(env, &route, recv, args)? else {
            return Ok(None);
        };
        let said = self.foretell(&route, receiver.as_ref(), &args);
        Ok(said.map(|said| Proof {
            counted: self.unknown_count(),
            said,
        }))
    }

    /// The operands, if each is `null`, a `String`, a `Class` or the bridge's own object for a
    /// host value.
    #[allow(clippy::type_complexity)]
    fn exact_operands(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<(Option<JavaValue>, Vec<JavaValue>)>, Fail> {
        let receiver = if route.kind == RouteKind::Virtual {
            match self.host_made(env, recv)? {
                Some(value) => Some(value),
                None => return Ok(None),
            }
        } else if recv.is_null() {
            None
        } else {
            return Ok(None);
        };
        if route.kind == RouteKind::StaticField {
            return Ok(args.is_none().then_some((receiver, Vec::new())));
        }
        let args = args.filter(|args| !args.is_null());
        let arity = args.map_or(Ok(0), |args| env.get_array_length(args))?;
        if arity as usize != route.params.len() {
            return Ok(None);
        }
        let mut values = Vec::with_capacity(route.params.len());
        for (index, ty) in (0..arity).zip(&route.params) {
            let object = env.get_object_array_element(args.ok_or(Fail::Jni)?, index)?;
            if object.is_null() {
                values.push(JavaValue::Ref(None));
            } else if ty == "Ljava/lang/String;" {
                if !env.is_instance_of(&object, "java/lang/String")? {
                    return Ok(None);
                }
                let string = JString::from(object);
                let text = super::string_value(env, &string)?;
                env.delete_local_ref(string)?;
                values.push(JavaValue::Ref(Some(text)));
            } else if ty == "Ljava/lang/Class;" {
                if !env.is_instance_of(&object, "java/lang/Class")? {
                    return Ok(None);
                }
                // Named as `Bridge`'s handle names it. This loads and initializes nothing.
                let name = env
                    .call_method(&object, "getName", "()Ljava/lang/String;", &[])?
                    .l()?;
                let name = JString::from(name);
                let text = super::string_value(env, &name)?.replace('.', "/");
                env.delete_local_ref(name)?;
                env.delete_local_ref(object)?;
                values.push(JavaValue::Host(HostRef::new(HostKind::Class, text)));
            } else {
                let Some(value) = self.host_made(env, &object)? else {
                    return Ok(None);
                };
                env.delete_local_ref(object)?;
                values.push(value);
            }
        }
        Ok(Some((receiver, values)))
    }

    /// The host value `object` stands for, if the bridge made the object for it. A mod's object,
    /// also one of a Loader type, was linked from Java or is not linked at all.
    fn host_made(&mut self, env: &mut JNIEnv, object: &JObject) -> Result<Option<JavaValue>, Fail> {
        if object.is_null() {
            return Ok(None);
        }
        let described = self.upcall(env, Upcall::Describe, &[JValue::Object(object).as_jni()])?;
        let Answer::Long(id) = described else {
            return Ok(None);
        };
        if id < 0 || self.handles.java_origin(id) {
            return Ok(None);
        }
        Ok(self
            .handles
            .get(id)
            .filter(|value| matches!(value, JavaValue::Host(_)))
            .cloned())
    }

    /// What the exact loader answers `route` on these values, if that is an object that crosses as
    /// Loader's own class rather than being counted on the way out.
    fn foretell(
        &mut self,
        route: &Route,
        receiver: Option<&JavaValue>,
        args: &[JavaValue],
    ) -> Option<FabricExactCrossing> {
        if !self.loader_exact || !listed(route.kind, &route.member) {
            return None;
        }
        if receiver.is_some() != (route.kind == RouteKind::Virtual)
            || !receiver
                .into_iter()
                .all(|value| self.crosses_exactly(value))
        {
            return None;
        }
        if self.backend.host().game_mixin_hooked(&route.member.owner) {
            return None;
        }
        let host = self.backend.host_ref()?;
        let said = host
            .fabric_exact_crossing(&route.member, receiver, args)
            .or_else(|| {
                let lists = &self.backend.hold.lists;
                host.fabric_containers_crossing(lists, &route.member, receiver, args)
            })?;
        let crosses = match &said {
            FabricExactCrossing::Answer(answer) => self.crosses_exactly(answer),
            _ => true,
        };
        crosses.then_some(said)
    }

    /// Whether a Loader object has its exact class here. Any other value is the JDK's or an enum
    /// constant, which the host's answer already settled.
    fn crosses_exactly(&mut self, value: &JavaValue) -> bool {
        let JavaValue::Host(handle) = value else {
            return true;
        };
        match handle.kind() {
            HostKind::FabricLoaderInstance
            | HostKind::FabricModContainer
            | HostKind::FabricExactMetadata
            | HostKind::FabricExactOrigin
            | HostKind::FabricExactCustomValue => {
                loader_exact_class(&self.facts, handle.kind(), handle.class()).is_some()
            }
            HostKind::FabricVersion
            | HostKind::FabricStringVersion
            | HostKind::FabricAnyVersionPredicate => self.exact_shim_class(handle).is_some(),
            _ => true,
        }
    }

    /// Run `f`, the dispatch of a crossing [`exact_call`] proved, with the held effects waiting.
    fn with_exact_crossing<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let hold = &mut self.backend.hold;
        let outer = (
            std::mem::replace(&mut hold.keep, true),
            std::mem::replace(&mut hold.exact, true),
        );
        let answer = f(self);
        (self.backend.hold.keep, self.backend.hold.exact) = outer;
        answer
    }

    /// Run `call`, the dispatch `proof` is about, and say whether it answered as foretold. If not,
    /// the held effects are applied before this gives the state back. A class that must first be
    /// initialized is no answer yet: the same call comes again.
    fn answer_as_said<'l>(
        &mut self,
        proof: &Proof,
        call: impl FnOnce(&mut Self) -> Result<Produced<'l>, Fail>,
    ) -> (Result<Produced<'l>, Fail>, bool) {
        let answer = self.with_exact_crossing(call);
        let as_said = match &answer {
            Err(Fail::Initialize(_)) => true,
            Err(_) => false,
            Ok(produced) => {
                self.unknown_count() == proof.counted
                    && self.produced_as_said(&proof.said, produced)
            }
        };
        if !as_said {
            self.backend
                .release_held_effects("a crossing that was not only the loader's");
        }
        (answer, as_said)
    }

    fn produced_as_said(&mut self, said: &FabricExactCrossing, produced: &Produced) -> bool {
        let stored;
        let answer = match produced {
            Produced::Value(value, _)
            | Produced::LoaderDirectory(value, _)
            | Produced::FabricModList(value, _) => Some(value),
            // `V1ModMetadata.getId` reads a field, so its text crosses as that field's one object.
            Produced::Stored { text, .. } => {
                stored = JavaValue::Ref(Some(text.clone()));
                Some(&stored)
            }
            _ => None,
        };
        let mut lists = std::mem::take(&mut self.backend.hold.lists);
        let as_said = self
            .backend
            .host_ref()
            .is_some_and(|host| host.fabric_crossing_answered(&mut lists, said, answer));
        self.backend.hold.lists = lists;
        as_said
    }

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
