//! A jar's classes, parsed once to validate and then kept as a compact summary plus the
//! bytes they parse from (lazyparse, docs/hotspot/scale.md).
//!
//! Resolve reads every class of a pack: [`crate::runtime::NativeJar`]'s read parses each one, in
//! entry order, so a malformed class fails the jar with the same first error, in the same
//! order, as it always did. What changes is what is kept afterwards. A jar read with its
//! bytes on disk ([`crate::runtime::NativeJar::from_path_lazy`]) keeps, per class, only
//!
//! - a [`ClassSummary`]: what resolve's whole-pack scans ask of every class (the class
//!   annotations' descriptors, for the Mixin scans; see [`JarClasses::annotated`]);
//! - the [`JarBytes`] the class was parsed from (a position in the jar file);
//!
//! and parses the class again, with the same parser over the same bytes, the first time
//! something needs the whole class ([`JarClass::get`]). The values are exactly what the
//! first parse gave ([`ClassFile::dormant`]), so no answer changes.
//!
//! # Honesty
//!
//! A re-parse reads the bytes back through [`JarBytes`], which checks them against the
//! entry's CRC-32 and length and the jar file's identity. A jar changed on disk is refused
//! (counted by [`crate::runtime::jar_source_refusals`], a panic), never parsed into other values.
//! A re-parse that fails on bytes that passed those checks is a broken invariant, and
//! panics too. Neither is answered: Decaf-on-HotSpot turns a panic during resolve into a
//! refused launch and one after it into a poisoned session (`jar_bytes`'s module docs).
//!
//! A jar read any other way (the interpreter's own `from_path`, `from_bytes`, a
//! hand-built jar) keeps its classes parsed, as before.

use crate::runtime::jar_bytes::JarBytes;
use crate::runtime::pool_text::{self, PoolText};
use crate::runtime::{Annotation, ClassFile};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// What resolve's whole-pack scans read of a class that is not parsed.
///
/// Only what the first parse produced, copied: a reader that needs anything else parses
/// the class again ([`JarClass::get`]) rather than guess. The text is interned, so it is
/// shared with the constant pools (and other summaries) rather than copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassSummary {
    /// [`ClassFile::access_flags`].
    access_flags: Option<u16>,
    default_initializer: bool,
    /// [`ClassFile::super_name`] (empty for `java/lang/Object`).
    super_name: PoolText,
    /// [`ClassFile::interfaces`], in class-file order.
    interfaces: Box<[PoolText]>,
    /// [`ClassFile::annotations`]' descriptors, in order (visible and invisible, as the
    /// parser merges them).
    annotations: Box<[PoolText]>,
}

impl ClassSummary {
    /// The summary of `class`, exactly as parsed.
    pub(crate) fn of(class: &ClassFile) -> Self {
        Self {
            access_flags: class.access_flags(),
            default_initializer: class
                .access_flags()
                .is_some_and(|flags| flags & 0x0200 != 0)
                && default_initializer(class),
            super_name: pool_text::intern_kept(&class.super_name),
            interfaces: class
                .interfaces()
                .iter()
                .map(|name| pool_text::intern_kept(name))
                .collect(),
            annotations: class
                .annotations
                .iter()
                .map(|annotation| pool_text::intern_kept(&annotation.descriptor))
                .collect(),
        }
    }

    /// Whether the class carries an annotation whose descriptor is `descriptor`.
    pub(crate) fn has_annotation(&self, descriptor: &str) -> bool {
        self.annotations.iter().any(|held| held == descriptor)
    }
}

/// Only the facts the woven type and initialization proofs need. No executable
/// platform bytecode, class-path entry or reference to a jar survives here.
#[derive(Debug, Clone)]
pub(crate) struct InterfaceFacts {
    pub(crate) parents: Vec<String>,
    pub(crate) default_initializer: bool,
}

