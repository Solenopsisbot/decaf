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
//! - no class that Decaf answers from a shim was asked for ([`Sign::Load`]). Every load of a game
//!   class by a mod's class goes through the mod loader: its supertypes, what its verification
//!   compares, what its code names, and lookups by name. A game class can only load another once it
//!   is loaded itself. Mixin applies nothing to a class loaded while it selects, but that class may
//!   be linked later, and its verification can load more. So a load during selection counts too.
//!
//! Every file decision asks again before it answers, through
//! [`Backend::settle_registration_effects`]. The first use applies all that waits, the pass's
//! effects first, in the order and with the causes they always had. So does an entrypoint that
//! fails, and the end of `preLaunch`.
//!
//! Not proven here: that the root stays unknown once application code may run. It is marked once,
//! at the first load, and a file a mod writes later is known again. Code that an entrypoint
//! registers with Mixin itself is asked for at every load, but not when a class loaded before that
//! is linked after it.

use super::{Backend, SessionLedger, State};
use horizon_native_java::cow_io::FilesChange;
use horizon_native_java::{MethodRef, OperandTier, StdHost};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

/// What Java saw that only the real launch does. Set where the bridge state may be borrowed and
/// loader monitors are held, so it takes this lock alone.
static SIGNS: Mutex<[Option<String>; 6]> = Mutex::new([None, None, None, None, None, None]);

/// The first game class a mod had initialized by name, as [`SIGNS`] keeps the first sign of all.
static BY_NAME: Mutex<Option<String>> = Mutex::new(None);

/// The kinds of [`SIGNS`]. `RealLoads.java` has the same numbers.
#[derive(Clone, Copy)]
enum Sign {
    /// Real Fabric loads a class through Mixin that Decaf has a shim for.
    Load = 0,
    /// Other code runs in the real launch: a use of the game for all this can tell.
    Differs = 1,
    /// A selected Mixin targets a parent library class, which Decaf cannot weave.
    Library = 2,
    /// Real Fabric loads a shim after mods registered late application code with Mixin.
    LateLoad = 3,
    /// A mod called `Mixins.addConfiguration`/`addConfigurations` after selection (B2).
    LateConfig = 4,
    /// A mod accessed a non-inert parent class or overrode `Object.finalize()` (ends `exact_returns`
    /// without altering the separate pre-launch file-hold semantics).
    ExactOutside = 5,
}

fn signs() -> std::sync::MutexGuard<'static, [Option<String>; 6]> {
    SIGNS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `RealLoads.sign`: the first of each kind is kept.
pub(crate) fn real_launch_sign(kind: i32, what: String) {
    let kind = match kind {
        0 => Sign::Load,
        2 => Sign::Library,
        3 => Sign::LateLoad,
        4 => Sign::LateConfig,
        5 => Sign::ExactOutside,
        _ => Sign::Differs,
    };
    signs()[kind as usize].get_or_insert(what);
}

// ---- Declared 26.3 server classpath index (B5) ----

const SERVER_26_3_CLASSPATH: &str = include_str!("../../data/server-26.3-classpath.txt");

struct DeclaredJar {
    #[cfg_attr(not(test), expect(dead_code))]
    name: &'static str,
    sha256: &'static str,
    server_entries: bool,
    exact_dirs: Vec<&'static str>,
    prefixes: Vec<&'static str>,
}

fn parse_declared_server_classpath() -> Vec<DeclaredJar> {
    let mut jars = Vec::new();
    let mut current: Option<DeclaredJar> = None;
    for raw in SERVER_26_3_CLASSPATH.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = raw.strip_prefix("jar ") {
            if let Some(jar) = current.take() {
                jars.push(jar);
            }
            let (name, sha_part) = rest
                .split_once(" sha256:")
                .expect("valid jar line in server-26.3-classpath.txt");
            current = Some(DeclaredJar {
                name,
                sha256: sha_part,
                server_entries: false,
                exact_dirs: Vec::new(),
                prefixes: Vec::new(),
            });
        } else if let Some(jar) = current.as_mut() {
            if trimmed == "@server-26.3-entries.txt" {
                jar.server_entries = true;
            } else if let Some(prefix) = trimmed.strip_prefix("prefix ") {
                jar.prefixes.push(prefix);
            } else {
                jar.exact_dirs.push(trimmed);
            }
        }
    }
    if let Some(jar) = current {
        jars.push(jar);
    }
    jars
}

