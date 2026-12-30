//! Single private counter primitive for counted host calls and session-file taint.
//!
//! Every counted call in `horizon-native-java` and `decaf-hotspot` increments the
//! counted-call table only through [`CountedCalls::record_count_primitive`]. Whenever
//! declared session config files or session folders exist for the launch, that primitive
//! itself marks them unknown unless the caller presents an explicit proof value:
//! - [`NoSessionTaint`], constructible only by [`NoSessionTaint::prove`] from a matched
//!   [`crate::runtime::io_epoch::PROVEN_NON_MUTATING`] entry with the operand evidence it needs and a
//!   non-shadowed JDK owner; or
//! - [`ConfinedSessionTaint`], constructible only after path-confined taint has already been
//!   applied to the affected concrete paths.

use std::collections::BTreeMap;
use std::ops::Deref;

use crate::runtime::{MethodRef, OperandTier};

/// Proof that a counted call cannot mutate any declared session config file or session folder.
///
/// The private unit field prevents construction outside this module. The only public
/// constructor is [`NoSessionTaint::prove`], which requires a matched entry on
/// [`crate::runtime::io_epoch::PROVEN_NON_MUTATING`], operand evidence satisfying its tier bound, and
/// confirmation that the owner is a genuine JDK class (not shadowed by a jar or linked class).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoSessionTaint {
    _private: (),
}

impl NoSessionTaint {
    /// Attempt to construct a non-tainting proof for `r` with operand evidence `tier` and
    /// `jdk_owner` (`true` only when `r.owner` is not defined or linked by a mod jar).
    pub fn prove(r: &MethodRef, tier: OperandTier, jdk_owner: bool) -> Option<Self> {
        (jdk_owner && crate::runtime::io_epoch::is_proven_non_mutating_call(r, tier))
            .then_some(Self { _private: () })
    }
}

/// Token proving that path-confined session-file taint for a concrete-target file operation
/// has already been applied immediately before recording the count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfinedSessionTaint {
    _private: (),
}

impl ConfinedSessionTaint {
    /// Construct after applying non-empty path-confined taint in `io_epoch` or `hotspot_api`.
    pub(crate) fn new_confined_after_taint() -> Self {
        Self { _private: () }
    }
}

/// How one recorded count affects declared session config files and session folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountSessionTaint {
    /// Fail-closed default: taint every declared session config file and session folder.
    TaintAll,
    /// Proven unable to mutate files by a matched `PROVEN_NON_MUTATING` entry and its operand
    /// evidence.
    ProvenNonMutating(NoSessionTaint),
    /// Confined taint for concrete affected paths was already applied immediately prior.
    Confined(ConfinedSessionTaint),
}

/// The two launch-time session opt-in diagnostic markers recorded before any mod code runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionDeclaration {
    ConfigFiles,
    Folders,
}

/// Counted unknown host calls, kept with their running total (`total`) and the session-file
/// taint latch (`session_tainted_all`).
///
/// Every increment in both `horizon-native-java` and `decaf-hotspot` passes through the single
/// private primitive [`Self::record_count_primitive`], so no route can record a count without
/// applying session-file taint unless it holds a real proof value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CountedCalls {
    calls: BTreeMap<String, usize>,
    total: usize,
    /// Set only while an embedder asks for names ([`crate::runtime::StdHost::start_counted_trace`]).
    trace: Option<CountedTrace>,
    /// True once `seed_fabric_files` or `declare_session_folders` declared session paths.
    session_files_declared: bool,
    /// Latched true by [`Self::record_count_primitive`] (and refusal/buffered-load hooks)
    /// whenever a count or refusal occurs without a [`NoSessionTaint`] or
    /// [`ConfinedSessionTaint`] proof while session files are declared.
    session_tainted_all: bool,
}

impl CountedCalls {
    /// The single private counter primitive.
    fn record_count_primitive(&mut self, key: String, taint: CountSessionTaint) {
        if let Some(trace) = &mut self.trace {
            trace.note(&key);
        }
        *self.calls.entry(key).or_default() += 1;
        self.total += 1;
        debug_assert_eq!(self.total, self.calls.values().sum::<usize>());
        if self.session_files_declared && matches!(taint, CountSessionTaint::TaintAll) {
            self.session_tainted_all = true;
        }
    }