/// JVMS 5.5 includes synthetic defaults. Even a private instance method can
/// trigger initialization on HotSpot. A body we cannot inspect is not safe.
fn default_initializer(class: &ClassFile) -> bool {
    !class.meta.reparsable
        || (class.methods.iter().any(|m| m.name == "<clinit>")
            && class
                .methods
                .iter()
                .any(|m| !m.is_static() && m.access & 0x0400 == 0))
}

/// A class's place in the hierarchy, read from its parse or its summary: what supertype
/// walks (resolve's load decisions) ask of every class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header<'a> {
    /// The class file's own `access_flags` ([`ClassFile::access_flags`]).
    pub(crate) access_flags: Option<u16>,
    /// The superclass, empty for `java/lang/Object`.
    pub(crate) super_name: &'a str,
    /// The declared interfaces, in class-file order.
    pub(crate) interfaces: Vec<&'a str>,
}

/// How many jar classes were parsed again after their jar read dropped them, process-wide.
static REPARSES: AtomicU64 = AtomicU64::new(0);

/// How many classes a lazy jar read dropped and something later parsed again
/// ([`JarClass::get`]), process-wide. For pack measurements (docs/hotspot/scale.md).
pub fn jar_class_reparses() -> u64 {
    REPARSES.load(Ordering::Relaxed)
}

/// `DECAF_REPARSE_TRACE`: where re-parses come from, by caller, for finding a resolve
/// reader that touches every class. Off unless the variable is set; `=bt` records the
/// first function names of a backtrace instead of the caller's line.
fn trace_reparse(caller: &'static std::panic::Location<'static>) {
    static ON: OnceLock<Option<bool>> = OnceLock::new();
    let Some(backtrace) = *ON.get_or_init(|| {
        std::env::var("DECAF_REPARSE_TRACE")
            .ok()
            .map(|mode| mode == "bt")
    }) else {
        return;
    };
    let site = if backtrace {
        std::backtrace::Backtrace::force_capture()
            .to_string()
            .lines()
            .map(str::trim)
            .filter_map(|line| line.split_once(": ").map(|(_, name)| name))
            .filter(|name| {
                !name.starts_with("std::")
                    && !name.starts_with("core::")
                    && !name.contains("jar_classes")
                    && !name.contains("__rust")
            })
            .take(8)
            .collect::<Vec<_>>()
            .join(" < ")
    } else {
        format!("{}:{}", caller.file(), caller.line())
    };
    let mut sites = TRACE.lock().unwrap_or_else(|poison| poison.into_inner());
    *sites.entry(site).or_default() += 1;
}

static TRACE: std::sync::Mutex<BTreeMap<String, u64>> = std::sync::Mutex::new(BTreeMap::new());

