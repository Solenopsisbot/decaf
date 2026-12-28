//! What an embedder knows about the code a launch did not run (docs/hotspot/sandbox.md, "Paths
//! the root mark spares").
use crate::runtime::{Host, Runtime, StdHost};
use std::sync::Arc;

/// The file epoch, the mark at `/`, says some skipped code may have changed any file. An embedder
/// that can show which files that code cannot reach answers here, and is told of every further
/// piece of skipped code. Local marks on a path always win over its answer.
pub trait SkippedCode: std::fmt::Debug + Send + Sync {
    /// Whether no code skipped so far can have touched canonical `path`.
    fn spares(&self, path: &str) -> bool;
    /// Code was skipped: a counted call that is not file-inert, a Mixin handler of a member the
    /// host answered, a listener nobody proved inert.
    fn note_skipped(&self);
    /// A call was refused, and the code that made it did not go on as it would have.
    fn note_refused(&self);
    /// A counted call may have changed what is at, above or below these canonical paths. None
    /// means the change cannot be confined.
    fn note_changed(&self, paths: &[String]);
    /// A counted call may have made these directories and the missing ones above them.
    fn note_made(&self, paths: &[String]);
}

impl StdHost {
    /// Attach what the embedder knows about skipped code. Without it the root mark covers every
    /// path a launch did not declare its own.
    pub fn with_skipped_code(mut self, skipped: Arc<dyn SkippedCode>) -> Self {
        self.skipped_code = Some(skipped);
        self
    }

    /// The embedder refused a call ([`SkippedCode::note_refused`]). It sets no mark.
    pub fn note_code_refused(&self) {
        if let Some(skipped) = &self.skipped_code {
            skipped.note_refused();
        }
    }

    /// An answer relied on [`SkippedCode::spares`], whose proof leaves names made from data out.
    pub fn count_spared_paths(&mut self) {
        self.unknown_host_calls.count(
            "hotspot#config paths no skipped code names (a name made from data is not seen)()V",
        );
    }

    /// [`SkippedCode::spares`] for this host, asked only while the root mark is set.
    pub(crate) fn epoch_spares(&self, path: &str) -> bool {
        self.skipped_code
            .as_ref()
            .is_some_and(|skipped| skipped.spares(path))
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Whether a later answer needs no file note: the root is unknown, nothing lists the causes,
    /// and nobody follows skipped code past the first mark.
    pub(crate) fn file_notes_done(&self) -> bool {
        self.host.skipped_code().is_none()
            && self.io_file_unknown("/")
            && !crate::runtime::io_epoch::ladder::causes_on()
    }

    pub(crate) fn note_paths_changed(&self, paths: &[String]) {
        if let Some(skipped) = self.host.skipped_code() {
            skipped.note_changed(paths);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::hotspot_api::HostSession;
    use crate::runtime::{MethodRef, NativeJar, OperandTier};
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct Told(Mutex<Vec<String>>);

    impl Told {
        fn add(&self, text: String) {
            self.0.lock().unwrap().push(text);
        }
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    impl SkippedCode for Told {
        fn spares(&self, path: &str) -> bool {
            path == SPARED
        }
        fn note_skipped(&self) {
            self.add("skipped".into());
        }
        fn note_refused(&self) {
            self.add("refused".into());
        }
        fn note_changed(&self, paths: &[String]) {
            self.add(format!("changed {paths:?}"));
        }
        fn note_made(&self, paths: &[String]) {
            self.add(format!("made {paths:?}"));
        }
    }

    const SPARED: &str = "/horizon/game/config/a.json";
    const OTHER: &str = "/horizon/game/config/b.json";

    fn call(owner: &str, name: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "()V".into(),
        }
    }

    #[test]
    fn a_spared_path_survives_the_root_mark_and_no_other_mark() {
        let told = Arc::new(Told::default());
        let mut host = StdHost::new().with_skipped_code(Arc::clone(&told) as _);
        host.set_file_epoch(&call("demo/Game", "run"), OperandTier::Other);
        assert_eq!(told.take(), ["skipped"]);
        assert!(!host.io_file_unknown(SPARED));
        assert!(!host.io_file_unknown("config/a.json"));
        assert!(host.io_file_unknown(OTHER));
        assert!(host.io_file_unknown("/"));
        let mut session = HostSession::new(NativeJar::default(), host, Default::default());
        let mut context = session.enter();
        assert!(!context.file_unknown(SPARED));
        assert!(context.file_unknown(OTHER));
        assert!(context.file_notes_due(), "later notes still count");
        context.mark_file_unknown(SPARED);
        assert!(context.file_unknown(SPARED), "a local mark wins");
    }

    #[test]
    fn everything_skipped_after_the_root_mark_is_still_told() {
        let told = Arc::new(Told::default());
        let mut host = StdHost::new().with_skipped_code(Arc::clone(&told) as _);
        host.enforce_game_mixin_hooks();
        host.note_code_refused();
        let mut session = HostSession::new(NativeJar::default(), host, Default::default());
        let mut context = session.enter();
        assert_eq!(told.take(), ["refused"]);
        for _ in 0..2 {
            context.note_counted_call(&call("demo/Game", "run"), OperandTier::Other);
            assert_eq!(told.take(), ["skipped"], "a counted call");
        }
        // The hooks are not settled, so any game member may be hooked.
        context.note_game_mixin_hooked_answer(&call("net/minecraft/Game", "run"));
        assert_eq!(told.take(), ["skipped"], "a hooked answer");
        let move_ = MethodRef {
            descriptor: "(Ljava/nio/file/Path;Ljava/nio/file/Path;[Ljava/nio/file/CopyOption;)Ljava/nio/file/Path;".into(),
            ..call("java/nio/file/Files", "move")
        };
        context.counted_file_paths(&move_, &["config/a.json".into()]);
        assert_eq!(told.take(), [format!("changed {:?}", [SPARED])]);
        context.counted_file_paths(&move_, &[]);
        assert_eq!(told.take(), ["changed []"]);
        context.counted_file_paths(&call("java/io/File", "mkdirs"), &["config/x".into()]);
        assert_eq!(told.take(), [r#"made ["/horizon/game/config/x"]"#]);
        context.mark_path_unknown("/");
        assert!(told.take().iter().all(|told| told == "changed []"));
    }

    #[test]
    fn a_mark_on_a_folder_or_on_the_roots_contents_wins() {
        for mark in ["?unknown-path:/horizon/game/config", "?unknown-file:/"] {
            let mut host = StdHost::new().with_skipped_code(Arc::new(Told::default()));
            host.set_file_epoch(&call("demo/Game", "run"), OperandTier::Other);
            host.io_paths.insert(mark.into(), "/".into());
            assert!(host.io_file_unknown(SPARED), "{mark}");
        }
    }
}
