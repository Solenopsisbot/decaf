//! What the interpreter's bootstrap pass did to the files waits until the game may have been used.
//!
//! Decaf runs the Mixin handlers of the game's bootstrap and class initializers before Mixin's
//! selection. Those it counts leave the state of the whole game folder unknown, and so may the
//! listeners of what the pass registered. Real Fabric runs that code when the game class it is in is
//! initialized. The launch class's `main` starts that after `preLaunch`, unless a mod uses the game
//! earlier. Until then nothing of it has touched a file, so a file answer that ignores it is exact.
//!
//! The mods' own code that runs while Mixins are applied waits with them (`Backend::application`):
//! `preApply` and `postApply` of config plugins, Mixin extensions, error handlers, injectors and
//! selectors a mod registered. Real Fabric runs it whenever Knot loads a class with a Mixin. Decaf
//! runs it for the classes it weaves, which are the mods', and not for a game class. So from the
//! first load it does not run it for, any file may be changed, and the root becomes unknown.
//!
//! # The proof
//!
//! The pass's two effects wait ([`Backend::settle_bootstrap_effects`]) only when all of this holds:
//!
//! - the pass changed no file and nothing registered since ([`BootstrapPass`]). What a handler
//!   really wrote is in the model already and cannot wait;
//! - the root is known, and the selection succeeded;
//! - nothing below happened yet.
//!
//! JVMS 5.5: a class's code first runs when it is initialized. Loading and linking it run none. So
//! the game was not used while each of these holds ([`Backend::game_use`]):
//!
//! - no crossing had an owner but the JDK's and Fabric Loader's ([`Backend::use_game`]). Decaf's
//!   shims reach the game through the bridge alone;
//! - no game class and no other shim but the Loader's is initialized in the JVM, or has a failed
//!   initializer (JVMTI's `GetClassStatus`, `game_init_trace.rs`). What JVMTI cannot say is a use;
//! - no lookup that initializes was answered without initializing ([`initialized_by_name`]);
//! - no call was refused, and none was counted whose skipped code might use the game
//!   ([`uses_no_game_code`]);
//! - no Mixin targets a library class, no class of the server's libraries that Decaf lacks was
//!   asked for, and no mod looked into Knot's class loader, where it can put a transformer of its
//!   own ([`Sign::Differs`], `RealLoads.java`). From there the real launch may run code that Decaf
//!   does not.
//!
//! And while mods have code that runs at a Mixin's application, a load is a use as well:
//!
//! - no class that Decaf answers from a shim was asked for ([`Sign::Load`]), but for one whose real
//!   class file makes the JVM load no class with a Mixin ([`Sign::Quiet`], `RealLinks.java`). Every
//!   load of a game class by a mod's class goes through the mod loader: its supertypes, what its
//!   verification compares, what its code names, and lookups by name. A game class can only load
//!   another once it is loaded itself. Mixin applies nothing to a class loaded while it selects, but
//!   that class may be linked later, and its verification can load more. So a load during selection
//!   counts too;
//! - no class is loaded that only reflection on a quiet class loads ([`Sign::Watch`]). The JVM
//!   resolves a member's types without asking the mod loader.
//!
//! Code that an entrypoint registers with Mixin itself is asked for at every load. A class loaded
//! before that may be linked after it, so from the registration on ([`Sign::Late`]) the loads until
//! then count too, even where no mod had such code.
//!
//! Every file decision asks again before it answers, through
//! [`Backend::settle_registration_effects`]. The first use applies all that waits, the pass's
//! effects first, in the order and with the causes they always had. So does an entrypoint that
//! fails, and the end of `preLaunch`.
//!
//! The root is marked once, at the first use, though application code may run at every later load.
//! Once is enough: nothing removes the mark. A file that a mod writes later stays unknown under it,
//! for that code may change it at any later load. The only paths known under the mark are those that
//! the launch declares as its own session's (`HostContext::session_path_known`). Application code
//! that changes one of those is counted here, and the change is not seen.