/// Re-parse counts by caller since the process started (`DECAF_REPARSE_TRACE`).
pub fn jar_class_reparse_trace() -> BTreeMap<String, u64> {
    TRACE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

#[derive(Debug)]
struct Slot {
    parsed: OnceLock<ClassFile>,
    /// The bytes the class parses from; `None` only while `parsed` holds a class that
    /// cannot be parsed back (a hand-built or changed class).
    raw: Option<Arc<JarBytes>>,
    /// Set for a class whose parse was dropped (and kept while it is parsed again).
    summary: Option<ClassSummary>,
}

/// One class of a jar or a linked class table: parsed, or its summary and bytes, parsed
/// again on first use. Clones share the slot, so a class one holder parses again is parsed
/// once for every holder.
#[derive(Debug, Clone)]
pub(crate) struct JarClass(Arc<Slot>);

impl JarClass {
    /// A class kept parsed.
    pub(crate) fn parsed(class: ClassFile) -> Self {
        Self(Arc::new(Slot {
            parsed: OnceLock::from(class),
            raw: None,
            summary: None,
        }))
    }

    /// `class` without its parse when it can be parsed back from its bytes
    /// ([`ClassFile::dormant`]): its summary and bytes. Otherwise `class` kept parsed.
    pub(crate) fn dropped(class: ClassFile) -> Self {
        match class.dormant() {
            Some(raw) => Self(Arc::new(Slot {
                parsed: OnceLock::new(),
                raw: Some(raw),
                summary: Some(ClassSummary::of(&class)),
            })),
            None => Self::parsed(class),
        }
    }

    /// This class without its parse, when it has one and can be parsed back; `None`
    /// otherwise (already unparsed, or not reparsable). A new slot: holders of this one
    /// keep what they have.
    pub(crate) fn dormant(&self) -> Option<Self> {
        let class = self.0.parsed.get()?;
        let raw = class.dormant()?;
        Some(Self(Arc::new(Slot {
            parsed: OnceLock::new(),
            raw: Some(raw),
            summary: Some(
                self.0
                    .summary
                    .clone()
                    .unwrap_or_else(|| ClassSummary::of(class)),
            ),
        })))
    }

    /// The parsed class, parsing it again from its bytes on first use.
    #[track_caller]
    pub(crate) fn get(&self) -> &ClassFile {
        self.get_from(std::panic::Location::caller())
    }

    /// The parsed class if it is parsed now, without parsing.
    pub(crate) fn peek(&self) -> Option<&ClassFile> {
        self.0.parsed.get()
    }

    /// Construct a dormant slot backed directly by a disk [`crate::runtime::jar_bytes::FileSlice`]
    /// without a [`ClassSummary`] (post-resolve compact revival). If `has_annotation` or
    /// `header` is ever queried on this slot, it revives from disk with full honesty checks.
    pub(crate) fn from_compact_slice(slice: crate::runtime::jar_bytes::FileSlice) -> Self {
        Self(Arc::new(Slot {
            parsed: OnceLock::new(),
            raw: Some(Arc::new(JarBytes::from_file_slice(slice))),
            summary: None,
        }))
    }

    /// The underlying disk [`crate::runtime::jar_bytes::FileSlice`] when this class is currently
    /// unparsed and backed on disk (eligible for post-resolve flat compaction).
    pub(crate) fn dormant_file_slice(&self) -> Option<&crate::runtime::jar_bytes::FileSlice> {
        if self.0.parsed.get().is_some() {
            return None;
        }
        self.0.raw.as_deref().and_then(JarBytes::file_slice)
    }

    /// Whether the class carries an annotation with `descriptor`, from its summary when it
    /// is not parsed (never parsing it for this when a summary is present).
    pub(crate) fn has_annotation(&self, descriptor: &str) -> bool {
        match (self.0.parsed.get(), &self.0.summary) {
            (Some(class), _) => class
                .annotations
                .iter()
                .any(|annotation: &Annotation| annotation.descriptor == descriptor),
            (None, Some(summary)) => summary.has_annotation(descriptor),
            (None, None) => self
                .get()
                .annotations
                .iter()
                .any(|annotation: &Annotation| annotation.descriptor == descriptor),
        }
    }

    /// The class's [`Header`], from its parse when it has one and its summary otherwise
    /// (never parsing it for this when a summary is present).
    pub(crate) fn header(&self) -> Header<'_> {
        match (self.0.parsed.get(), &self.0.summary) {
            (Some(class), _) => Header {
                access_flags: class.access_flags(),
                super_name: &class.super_name,
                interfaces: class.interfaces().iter().map(String::as_str).collect(),
            },
            (None, Some(summary)) => Header {
                access_flags: summary.access_flags,
                super_name: &summary.super_name,
                interfaces: summary.interfaces.iter().map(PoolText::as_str).collect(),
            },
            (None, None) => {
                let class = self.get();
                Header {
                    access_flags: class.access_flags(),
                    super_name: &class.super_name,
                    interfaces: class.interfaces().iter().map(String::as_str).collect(),
                }
            }
        }
    }

    pub(crate) fn interface_facts(&self) -> Option<InterfaceFacts> {
        let header = self.header();
        if header.access_flags? & 0x0200 == 0 || header.super_name != "java/lang/Object" {
            return None;
        }
        Some(InterfaceFacts {
            parents: header.interfaces.into_iter().map(str::to_owned).collect(),
            default_initializer: self.summary().map_or_else(
                || default_initializer(self.get()),
                |s| s.default_initializer,
            ),
        })
    }

    /// The summary this class was kept with, if its parse was dropped.
    pub(crate) fn summary(&self) -> Option<&ClassSummary> {
        self.0.summary.as_ref()
    }

    /// Extract this slot's state onto the current thread's allocator arena
    /// without holding any [`PoolText`] reference (for dormant slots), packing
    /// temporary text into `strings` so dropping the staging buffer leaves no
    /// small-chunk holes on the destination arena.
    pub(crate) fn extract_for_rehome(
        &self,
        sources: &mut std::collections::HashMap<usize, Arc<crate::runtime::jar_bytes::JarSource>>,
        strings: &mut RehomeStrings,
    ) -> ExtractedJarClass {
        let pack_summary = |s: &ClassSummary, strings: &mut RehomeStrings| ExtractedSummary {
            access_flags: s.access_flags,
            default_initializer: s.default_initializer,
            super_name: strings.push(s.super_name.as_str()),
            interfaces: strings.push_iter(s.interfaces.iter().map(|t| t.as_str())),
            annotations: strings.push_iter(s.annotations.iter().map(|t| t.as_str())),
        };
        let raw = self.0.raw.as_ref().map(|jb| Arc::new(jb.rehome(sources)));
        if let Some(class) = self.0.parsed.get() {
            let summary = self.0.summary.as_ref().map(|s| pack_summary(s, strings));
            return ExtractedJarClass::Parsed {
                class: class.clone(),
                raw,
                summary,
            };
        }
        let summary = self
            .0
            .summary
            .as_ref()
            .expect("an unparsed jar class keeps its summary");
        ExtractedJarClass::Dormant {
            raw,
            summary: pack_summary(summary, strings),
        }
    }

    /// Rebuild a slot extracted by [`Self::extract_for_rehome`] on the current
    /// thread's allocator arena, re-interning its summary text cleanly.
    pub(crate) fn from_rehomed(extracted: ExtractedJarClass, strings: &RehomeStrings) -> Self {
        let intern_summary = |s: ExtractedSummary| ClassSummary {
            access_flags: s.access_flags,
            default_initializer: s.default_initializer,
            super_name: pool_text::intern_kept(strings.get(s.super_name)),
            interfaces: strings
                .get_range(s.interfaces)
                .map(pool_text::intern_kept)
                .collect(),
            annotations: strings
                .get_range(s.annotations)
                .map(pool_text::intern_kept)
                .collect(),
        };
        match extracted {
            ExtractedJarClass::Dormant { raw, summary } => Self(Arc::new(Slot {
                parsed: OnceLock::new(),
                raw,
                summary: Some(intern_summary(summary)),
            })),
            ExtractedJarClass::Parsed {
                class,
                raw,
                summary,
            } => Self(Arc::new(Slot {
                parsed: OnceLock::from(class),
                raw,
                summary: summary.map(intern_summary),
            })),
        }
    }
}

