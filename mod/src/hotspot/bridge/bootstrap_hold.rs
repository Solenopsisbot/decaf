//! What the interpreter's bootstrap pass did to the files waits until the game may have been used.
//!
//! Decaf runs the Mixin handlers of the game's bootstrap and class initializers before Mixin's
//! selection. Those it counts leave the state of the whole game folder unknown, and so may the
//! listeners of what the pass registered. Real Fabric runs that code when the game class it is in is
//! initialized. The launch class's `main` starts that after `preLaunch`, unless a mod uses the game
//! earlier. Until then nothing of it has touched a file, so a file answer that ignores it is exact.
//!
//! # The proof
//!
//! The two effects wait ([`Backend::settle_bootstrap_effects`]) only when all of this holds:
//!
//! - the pass changed no file and nothing registered since ([`BootstrapPass`]). What a handler
//!   really wrote is in the model already and cannot wait;
//! - the root is known, and the selection succeeded;
//! - code of the mods' that runs while Mixins are applied can neither run game code nor change a
//!   file outside folders it names (horizon-native-java `apply_code.rs`). Real Fabric runs it
//!   for every class it loads, Decaf does not for a game class. Those folders become unknown, and
//!   so do the files a mod has open for writing. Code there that calls by reflection, or a callable
//!   other code may have made, can do anything, so with it nothing waits ([`application_unproven`]);
//! - the game was not used yet.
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
//!   ([`uses_no_game_code`]).
//!
//! Every file decision asks again before it answers, through
//! [`Backend::settle_registration_effects`]. The first use applies both effects, in the order and
//! with the causes they always had. So does an entrypoint that fails, and the end of `preLaunch`.
//!
//! Not proven here: what mod code run at Mixin application writes to a stream that an entrypoint
//! opened and left open, and what an object of a mod's class does that this code knows only as a
//! JDK type such as `List`.

use super::{Backend, SessionLedger, State};
use crate::runtime::cow_io::FilesChange;
use crate::runtime::{ApplyCode, GameMixins, StdHost};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The first lookup by name that initializes a game class in the real game. Set from Java, where
/// the bridge state may be borrowed.
static BY_NAME: Mutex<Option<String>> = Mutex::new(None);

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
    apply_folders: Vec<String>,
    open_files: Vec<String>,
    apply_reflective: Vec<String>,
    apply_callbacks: Vec<String>,
}

/// Why the mods' code that runs while Mixins are applied may change a file or use the game, if it
/// may. A folder it names is no reason: that folder alone becomes unknown.
fn application_unproven(apply: &ApplyCode) -> Option<String> {
    let why: Vec<String> = [
        ("", &apply.unproven),
        ("calls by reflection in ", &apply.reflective),
        ("a callable made elsewhere in ", &apply.callbacks),
    ]
    .into_iter()
    .filter(|(_, methods)| !methods.is_empty())
    .map(|(what, methods)| {
        let methods: Vec<&str> = methods.iter().map(String::as_str).collect();
        format!("{what}{}", methods.join(", "))
    })
    .collect();
    (!why.is_empty()).then(|| format!("applying Mixins: {}", why.join("; ")))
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
        BY_NAME
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(|| internal.to_owned());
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
    ) || crate::runtime::counted_without_caller_code(key)
}

impl Hold {
    /// A callback counted under `key` before anything ran it, which uses nothing.
    pub(super) fn counted_by_pass(&mut self, key: String) {
        *self.before.entry(key).or_default() += 1;
        self.looked_at += 1;
    }
}

impl State {
    /// Before the loader opens: what is counted from here on may stand for a use of the game.
    pub(crate) fn begin_bootstrap_hold(&mut self) {
        BY_NAME.lock().unwrap_or_else(|e| e.into_inner()).take();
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
    /// Mixin's selection is over (`selected`: without an error). Apply the pass's two file
    /// effects, or let them wait (module docs).
    pub(crate) fn settle_bootstrap_effects(&mut self, pass: BootstrapPass, selected: bool) {
        let why = self.not_held(pass, selected);
        if why.is_some() {
            self.hold.not_held = why;
            self.apply_bootstrap_effects();
            return;
        }
        self.mark_apply_folders();
        self.hold.active = true;
    }

    /// What applying Mixins may change is unknown from now on: the folders its code names, and
    /// the files the mods hold open.
    fn mark_apply_folders(&mut self) {
        let folders = self.hold.apply_folders.clone();
        let mut context = self.session().enter();
        for folder in folders {
            context.mark_path_unknown(&format!("/horizon/game/{folder}"));
        }
        let open = context.files_open_for_writing();
        for path in &open {
            context.mark_path_unknown(path);
        }
        self.hold.open_files = open;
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
        let apply = match self.host().game_mixins() {
            GameMixins::Selected(selection) => selection.apply_code().clone(),
            _ => return Some("the selected Mixins are not known".into()),
        };
        let unproven = application_unproven(&apply);
        self.hold.apply_folders = apply.folders.into_iter().collect();
        self.hold.apply_reflective = apply.reflective.into_iter().collect();
        self.hold.apply_callbacks = apply.callbacks.into_iter().collect();
        unproven.or_else(|| self.game_use())
    }

    /// The first sign that game code may have run, if any (module docs).
    pub(super) fn game_use(&mut self) -> Option<String> {
        if let Some(name) = &*BY_NAME.lock().unwrap_or_else(|e| e.into_inner()) {
            return Some(format!("a lookup of {name} by name"));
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
        if let Some(key) = self.hold.counted.keys().find(|key| !uses_no_game_code(key)) {
            return Some(format!("a counted call of {key}"));
        }
        let vm = super::BRIDGE_VM.lock().unwrap_or_else(|e| e.into_inner());
        // Without a JVM no Java runs.
        let vm = vm.as_ref()?;
        match vm.get_env() {
            Ok(mut env) => crate::hotspot::game_init_trace::game_use(&mut env, &self.facts),
            Err(why) => Some(format!("initialized classes unread: {why}")),
        }
    }

    /// Before a routed member runs or is answered.
    pub(super) fn use_game(&mut self, owner: &str, name: &str) {
        self.use_in_window(owner, name);
        if self.hold.active && game_owner(owner) {
            self.release_bootstrap_effects(&format!("a call of {owner}#{name}"));
        }
    }

    /// Whether dispatching a member of `owner` can observe no file and use no game class, so that
    /// nothing need be asked. Only the Loader's members and its collections get this far.
    pub(super) fn bootstrap_effects_wait_for(&self, owner: &str) -> bool {
        self.hold.active
            && ["net/fabricmc/loader/", "net/fabricmc/api/", "java/util/"]
                .iter()
                .any(|own| owner.starts_with(own))
    }

    /// Before a file decision: whether the effects still wait.
    pub(super) fn bootstrap_effects_wait(&mut self) -> bool {
        if self.hold.active
            && let Some(why) = self.game_use()
        {
            self.release_bootstrap_effects(&why);
        }
        self.hold.active
    }

    /// Apply what waits, if anything does.
    pub(crate) fn release_bootstrap_effects(&mut self, why: &str) {
        if std::mem::take(&mut self.hold.active) {
            self.hold.released_by = Some(why.to_owned());
            self.apply_bootstrap_effects();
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
            "mixin_application": {
                "folders_unknown": hold.apply_folders,
                "open_files_unknown": hold.open_files,
                "reflection_not_followed": hold.apply_reflective,
                "callables_not_followed": hold.apply_callbacks,
            },
        })
    }
}