    /// Record a counted call that taints all declared session files (the fail-closed default).
    pub(crate) fn record_tainting(&mut self, key: impl Into<String>) {
        self.record_count_primitive(key.into(), CountSessionTaint::TaintAll);
    }

    /// Record a counted call with an explicit [`CountSessionTaint`] decision.
    pub(crate) fn record_with_taint(&mut self, key: impl Into<String>, taint: CountSessionTaint) {
        self.record_count_primitive(key.into(), taint);
    }

    /// Record one of the two launch-time opt-in declaration markers before any mod code runs.
    /// Marks `session_files_declared` without tainting the newly declared files.
    pub(crate) fn record_session_declaration(&mut self, kind: SessionDeclaration) {
        self.session_files_declared = true;
        let key = match kind {
            SessionDeclaration::ConfigFiles => {
                "hotspot#session config files (only executed Decaf writes are applied)()V"
            }
            SessionDeclaration::Folders => {
                "hotspot#session folders (only executed Decaf writes are applied)()V"
            }
        };
        // Launch-time declaration before any mod code executes.
        self.record_count_primitive(
            key.to_owned(),
            CountSessionTaint::ProvenNonMutating(NoSessionTaint { _private: () }),
        );
    }

    /// Apply session-file taint for a refusal or a Java-side buffered loader count.
    /// Only an explicit [`NoSessionTaint`] proof avoids tainting when session files exist.
    pub(crate) fn note_refusal_or_buffered_load(&mut self, proof: Option<NoSessionTaint>) {
        if self.session_files_declared && proof.is_none() {
            self.session_tainted_all = true;
        }
    }

    /// Whether an unconfined count, refusal, or buffered loader count has tainted all declared
    /// session config files and session folders.
    pub(crate) fn session_tainted_all(&self) -> bool {
        self.session_tainted_all
    }

    /// Restore the session taint latch from a `FilesSnapshot` (plugin rollback) or test reset.
    pub(crate) fn restore_session_taint(&mut self, tainted: bool) {
        self.session_tainted_all = tainted;
    }

    /// Start collecting counted member names ([`crate::runtime::StdHost::start_counted_trace`]).
    pub(crate) fn start_trace(&mut self) {
        self.trace = Some(CountedTrace::default());
    }

    /// End trace collection ([`crate::runtime::StdHost::take_counted_trace`]).
    pub(crate) fn take_trace(&mut self) -> CountedTrace {
        self.trace.take().unwrap_or_default()
    }

    /// The sum of every counted call, without walking the table.
    pub fn total(&self) -> usize {
        self.total
    }
}

impl Deref for CountedCalls {
    type Target = BTreeMap<String, usize>;

    fn deref(&self) -> &Self::Target {
        &self.calls
    }
}

/// The first distinct Java members counted since [`crate::runtime::StdHost::start_counted_trace`], so a
/// refusal can name them without copying or comparing the counted-call table. A diagnostic:
/// nothing decides anything by it.
///
/// It holds at most [`Self::MEMBERS`] texts of at most [`Self::MEMBER_BYTES`] bytes, and allocates
/// nothing until a call is counted. Only a key that has the form of a member (`owner#name` and a
/// descriptor) is kept. Any other key, such as a `bridge: ...` tag, can hold a run's own text, so
/// it is left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CountedTrace {
    members: Vec<String>,
    named: usize,
}

impl CountedTrace {
    /// How many members are kept.
    pub const MEMBERS: usize = 4;
    /// Where a member's text is cut. Two that differ only after it are kept as one.
    pub const MEMBER_BYTES: usize = 240;

    fn note(&mut self, key: &str) {
        let is_member = key
            .split_once('#')
            .is_some_and(|(owner, name)| !owner.is_empty() && !name.is_empty())
            && !key.contains(|c: char| c.is_whitespace() || c.is_control() || c == ':');
        if !is_member {
            return;
        }
        let mut end = key.len().min(Self::MEMBER_BYTES);
        while !key.is_char_boundary(end) {
            end -= 1;
        }
        let member = &key[..end];
        if !self.members.iter().any(|kept| kept == member) {
            if self.members.len() == Self::MEMBERS {
                return;
            }
            self.members.push(member.to_owned());
        }
        self.named += 1;
    }