/// Contiguous string staging buffer for [`crate::runtime::rehome_after_resolve`].
///
/// Packing every temporary extracted class name and summary string into one
/// large `String` and one span table lets glibc back the staging buffers with
/// direct `mmap` regions that `munmap` cleanly on drop, instead of leaving
/// tens of thousands of freed small-chunk holes in the destination arena.
#[derive(Default)]
pub(crate) struct RehomeStrings {
    buf: String,
    spans: Vec<(usize, usize)>,
}

impl RehomeStrings {
    pub(crate) fn push(&mut self, s: &str) -> usize {
        let start = self.buf.len();
        self.buf.push_str(s);
        let end = self.buf.len();
        let idx = self.spans.len();
        self.spans.push((start, end));
        idx
    }

    pub(crate) fn push_iter<'a>(&mut self, iter: impl Iterator<Item = &'a str>) -> (usize, usize) {
        let first = self.spans.len();
        for s in iter {
            self.push(s);
        }
        (first, self.spans.len() - first)
    }

    pub(crate) fn get(&self, idx: usize) -> &str {
        let (start, end) = self.spans[idx];
        &self.buf[start..end]
    }

    pub(crate) fn get_range(&self, (start, count): (usize, usize)) -> impl Iterator<Item = &str> {
        self.spans[start..start + count]
            .iter()
            .map(|&(a, b)| &self.buf[a..b])
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ExtractedSummary {
    access_flags: Option<u16>,
    default_initializer: bool,
    super_name: usize,
    interfaces: (usize, usize),
    annotations: (usize, usize),
}

pub(crate) enum ExtractedJarClass {
    Dormant {
        raw: Option<Arc<JarBytes>>,
        summary: ExtractedSummary,
    },
    Parsed {
        class: ClassFile,
        raw: Option<Arc<JarBytes>>,
        summary: Option<ExtractedSummary>,
    },
}

/// A jar's classes by internal name: [`JarClass`]es, read like the map of parsed classes
/// it replaces. Names are `Arc<str>` so a linked class table shares them instead of
/// copying (plan #2).
#[derive(Clone, Default)]
pub(crate) struct JarClasses {
    map: BTreeMap<Arc<str>, JarClass>,
    /// A launch loader may see another definition. Keep only names, never
    /// install an alternative body in the interpreter's dispatch table.
    pub(crate) versioned: BTreeSet<String>,
}

impl JarClasses {
    pub(crate) fn with_versioned(versioned: BTreeSet<String>) -> Self {
        Self {
            versioned,
            ..Self::default()
        }
    }

    /// The class named `name`, parsed.
    #[track_caller]
    pub(crate) fn get(&self, name: &str) -> Option<&ClassFile> {
        let caller = std::panic::Location::caller();
        self.map.get(name).map(|class| class.get_from(caller))
    }

    /// The slot of the class named `name`, without parsing it.
    pub(crate) fn slot(&self, name: &str) -> Option<&JarClass> {
        self.map.get(name)
    }

    pub(crate) fn contains_key(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }

    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// The class names, in order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &Arc<str>> + Clone {
        self.map.keys()
    }

    /// Every class, parsed, in name order (see [`Self::iter`]).
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn values(&self) -> impl Iterator<Item = &ClassFile> {
        let caller = std::panic::Location::caller();
        self.map.values().map(move |class| class.get_from(caller))
    }

    /// Every `(name, class)`, parsed, in name order: parses every class a lazy read dropped
    /// (a whole-pack scan that needs only annotations uses [`Self::annotated`]).
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&Arc<str>, &ClassFile)> {
        let caller = std::panic::Location::caller();
        self.map
            .iter()
            .map(move |(name, class)| (name, class.get_from(caller)))
    }

    /// Every `(name, slot)`, in name order, parsing nothing.
    pub(crate) fn slots(&self) -> impl Iterator<Item = (&Arc<str>, &JarClass)> {
        self.map.iter()
    }

    /// The classes carrying an annotation with `descriptor`, parsed, in name order. Only
    /// those are parsed: the others are skipped on their summary, which holds exactly the
    /// descriptors the parse gave ([`ClassSummary`]), so a scan that skips every class
    /// without that annotation visits exactly the classes it visited before.
    #[track_caller]
    pub(crate) fn annotated<'a>(
        &'a self,
        descriptor: &'a str,
    ) -> impl Iterator<Item = &'a ClassFile> + 'a {
        let caller = std::panic::Location::caller();
        self.map
            .values()
            .filter(move |class| class.has_annotation(descriptor))
            .map(move |class| class.get_from(caller))
    }

    /// [`Self::annotated`] with each class's name.
    #[track_caller]
    pub(crate) fn annotated_iter<'a>(
        &'a self,
        descriptor: &'a str,
    ) -> impl Iterator<Item = (&'a Arc<str>, &'a ClassFile)> + 'a {
        let caller = std::panic::Location::caller();
        self.map
            .iter()
            .filter(move |(_, class)| class.has_annotation(descriptor))
            .map(move |(name, class)| (name, class.get_from(caller)))
    }

    pub(crate) fn insert(&mut self, name: impl Into<Arc<str>>, class: JarClass) {
        self.map.insert(name.into(), class);
    }

    /// Drop the parse of every class that can be parsed back ([`JarClass::dormant`]).
    /// Answers how many were dropped.
    pub(crate) fn make_dormant(&mut self) -> usize {
        let mut dropped = 0;
        for class in self.map.values_mut() {
            if let Some(dormant) = class.dormant() {
                *class = dormant;
                dropped += 1;
            }
        }
        dropped
    }
}

