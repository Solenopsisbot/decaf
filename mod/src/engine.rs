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
/// the default build behaves exactly as it did before engines existed.
pub(crate) fn preference() -> Vec<Box<dyn Engine>> {
    vec![
        #[cfg(decaf_hotspot)]
        Box::new(crate::engine_hotspot::HotSpot),
        Box::new(Interpreter),
    ]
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