use super::{Backend, SessionLedger, State};
use horizon_native_java::cow_io::FilesChange;
use horizon_native_java::{MethodRef, OperandTier, StdHost};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// What Java saw that only the real launch does. Set where the bridge state may be borrowed and
/// loader monitors are held, so it takes this lock alone.
static SIGNS: Mutex<Signs> = Mutex::new(Signs::new());

/// The kinds of [`Signs`]. `RealLoads.java` has the same numbers.
#[derive(Clone, Copy)]
enum Sign {
    /// Real Fabric loads a class through Mixin that Decaf has a shim for.
    Load = 0,
    /// Other code runs in the real launch: a use of the game for all this can tell.
    Differs = 1,
    /// Real Fabric loads this class, and that applies no Mixin.
    Quiet = 2,
    /// Reflection on a quiet class may load this one, and nobody looked at what follows.
    Watch = 3,
    /// Mixin got code to run after the selection.
    Late = 4,
}

/// The first of a kind is kept, and every name of the two sets.
struct Signs {
    load: Option<String>,
    differs: Option<String>,
    late: Option<String>,
    quiet: BTreeSet<String>,
    watched: BTreeSet<String>,
    /// Nothing waits any more, so none is kept from here on.
    ended: bool,
}

impl Signs {
    const fn new() -> Self {
        Self {
            load: None,
            differs: None,
            late: None,
            quiet: BTreeSet::new(),
            watched: BTreeSet::new(),
            ended: false,
        }
    }

    /// The use that these are, or the classes whose load would be one. `code`: whether mods have
    /// code that runs at a Mixin's application. Without it a load runs nothing.
    fn used(&self, code: bool) -> Result<BTreeSet<String>, String> {
        let code = code || self.late.is_some();
        let load = self.load.as_ref().filter(|_| code);
        match self.differs.as_ref().or(load) {
            Some(sign) => Err(sign.clone()),
            None if code => Ok(self.watched.difference(&self.quiet).cloned().collect()),
            None => Ok(BTreeSet::new()),
        }
    }
}

fn signs() -> std::sync::MutexGuard<'static, Signs> {
    SIGNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `RealLoads.sign`. A kind that is not known here is the strongest.
pub(crate) fn real_launch_sign(kind: i32, what: String) {
    let mut signs = signs();
    if signs.ended {
        return;
    }
    let first = match kind {
        k if k == Sign::Load as i32 => &mut signs.load,
        k if k == Sign::Late as i32 => &mut signs.late,
        k if k == Sign::Quiet as i32 => {
            signs.quiet.insert(what);
            return;
        }
        k if k == Sign::Watch as i32 => {
            signs.watched.insert(what);
            return;
        }
        _ => &mut signs.differs,
    };
    first.get_or_insert(what);
}

/// What the bootstrap pass left in the host, read right after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BootstrapPass {
    registrations: usize,
    /// It changed nothing of the files but the root's mark.
    only_root_mark: bool,
}

impl BootstrapPass {
    pub(crate) fn of(host: &StdHost, change: &FilesChange) -> Self {
        Self {
            registrations: host.registrations().len(),
            only_root_mark: change.other_rows == 0
                && change
                    .paths
                    .iter()
                    .all(|(path, what)| path == "/" && *what == "path_unknown"),
        }
    }
}

/// Whether the effects wait, and what became of them.
#[derive(Default)]
pub(super) struct Hold {
    active: bool,
    /// Knows of every refusal, those included that never reach the backend.
    ledger: Option<Arc<Mutex<SessionLedger>>>,
    /// What was counted before the loader opened, by member, and the total last looked at.
    before: BTreeMap<String, usize>,
    looked_at: usize,
    not_held: Option<String>,
    released_by: Option<String>,
    /// What was counted while the effects waited, for the report.
    counted: BTreeMap<String, usize>,
    /// The mods' code that runs while Mixins are applied, or `None` when that is not known.
    application: Option<Vec<MethodRef>>,
    /// Real Fabric cannot have run it yet for a class that Decaf did not weave.
    application_waits: bool,
}