static DECLARED_SERVER_JARS: LazyLock<Vec<DeclaredJar>> =
    LazyLock::new(parse_declared_server_classpath);

struct ServerPackageIndex {
    check_server_entries: bool,
    exact_dirs: HashSet<&'static str>,
    prefixes: Vec<&'static str>,
}

impl ServerPackageIndex {
    fn from_missing_shas(present_shas: &HashSet<String>) -> Self {
        let mut check_server_entries = false;
        let mut exact_dirs = HashSet::new();
        let mut prefixes = Vec::new();
        for jar in DECLARED_SERVER_JARS.iter() {
            if present_shas.contains(jar.sha256) {
                continue;
            }
            if jar.server_entries {
                check_server_entries = true;
            }
            for &dir in &jar.exact_dirs {
                exact_dirs.insert(dir);
            }
            for &prefix in &jar.prefixes {
                prefixes.push(prefix);
            }
        }
        Self {
            check_server_entries,
            exact_dirs,
            prefixes,
        }
    }

    fn matches(&self, internal: &str) -> bool {
        if self.check_server_entries && crate::loader::builtin_roots::server_class(internal) {
            return true;
        }
        if let Some(slash) = internal.rfind('/') {
            let dir = &internal[..=slash];
            if self.exact_dirs.contains(dir) {
                return true;
            }
        }
        self.prefixes
            .iter()
            .any(|prefix| internal.starts_with(prefix))
    }
}

static ALL_DECLARED_SERVER_INDEX: LazyLock<ServerPackageIndex> =
    LazyLock::new(|| ServerPackageIndex::from_missing_shas(&HashSet::new()));

static MISSING_SERVER_INDEX: Mutex<Option<ServerPackageIndex>> = Mutex::new(None);

/// Record the SHA-256 digests of every jar on this launch's `--cp`, so B5's absent-class check
/// knows exactly which declared 26.3 server classpath jars are missing from Decaf's launch.
pub(crate) fn configure_launch_classpath(cp: &str) {
    let mut present = HashSet::new();
    for path in std::env::split_paths(cp) {
        if !path.is_file() {
            continue;
        }
        if let Ok(mut file) = std::fs::File::open(&path) {
            let mut hasher = Sha256::new();
            if std::io::copy(&mut file, &mut hasher).is_ok() {
                present.insert(format!("{:x}", hasher.finalize()));
            }
        }
    }
    let index = ServerPackageIndex::from_missing_shas(&present);
    *MISSING_SERVER_INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(index);
}

/// Whether `internal` (slash form) is provided by a jar in the real 26.3 server's declared
/// classpath that is absent from this launch's `--cp` (B5).
pub(crate) fn is_missing_server_classpath_class(internal: &str) -> bool {
    let guard = MISSING_SERVER_INDEX
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match guard.as_ref() {
        Some(index) => index.matches(internal),
        None => ALL_DECLARED_SERVER_INDEX.matches(internal),
    }
}

/// Whether `internal` (slash form) is provided by ANY jar in the real 26.3 server's declared
/// classpath (used for `Weaving.ABSENT` Mixin target detection).
pub(crate) fn is_declared_server_classpath_class(internal: &str) -> bool {
    ALL_DECLARED_SERVER_INDEX.matches(internal)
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
    /// First routed game or Fabric API call seen, even after the file hold has ended.
    game_called: Option<String>,
}