impl JarClass {
    /// [`Self::get`] attributing a re-parse to `caller` (an iterator's creator).
    fn get_from(&self, caller: &'static std::panic::Location<'static>) -> &ClassFile {
        self.get_counting(caller, || {})
    }

    /// [`Self::get_from`], calling `reparsed` once if this call is the one that parsed the
    /// class again (a caller's own counter, such as a linked table's revivals).
    ///
    /// Everything is counted only after the parse succeeded, and inside the one-time
    /// initialisation: a refused re-parse (a jar that changed on disk panics out of
    /// [`ClassFile::reparse`]) counts nothing and leaves the class unparsed, and two threads
    /// that race to read the same class count one re-parse between them.
    pub(crate) fn get_counting(
        &self,
        caller: &'static std::panic::Location<'static>,
        reparsed: impl FnOnce(),
    ) -> &ClassFile {
        if let Some(class) = self.0.parsed.get() {
            return class;
        }
        self.0.parsed.get_or_init(|| {
            let class = ClassFile::reparse(
                self.0
                    .raw
                    .as_ref()
                    .expect("an unparsed jar class keeps its bytes"),
            );
            REPARSES.fetch_add(1, Ordering::Relaxed);
            trace_reparse(caller);
            reparsed();
            class
        })
    }
}

