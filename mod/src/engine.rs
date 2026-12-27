//! Which engine runs the pack's Java (docs/hotspot/mod-integration.md, "Engine selection").
//!
//! An [`Engine`] starts the whole pack: it reads every jar, runs every entrypoint and loading
//! stage, and leaves one [`crate::LoadedJar`] or refused [`crate::JarRow`] per jar in the mod's
//! state. Everything after that (content declarations, parts, listeners, the report) is the same
//! code whichever engine started the pack, because both engines leave the same `StdHost` type
//! behind (`crate::runtime`).
//!
//! The choice is **per pack** and is made before any Java runs: engines are tried in
//! [`preference`] order, and one that cannot take the pack *declines* it and hands the jar files
//! back untouched, so the next engine starts from nothing. An engine that has begun running Java
//! never declines: a replay on another engine would run the mods' side effects twice, and objects
//! shared between mods (libraries, statics, events) would split between two heaps.
//!
//! This module and the engines know nothing of Sunrise's API; the hooks in `lib.rs` and
//! `content.rs` call [`State::ensure_loaded`](crate::State) as before.

use crate::State;

/// One jar of the pack: its file name in `config/horizon_java/java-mods/` and its bytes.
pub(crate) type JarFile = (String, Vec<u8>);

/// An engine's refusal to start the pack, before it ran any Java.
pub(crate) struct Declined {
    /// The pack, untouched, for the next engine.
    pub(crate) files: Vec<JarFile>,
    /// Why, for the log line.
    pub(crate) reason: String,
}

/// Something that can start a pack of Java mods.
pub(crate) trait Engine {
    /// The engine's name in log lines and the report.
    fn name(&self) -> &'static str;

    /// Start every jar in `files` (sorted by file name) and record each one in `state`, or decline
    /// the pack without running any of it. `owned` and `game_version` are what the content phase
    /// knows: the namespaces this mod may declare, and the running game's version.
    fn start_pack(
        &mut self,
        state: &mut State,
        files: Vec<JarFile>,
        owned: &[String],
        game_version: Option<&str>,
    ) -> Result<(), Declined>;
}

/// Decaf's bytecode interpreter: the default, and the engine every pack falls back to. It never
/// declines.
pub(crate) struct Interpreter;

impl Engine for Interpreter {
    fn name(&self) -> &'static str {
        "interpreter"
    }

    fn start_pack(
        &mut self,
        state: &mut State,
        files: Vec<JarFile>,
        owned: &[String],
        game_version: Option<&str>,
    ) -> Result<(), Declined> {
        state.start_pack_interpreted(files, owned, game_version);
        Ok(())
    }
}

/// The engines to try, best first. Without `--cfg decaf_hotspot` this is the interpreter alone, so
/// the default build behaves exactly as it did before engines existed; asked for HotSpot there
/// (`DECAF_ENGINE=hotspot`), it says it has none rather than ignore the request quietly.
pub(crate) fn preference() -> Vec<Box<dyn Engine>> {
    #[cfg(not(decaf_hotspot))]
    if std::env::var_os("DECAF_ENGINE").is_some_and(|value| value.to_str() == Some("hotspot")) {
        log::warn!(
            "{}: DECAF_ENGINE=hotspot, but this build has no HotSpot engine (it is compiled \
             with --cfg decaf_hotspot); the interpreter runs the pack",
            crate::LOG
        );
    }
    vec![
        #[cfg(decaf_hotspot)]
        Box::new(crate::engine_hotspot::HotSpot),
        Box::new(Interpreter),
    ]
}

/// Whether the client pass (`client::State::ensure_loaded_with_version`) may run the jar in
/// `file` on the interpreter, claiming it there: false for a jar the HotSpot engine holds, which
/// the client pass refuses without running any of its Java. One pack never runs on two engines
/// in one process (H10 in-game review M1). Always true in the default build.
pub(crate) fn client_may_interpret(file: &str) -> bool {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::client_claim(file)
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = file;
        true
    }
}

/// Whether the jar in `file` may run Java on the interpreter after its start: a jar the HotSpot
/// engine started keeps its objects in the JVM, so content code skips it where it would bind the
/// jar's Java (parts, component codecs, attachment types). Always true in the default build.
pub(crate) fn runs_on_interpreter(file: &str) -> bool {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::runs_on_interpreter(file)
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = file;
        true
    }
}

/// Run `slots` (indices into `loaded.listeners`, in the loaders' order) of a jar
/// [`runs_on_interpreter`] refuses, on the engine that started it, and answer each one's outcome
/// in `slots`' order (`engine_hotspot::run_listeners`). Never called in the default build, where
/// every jar runs on the interpreter.
pub(crate) fn run_listeners(
    loaded: &mut crate::LoadedJar,
    slots: &[usize],
    firing: &mut crate::runtime::events::EventFiring,
) -> Vec<Result<crate::runtime::events::ListenerRun, String>> {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::run_listeners(loaded, slots, firing)
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = (loaded, firing);
        slots
            .iter()
            .map(|_| Err("this build has no engine but the interpreter".to_owned()))
            .collect()
    }
}