impl Hold {
    /// What the mods' code inside the game's bootstrap is counted under (`bootstrap_window.rs`). It
    /// did not run, so its count is no use of the game.
    pub(super) fn counted_unrun(&mut self, key: String) {
        *self.before.entry(key).or_default() += 1;
        self.looked_at += 1;
    }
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
/// Inverted: any class not proven to be JDK or Fabric Loader records `BY_NAME`.
pub(crate) fn initialized_by_name(internal: &str) {
    initialized_by_name_loader(internal, game_owner(internal));
}

/// Like [`initialized_by_name`], but decides JDK vs non-JDK by the defining `ClassLoader`
/// (`non_platform == true` when the class was NOT defined by bootstrap or `PlatformClassLoader`),
/// so `--cp` classes named `jdk/*`, `javax/*`, or `sun/*` cannot bypass `BY_NAME` by name (B2).
pub(crate) fn initialized_by_name_loader(internal: &str, non_platform: bool) {
    if !non_platform {
        return;
    }
    let facts = super::active_facts();
    if !crate::game_init_trace::is_proven_inert(internal, facts.as_deref()) {
        let what = format!("a lookup of {internal} by name");
        let mut first = BY_NAME.lock().unwrap_or_else(|e| e.into_inner());
        first.get_or_insert_with(|| what.clone());
        drop(first);
        real_launch_sign(Sign::Differs as i32, what);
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

/// Whether the counted member `key` only lists members of a class. That initializes none (JVMS 5.5)
/// and runs no code of a mod. It can still show that the loader is not Knot's, so the files do not
/// wait for it ([`uses_no_game_code`]).
fn reads_members(key: &str) -> bool {
    let name = key
        .strip_prefix("java/lang/Class#get")
        .and_then(|rest| rest.split('(').next());
    name.is_some_and(|name| {
        let name = name.strip_prefix("Declared").unwrap_or(name);
        matches!(
            name.strip_suffix('s').unwrap_or(name),
            "Field" | "Method" | "Constructor"
        )
    })
}

impl State {
    /// Before the loader opens: what is counted from here on may stand for a use of the game.
    pub(crate) fn begin_bootstrap_hold(&mut self) {
        *signs() = [None, None, None, None, None, None];
        *BY_NAME.lock().unwrap_or_else(|e| e.into_inner()) = None;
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

    /// Whether mods have code that runs while Mixins are applied, or whether that is not known.
    fn has_application_code(&self) -> bool {
        !matches!(&self.hold.application, Some(code) if code.is_empty())
    }

    /// The first sign that game code may have run, if any (module docs).
    pub(super) fn game_use(&mut self) -> Option<String> {
        let [
            load,
            differs,
            library,
            late_load,
            late_config,
            _exact_outside,
        ] = &*signs();
        // Without such code a load runs nothing.
        let load = load.as_ref().filter(|_| self.hold.application_waits);
        if let Some(sign) = differs
            .as_ref()
            .or(library.as_ref())
            .or(late_config.as_ref())
            .or(late_load.as_ref())
            .or(load)
        {
            return Some(sign.clone());
        }
        self.initialized(uses_no_game_code, false)
    }

    /// Fail-closed check for `exact_returns`: any sign (absent real server class / loader shape
    /// `Sign::Differs`, library Mixin, late config, late load, shim load with application code,
    /// mod access to non-inert parent class / finalizer `Sign::ExactOutside`), lookup by name,
    /// routed game call, refusal, counted call, or ANY class outside `{JDK, mod's own class,
    /// verified proven-inert}` loaded/initialized via JVMTI.
    pub(super) fn game_ran(&mut self) -> Option<String> {
        let [
            load,
            differs,
            library,
            late_load,
            late_config,
            exact_outside,
        ] = &*signs();
        let load = load.as_ref().filter(|_| self.has_application_code());
        if let Some(sign) = differs
            .as_ref()
            .or(library.as_ref())
            .or(late_config.as_ref())
            .or(late_load.as_ref())
            .or(load)
            .or(exact_outside.as_ref())
        {
            return Some(sign.clone());
        }
        self.initialized(|key| uses_no_game_code(key) || reads_members(key), true)
    }

    /// `harmless` says which counted calls surely initialized no game class.
    /// `fail_closed_classes`: when true (`game_ran`), uses the inverted JVMTI classifier
    /// (`game_init_trace::exact_class_outside`).
    fn initialized(
        &mut self,
        harmless: fn(&str) -> bool,
        fail_closed_classes: bool,
    ) -> Option<String> {
        let by_name = BY_NAME.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if by_name.is_some() {
            return by_name;
        }
        if let Some(called) = &self.hold.game_called {
            return Some(called.clone());
        }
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
        if let Some(key) = self.hold.counted.keys().find(|key| !harmless(key)) {
            return Some(format!("a counted call of {key}"));
        }
        let vm = super::BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
        // Without a JVM no Java runs.
        let vm = vm.as_ref()?;
        match vm.get_env() {
            Ok(mut env) => {
                if fail_closed_classes {
                    crate::game_init_trace::exact_class_outside(&mut env, &self.facts)
                } else {
                    crate::game_init_trace::game_use(&mut env, &self.facts)
                }
            }
            Err(why) => Some(format!("initialized classes unread: {why}")),
        }
    }

    /// Before a routed member runs or is answered.
    pub(super) fn use_game(&mut self, owner: &str, name: &str) {
        if game_owner(owner) {
            let why = format!("a call of {owner}#{name}");
            self.hold.game_called.get_or_insert_with(|| why.clone());
            if self.waits() {
                self.release_bootstrap_effects(&why);
            }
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
        json!({
            "held": hold.not_held.is_none(),
            "not_held": hold.not_held,
            "released_by": hold.released_by,
            "counted_before_release": hold.counted,
            "application_code": hold.application.as_ref().map(|code| {
                code.iter()
                    .map(|m| format!("{}#{}{}", m.owner, m.name, m.descriptor))
                    .collect::<Vec<_>>()
            }),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    //! No JVM: what JVMTI says of a class is `game_init_trace.rs`'s own test.
    use super::*;
    use crate::bridge::{RouteKind, RouteSpec};
    use crate::facts::Facts;
    use horizon_native_java::{GameMixins, Host, MethodRef, OperandTier, Selection};

    const HANDLER: &str = "demo/mixin/BlockMixin";
    const HOOK: &str = "demo/Plugin#postApply(Ljava/lang/String;)V";

    /// The signs are one set for the process.
    static ALONE: Mutex<()> = Mutex::new(());

    pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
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

        type Use = (&'static str, fn(&mut State));
        let uses: [Use; 8] = [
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

    /// B5: `server-26.3-classpath.txt` must record the exact same 48 jar names and SHA-256 digests
    /// as `fabric-api-preinit-26.3.txt`, and missing-jar matching must cover real server classes
    /// while leaving absent non-server names quiet.
    #[test]
    fn declared_server_classpath_matches_preinit_digests_and_filters_by_cp() {
        let preinit = include_str!("../../data/fabric-api-preinit-26.3.txt");
        let expected: Vec<(&str, &str)> = preinit
            .lines()
            .filter_map(|line| {
                let rest = line
                    .strip_prefix("# input server ")
                    .or_else(|| line.strip_prefix("# input library "))?;
                rest.split_once(" sha256:")
            })
            .collect();
        let actual: Vec<(&str, &str)> = DECLARED_SERVER_JARS
            .iter()
            .map(|j| (j.name, j.sha256))
            .collect();
        assert_eq!(actual, expected, "classpath index must match declared jars");
        assert_eq!(actual.len(), 48);

        let all = ServerPackageIndex::from_missing_shas(&HashSet::new());
        for present in [
            "joptsimple/OptionParser",
            "oshi/SystemInfo",
            "io/netty/handler/ssl/SslContext",
            "com/mojang/authlib/GameProfile",
            "com/mojang/jtracy/TracyClient",
            "net/minecraft/server/MinecraftServer",
            "com/google/gson/JsonParser",
            "org/apache/commons/io/FileUtils",
            "net/fabricmc/loader/impl/FabricLoaderImpl",
        ] {
            assert!(all.matches(present), "expected match for {present}");
        }
        for absent in [
            "net/minecraft/world/Absent",
            "some/other/Library",
            "com/example/NotOnServer",
        ] {
            assert!(!all.matches(absent), "unexpected match for {absent}");
        }

        // When gson-2.14.0.jar's SHA-256 is present on --cp, com/google/gson/* is satisfied.
        let gson_present = HashSet::from([
            "2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f".to_owned(),
        ]);
        let with_gson = ServerPackageIndex::from_missing_shas(&gson_present);
        assert!(!with_gson.matches("com/google/gson/DoesNotExist"));
        assert!(with_gson.matches("joptsimple/OptionParser"));
    }
}