    /// The members, in the order they were first counted.
    pub fn members(&self) -> &[String] {
        &self.members
    }

    /// How many counted calls were of [`Self::members`].
    pub fn named_calls(&self) -> usize {
        self.named
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read_dir src") {
            let entry = entry.expect("dir entry");
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    /// Source-level guard: no code outside `session_counter.rs` may touch the raw counter
    /// fields, call `record_count_primitive`, construct `NoSessionTaint` / `ConfinedSessionTaint`
    /// literals, or bypass the counter primitive via the old `.unknown_host_calls.count(` call.
    #[test]
    fn no_code_outside_session_counter_touches_raw_counters_directly() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        assert!(!files.is_empty(), "expected rust sources under {src_dir:?}");

        let forbidden_everywhere_else = [
            "record_count_primitive",
            "unknown_host_calls.count(",
            "unknown_host_calls.calls",
            "unknown_host_calls.total =",
            "unknown_host_calls.total +=",
            "session_tainted_all =",
            "session_files_declared =",
            "NoSessionTaint {",
            "ConfinedSessionTaint {",
        ];
        let confined_allowed = ["session_counter.rs", "io_epoch.rs", "hotspot_api.rs"];

        let mut violations = Vec::new();
        for path in files {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file_name == "session_counter.rs" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            for (idx, raw_line) in text.lines().enumerate() {
                let code = raw_line.split("//").next().unwrap_or("");
                for pat in forbidden_everywhere_else {
                    if code.contains(pat) {
                        violations.push(format!(
                            "{}:{}: forbidden `{pat}`",
                            path.display(),
                            idx + 1
                        ));
                    }
                }
                if code.contains("new_confined_after_taint")
                    && !confined_allowed.contains(&file_name)
                {
                    violations.push(format!(
                        "{}:{}: unexpected `new_confined_after_taint`",
                        path.display(),
                        idx + 1
                    ));
                }
            }
        }
        assert!(
            violations.is_empty(),
            "raw counter / proof bypasses found outside session_counter.rs:\n{}",
            violations.join("\n")
        );
    }

    #[test]
    fn record_tainting_latches_session_taint_when_declared() {
        let mut counter = CountedCalls::default();
        counter.record_tainting("demo/Pre#before()V");
        assert!(
            !counter.session_tainted_all(),
            "no session files declared yet"
        );
        counter.record_session_declaration(SessionDeclaration::ConfigFiles);
        assert!(
            !counter.session_tainted_all(),
            "launch declaration must not taint the newly declared files"
        );
        counter.record_tainting("demo/Mod#count()V");
        assert!(
            counter.session_tainted_all(),
            "any unproved count must latch session taint"
        );
    }

    #[test]
    fn no_session_taint_proof_requires_jdk_owner_and_operand_evidence() {
        let exists = MethodRef {
            owner: "java/nio/file/Files".into(),
            name: "exists".into(),
            descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z".into(),
        };
        assert!(NoSessionTaint::prove(&exists, OperandTier::JdkData, true).is_some());
        assert!(NoSessionTaint::prove(&exists, OperandTier::Pure, true).is_some());
        assert!(
            NoSessionTaint::prove(&exists, OperandTier::Other, true).is_none(),
            "missing or mod Path evidence must refuse proof"
        );
        assert!(
            NoSessionTaint::prove(&exists, OperandTier::JdkData, false).is_none(),
            "jar-shadowed JDK class must refuse proof"
        );
        for bad in [
            ("java/lang/String", "notify", "()V"),
            ("java/lang/Integer", "wait", "(J)V"),
            (
                "java/lang/String",
                "lookupCharset",
                "(Ljava/lang/String;)Ljava/nio/charset/Charset;",
            ),
            ("java/lang/System", "gc", "()V"),
        ] {
            let r = MethodRef {
                owner: bad.0.into(),
                name: bad.1.into(),
                descriptor: bad.2.into(),
            };
            assert!(
                NoSessionTaint::prove(&r, OperandTier::Pure, true).is_none(),
                "must not prove {bad:?}"
            );
        }
    }
}