/// The usages of the commands a jar [`runs_on_interpreter`] refuses registered on its engine,
/// and how many usages were left out (`engine_hotspot::commands`), once its registration
/// listeners ran. `facade` is that registration's. Nothing in the default build.
pub(crate) fn commands(
    loaded: &mut crate::LoadedJar,
    facade: &std::sync::Arc<crate::runtime::events::EventFacade>,
) -> (Vec<crate::Command>, usize) {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::commands(loaded, facade)
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = (loaded, facade);
        (Vec::new(), 0)
    }
}

/// One of those usages ran: what its engine answers (`engine_hotspot::run_command`). Never
/// called in the default build, which registers none.
pub(crate) fn run_command(
    loaded: &mut crate::LoadedJar,
    usage: &str,
    facade: std::sync::Arc<crate::runtime::events::EventFacade>,
    host: &mut dyn crate::ServerHost,
    source: &crate::CommandSource,
    invocation: &crate::CommandInvocation,
) -> Result<i32, Box<mod_api::Text>> {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::run_command(loaded, usage, facade, host, source, invocation)
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = (loaded, facade, host, source, invocation);
        Err(crate::refuse(
            usage,
            "this build has no engine but the interpreter".to_owned(),
        ))
    }
}

/// Whether a jar of `jars` runs on another engine than the interpreter (the HotSpot engine).
pub(crate) fn any_elsewhere(jars: &[crate::LoadedJar]) -> bool {
    #[cfg(decaf_hotspot)]
    {
        jars.iter().any(|jar| !runs_on_interpreter(&jar.row.file))
    }
    #[cfg(not(decaf_hotspot))]
    {
        let _ = jars;
        false
    }
}

/// A server tick ended: each jar another engine started finishes the tick there
/// (`engine_hotspot::tick_ended`: the model session's collection point, and the count of level
/// tick listeners Sunrise gave no hook for). `levels` is the server's levels when vanilla ran
/// the tick's body, `None` when it didn't. `facade` is the tick's façade (the server's kind
/// with it), which a window the engine runs alone at the tick's end carries (H10 in-game r4
/// review B2). `lib.rs` calls it only when [`any_elsewhere`].
pub(crate) fn tick_ended(
    jars: &mut [crate::LoadedJar],
    levels: Option<&[String]>,
    facade: &std::sync::Arc<crate::runtime::events::EventFacade>,
) {
    #[cfg(decaf_hotspot)]
    for jar in jars
        .iter_mut()
        .filter(|jar| !runs_on_interpreter(&jar.row.file))
    {
        crate::engine_hotspot::tick_ended(jar, levels, facade);
    }
    #[cfg(not(decaf_hotspot))]
    let _ = (jars, levels, facade);
}

/// Whether a jar another engine started left tasks for the first client tick. One atomic read:
/// `lib.rs` asks on every client tick.
pub(crate) fn client_tasks_waiting() -> bool {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::client_tasks_waiting()
    }
    #[cfg(not(decaf_hotspot))]
    {
        false
    }
}

/// The first client tick after the start: each jar another engine started runs its tasks there
/// (`engine_hotspot::client_tick`).
pub(crate) fn client_tick(jars: &mut [crate::LoadedJar]) {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::client_tick_begins();
        for jar in jars
            .iter_mut()
            .filter(|jar| !runs_on_interpreter(&jar.row.file))
        {
            crate::engine_hotspot::client_tick(jar);
        }
    }
    #[cfg(not(decaf_hotspot))]
    let _ = jars;
}

/// A server stopped (`SERVER_STOPPED`, after its listeners ran): each jar another engine started
/// lets that server go there when another may follow in this process
/// (`engine_hotspot::server_stopped`: a client's next single player world is a new server
/// object, H10 in-game r4 M2). `dedicated`: the stopped server was a dedicated server.
pub(crate) fn server_stopped(jars: &mut [crate::LoadedJar], dedicated: bool) {
    if dedicated {
        return;
    }
    for jar in jars {
        if runs_on_interpreter(&jar.row.file) {
            jar.host.end_server();
        } else {
            #[cfg(decaf_hotspot)]
            crate::engine_hotspot::server_stopped(jar, dedicated);
        }
    }
}

/// What another engine's listener dispatch did this process, as one log line, if it did
/// anything (`engine_hotspot::dispatch_summary`).
pub(crate) fn dispatch_summary() -> Option<String> {
    #[cfg(decaf_hotspot)]
    {
        crate::engine_hotspot::dispatch_summary()
    }
    #[cfg(not(decaf_hotspot))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(decaf_hotspot))]
    #[test]
    fn the_default_build_has_the_interpreter_alone() {
        let names: Vec<_> = super::preference().iter().map(|e| e.name()).collect();
        assert_eq!(names, ["interpreter"]);
        assert!(super::runs_on_interpreter("any.jar"));
    }
}