impl std::fmt::Debug for JarClasses {
    /// The text the map of parsed classes this replaced printed (`{"name": ClassFile {..}}`),
    /// so a jar's `Debug` does not depend on which classes are parsed now. It parses every
    /// class: for diagnostics and tests only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.map.iter().map(|(name, class)| (&**name, class.get())))
            .finish()
    }
}

impl FromIterator<ClassFile> for JarClasses {
    /// Classes kept parsed, keyed by their own names (a later class of a name wins, as a
    /// map's `collect` did).
    fn from_iter<I: IntoIterator<Item = ClassFile>>(classes: I) -> Self {
        Self {
            map: classes
                .into_iter()
                .map(|class| (Arc::from(class.name.as_str()), JarClass::parsed(class)))
                .collect(),
            ..Self::default()
        }
    }
}

impl From<BTreeMap<String, ClassFile>> for JarClasses {
    /// Classes kept parsed under the names given (hand-built jars in tests).
    fn from(classes: BTreeMap<String, ClassFile>) -> Self {
        Self {
            map: classes
                .into_iter()
                .map(|(name, class)| (Arc::from(name), JarClass::parsed(class)))
                .collect(),
            ..Self::default()
        }
    }
}

impl std::ops::Index<&str> for JarClasses {
    type Output = ClassFile;

    #[track_caller]
    fn index(&self, name: &str) -> &ClassFile {
        self.get(name).expect("no class of that name in the jar")
    }
}

/// What [`lazy_parse_equivalence`] compared.
#[doc(hidden)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LazyParseCheck {
    /// Classes the jar holds.
    pub classes: usize,
    /// Classes the lazy read kept as summary and bytes, each parsed again and compared.
    pub dropped: usize,
    /// Classes the lazy read kept parsed (`@Mixin` classes).
    pub kept_parsed: usize,
    /// The error both reads gave, when the jar does not read.
    pub error: Option<String>,
}