/// Whether code of `owner` is, or may start, the game's: anything but the JDK's and the Loader's.
pub(crate) fn game_owner(owner: &str) -> bool {
    ![
        "java/",
        "javax/",
        "jdk/",
        "sun/",
        "net/fabricmc/loader/",
        "net/fabricmc/api/",
    ]
    .iter()
    .any(|own| owner.starts_with(own))
}

/// Java answered a lookup of `internal`, a class it did not initialize where the JDK would have.
pub(crate) fn initialized_by_name(internal: &str) {
    let shim = super::active_facts().is_none_or(|facts| facts.contains_class(internal));
    if game_owner(internal) && (shim || internal.starts_with("net/minecraft/")) {
        real_launch_sign(
            Sign::Differs as i32,
            format!("a lookup of {internal} by name"),
        );
    }
}

/// Whether what was not run of the counted member `key` (`owner#name` and descriptor) can use no
/// game class:
///
/// - JDK members that run no caller's code (`io_epoch::file_inert_tier`);
/// - a class that no jar holds, or one a plugin only asked for: a load at most;
/// - reads of a class file or a resource, and of a class's annotations;
/// - a delayed task. Its body runs in Decaf too, and what it does is seen there;
/// - `Properties.store`. It ran, into a stand-in stream (sandbox.md, "Properties.store"), or its
///   count has made the root unknown by itself.
fn uses_no_game_code(key: &str) -> bool {
    let Some((owner, rest)) = key.split_once('#') else {
        return false;
    };
    let name = rest.split('(').next().unwrap_or(rest);
    if name == "<load>" {
        return true;
    }
    matches!(
        (owner, name),
        ("hotspot", "scheduled delayed/periodic task")
            | (
                "org/spongepowered/asm/service/IClassBytecodeProvider",
                "getClassNode"
            )
            | (
                "java/lang/Class" | "java/lang/ClassLoader",
                "getResource"
                    | "getResources"
                    | "getResourceAsStream"
                    | "getSystemResource"
                    | "getSystemResources"
                    | "getSystemResourceAsStream"
            )
            | ("java/lang/Class", "isAnnotationPresent")
            | ("java/util/Properties", "store")
    ) || horizon_native_java::counted_without_caller_code(key)
}

impl State {
    /// Before the loader opens: what is counted from here on may stand for a use of the game.
    pub(crate) fn begin_bootstrap_hold(&mut self) {
        *signs() = Signs::new();
        let host = self.backend.host();
        let before = host.unknown_host_calls().into_iter().collect();
        let looked_at = host.unknown_host_call_count();
        self.backend.hold = Hold {
            ledger: Some(Arc::clone(&self.ledger)),
            before,
            looked_at,
            ..Hold::default()
        };
    }
}

impl Backend {
    /// The mods' code that runs while Mixins are applied, as Java read it after the selection
    /// (`owner#name` and descriptor). A row that is no member stands for code nobody could read.
    pub(crate) fn set_application_code(&mut self, rows: &[String]) {
        self.hold.application = rows
            .iter()
            .map(|row| {
                let (owner, rest) = row.split_once('#')?;
                let at = rest.find('(')?;
                Some(MethodRef {
                    owner: owner.into(),
                    name: rest[..at].into(),
                    descriptor: rest[at..].into(),
                })
            })
            .collect();
    }

    /// Mixin's selection is over (`selected`: without an error). Apply the pass's two file
    /// effects, or let them wait (module docs).
    pub(crate) fn settle_bootstrap_effects(&mut self, pass: BootstrapPass, selected: bool) {
        self.hold.application_waits =
            !matches!(&self.hold.application, Some(code) if code.is_empty());
        let used = self.game_use();
        self.hold.not_held = self.not_held(pass, selected).or_else(|| used.clone());
        self.hold.active = self.hold.not_held.is_none();
        if !self.hold.active {
            self.apply_bootstrap_effects();
        }
        if let Some(why) = used {
            self.release_bootstrap_effects(&why);
        }
    }

    fn not_held(&mut self, pass: BootstrapPass, selected: bool) -> Option<String> {
        if !selected {
            return Some("Mixin's selection failed".into());
        }
        if self.session().enter().file_epoch().0 {
            return Some("the game folder was unknown already".into());
        }
        if !pass.only_root_mark {
            return Some("the bootstrap pass changed files".into());
        }
        if self.host().registrations().len() != pass.registrations {
            return Some("something was registered during selection".into());
        }
        None
    }

    /// The first sign that game code may have run, if any (module docs).
    fn game_use(&mut self) -> Option<String> {
        let used = signs().used(self.hold.application_waits);
        let watched = match used {
            Ok(watched) => watched,
            Err(sign) => return Some(sign),
        };
        if let Some(ledger) = &self.hold.ledger
            && ledger.lock().unwrap_or_else(|e| e.into_inner()).refused
        {
            return Some("a refused call".into());
        }
        let total = self.host().unknown_host_call_count();
        if total != self.hold.looked_at {
            self.hold.looked_at = total;
            for (key, count) in self.host().unknown_host_calls() {
                let before = self.hold.before.get(&key).copied().unwrap_or(0);
                if count > before {
                    self.hold.counted.insert(key, count - before);
                }
            }
        }
        if let Some(key) = self.hold.counted.keys().find(|key| !uses_no_game_code(key)) {
            return Some(format!("a counted call of {key}"));
        }
        let vm = super::BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
        // Without a JVM no Java runs.
        let vm = vm.as_ref()?;
        match vm.get_env() {
            Ok(mut env) => crate::game_init_trace::game_use(&mut env, &self.facts, &watched),
            Err(why) => Some(format!("initialized classes unread: {why}")),
        }
    }

    /// Before a routed member runs or is answered.
    pub(super) fn use_game(&mut self, owner: &str, name: &str) {
        if self.waits() && game_owner(owner) {
            self.release_bootstrap_effects(&format!("a call of {owner}#{name}"));
        }
    }

    /// Whether dispatching a member of `owner` can observe no file and use no game class, so that
    /// nothing need be asked. Only the Loader's members and its collections get this far.
    pub(super) fn bootstrap_effects_wait_for(&self, owner: &str) -> bool {
        self.waits()
            && ["net/fabricmc/loader/", "net/fabricmc/api/", "java/util/"]
                .iter()
                .any(|own| owner.starts_with(own))
    }

    fn waits(&self) -> bool {
        self.hold.active || self.hold.application_waits
    }

    /// Before a file decision: whether the pass's effects still wait.
    pub(super) fn bootstrap_effects_wait(&mut self) -> bool {
        if self.waits()
            && let Some(why) = self.game_use()
        {
            self.release_bootstrap_effects(&why);
        }
        self.hold.active
    }

    /// Apply what waits, if anything does.
    pub(crate) fn release_bootstrap_effects(&mut self, why: &str) {
        if !self.waits() {
            return;
        }
        self.hold.released_by = Some(why.to_owned());
        if std::mem::take(&mut self.hold.active) {
            self.apply_bootstrap_effects();
        }
        if std::mem::take(&mut self.hold.application_waits) && self.session.is_some() {
            let code = self.hold.application.as_ref().and_then(|code| code.first());
            let code = code.cloned().unwrap_or_else(|| MethodRef {
                owner: "org/spongepowered/asm/mixin/transformer/ext/Extensions".into(),
                name: "preApply".into(),
                descriptor: "()V".into(),
            });
            self.session()
                .enter()
                .note_counted_call(&code, OperandTier::Other);
        }
    }

    /// `preLaunch` is over, or the launch stopped in it: [`Self::release_bootstrap_effects`].
    pub(crate) fn end_bootstrap_hold(&mut self, why: &str) {
        self.release_bootstrap_effects(why);
        signs().ended = true;
    }

    fn apply_bootstrap_effects(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let mut context = session.enter();
        context.apply_deferred_file_epoch();
        context.account_pending_registration_effects();
    }