/// lazyparse's equivalence check (tests): read `path` eagerly ([`crate::runtime::NativeJar::from_path`])
/// and lazily ([`crate::runtime::NativeJar::from_path_lazy`]) and compare every class.
///
/// - Both reads hold the same class names, or give the same error.
/// - A class the lazy read dropped has exactly the summary the eager parse gives
///   ([`ClassSummary::of`]), the same [`Header`], and answers every annotation descriptor
///   the eager class carries (and `@Mixin`, which only the summary may decide) the same.
/// - That class parsed again ([`JarClass::get`]) is the eager class: the same `Debug` text,
///   which prints every parsed value and the class file's bytes.
/// - A class the lazy read kept parsed is the eager class too.
///
/// `Err` names the first difference.
#[doc(hidden)]
pub fn lazy_parse_equivalence(path: &std::path::Path) -> Result<LazyParseCheck, String> {
    let eager = crate::runtime::NativeJar::from_path(path);
    let lazy = crate::runtime::NativeJar::from_path_lazy(path);
    let (eager, lazy) = match (eager, lazy) {
        (Ok(eager), Ok(lazy)) => (eager, lazy),
        (Err(eager), Err(lazy)) => {
            let (eager, lazy) = (eager.to_string(), lazy.to_string());
            return if eager == lazy {
                Ok(LazyParseCheck {
                    error: Some(eager),
                    ..LazyParseCheck::default()
                })
            } else {
                Err(format!("eager read: {eager}; lazy read: {lazy}"))
            };
        }
        (eager, lazy) => {
            return Err(format!(
                "eager read: {:?}; lazy read: {:?}",
                eager.err().map(|e| e.to_string()),
                lazy.err().map(|e| e.to_string())
            ));
        }
    };
    compare(&eager.classes, &lazy.classes)
}

/// [`lazy_parse_equivalence`]'s comparison of an eager and a lazy read's classes.
pub(crate) fn compare(eager: &JarClasses, lazy: &JarClasses) -> Result<LazyParseCheck, String> {
    let names = |classes: &JarClasses| classes.keys().cloned().collect::<Vec<_>>();
    if names(eager) != names(lazy) {
        return Err("the reads hold different class names".to_owned());
    }
    let mut check = LazyParseCheck {
        classes: lazy.len(),
        ..LazyParseCheck::default()
    };
    for (name, slot) in lazy.slots() {
        let full = eager
            .get(name)
            .ok_or_else(|| format!("{name}: missing from the eager read"))?;
        if slot.peek().is_some() {
            check.kept_parsed += 1;
        } else {
            check.dropped += 1;
            let summary = slot
                .summary()
                .ok_or_else(|| format!("{name}: dropped without a summary"))?;
            if *summary != ClassSummary::of(full) {
                return Err(format!(
                    "{name}: summary {summary:?} is not the parse's {:?}",
                    ClassSummary::of(full)
                ));
            }
            let parsed = JarClass::parsed(full.clone());
            if slot.header() != parsed.header() {
                return Err(format!(
                    "{name}: header {:?} is not the parse's {:?}",
                    slot.header(),
                    parsed.header()
                ));
            }
            for descriptor in full
                .annotations
                .iter()
                .map(|annotation| annotation.descriptor.as_str())
                .chain([crate::runtime::MIXIN_ANNOTATION_DESCRIPTOR, "Lnot/Present;"])
            {
                if slot.has_annotation(descriptor) != parsed.has_annotation(descriptor) {
                    return Err(format!(
                        "{name}: annotation {descriptor} answered differently"
                    ));
                }
            }
            if slot.peek().is_some() {
                return Err(format!("{name}: reading the summary parsed the class"));
            }
        }
        let again = slot.get();
        if format!("{again:?}") != format!("{full:?}") {
            return Err(format!("{name}: parsed again, it is not the eager parse"));
        }
    }
    Ok(check)
}