    /// The report's `fabric_bootstrap_hold`.
    pub(crate) fn bootstrap_hold_report(&self) -> Value {
        let hold = &self.hold;
        let signs = signs();
        json!({
            "held": hold.not_held.is_none(),
            "not_held": hold.not_held,
            "released_by": hold.released_by,
            "counted_before_release": hold.counted,
            "quiet_loads": signs.quiet,
            "signs": {"load": signs.load, "differs": signs.differs, "late": signs.late},
            "application_code": hold.application.as_ref().map(|code| {
                code.iter()
                    .map(|m| format!("{}#{}{}", m.owner, m.name, m.descriptor))
                    .collect::<Vec<_>>()
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    //! No JVM: what JVMTI says of a class is `game_init_trace.rs`'s own test.
    use super::*;
    use crate::bridge::{RouteKind, RouteSpec};
    use crate::facts::Facts;
    use horizon_native_java::{GameMixins, Host, MethodRef, OperandTier, Selection};

    const HANDLER: &str = "demo/mixin/BlockMixin";
    const HOOK: &str = "demo/Plugin#postApply(Ljava/lang/String;)V";

    /// The signs are one set for the process.
    static ALONE: Mutex<()> = Mutex::new(());

    fn alone() -> std::sync::MutexGuard<'static, ()> {
        ALONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn member(owner: &str, name: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        }
    }

    /// A launch whose bootstrap pass counted one handler and did `also`, up to the end of a
    /// selection during which `selection` ran. `code`: the mods' code that Mixin would run.
    fn launch(also: fn(&mut StdHost), selection: fn(&mut State), code: &[&str]) -> State {
        let mut host = StdHost::new();
        let before = host.files_snapshot();
        host.set_file_epoch(&member(HANDLER, "onInit"), OperandTier::Other);
        also(&mut host);
        let pass = BootstrapPass::of(&host, &before.changed_since(&host.files_snapshot()));
        assert!(host.defer_file_epoch_past_selection(false));
        host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::default())));
        let mut state = State::new(host, Facts::default())
            .with_routes(
                [
                    ("net/minecraft/world/level/block/Block", "init"),
                    ("net/fabricmc/fabric/api/event/Event", "init"),
                    ("net/fabricmc/loader/api/FabricLoader", "getInstance"),
                ]
                .map(|(owner, name)| RouteSpec {
                    kind: RouteKind::Static,
                    member: member(owner, name),
                }),
            )
            .unwrap();
        state.ensure_models_bound().unwrap();
        state.begin_bootstrap_hold();
        selection(&mut state);
        let code: Vec<String> = code.iter().map(|row| (*row).to_owned()).collect();
        state.backend.set_application_code(&code);
        state.backend.settle_bootstrap_effects(pass, true);
        state
    }

    /// Who made the game folder unknown, as a file decision finds it.
    fn cause(state: &mut State) -> Option<String> {
        let context = state.backend.model_context();
        let (unknown, cause) = context.file_epoch();
        unknown.then(|| cause.map_or_else(String::new, |(m, _)| m.owner.clone()))
    }

    fn enter(state: &mut State, route: i32) {
        let route = Arc::clone(state.route(route).unwrap());
        state.backend.note_hooked_route_entry(&route);
    }

    fn count(state: &mut State, owner: &str, name: &str) {
        let _ = state
            .backend
            .host()
            .unknown_operand_call(&member(owner, name));
    }

    /// The effects wait through what uses no game code, and end at the first thing that does.
    #[test]
    fn the_bootstrap_effects_wait_for_the_first_use_of_the_game() {
        let _alone = alone();
        let nothing: fn(&mut State) = |_| {};
        let mut idle = launch(|_| {}, nothing, &[]);
        assert_eq!(idle.backend.hold.not_held, None);
        enter(&mut idle, 2);
        count(&mut idle, "gone/Class", "<load>");
        count(
            &mut idle,
            "org/spongepowered/asm/service/IClassBytecodeProvider",
            "getClassNode",
        );
        count(&mut idle, "java/nio/file/Files", "exists");
        // A store that ran is counted alone. One that did not is noted too, as every such call,
        // and makes the root unknown by itself.
        let mut stored = launch(|_| {}, nothing, &[]);
        count(&mut stored, "java/util/Properties", "store");
        assert_eq!(cause(&mut stored), None);
        stored
            .backend
            .model_context()
            .note_counted_call(&member("java/util/Properties", "store"), OperandTier::Other);
        assert_eq!(cause(&mut stored).as_deref(), Some("java/util/Properties"));
        initialized_by_name("net/fabricmc/loader/api/FabricLoader");
        initialized_by_name("java/lang/String");
        assert_eq!(cause(&mut idle), None);
        idle.backend.release_bootstrap_effects("the end");
        assert_eq!(cause(&mut idle).as_deref(), Some(HANDLER));
        assert_eq!(
            idle.backend.bootstrap_hold_report()["released_by"],
            "the end"
        );

        let uses: [(&str, fn(&mut State)); 8] = [
            ("a game route", |s| enter(s, 0)),
            ("a Fabric API route", |s| enter(s, 1)),
            ("an answer without a route", |s| {
                s.backend
                    .note_hooked_member(&member("net/minecraft/core/Registry", "get"));
            }),
            ("a counted game call", |s| {
                count(s, "net/minecraft/core/Registry", "get");
            }),
            ("a counted callback", |s| {
                count(s, "java/util/concurrent/Executor", "execute");
            }),
            ("a refusal", |s| {
                s.counted_refusal("no".into());
            }),
            ("a lookup by name", |_| {
                initialized_by_name("net/minecraft/world/level/block/Block");
            }),
            ("a look into Knot's loader", |_| {
                real_launch_sign(Sign::Differs as i32, "a look".into());
            }),
        ];
        for (what, used) in uses {
            // While the effects wait.
            let mut state = launch(|_| {}, nothing, &[]);
            assert_eq!(cause(&mut state), None, "{what}");
            used(&mut state);
            assert_eq!(cause(&mut state).as_deref(), Some(HANDLER), "{what}");
            assert!(state.backend.hold.released_by.is_some(), "{what}");
        }
        for (what, used) in &uses[3..] {
            // And already during selection.
            let mut state = launch(|_| {}, *used, &[]);
            assert!(state.backend.hold.not_held.is_some(), "{what}");
            assert_eq!(cause(&mut state).as_deref(), Some(HANDLER), "{what}");
        }
    }

    /// What the pass really did to the files cannot wait.
    #[test]
    fn only_the_mark_of_a_known_pass_waits() {
        let _alone = alone();
        let wrote: fn(&mut StdHost) = |host| {
            host.mark_presented_paths_unknown(["/horizon/game/config/a.toml"]);
        };
        for (also, held) in [((|_| {}) as fn(&mut StdHost), true), (wrote, false)] {
            let mut state = launch(also, |_| {}, &[]);
            assert_eq!(state.backend.hold.not_held.is_none(), held);
            assert_eq!(cause(&mut state).is_none(), held);
        }
    }

    const LOAD: fn(&mut State) = |_| real_launch_sign(Sign::Load as i32, "a load of G".into());

    /// A load runs what mods registered with Mixin, whether that is known or not. It runs nothing
    /// where there is none.
    #[test]
    fn a_game_class_load_is_a_use_when_mods_have_code_that_mixin_runs() {
        let _alone = alone();
        for code in [&[HOOK][..], &["?"], &[HOOK, "?"]] {
            let mut state = launch(|_| {}, |_| {}, code);
            assert_eq!(state.backend.hold.not_held, None);
            assert_eq!(cause(&mut state), None, "{code:?}");
            LOAD(&mut state);
            assert_eq!(cause(&mut state).as_deref(), Some(HANDLER), "{code:?}");
            assert_eq!(
                state.backend.hold.released_by.as_deref(),
                Some("a load of G")
            );
            // And already during selection.
            let mut state = launch(|_| {}, LOAD, code);
            assert_eq!(state.backend.hold.not_held.as_deref(), Some("a load of G"));
            assert!(cause(&mut state).is_some(), "{code:?}");
        }
        let mut state = launch(|_| {}, LOAD, &[]);
        assert_eq!(state.backend.hold.not_held, None);
        LOAD(&mut state);
        assert_eq!(cause(&mut state), None);
    }

    /// A quiet load ends nothing. What only reflection loads is looked for until it is quiet too,
    /// and code that comes late makes the loads before it count.
    #[test]
    fn quiet_loads_end_nothing_and_late_code_makes_earlier_loads_count() {
        let _alone = alone();
        let sign = |kind: Sign, what: &str| real_launch_sign(kind as i32, what.into());
        let watched = |code: bool| signs().used(code).map(Vec::from_iter);
        let mut state = launch(|_| {}, |_| {}, &[HOOK]);
        sign(Sign::Watch, "a/Named");
        sign(Sign::Watch, "a/Other");
        sign(Sign::Quiet, "a/Quiet");
        assert_eq!(cause(&mut state), None);
        assert_eq!(
            watched(true),
            Ok(vec!["a/Named".to_owned(), "a/Other".to_owned()])
        );
        assert_eq!(watched(false), Ok(vec![]));
        sign(Sign::Quiet, "a/Named");
        assert_eq!(watched(true), Ok(vec!["a/Other".to_owned()]));
        assert_eq!(
            state.backend.bootstrap_hold_report()["quiet_loads"],
            json!(["a/Named", "a/Quiet"])
        );
        assert_eq!(
            state.backend.bootstrap_hold_report()["signs"],
            json!({"load": null, "differs": null, "late": null})
        );

        // No mod had code to run, so the load ran none. The class may be linked after there is.
        let mut state = launch(|_| {}, LOAD, &[]);
        sign(Sign::Watch, "a/Named");
        assert_eq!(cause(&mut state), None);
        sign(Sign::Late, "Mixins#registerErrorHandlerClass");
        assert_eq!(watched(false), Err("a load of G".to_owned()));
        assert_eq!(cause(&mut state).as_deref(), Some(HANDLER));
        // Late code alone runs nothing.
        let mut state = launch(|_| {}, |_| {}, &[]);
        sign(Sign::Late, "Mixins#registerErrorHandlerClass");
        assert_eq!(cause(&mut state), None);
        sign(Sign::Watch, "a/Named");
        assert_eq!(watched(false), Ok(vec!["a/Named".to_owned()]));
        // A kind from a newer Java side counts as the strongest.
        real_launch_sign(99, "what".into());
        assert_eq!(watched(false), Err("what".to_owned()));
        assert_eq!(
            state.backend.bootstrap_hold_report()["signs"],
            json!({"load": null, "differs": "what", "late": "Mixins#registerErrorHandlerClass"})
        );
        // The game loads its classes after `preLaunch`, and the report is not about those.
        state.backend.end_bootstrap_hold("the end");
        LOAD(&mut state);
        assert_eq!(
            state.backend.bootstrap_hold_report()["signs"]["load"],
            Value::Null
        );
    }

    /// The hooks are unknown code of their own: a launch whose bootstrap pass left nothing to
    /// wait for loses the root to them, with the hook as the cause.
    #[test]
    fn code_that_mixin_runs_makes_the_root_unknown_by_itself() {
        let _alone = alone();
        let settle = |code: &[&str]| {
            let mut state = State::new(StdHost::new(), Facts::default());
            state.ensure_models_bound().unwrap();
            state.begin_bootstrap_hold();
            let code: Vec<String> = code.iter().map(|row| (*row).to_owned()).collect();
            state.backend.set_application_code(&code);
            let pass = BootstrapPass {
                registrations: 0,
                only_root_mark: true,
            };
            state.backend.settle_bootstrap_effects(pass, true);
            assert_eq!(cause(&mut state), None);
            state
        };
        for (code, owner) in [
            (HOOK, "demo/Plugin"),
            (
                "?",
                "org/spongepowered/asm/mixin/transformer/ext/Extensions",
            ),
        ] {
            let mut state = settle(&[code]);
            LOAD(&mut state);
            assert!(!state.backend.bootstrap_effects_wait());
            assert_eq!(cause(&mut state).as_deref(), Some(owner));
        }
        let mut state = settle(&[]);
        state.backend.release_bootstrap_effects("the end");
        assert_eq!(cause(&mut state), None);
    }
}
