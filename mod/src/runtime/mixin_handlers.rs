//! Selected handler summaries: what a selected Mixin's members do, read from
//! their bytecode, without running or weaving them.
//!
//! In real Fabric a selected Mixin on a game class is woven into that class and
//! its handlers run. Decaf does not weave game-target Mixins into its shims, so
//! every handler is code the real game runs and Decaf never does. Any answer
//! Decaf gives about the target's state must therefore come with a proof that no
//! selected handler could have changed it. This module is the single place that
//! reads the handler bytecode those proofs need. It is shared by the block state
//! graph proof (P3), the file-effect closures (P5) and the duck-state weaving
//! (P8); keep it general and keep game- or mod-specific policy in the consumers.
//!
//! # Contract
//!
//! [`summarize`] takes one Mixin class (internal name) and a class lookup, and
//! answers a [`MixinSummary`]:
//!
//! * One [`MemberSummary`] per method the class declares, with its [`Role`]
//!   (injector kind, `@Overwrite`, merged/`@Unique` method, accessor, invoker,
//!   shadow, field initializer), the target methods it applies to
//!   ([`Selector`]), its injection points ([`Point`]), whether it is
//!   `cancellable`, and its [`Effects`].
//! * [`Effects`] are over the member's own body **and its closure**: private and
//!   other members of the same Mixin it calls (they are merged into the target),
//!   static, special, private or final calls into other mod classes, the static
//!   initializers of mod classes it may initialize, lambda bodies it creates, and
//!   accessor/invoker interfaces of other Mixins (mapped to the field or method
//!   they stand for). Calls into game classes (`net/minecraft/`, `com/mojang/`) and
//!   the JDK are recorded, never followed: what they do is the consumer's
//!   knowledge, and a game call may dispatch into mod overrides. Calls to the
//!   Mixin's `@Shadow` methods, and to members it inherits from a game or JDK
//!   superclass, are such calls. Mod classes the closure instantiates are
//!   listed in [`Effects::instances`]: only their constructors are followed,
//!   except for classes nested in the Mixin (see `Walk::nested_created`).
//! * Field and method owners that name the Mixin itself are reported as
//!   [`Owner::Target`]: Mixin rewrites them to whichever target the member is
//!   woven into. Every other owner is reported verbatim.
//! * Anything the walk cannot follow exactly makes the summary incomplete:
//!   [`Effects::opaque`] lists why (an unresolved class, a virtual call into
//!   overridable mod code, an unknown `invokedynamic` bootstrap, a native method,
//!   a closure over the bound). **A consumer must treat an incomplete summary as
//!   "may do anything"**, unless its state can only be reached by code merged
//!   into the target: then it may ignore [`Effects::opaque`], but not
//!   [`Effects::cut`]. Treat [`Effects::reflective`] (code that can reach
//!   a field or method the closure does not name: reflection,
//!   `MethodHandle`/`VarHandle`, `Unsafe`, class loading or native libraries, and
//!   every closure that was cut) the same way for any state it cannot otherwise
//!   protect. JDK members and call-site
//!   bootstraps in the same packages that reach nothing unnamed are pinned one by
//!   one ([`HARMLESS_REFLECTION`], [`Walk::dynamic`]) and listed apart, in
//!   [`Effects::harmless_reflection`]; everything else there stays reflective.
//! * `@Shadow @Mutable` fields are listed in [`MixinSummary::mutable`]: they make a
//!   `final` target field writable by every class, not only by the Mixin.
//!
//! [`StoreFact`] and [`order`] place an injection relative to a field store in a
//! game method, from facts the consumer pins from the real bytecode (Decaf never
//! has the game's own bytecode at run time). A handler whose selector does not
//! name the stored method or a method it calls is [`Order::Outside`]: it runs
//! only when its own target runs.
//!
//! Summaries are a pure function of the class bytes the lookup returns. They
//! are cached per thread together with every class the walk asked for (held,
//! so an address cannot be reused) and reused only while the lookup still
//! answers each of them with the same class, or still with none.
use crate::runtime::game_hooks::member_annotation_values;
use crate::runtime::{Annotation, AnnotationValue, ClassFile, Cp};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
const SHADOW: &str = "Lorg/spongepowered/asm/mixin/Shadow;";
const MUTABLE: &str = "Lorg/spongepowered/asm/mixin/Mutable;";
const OVERWRITE: &str = "Lorg/spongepowered/asm/mixin/Overwrite;";
const UNIQUE: &str = "Lorg/spongepowered/asm/mixin/Unique;";
const INTRINSIC: &str = "Lorg/spongepowered/asm/mixin/Intrinsic;";
const IMPLEMENTS: &str = "Lorg/spongepowered/asm/mixin/Implements;";
const INTERFACE: &str = "Lorg/spongepowered/asm/mixin/Interface;";
const ACCESSOR: &str = "Lorg/spongepowered/asm/mixin/gen/Accessor;";
const INVOKER: &str = "Lorg/spongepowered/asm/mixin/gen/Invoker;";
const AT: &str = "Lorg/spongepowered/asm/mixin/injection/At;";
/// The most methods one summary's closure may visit before it is incomplete.
/// Stopping leaves code unread that could be read, so it also counts as
/// reflective. The largest handler in the 198-mod pack that must be read to its
/// end is wover's on `onExplosionHit`, about 1,700 methods.
const MAX_CLOSURE: usize = 8192;

/// How far a closure that is already reflective is followed: its sets do not
/// bound what it reaches ([`Effects::reflective`]) however much more is read.
/// A consumer that asks a set anyway must refuse one that was [`Effects::cut`].
const MAX_REFLECTIVE_CLOSURE: usize = 512;

/// A field or method owner as the woven target sees it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// The Mixin's own class name: the woven target, whichever it is.
    Target,
    Class(String),
}

impl Owner {
    pub fn is(&self, target: &str, name: &str) -> bool {
        match self {
            Owner::Target => target == name,
            Owner::Class(owner) => owner == name,
        }
    }
}

/// A field reference (`owner`, `name`, `descriptor`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FieldKey {
    pub owner: Owner,
    pub name: String,
    pub descriptor: String,
}

/// A method reference with the invoke opcode that named it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallKey {
    pub opcode: u8,
    pub owner: Owner,
    pub name: String,
    pub descriptor: String,
}

/// A target method a member applies to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    /// A literal name, with a descriptor when the selector gave one.
    Exact {
        name: String,
        descriptor: Option<String>,
    },
    /// A wildcard, regex, `@Desc`, or anything else not resolved to one name.
    Unresolved(String),
}

impl Selector {
    /// Whether this selector may apply to `name`. An unresolved one may.
    pub fn may_select(&self, name: &str) -> bool {
        match self {
            Selector::Exact { name: n, .. } => n == name,
            Selector::Unresolved(_) => true,
        }
    }
}

/// One `@At` of an injector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Point {
    Head,
    Return,
    Tail,
    /// `INVOKE`, `INVOKE_ASSIGN` or `INVOKE_STRING`, with its literal target.
    Invoke(Option<String>),
    /// `FIELD`, with its literal target.
    Field(Option<String>),
    /// Any other injection point (`NEW`, `CONSTANT`, `LOAD`, `STORE`, `JUMP`, a
    /// custom point, or one with a `shift`/`by`/`slice` modifier).
    Other(String),
}

/// What kind of member this is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// An injector, by its annotation's simple name (`Inject`, `Redirect`,
    /// `ModifyArg`, `WrapOperation`, ...). A method whose annotation this module
    /// does not know has its own role and, right after it, a second summary with
    /// this one: the annotation's whole internal name, an unresolved selector
    /// and effects that say nothing was read ([`custom_injector`]).
    Injector(String),
    Overwrite,
    /// A method merged into the target under its own name (`@Unique`,
    /// `@Intrinsic` or unannotated).
    Merged,
    Accessor,
    Invoker,
    Shadow,
    /// The Mixin's constructor: its field initializers run in every target
    /// constructor.
    Initializer,
    /// The Mixin's static initializer, merged into the target's.
    StaticInitializer,
}

/// What the member's body and closure may do. See the module contract.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub writes: BTreeSet<FieldKey>,
    pub reads: BTreeSet<FieldKey>,
    pub calls: BTreeSet<CallKey>,
    /// Any `*astore` instruction.
    pub array_stores: bool,
    /// The walk stopped at its cap, or could not read code of the Mixin itself
    /// or of a class nested in it, which has the target's private access: the
    /// sets hold only what was read. The closure is then reflective and
    /// incomplete too.
    pub cut: bool,
    /// Mod classes whose static initializer the closure may run.
    pub initializes: BTreeSet<String>,
    /// Mod classes the closure instantiates. Their constructors are followed;
    /// their other methods are not (unless the class is nested in the Mixin,
    /// whose methods are all followed), and may run once the instance reaches
    /// game or JDK code (a listener, a callback). A consumer that needs every
    /// method that can run must require this to be empty.
    pub instances: BTreeSet<String>,
    /// Every way the closure can reach a field or method it does not name:
    /// reflection, method or var handles, `Unsafe`, field updaters, class
    /// loading, native code. See [`Effects::reflective`].
    pub reflection: BTreeSet<String>,
    /// Members of the reflection and handle packages the closure uses that
    /// reach nothing it does not name ([`HARMLESS_REFLECTION`] and the pinned
    /// bootstraps of [`Walk::dynamic`]), or only `public` fields, to read
    /// ([`lists_public_fields`]). Kept for diagnostics: they say nothing
    /// about completeness, which [`Effects::opaque`] alone answers.
    pub harmless_reflection: BTreeSet<String>,
    /// Why the closure is incomplete. Empty only when every path was followed.
    pub opaque: BTreeSet<String>,
}

impl Effects {
    pub fn complete(&self) -> bool {
        self.opaque.is_empty()
    }

    /// Whether the closure can reach a field or method it does not name, so
    /// [`Self::reads`], [`Self::writes`] and [`Self::calls`] do not bound it.
    /// One exception: a read of `public` fields it does not name leaves this
    /// false and the closure incomplete ([`lists_public_fields`]).
    pub fn reflective(&self) -> bool {
        !self.reflection.is_empty()
    }

    /// Whether the closure may store to a field named `name` with `descriptor`,
    /// under any owner. Owner-insensitive on purpose: a consumer asking about a
    /// field it protects should not depend on how a reference spelled its owner.
    /// A closure that was [`Self::cut`] may store to any.
    pub fn may_write(&self, name: &str, descriptor: &str) -> bool {
        self.cut
            || self
                .writes
                .iter()
                .any(|f| f.name == name && f.descriptor == descriptor)
    }

    /// Whether the closure names a method `name` (any owner or descriptor).
    pub fn may_call(&self, name: &str) -> bool {
        self.calls.iter().any(|c| c.name == name)
    }

    fn absorb(&mut self, other: &Effects) {
        self.writes.extend(other.writes.iter().cloned());
        self.reads.extend(other.reads.iter().cloned());
        self.calls.extend(other.calls.iter().cloned());
        self.array_stores |= other.array_stores;
        self.cut |= other.cut;
        self.initializes.extend(other.initializes.iter().cloned());
        self.instances.extend(other.instances.iter().cloned());
        self.reflection.extend(other.reflection.iter().cloned());
        self.harmless_reflection
            .extend(other.harmless_reflection.iter().cloned());
        self.opaque.extend(other.opaque.iter().cloned());
    }

    /// Record code that was not read; `merged` when it is the Mixin's own or
    /// that of a class nested in it.
    fn unread(&mut self, merged: bool, why: String) {
        if merged {
            self.reflection.insert(why.clone());
            self.cut = true;
        }
        self.opaque.insert(why);
    }
}

/// One declared method of a Mixin class.
#[derive(Clone, Debug)]
pub struct MemberSummary {
    pub name: String,
    pub descriptor: String,
    pub access: u16,
    pub role: Role,
    pub selectors: Vec<Selector>,
    pub points: Vec<Point>,
    pub cancellable: bool,
    pub effects: Effects,
}

impl MemberSummary {
    /// Whether this stands for what an annotation nobody here knows may make of the member
    /// ([`custom_injector`]).
    pub(crate) fn of_unknown_injector(&self) -> bool {
        matches!(&self.role, Role::Injector(name) if name.contains('/'))
    }
}

/// One selected Mixin class. See the module contract.
#[derive(Clone, Debug)]
pub struct MixinSummary {
    pub mixin: String,
    pub targets: Vec<String>,
    pub interfaces: Vec<String>,
    /// Fields the Mixin adds (neither `@Shadow` nor inherited).
    pub added_fields: Vec<(String, String)>,
    /// `@Shadow @Mutable` fields and `@Mutable` accessors: target fields made
    /// non-final for every class.
    pub mutable: Vec<(String, String)>,
    pub members: Vec<MemberSummary>,
    /// Why the class as a whole could not be read. Every member is then absent.
    pub opaque: Option<String>,
}

impl MixinSummary {
    /// Every member's effects, merged, for consumers that need a property of
    /// the whole Mixin. Includes the class-level reason, if any.
    pub fn all_effects(&self) -> Effects {
        let mut all = Effects::default();
        for member in &self.members {
            all.absorb(&member.effects);
        }
        if let Some(reason) = &self.opaque {
            all.opaque.insert(reason.clone());
        }
        all
    }

    /// Whether, woven into a target, this Mixin leaves every static field
    /// the target declares holding what the target's own static initializer
    /// stores, and leaves `getstatic` resolution through the target as
    /// declared. Consumers that read a vanilla static as the game declares
    /// it (property aliases, P1b's static answers) ask this of every Mixin
    /// the runtime selected for the class ([`crate::runtime::Runtime`]'s
    /// `selected_mixins_targeting`).
    ///
    /// `reach` says which of the target's own methods its `<clinit>` runs
    /// (directly, through javac lambdas, or transitively) and whether it
    /// instantiates the target. Decaf has no game bytecode at run time, so
    /// a consumer pins it from javap for a game class, as with
    /// [`StoreFact`]. A consumer without the fact must not call this: it
    /// must treat any selected Mixin as changing the statics. Methods of
    /// *other* classes the initializer calls (`EnumProperty.create`, say)
    /// are the consumer's to check, through the Mixins selected for them.
    ///
    /// The JVM lets a `final` static be stored only by its class's
    /// `<clinit>` (JVMS 6.5 `putstatic`, enforced for class files from 53),
    /// so a woven Mixin can change what one holds only through:
    ///
    /// * a `@Mutable` shadow or accessor (any entry in [`Self::mutable`]);
    /// * a member that may select `<clinit>` or a method `reach` names: an
    ///   injector there, an `@Overwrite`, or a merged method with the same
    ///   name and descriptor, which Mixin merges as an implicit overwrite
    ///   (`MixinApplicatorStandard.mergeMethod`) unless the config demands
    ///   `@Overwrite`. A `@Unique` one is refused too (conservative). An
    ///   unresolved selector may select anything;
    /// * when `reach.instantiates`, a member that may select `<init>` (its
    ///   field initializers included);
    /// * its own static initializer, merged into the target's, when it
    ///   stores a target field or is not fully known;
    /// * any member whose closure was not read to its end;
    /// * any member storing a target field, however the owner is spelled
    ///   (a non-final static is writable), or storing into an array while
    ///   reading a target field (a static array's contents), or whose merged
    ///   code was not all read.
    ///
    /// Resolution (JVMS 5.4.3.2: the class's own fields, then its
    /// superinterfaces, then its superclass) changes when the Mixin adds a
    /// field, or adds an interface that is not a linked leaf interface
    /// without fields. `lookup` resolves those interfaces. An unreadable
    /// summary keeps nothing. Reflection and `Unsafe` from code that runs
    /// later are the global hazard any mod code is, not a property of the
    /// Mixin.
    pub fn keeps_declared_statics(&self, lookup: &Lookup<'_>, reach: &ClinitReach) -> bool {
        self.keeps_declared_statics_past(lookup, reach, &|_| false)
    }

    /// [`Self::keeps_declared_statics`] for a consumer that has read the code
    /// behind some target field reads: `apart` answers whether every read of
    /// that field is proved to hand no array store its array. It settles only
    /// that one condition. Every other one, and every other read, stays.
    pub(crate) fn keeps_declared_statics_past(
        &self,
        lookup: &Lookup<'_>,
        reach: &ClinitReach,
        apart: &dyn Fn(&FieldKey) -> bool,
    ) -> bool {
        if self.opaque.is_some() || !self.mutable.is_empty() || !self.added_fields.is_empty() {
            return false;
        }
        let target_field = |field: &FieldKey| match &field.owner {
            Owner::Target => true,
            Owner::Class(owner) => self.targets.iter().any(|t| t == owner),
        };
        let selects = |selector: &Selector, name: &str, descriptor: &str| match selector {
            Selector::Exact {
                name: n,
                descriptor: d,
            } => n == name && d.as_deref().is_none_or(|d| d == descriptor),
            Selector::Unresolved(_) => true,
        };
        let members = self.members.iter().all(|member| {
            let effects = &member.effects;
            // A store in code left unread is one it did not see.
            if effects.cut
                || effects.writes.iter().any(target_field)
                || (effects.array_stores
                    && effects.reads.iter().any(|f| target_field(f) && !apart(f)))
            {
                return false;
            }
            match member.role {
                // Its summary names `<clinit>` because that is where it is
                // merged: judged by its body, not its selector.
                Role::StaticInitializer => return effects.complete() && !effects.reflective(),
                // These stand for target members; they replace nothing.
                Role::Shadow | Role::Accessor | Role::Invoker => return true,
                _ => {}
            }
            !member.selectors.iter().any(|s| {
                s.may_select("<clinit>")
                    || (reach.instantiates && s.may_select("<init>"))
                    || reach
                        .methods
                        .iter()
                        .any(|(name, descriptor)| selects(s, name, descriptor))
            })
        });
        members
            && self.interfaces.iter().all(|name| {
                lookup(name).is_some_and(|file| {
                    file.name == *name
                        && file
                            .access_flags()
                            .is_some_and(|access| access & 0x0200 != 0)
                        && file.fields.is_empty()
                        && file.meta.interfaces.is_empty()
                })
            })
    }
}

/// What a target's `<clinit>` runs of the target itself: for
/// [`MixinSummary::keeps_declared_statics`]. Pin it from javap for a game
/// class; [`ClinitReach::of_class`] gives a conservative one for a class
/// whose bytecode Decaf holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClinitReach {
    /// `(name, descriptor)` of every target method the initializer may run.
    pub methods: Vec<(String, String)>,
    /// Whether the initializer may construct the target.
    pub instantiates: bool,
}

impl ClinitReach {
    /// A pinned fact.
    pub fn pinned(methods: &[(&str, &str)], instantiates: bool) -> Self {
        Self {
            methods: methods
                .iter()
                .map(|&(n, d)| (n.to_owned(), d.to_owned()))
                .collect(),
            instantiates,
        }
    }

    /// Every method `file` declares, and construction: a superset of what
    /// its initializer can reach, without reading the code.
    pub fn of_class(file: &ClassFile) -> Self {
        Self {
            methods: file
                .methods
                .iter()
                .map(|m| (m.name.to_string(), m.descriptor.to_string()))
                .collect(),
            instantiates: true,
        }
    }
}

/// Where an injection runs relative to one store in a game method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Before,
    After,
    /// Both, either, or not decidable from the facts.
    Unknown,
    /// The handler does not run during the stored method at all.
    Outside,
}

/// A store of one field in one game method, with the methods that method
/// invokes and their bytecode offsets. Pin these from javap of the real class.
#[derive(Clone, Copy, Debug)]
pub struct StoreFact {
    pub method: &'static str,
    pub descriptor: &'static str,
    pub offset: u32,
    /// `(name, offset)` of every method invoked from `method`, in order.
    pub invokes: &'static [(&'static str, u32)],
}

/// Place one (selector, point) pair of a handler relative to `fact`.
pub fn order(selector: &Selector, point: &Point, fact: &StoreFact) -> Order {
    let classify = |offsets: &mut dyn Iterator<Item = u32>| {
        let (mut before, mut after, mut any) = (false, false, false);
        for at in offsets {
            any = true;
            before |= at < fact.offset;
            after |= at > fact.offset;
        }
        match (any, before, after) {
            (true, true, false) => Order::Before,
            (true, false, true) => Order::After,
            _ => Order::Unknown,
        }
    };
    let Selector::Exact { name, descriptor } = selector else {
        return Order::Unknown;
    };
    if name == fact.method {
        if descriptor.as_deref().is_some_and(|d| d != fact.descriptor) {
            return Order::Outside;
        }
        return match point {
            Point::Head if fact.offset > 0 => Order::Before,
            Point::Return | Point::Tail => Order::After,
            Point::Invoke(Some(target)) => {
                let callee = invoke_target_name(target);
                classify(
                    &mut fact
                        .invokes
                        .iter()
                        .filter(|(n, _)| Some(*n) == callee)
                        .map(|(_, at)| *at),
                )
            }
            _ => Order::Unknown,
        };
    }
    let mut called = fact
        .invokes
        .iter()
        .filter(|(n, _)| n == name)
        .map(|(_, at)| *at)
        .peekable();
    if called.peek().is_none() {
        return Order::Outside;
    }
    classify(&mut called)
}

/// The method name of a literal `INVOKE` target such as `Lowner;name(desc)ret`.
pub(crate) fn invoke_target_name(target: &str) -> Option<&str> {
    let after = target.split_once(';').map_or(target, |(_, rest)| rest);
    let name = after.split('(').next()?;
    (!name.is_empty() && !target.contains('*')).then_some(name)
}

type Lookup<'a> = dyn Fn(&str) -> Option<&'a ClassFile> + 'a;

/// A second, bounded walk for a consumer that can justify specific reflective
/// operations only when it also knows *where* each one occurs. The ordinary
/// summary, its budget and its persistent encoding stay unchanged.
#[derive(Clone, Default)]
pub(crate) struct ReflectionSites(pub BTreeMap<(String, String), BTreeSet<String>>);

type SummaryEntry = (
    Vec<(String, Option<ClassFile>)>,
    Arc<MixinSummary>,
    Arc<ReflectionSites>,
);
type SummaryCache = std::cell::RefCell<BTreeMap<String, SummaryEntry>>;

thread_local! {
    /// Mixins whose summary is being built on this thread, so two Mixins that
    /// call into each other end incomplete instead of recursing.
    static BUILDING: std::cell::RefCell<BTreeSet<String>> = const { std::cell::RefCell::new(BTreeSet::new()) };
    static CACHE: SummaryCache = const { std::cell::RefCell::new(BTreeMap::new()) };
    static TRACED: SummaryCache = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn same(a: Option<&ClassFile>, b: Option<&ClassFile>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(&a.0, &b.0),
        (None, None) => true,
        _ => false,
    }
}

/// Summarize one Mixin class. `lookup` resolves mod and Mixin classes by
/// internal name; game and JDK classes are never asked for.
pub fn summarize<'a>(mixin: &str, lookup: &Lookup<'a>) -> Arc<MixinSummary> {
    cached_summary(mixin, lookup, false).0
}

/// Include the class and method of each reflective operation. Keep every
/// reflection flag and still report a cut at the ordinary full walk limit.
/// A consumer must reject cuts, unreadable Mixins and unaccounted operations.
pub(crate) fn trace_reflection<'a>(
    mixin: &str,
    lookup: &Lookup<'a>,
) -> (Arc<MixinSummary>, Arc<ReflectionSites>) {
    cached_summary(mixin, lookup, true)
}

fn cached_summary<'a>(
    mixin: &str,
    lookup: &Lookup<'a>,
    trace: bool,
) -> (Arc<MixinSummary>, Arc<ReflectionSites>) {
    let table = if trace { &TRACED } else { &CACHE };
    let cached = table.with(|cache| {
        let cache = cache.borrow();
        let (read, summary, sites) = cache.get(mixin)?;
        read.iter()
            .all(|(name, file)| same(lookup(name), file.as_ref()))
            .then(|| (Arc::clone(summary), Arc::clone(sites)))
    });
    if let Some(summary) = cached {
        return summary;
    }
    if !BUILDING.with(|b| b.borrow_mut().insert(mixin.to_owned())) {
        return (
            Arc::new(MixinSummary {
                mixin: mixin.to_owned(),
                targets: Vec::new(),
                interfaces: Vec::new(),
                added_fields: Vec::new(),
                mutable: Vec::new(),
                members: Vec::new(),
                opaque: Some(format!("recursive reference to mixin {mixin}")),
            }),
            Arc::default(),
        );
    }
    let mut walk = Walk {
        sites: trace.then(ReflectionSites::default),
        lookup,
        read: BTreeMap::new(),
        shadows: BTreeSet::new(),
        merged: BTreeMap::new(),
    };
    let summary = Arc::new(walk.mixin(mixin));
    BUILDING.with(|b| b.borrow_mut().remove(mixin));
    let read = walk.read.into_iter().collect();
    let sites = Arc::new(walk.sites.unwrap_or_default());
    table.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 4096 {
            cache.clear();
        }
        cache.insert(
            mixin.to_owned(),
            (read, Arc::clone(&summary), Arc::clone(&sites)),
        );
    });
    (summary, sites)
}

struct Walk<'l, 'a> {
    sites: Option<ReflectionSites>,
    lookup: &'l Lookup<'a>,
    /// Every class asked for, with the answer, for the cache check.
    read: BTreeMap<String, Option<ClassFile>>,
    /// The summarized Mixin's `@Shadow` methods: calls to them are calls to
    /// the target's own member, never into the Mixin's placeholder body.
    shadows: BTreeSet<(String, String)>,
    /// [`Self::merged_code`] by class: the answer reads the class's attributes.
    merged: BTreeMap<String, bool>,
}

fn strings(value: Option<&AnnotationValue>) -> Option<Vec<String>> {
    match value? {
        AnnotationValue::String(s) => Some(vec![s.to_string()]),
        AnnotationValue::Array(items) => items
            .iter()
            .map(|v| match v {
                AnnotationValue::String(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn selector(raw: &str) -> Selector {
    let (name, descriptor) = match raw.find('(') {
        Some(i) => (&raw[..i], Some(raw[i..].to_owned())),
        None => (raw, None),
    };
    // Qualified (`Lowner;name`), wildcard, regex or remapped forms stay
    // unresolved. Only plain Java identifiers and the two special names pass.
    // The name is checked, not the descriptor, whose `L...;` always has `;`
    // and `/`. A qualified selector keeps them in its name part.
    if name.is_empty()
        || name.contains(['*', '{', '}', '@', '|', ';', '/', ' '])
        || descriptor
            .as_deref()
            .is_some_and(|d| d.contains(['*', '{', '}', '@', '|', ' ']))
        || !(matches!(name, "<init>" | "<clinit>")
            || name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')))
    {
        return Selector::Unresolved(raw.to_owned());
    }
    Selector::Exact {
        name: name.to_owned(),
        descriptor,
    }
}

fn point(at: &Annotation) -> Point {
    let value = strings(at.values.get("value"))
        .and_then(|v| v.into_iter().next())
        .unwrap_or_default();
    let target = strings(at.values.get("target")).and_then(|v| v.into_iter().next());
    // A shift, offset, ordinal-free slice or custom argument moves the point.
    let modified = at
        .values
        .keys()
        .any(|k| !matches!(k, "value" | "target" | "ordinal" | "opcode" | "remap"));
    if modified {
        return Point::Other(value);
    }
    match value.as_str() {
        "HEAD" => Point::Head,
        "RETURN" => Point::Return,
        "TAIL" => Point::Tail,
        "INVOKE" | "INVOKE_ASSIGN" | "INVOKE_STRING" => Point::Invoke(target),
        "FIELD" => Point::Field(target),
        _ => Point::Other(value),
    }
}

fn points(value: Option<&AnnotationValue>) -> Option<Vec<Point>> {
    match value? {
        AnnotationValue::Annotation(a) if a.descriptor.as_str() == AT => Some(vec![point(a)]),
        AnnotationValue::Array(items) => items
            .iter()
            .map(|v| match v {
                AnnotationValue::Annotation(a) if a.descriptor.as_str() == AT => Some(point(a)),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// `getFoo`/`isFoo`/`setFoo` → `foo`; `callFoo`/`invokeFoo` → `foo`.
fn derived_name(method: &str, prefixes: &[&str]) -> Option<String> {
    for prefix in prefixes {
        if let Some(rest) = method.strip_prefix(prefix)
            && let Some(first) = rest.chars().next()
        {
            return Some(first.to_lowercase().chain(rest.chars().skip(1)).collect());
        }
    }
    None
}

fn tagged(tags: &[Annotation], descriptor: &str) -> bool {
    tags.iter().any(|a| a.descriptor.as_str() == descriptor)
}

/// A CLASS-retained @Implements adds the interface even when the Mixin
/// declares no prefixed methods. Keep both facts from the same annotation.
#[derive(Debug, Clone)]
struct SoftInterface {
    name: String,
    prefix: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SoftImplements(Option<Box<[SoftInterface]>>);

impl Default for SoftImplements {
    fn default() -> Self {
        Self(Some(Box::default()))
    }
}

impl SoftImplements {
    pub(crate) fn unreadable(&mut self) {
        self.0 = None;
    }

    /// MixinInfo.State.readImplementations reads the invisible table only.
    /// InterfaceInfo requires a prefix of at least two characters ending in '$'.
    pub(crate) fn observe(&mut self, annotation: &Annotation) {
        if annotation.descriptor != IMPLEMENTS {
            return;
        }
        let Some(AnnotationValue::Array(items)) = annotation.values.get("value") else {
            self.unreadable();
            return;
        };
        if !matches!(self.0.as_deref(), Some([])) {
            self.unreadable();
            return;
        }
        self.0 = items
            .iter()
            .map(|item| {
                let AnnotationValue::Annotation(tag) = item else {
                    return None;
                };
                let AnnotationValue::String(desc) = tag.values.get("iface")? else {
                    return None;
                };
                let AnnotationValue::String(prefix) = tag.values.get("prefix")? else {
                    return None;
                };
                let name = desc.strip_prefix('L')?.strip_suffix(';')?;
                if tag.descriptor != INTERFACE
                    || !prefix.ends_with('$')
                    || prefix.len() < 2
                    || name.contains(['[', ';', '.'])
                    || name.split('/').any(str::is_empty)
                {
                    return None;
                }
                Some(SoftInterface {
                    name: name.to_owned(),
                    prefix: prefix.to_string(),
                })
            })
            .collect();
    }

    pub(crate) fn interfaces(&self) -> Option<impl ExactSizeIterator<Item = &str>> {
        Some(self.0.as_ref()?.iter().map(|i| i.name.as_str()))
    }

    /// The target methods the merged method `name` replaces besides its own
    /// name's.
    pub(crate) fn selectors(&self, name: &str, descriptor: &str) -> Vec<Selector> {
        let Some(interfaces) = &self.0 else {
            return vec![Selector::Unresolved("unreadable @Implements".into())];
        };
        interfaces
            .iter()
            .filter_map(|i| name.strip_prefix(i.prefix.as_str()))
            .map(|name| Selector::Exact {
                name: name.to_owned(),
                descriptor: Some(descriptor.to_owned()),
            })
            .collect()
    }
}

fn injector_name(descriptor: &str) -> Option<&str> {
    let inner = descriptor.strip_prefix('L')?.strip_suffix(';')?;
    if inner.starts_with("org/spongepowered/asm/mixin/injection/")
        || inner.starts_with("com/llamalad7/mixinextras/injector/")
    {
        let simple = inner.rsplit('/').next()?;
        (!matches!(simple, "At" | "Desc" | "Slice" | "Coerce" | "Group")).then_some(simple)
    } else {
        None
    }
}

/// Method annotations that are no injector and change nothing of how Mixin applies the method,
/// besides Mixin's own (everything under [`MIXIN_PACKAGE`] that [`injector_name`] does not name).
const PLAIN_ANNOTATIONS: &[&str] = &[
    "Lcom/google/errorprone/annotations/CanIgnoreReturnValue;",
    "Lcom/google/errorprone/annotations/Keep;",
    "Lcom/llamalad7/mixinextras/expression/Definition;",
    "Lcom/llamalad7/mixinextras/expression/Definitions;",
    "Lcom/llamalad7/mixinextras/expression/Expression;",
    "Lcom/llamalad7/mixinextras/expression/Expressions;",
    "Ljava/lang/Deprecated;",
    "Ljava/lang/SafeVarargs;",
    "Ljavax/annotation/CheckForNull;",
    "Ljavax/annotation/Nonnull;",
    "Ljavax/annotation/Nullable;",
    "Ljavax/annotation/ParametersAreNonnullByDefault;",
    "Lnet/fabricmc/api/Environment;",
    "Lorg/jspecify/annotations/NullMarked;",
    "Lorg/jspecify/annotations/NullUnmarked;",
];

const MIXIN_PACKAGE: &str = "Lorg/spongepowered/asm/mixin/";

/// The annotation, by internal name, that may make a method of a Mixin an injector no table here
/// knows. A mod can register an injector of its own (sponge-mixin 0.17.5,
/// `InjectionInfo.register`), and what its annotation selects is then its own affair, so every
/// unknown one counts. Mixin looks for injectors among a method's runtime-visible annotations
/// only (`InjectionInfo.getInjectorAnnotation`), and refuses a method with two of them, so the
/// unknown one beside a known injector is no second injector.
pub(crate) fn unknown_injector(method: &crate::runtime::Method) -> Option<&str> {
    let visible = || method.annotations.iter().map(|a| a.descriptor.as_str());
    if visible().any(|d| injector_name(d).is_some()) {
        return None;
    }
    visible()
        .find(|d| !d.starts_with(MIXIN_PACKAGE) && !PLAIN_ANNOTATIONS.contains(d))
        .map(|d| {
            d.strip_prefix('L')
                .and_then(|d| d.strip_suffix(';'))
                .unwrap_or(d)
        })
}

/// `member` as the injector its unknown annotation `name` may make of it. Mixin takes a method
/// for an injector before it looks for any other role, but only a registered annotation makes it
/// one, so this stands beside the member's own role and not in its place. Nothing says where the
/// injector goes or what code it puts there: it may select any method, at any point, and its
/// effects are those of code that was not read.
fn custom_injector(member: &MemberSummary, name: &str) -> MemberSummary {
    let mut custom = member.clone();
    // The whole name, which no consumer takes for one of Mixin's own.
    custom.role = Role::Injector(name.to_owned());
    custom.selectors = vec![Selector::Unresolved(format!("@{name}"))];
    custom.points = vec![Point::Other(format!("@{name}"))];
    custom.cancellable = true;
    custom
        .effects
        .unread(true, format!("unknown injector @{name}"));
    custom
}

fn game(owner: &str) -> bool {
    owner.starts_with("net/minecraft/") || owner.starts_with("com/mojang/")
}

fn jdk(owner: &str) -> bool {
    owner.starts_with("java/")
        || owner.starts_with("javax/")
        || owner.starts_with("jdk/")
        || owner.starts_with("sun/")
        || owner.starts_with("com/sun/")
}

/// The JDK types whose methods run the code of whoever made the object: a lambda, a method
/// reference or a mod's own class (`Runnable.run`, `Function.apply`, `Comparator.compare`).
fn callback_type(class: &str) -> bool {
    class.starts_with("java/util/function/")
        || matches!(
            class,
            "java/lang/Runnable" | "java/util/concurrent/Callable" | "java/util/Comparator"
        )
}

/// [`callback_type`] of a field descriptor.
fn callback_descriptor(descriptor: &str) -> bool {
    descriptor
        .strip_prefix('L')
        .and_then(|name| name.strip_suffix(';'))
        .is_some_and(callback_type)
}

/// Why the JDK call `callee` may run code the walk did not read, or `None`. Code that was read is
/// in the closure already: a lambda or method reference made in the closure is followed where it
/// is made ([`Walk::dynamic`]). What the JDK runs is a different object when
/// - the call is an instance method of a [`callback_type`] (`run`, `apply`, `get`, `accept`,
///   `test`, `compare`): its receiver may be a lambda a mod made in `preLaunch` and stored in a
///   field, or an object of a mod's class, which the walk cannot see; or
/// - the call is handed a [`callback_type`] argument that is not the one lambda the instruction
///   before it made (`fresh`).
///
/// Other JDK calls that can end in mod code (`hashCode`, `equals`, `toString` and `compareTo` of
/// a mod's object a collection or a string builder is given, an iterator, a thread's body) are
/// what [`Effects::instances`] is for, and are not asked here.
fn unread_callback(
    op: u8,
    callee: &crate::runtime::MethodRef,
    fresh: impl FnOnce() -> bool,
) -> Option<String> {
    const INVOKEVIRTUAL: u8 = 0xb6;
    const INVOKEINTERFACE: u8 = 0xb9;
    if !jdk(&callee.owner) {
        return None;
    }
    let receiver = matches!(op, INVOKEVIRTUAL | INVOKEINTERFACE) && callback_type(&callee.owner);
    let handed = crate::runtime::descriptor_arguments(&callee.descriptor)
        .iter()
        .any(|argument| callback_descriptor(argument));
    if receiver || handed && !fresh() {
        Some(format!(
            "{}#{} may run code the walk did not read",
            callee.owner, callee.name
        ))
    } else {
        None
    }
}

/// Whether the one callback `descriptor` takes is its last argument, and the instruction at
/// `before` (just before the call at `pc`) is the `invokedynamic` that made it.
fn last_argument_is_fresh_lambda(
    file: &ClassFile,
    code: &[u8],
    pc: usize,
    descriptor: &str,
) -> bool {
    let arguments = crate::runtime::descriptor_arguments(descriptor);
    let handed = arguments
        .iter()
        .filter(|argument| callback_descriptor(argument))
        .count();
    if handed != 1
        || !arguments
            .last()
            .is_some_and(|last| callback_descriptor(last))
    {
        return false;
    }
    let mut before = None;
    let mut at = 0;
    while at < pc {
        before = Some(at);
        let Some(len) = crate::runtime::reference_identity::instruction_length(code, at) else {
            return false;
        };
        at += len;
    }
    let Some(before) = before.filter(|before| code[*before] == 0xba) else {
        return false;
    };
    code.get(before + 1..before + 3)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .and_then(|index| file.invoke_dynamic_descriptor(index).ok())
        .is_some_and(|site| callback_descriptor(crate::runtime::return_desc(&site)))
}

/// The members [`reflective`] would flag that reach no field and no method:
/// `(owner, name, descriptor)`, each read from the JDK 25 source. Pinned
/// exactly, so an overload or a new member stays flagged.
///
/// * `Array.newInstance` (both): `newArray`/`multiNewArray` allocate an array
///   of the given component type. No constructor or initializer runs (JVMS 5.5:
///   creating an array does not initialize its component class), and no existing
///   object is read or written.
/// * `Array.getLength`: the length of the array it is handed.
///
/// `Array.set*` is not here: it stores into an array the summary would then
/// have to report as [`Effects::array_stores`].
const HARMLESS_REFLECTION: &[(&str, &str, &str)] = &[
    (
        "java/lang/reflect/Array",
        "newInstance",
        "(Ljava/lang/Class;I)Ljava/lang/Object;",
    ),
    (
        "java/lang/reflect/Array",
        "newInstance",
        "(Ljava/lang/Class;[I)Ljava/lang/Object;",
    ),
    (
        "java/lang/reflect/Array",
        "getLength",
        "(Ljava/lang/Object;)I",
    ),
];

fn harmless_reflection(callee: &crate::runtime::MethodRef) -> bool {
    HARMLESS_REFLECTION
        .iter()
        .any(|&(o, n, d)| o == callee.owner && n == callee.name && d == callee.descriptor)
}

/// What a method that lists a class's public fields ([`lists_public_fields`]) does with
/// them: `(owner, name, descriptor)`, JDK 25 source. `getFields` answers only `public`
/// members; the metadata getters read the `Field` object itself; `get` reads the field.
const PUBLIC_FIELD_READS: &[(&str, &str, &str)] = &[
    (
        "java/lang/Class",
        "getFields",
        "()[Ljava/lang/reflect/Field;",
    ),
    (FIELD, "getName", "()Ljava/lang/String;"),
    (FIELD, "getType", "()Ljava/lang/Class;"),
    (FIELD, "getModifiers", "()I"),
    (FIELD, "get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
    ("java/lang/reflect/Modifier", "isPublic", "(I)Z"),
    ("java/lang/reflect/Modifier", "isStatic", "(I)Z"),
    ("java/lang/reflect/Modifier", "isFinal", "(I)Z"),
];

const FIELD: &str = "java/lang/reflect/Field";

/// Feed every policy constant of this module into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"mixin_handlers-v4");
    for name in PLAIN_ANNOTATIONS {
        sink(name.as_bytes());
    }
    sink(&(MAX_CLOSURE as u64).to_be_bytes());
    sink(&(MAX_REFLECTIVE_CLOSURE as u64).to_be_bytes());
    for &(owner, name, desc) in HARMLESS_REFLECTION {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(desc.as_bytes());
    }
    for &(owner, name, desc) in PUBLIC_FIELD_READS {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(desc.as_bytes());
    }
}

fn public_field_read(callee: &crate::runtime::MethodRef) -> bool {
    PUBLIC_FIELD_READS
        .iter()
        .any(|&(o, n, d)| o == callee.owner && n == callee.name && d == callee.descriptor)
}

/// Whether every `Field` `method` can hold came from its own `Class.getFields()` calls, so
/// each is a `public` field: a constant-holder scan (wover's `WoverCodecs$Names.of`). Reading
/// one gives the code nothing a plain `getfield` anywhere in the pack could not, whatever
/// class it is merged into: no private or `protected` state, and no store.
///
/// The method may take no `Field`, read none from a field, be answered one by any other call,
/// cast to one or make an array of them, and the `getFields` array must stay in the method and
/// be stored into by nobody ([`crate::runtime::array_alias::kept_local`]): the verifier lets a `Field`
/// into the method in no other way (JVMS 4.10.1).
fn lists_public_fields(file: &ClassFile, method: &crate::runtime::Method) -> bool {
    let holds = |text: &str| text.contains(FIELD);
    let Some(code) = method.code.as_deref() else {
        return false;
    };
    if crate::runtime::descriptor_arguments(&method.descriptor)
        .iter()
        .any(|a| holds(a))
    {
        return false;
    }
    let lister = |m: &crate::runtime::MethodRef| m.owner == "java/lang/Class" && m.name == "getFields";
    let mut pc = 0;
    while pc < code.len() {
        let Some(len) = crate::runtime::reference_identity::instruction_length(code, pc) else {
            return false;
        };
        let index = || Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
        let brings_one = match code[pc] {
            0xb2 | 0xb4 => index()
                .and_then(|i| file.field_ref_cached(i).ok())
                .is_none_or(|f| holds(&f.descriptor)),
            0xb6..=0xb9 => index()
                .and_then(|i| file.method_site(i).ok())
                .is_none_or(|s| {
                    holds(crate::runtime::return_desc(&s.method.descriptor)) && !lister(&s.method)
                }),
            0xba => index()
                .and_then(|i| file.invoke_dynamic_descriptor(i).ok())
                .is_none_or(|d| holds(crate::runtime::return_desc(&d))),
            // checkcast, anewarray, multianewarray.
            0xc0 | 0xbd | 0xc5 => index()
                .and_then(|i| crate::runtime::class_name(&file.pool, i).ok())
                .is_none_or(|c| holds(&c)),
            _ => false,
        };
        if brings_one {
            return false;
        }
        pc += len;
    }
    crate::runtime::array_alias::kept_local(file, method, &lister)
}

const SWITCH_BOOTSTRAPS: &str = "java/lang/runtime/SwitchBootstraps";
const OBJECT_METHODS: &str = "java/lang/runtime/ObjectMethods";

/// JDK members that reach reflection, handles, `Unsafe`, field updaters, class
/// loading or native libraries, less [`HARMLESS_REFLECTION`]. The consumer
/// decides what they mean for its state.
fn reflective(owner: &str, name: &str) -> bool {
    owner.starts_with("java/lang/reflect/")
        // `newUpdater(Class, ..., String)` reaches a volatile field by name.
        || (owner.starts_with("java/util/concurrent/atomic/") && owner.ends_with("FieldUpdater"))
        || owner.starts_with("java/lang/invoke/")
        || owner.starts_with("jdk/internal/")
        || owner.starts_with("sun/")
        || owner == "java/lang/ClassLoader"
        || owner.ends_with("/Unsafe")
        || (owner == "java/lang/Class"
            && matches!(
                name,
                "forName"
                    | "newInstance"
                    | "getField"
                    | "getFields"
                    | "getDeclaredField"
                    | "getDeclaredFields"
                    | "getMethod"
                    | "getMethods"
                    | "getDeclaredMethod"
                    | "getDeclaredMethods"
                    | "getConstructor"
                    | "getConstructors"
                    | "getDeclaredConstructor"
                    | "getDeclaredConstructors"
                    | "getRecordComponents"
            ))
        || (matches!(owner, "java/lang/System" | "java/lang/Runtime")
            && matches!(name, "load" | "loadLibrary"))
}

/// One method to walk: class, name, descriptor, and whether it is in the
/// Mixin itself (owners naming it map to [`Owner::Target`]).
type Work = (String, String, String);

/// Whether `class` is the Mixin or named as a class nested in it
/// ([`Walk::merged_code`]): all there is to go by for one that cannot be read.
fn merged_name(mixin: &str, class: &str) -> bool {
    class
        .strip_prefix(mixin)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('$'))
}

impl Walk<'_, '_> {
    fn class(&mut self, name: &str) -> Option<ClassFile> {
        let file = (self.lookup)(name).cloned();
        self.read.insert(name.to_owned(), file.clone());
        file
    }

    fn mixin(&mut self, mixin: &str) -> MixinSummary {
        let mut summary = MixinSummary {
            mixin: mixin.to_owned(),
            targets: Vec::new(),
            interfaces: Vec::new(),
            added_fields: Vec::new(),
            mutable: Vec::new(),
            members: Vec::new(),
            opaque: None,
        };
        let Some(file) = self.class(mixin) else {
            summary.opaque = Some(format!("unresolved mixin {mixin}"));
            return summary;
        };
        let Some(tag) = file
            .annotations
            .iter()
            .find(|a| a.descriptor.as_str() == MIXIN)
        else {
            summary.opaque = Some(format!("{mixin} has no @Mixin"));
            return summary;
        };
        summary.targets = crate::runtime::mixin_target_owners(tag);
        summary.interfaces = file.meta.interfaces.clone();
        let Ok((fields, methods)) = member_annotation_values(&file) else {
            summary.opaque = Some(format!("unreadable member annotations in {mixin}"));
            return summary;
        };
        let soft = &file.meta.soft_implements;
        let has = |tags: Option<&Vec<Annotation>>, d: &str| {
            tags.is_some_and(|t| t.iter().any(|a| a.descriptor.as_str() == d))
        };
        for field in &file.fields {
            let tags = fields.get(&format!("{}|{}", field.name, field.descriptor));
            let key = (field.name.to_string(), field.descriptor.to_string());
            if has(tags, SHADOW) {
                if has(tags, MUTABLE) {
                    summary.mutable.push(key);
                }
            } else {
                summary.added_fields.push(key);
            }
        }
        for method in &file.methods {
            if methods
                .get(&format!("{}|{}", method.name, method.descriptor))
                .is_some_and(|tags| tagged(tags, SHADOW))
            {
                self.shadows
                    .insert((method.name.to_string(), method.descriptor.to_string()));
            }
        }
        for method in &file.methods {
            let tags = methods
                .get(&format!("{}|{}", method.name, method.descriptor))
                .map_or(&[][..], Vec::as_slice);
            let mut member = MemberSummary {
                name: method.name.to_string(),
                descriptor: method.descriptor.to_string(),
                access: method.access,
                role: Role::Merged,
                selectors: Vec::new(),
                points: Vec::new(),
                cancellable: false,
                effects: Effects::default(),
            };
            let own = Selector::Exact {
                name: member.name.clone(),
                descriptor: Some(member.descriptor.clone()),
            };
            let mut unreadable = None;
            if method.name.as_str() == "<init>" {
                member.role = Role::Initializer;
                member.selectors.push(selector("<init>"));
            } else if method.name.as_str() == "<clinit>" {
                member.role = Role::StaticInitializer;
                member.selectors.push(selector("<clinit>"));
            } else if let Some(tag) = tags.iter().find(|a| injector_name(&a.descriptor).is_some()) {
                member.role = Role::Injector(injector_name(&tag.descriptor).unwrap().to_owned());
                if tag.values.contains_key("target") {
                    member
                        .selectors
                        .push(Selector::Unresolved("@Desc target".into()));
                }
                match strings(tag.values.get("method")) {
                    Some(names) => member.selectors.extend(names.iter().map(|n| selector(n))),
                    None if !tag.values.contains_key("target") => {
                        unreadable = Some("injector without a method selector");
                    }
                    None => {}
                }
                match tag.values.get("at") {
                    None => {}
                    value => match points(value) {
                        Some(found) => member.points = found,
                        None => unreadable = Some("unreadable @At"),
                    },
                }
                member.cancellable = matches!(
                    tag.values.get("cancellable"),
                    Some(AnnotationValue::Bool(true))
                );
                if tag.values.contains_key("slice") {
                    member.points.push(Point::Other("slice".into()));
                }
            } else if tagged(tags, OVERWRITE) {
                member.role = Role::Overwrite;
                member.selectors.push(own);
                member
                    .selectors
                    .extend(soft.selectors(&method.name, &method.descriptor));
            } else if let Some(tag) = tags
                .iter()
                .find(|a| matches!(a.descriptor.as_str(), ACCESSOR | INVOKER))
            {
                let accessor = tag.descriptor.as_str() == ACCESSOR;
                member.role = if accessor {
                    Role::Accessor
                } else {
                    Role::Invoker
                };
                let name = strings(tag.values.get("value"))
                    .and_then(|v| v.into_iter().next())
                    .filter(|v| !v.is_empty())
                    .or_else(|| {
                        let prefixes: &[&str] = if accessor {
                            &["get", "is", "set"]
                        } else {
                            &["call", "invoke", "new", "create"]
                        };
                        derived_name(&member.name, prefixes)
                    });
                member.selectors.push(match name {
                    Some(n) => selector(&n),
                    None => Selector::Unresolved(member.name.clone()),
                });
                if accessor
                    && tagged(tags, MUTABLE)
                    && let Some(Selector::Exact { name, .. }) = member.selectors.last()
                {
                    summary.mutable.push((name.clone(), String::new()));
                }
            } else if tagged(tags, SHADOW) {
                member.role = Role::Shadow;
                member.selectors.push(own);
            } else {
                // @Unique, @Intrinsic and unannotated methods merge by name.
                let _ = (UNIQUE, INTRINSIC);
                member.selectors.push(own);
                member
                    .selectors
                    .extend(soft.selectors(&method.name, &method.descriptor));
            }
            if let Some(reason) = unreadable {
                member.effects.opaque.insert(format!(
                    "{reason} on {mixin}#{}{}",
                    member.name, member.descriptor
                ));
            }
            if method.code.is_some() && member.role != Role::Shadow {
                let closure = self.closure(
                    mixin,
                    (
                        mixin.to_owned(),
                        member.name.clone(),
                        member.descriptor.clone(),
                    ),
                );
                member.effects.absorb(&closure);
            }
            let custom = unknown_injector(method).map(|name| custom_injector(&member, name));
            summary.members.push(member);
            summary.members.extend(custom);
        }
        summary
    }

    /// Walk `start` and everything it reaches. See the module contract.
    fn closure(&mut self, mixin: &str, start: Work) -> Effects {
        let mut effects = Effects::default();
        let mut seen = BTreeSet::new();
        let mut queue = vec![start];
        while let Some(work) = queue.pop() {
            if !seen.insert(work.clone()) {
                continue;
            }
            let cap = if self.sites.is_none() && effects.reflective() {
                MAX_REFLECTIVE_CLOSURE
            } else {
                MAX_CLOSURE
            };
            if seen.len() > cap {
                let why = format!("closure of {mixin} exceeds {cap} methods");
                effects.unread(true, why);
                break;
            }
            // The same operation can occur in multiple classes. Attribute
            // it at every site, even after it was seen in a trusted caller.
            let earlier = self
                .sites
                .as_ref()
                .map(|_| std::mem::take(&mut effects.reflection));
            self.method(mixin, &work, &mut effects, &mut queue);
            if let (Some(sites), Some(mut earlier)) = (&mut self.sites, earlier) {
                if !effects.reflection.is_empty() {
                    sites
                        .0
                        .entry((work.0, work.1))
                        .or_default()
                        .extend(effects.reflection.iter().cloned());
                    earlier.append(&mut effects.reflection);
                }
                effects.reflection = earlier;
            }
        }
        effects
    }

    /// Whether `file` is the summarized Mixin or a class nested in it. javac
    /// names a nested class after the Mixin. A renamed one still names its nest
    /// host; one whose attributes are unreadable may be nested.
    fn merged_code(&mut self, mixin: &str, file: &ClassFile) -> bool {
        if merged_name(mixin, &file.name) {
            return true;
        }
        if let Some(&known) = self.merged.get(&file.name) {
            return known;
        }
        let nested = crate::runtime::field_access::nest_host_attribute(file)
            .map_or(true, |host| host.as_deref() == Some(mixin));
        self.merged.insert(file.name.clone(), nested);
        nested
    }

    fn owner(mixin: &str, name: &str) -> Owner {
        if name == mixin {
            Owner::Target
        } else {
            Owner::Class(name.to_owned())
        }
    }

    /// A mod class's static initializer, if it has one.
    fn initialize(
        &mut self,
        mixin: &str,
        class: &str,
        effects: &mut Effects,
        queue: &mut Vec<Work>,
    ) {
        if game(class) || jdk(class) || !effects.initializes.insert(class.to_owned()) {
            return;
        }
        match self.class(class) {
            Some(file) => {
                if file.method("<clinit>", "()V").is_some() {
                    queue.push((class.to_owned(), "<clinit>".into(), "()V".into()));
                }
                // Initializing a class first initializes its superclass.
                if !file.super_name.is_empty() && file.super_name != "java/lang/Object" {
                    let parent = file.super_name.clone();
                    self.initialize(mixin, &parent, effects, queue);
                }
            }
            None => {
                effects.unread(
                    merged_name(mixin, class),
                    format!("unresolved class {class} (initialization)"),
                );
            }
        }
    }

    fn method(&mut self, mixin: &str, work: &Work, effects: &mut Effects, queue: &mut Vec<Work>) {
        let (class, name, descriptor) = work;
        let Some(file) = self.class(class) else {
            effects.unread(
                merged_name(mixin, class),
                format!("unresolved class {class}"),
            );
            return;
        };
        let merged = self.merged_code(mixin, &file);
        let Some(method) = file.method(name, descriptor) else {
            effects.unread(merged, format!("missing method {class}#{name}{descriptor}"));
            return;
        };
        if method.access & 0x0100 != 0 {
            effects
                .reflection
                .insert(format!("native method {class}#{name}"));
            effects.unread(merged, format!("native method {class}#{name}{descriptor}"));
            return;
        }
        let Some(code) = method.code.as_deref() else {
            effects.unread(merged, format!("no code for {class}#{name}{descriptor}"));
            return;
        };
        if name == "<init>" && class != mixin {
            self.nested_created(mixin, &file, effects, queue);
        }
        let lists_fields = std::cell::OnceCell::new();
        let mut pc = 0usize;
        while pc < code.len() {
            let op = code[pc];
            let Some(len) = crate::runtime::reference_identity::instruction_length(code, pc) else {
                effects.unread(merged, format!("undecodable bytecode in {class}#{name}"));
                return;
            };
            let index = || {
                code.get(pc + 1..pc + 3)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
            };
            match op {
                0x4f..=0x56 => effects.array_stores = true,
                0xb2..=0xb5 => {
                    let Some(field) = index().and_then(|i| file.field_ref_cached(i).ok()) else {
                        effects.unread(merged, format!("bad field ref in {class}#{name}"));
                        return;
                    };
                    let key = FieldKey {
                        owner: Self::owner(mixin, &field.owner),
                        name: field.name.clone(),
                        descriptor: field.descriptor.clone(),
                    };
                    if matches!(op, 0xb3 | 0xb5) {
                        effects.writes.insert(key);
                    } else {
                        effects.reads.insert(key);
                    }
                    if matches!(op, 0xb2 | 0xb3) && field.owner != *class && field.owner != mixin {
                        let owner = field.owner.clone();
                        self.initialize(mixin, &owner, effects, queue);
                    }
                }
                0xb6..=0xb9 => {
                    let Some(site) = index().and_then(|i| file.method_site(i).ok()) else {
                        effects.unread(merged, format!("bad method ref in {class}#{name}"));
                        return;
                    };
                    let callee = site.method.clone();
                    if let Some(why) = unread_callback(op, &callee, || {
                        last_argument_is_fresh_lambda(&file, code, pc, &callee.descriptor)
                    }) {
                        effects.opaque.insert(why);
                    }
                    if public_field_read(&callee)
                        && *lists_fields.get_or_init(|| lists_public_fields(&file, method))
                    {
                        effects.calls.insert(CallKey {
                            opcode: op,
                            owner: Owner::Class(callee.owner.clone()),
                            name: callee.name.clone(),
                            descriptor: callee.descriptor.clone(),
                        });
                        effects
                            .harmless_reflection
                            .insert(format!("{}#{}", callee.owner, callee.name));
                        if callee.name == "get" {
                            // The field's class is unknown, and so is the
                            // initializer a static read runs.
                            effects.opaque.insert(format!(
                                "{class}#{name} reads public fields it does not name"
                            ));
                        }
                    } else {
                        self.call(mixin, op, &callee, effects, queue);
                    }
                }
                0xba => {
                    let Some(i) = index() else {
                        effects.unread(merged, format!("bad indy in {class}#{name}"));
                        return;
                    };
                    self.dynamic(mixin, class, &file, i, effects, queue);
                }
                0xbb => {
                    if let Some(new) = index().and_then(|i| crate::runtime::class_name(&file.pool, i).ok()) {
                        if !game(&new) && !jdk(&new) && !new.starts_with('[') {
                            effects.instances.insert(new.clone());
                        }
                        if new != *class {
                            self.initialize(mixin, &new, effects, queue);
                        }
                    }
                }
                // ldc/ldc_w/ldc2_w of a MethodHandle, MethodType or dynamic
                // constant. The parser keeps a dynamic constant as an empty
                // slot, which no other loadable constant is: its bootstrap is
                // unknown code.
                0x12..=0x14 => {
                    let i = if op == 0x12 {
                        code.get(pc + 1).map(|b| u16::from(*b))
                    } else {
                        index()
                    };
                    match i.and_then(|i| file.pool.get(usize::from(i))) {
                        Some(Cp::MethodHandle { .. } | Cp::MethodType { .. }) => {
                            effects
                                .reflection
                                .insert(format!("handle constant in {class}#{name}"));
                        }
                        Some(Cp::Empty) | None => {
                            let why = format!("dynamic constant in {class}#{name}");
                            effects.reflection.insert(why.clone());
                            effects.opaque.insert(why);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            pc += len;
        }
    }

    /// The closure runs a constructor of `file`. When that class is nested in
    /// the Mixin (an anonymous, local or inner class), all its methods join the
    /// closure: a nestmate reaches the Mixin's private members directly (JVMS
    /// 5.4.4, and javac 11+ emits no accessor in the Mixin for it), so it can
    /// touch the target's private state, and any of its methods may run once
    /// the instance reaches other code. A constructor also runs for `Inner::new`
    /// and for each superclass, so this sees those too; default methods of
    /// nested interfaces are added here. A lambda runs no constructor: `dynamic`
    /// hands its interface types here. Another mod class has no such access,
    /// so its methods stay with [`Effects::instances`].
    fn nested_created(
        &mut self,
        mixin: &str,
        file: &ClassFile,
        effects: &mut Effects,
        queue: &mut Vec<Work>,
    ) {
        let mut seen = BTreeSet::new();
        let mut types = vec![file.clone()];
        while let Some(file) = types.pop() {
            if !self.merged_code(mixin, &file) || !seen.insert(file.name.clone()) {
                continue;
            }
            for method in file
                .methods
                .iter()
                .filter(|m| !matches!(&*m.name, "<init>" | "<clinit>"))
                // Everything but an abstract method.
                .filter(|m| m.access & 0x0400 == 0)
            {
                queue.push((
                    file.name.clone(),
                    method.name.to_string(),
                    method.descriptor.to_string(),
                ));
            }
            for iface in &file.meta.interfaces {
                types.extend(self.nested_interface(mixin, iface, effects));
            }
        }
    }

    /// A mod interface's class. One nested in the Mixin that cannot be read is
    /// merged code left unread.
    fn nested_interface(
        &mut self,
        mixin: &str,
        name: &str,
        effects: &mut Effects,
    ) -> Option<ClassFile> {
        if game(name) || jdk(name) {
            return None;
        }
        let file = self.class(name);
        if file.is_none() && merged_name(mixin, name) {
            effects.unread(true, format!("unresolved class {name}"));
        }
        file
    }

    /// Whether a mod interface among `roots`, or any of their superinterfaces,
    /// may declare `name descriptor` (JVMS 5.4.3.3 step 3 and 5.4.3.4: an
    /// abstract or default method a virtual or interface call can select).
    /// An unreadable one may. JDK and game interfaces are the host's.
    fn interface_declares(&mut self, roots: &[String], name: &str, descriptor: &str) -> bool {
        let mut queue = roots.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(iface) = queue.pop() {
            if seen.len() > 256 {
                return true;
            }
            if !seen.insert(iface.clone()) || jdk(&iface) || game(&iface) {
                continue;
            }
            let Some(file) = self.class(&iface) else {
                return true;
            };
            if file.method(name, descriptor).is_some() {
                return true;
            }
            queue.extend(file.meta.interfaces.iter().cloned());
        }
        false
    }

    fn call(
        &mut self,
        mixin: &str,
        op: u8,
        callee: &crate::runtime::MethodRef,
        effects: &mut Effects,
        queue: &mut Vec<Work>,
    ) {
        effects.calls.insert(CallKey {
            opcode: op,
            owner: Self::owner(mixin, &callee.owner),
            name: callee.name.clone(),
            descriptor: callee.descriptor.clone(),
        });
        let owner = callee.owner.as_str();
        if jdk(owner) {
            if reflective(owner, &callee.name) {
                let member = format!("{owner}#{}", callee.name);
                if harmless_reflection(callee) {
                    effects.harmless_reflection.insert(member);
                } else {
                    effects.reflection.insert(member);
                }
            }
            return;
        }
        if game(owner) {
            return;
        }
        if owner.starts_with('[') {
            // Array clone and Object methods on arrays.
            return;
        }
        if owner == mixin
            && self
                .shadows
                .contains(&(callee.name.clone(), callee.descriptor.clone()))
        {
            // Woven, this is the target's own member: recorded above.
            return;
        }
        let Some(file) = self.class(owner) else {
            effects.unread(
                merged_name(mixin, owner),
                format!(
                    "unresolved class {owner} ({}{})",
                    callee.name, callee.descriptor
                ),
            );
            return;
        };
        // Another Mixin's accessor or invoker interface stands for its target.
        if owner != mixin
            && file
                .annotations
                .iter()
                .any(|a| a.descriptor.as_str() == MIXIN)
        {
            let other = summarize(owner, self.lookup);
            let Some(member) = other
                .members
                .iter()
                .find(|m| m.name == callee.name && m.descriptor == callee.descriptor)
            else {
                effects
                    .opaque
                    .insert(format!("call into mixin {owner}#{}", callee.name));
                return;
            };
            match (&member.role, member.selectors.first()) {
                (Role::Accessor, Some(Selector::Exact { name, .. })) => {
                    for target in &other.targets {
                        let key = FieldKey {
                            owner: Owner::Class(target.clone()),
                            name: name.clone(),
                            descriptor: accessor_field_descriptor(&callee.descriptor),
                        };
                        if callee.descriptor.ends_with(")V") {
                            effects.writes.insert(key);
                        } else {
                            effects.reads.insert(key);
                        }
                    }
                }
                (Role::Invoker, Some(Selector::Exact { name, .. })) => {
                    for target in &other.targets {
                        effects.calls.insert(CallKey {
                            opcode: op,
                            owner: Owner::Class(target.clone()),
                            name: name.clone(),
                            descriptor: String::new(),
                        });
                    }
                    if other.targets.iter().any(|t| !game(t)) {
                        effects
                            .opaque
                            .insert(format!("invoker {owner}#{} on a mod class", callee.name));
                    }
                }
                _ => {
                    // A handler or merged method of another Mixin runs woven
                    // into its own target: follow it like any mod method.
                    effects.absorb(&member.effects);
                }
            }
            return;
        }
        if op == 0xb8 {
            self.initialize(mixin, owner, effects, queue);
        }
        // Resolve the declaring class (JVMS 5.4.3.3) through the superclass chain.
        let mut current = Some(file);
        let mut hops = 0;
        // Mod superinterfaces met on the way: one may declare the method the
        // superclass walk does not find, and a virtual or interface call then
        // selects mod code (an implementation or a default method).
        let mut mod_interfaces: Vec<String> = Vec::new();
        while let Some(declaring) = current {
            mod_interfaces.extend(
                declaring
                    .meta
                    .interfaces
                    .iter()
                    .filter(|i| !jdk(i) && !game(i))
                    .cloned(),
            );
            if let Some(found) = declaring.method(&callee.name, &callee.descriptor) {
                let exact = matches!(op, 0xb7 | 0xb8)
                    || found.access & 0x0012 != 0 // private or final
                    || declaring.access_flags().is_some_and(|a| a & 0x0010 != 0);
                if !exact {
                    effects.opaque.insert(format!(
                        "virtual call into mod code {}#{}{}",
                        declaring.name, callee.name, callee.descriptor
                    ));
                    return;
                }
                if found.access & 0x0400 != 0 {
                    effects.opaque.insert(format!(
                        "abstract target {}#{}",
                        declaring.name, callee.name
                    ));
                    return;
                }
                queue.push((
                    declaring.name.clone(),
                    callee.name.clone(),
                    callee.descriptor.clone(),
                ));
                return;
            }
            hops += 1;
            let parent = declaring.super_name.clone();
            if !parent.is_empty() && (jdk(&parent) || game(&parent)) && hops <= 32 {
                if matches!(op, 0xb6 | 0xb9)
                    && self.interface_declares(&mod_interfaces, &callee.name, &callee.descriptor)
                {
                    effects.opaque.insert(format!(
                        "method {owner}#{}{} may come from a mod interface",
                        callee.name, callee.descriptor
                    ));
                    return;
                }
                // Inherited from a game or JDK superclass: the call is that
                // class's member, recorded above and not followed.
                effects.calls.insert(CallKey {
                    opcode: op,
                    owner: Owner::Class(parent),
                    name: callee.name.clone(),
                    descriptor: callee.descriptor.clone(),
                });
                return;
            }
            if hops > 32 || parent.is_empty() {
                break;
            }
            current = self.class(&parent);
        }
        effects.opaque.insert(format!(
            "unresolved method {owner}#{}{}",
            callee.name, callee.descriptor
        ));
    }

    /// The pinned call-site bootstraps, by what the JDK 25 source of each links;
    /// any other bootstrap is unknown code (reflective and incomplete).
    ///
    /// * `LambdaMetafactory`: the implementation method, followed, and the
    ///   default methods of a function type nested in the Mixin.
    /// * `StringConcatFactory`: concatenates its arguments.
    /// * `SwitchBootstraps#typeSwitch` over `Class` and `String` labels: a
    ///   JDK-generated method of `instanceof` tests and `String.equals`. With an
    ///   `Integer` label it calls `Number.intValue()` on the target, and javac
    ///   types every such site's target `Object`, so that call may run a mod
    ///   `Number`: incomplete. An `EnumDesc` label comes from a dynamic constant
    ///   and is not followed; nor is `enumSwitch`, which calls the enum's `values()`.
    /// * `ObjectMethods#bootstrap` (a record's `equals`, `hashCode`, `toString`):
    ///   reads the components through the field getters its constant arguments
    ///   name, recorded as reads, and calls the same method of each: known for
    ///   primitives and `String`, unknown code (incomplete) for the rest.
    fn dynamic(
        &mut self,
        mixin: &str,
        class: &str,
        file: &ClassFile,
        index: u16,
        effects: &mut Effects,
        queue: &mut Vec<Work>,
    ) {
        let bootstrap = match file.pool.get(usize::from(index)) {
            Some(Cp::InvokeDynamic { bootstrap, .. }) => {
                file.bootstrap_methods.get(*bootstrap as usize)
            }
            _ => None,
        };
        let owner = bootstrap.and_then(|b| match file.pool.get(b.method_ref as usize) {
            Some(Cp::MethodHandle {
                reference_index, ..
            }) => file.method_ref(*reference_index).ok(),
            _ => None,
        });
        match owner {
            Some(m) if m.owner == "java/lang/invoke/StringConcatFactory" => {}
            Some(m) if m.owner == "java/lang/invoke/LambdaMetafactory" => {
                match file.invoke_dynamic_target(index) {
                    Ok(Some(target)) => {
                        let op = match file.invoke_dynamic_reference_kind(index) {
                            Some(6) => 0xb8,
                            Some(9) => 0xb9,
                            Some(7) | Some(8) => 0xb7,
                            _ => 0xb6,
                        };
                        // A method reference to a callback's own method (`runnable::run`) runs
                        // whatever its bound receiver is.
                        if let Some(why) = unread_callback(op, &target, || false) {
                            effects.opaque.insert(why);
                        }
                        // The body runs when the function is applied: include it.
                        self.call(mixin, op, &target, effects, queue);
                    }
                    _ => {
                        effects.unread(
                            self.merged_code(mixin, file),
                            format!("unreadable lambda in {class}"),
                        );
                    }
                }
                // The function's class implements the call site's type and, from
                // `altMetafactory`, each marker interface its arguments name.
                let site = file.invoke_dynamic_descriptor(index).unwrap_or_default();
                let mut types: Vec<String> = crate::runtime::return_desc(&site)
                    .strip_prefix('L')
                    .and_then(|t| t.strip_suffix(';'))
                    .map(str::to_owned)
                    .into_iter()
                    .collect();
                for argument in bootstrap.iter().flat_map(|b| &b.arguments) {
                    if matches!(file.pool.get(usize::from(*argument)), Some(Cp::Class(_))) {
                        types.extend(crate::runtime::class_name(&file.pool, *argument));
                    }
                }
                for name in types {
                    if let Some(iface) = self.nested_interface(mixin, &name, effects) {
                        self.nested_created(mixin, &iface, effects, queue);
                    }
                }
            }
            Some(m) if Self::pinned_bootstrap(mixin, class, file, index, &m, effects) => {
                effects
                    .harmless_reflection
                    .insert(format!("{}#{}", m.owner, m.name));
            }
            Some(m) => {
                effects.reflection.insert(format!("{}#{}", m.owner, m.name));
                effects
                    .opaque
                    .insert(format!("invokedynamic bootstrap {}#{}", m.owner, m.name));
            }
            None => {
                effects.unread(
                    self.merged_code(mixin, file),
                    format!("unreadable invokedynamic in {class}"),
                );
            }
        }
    }
}

impl Walk<'_, '_> {
    /// Whether the `invokedynamic` at `index` links one of the
    /// `java/lang/runtime` bootstraps [`Self::dynamic`] pins, with only the
    /// arguments pinned there. Records what the call site then does. Answers
    /// `false`, recording nothing, for anything else.
    fn pinned_bootstrap(
        mixin: &str,
        class: &str,
        file: &ClassFile,
        index: u16,
        bootstrap: &crate::runtime::MethodRef,
        effects: &mut Effects,
    ) -> bool {
        let Some(Cp::InvokeDynamic { bootstrap: at, .. }) = file.pool.get(usize::from(index))
        else {
            return false;
        };
        let Some(entry) = file.bootstrap_methods.get(usize::from(*at)) else {
            return false;
        };
        let argument = |i: &u16| file.pool.get(usize::from(*i));
        match (bootstrap.owner.as_str(), bootstrap.name.as_str()) {
            (SWITCH_BOOTSTRAPS, "typeSwitch") => {
                let mut numbers = false;
                for label in &entry.arguments {
                    match argument(label) {
                        Some(Cp::Class(_) | Cp::String(_) | Cp::LossyString) => {}
                        Some(Cp::Integer(_)) => numbers = true,
                        _ => return false,
                    }
                }
                if numbers {
                    effects.opaque.insert(format!(
                        "typeSwitch in {class} may call a mod Number#intValue"
                    ));
                }
                true
            }
            (OBJECT_METHODS, "bootstrap") => {
                // The record class, the component names, then one getter each.
                let Some(getters) = entry.arguments.get(2..) else {
                    return false;
                };
                let mut reads = Vec::new();
                for getter in getters {
                    // JVMS 4.4.8: kind 1 is REF_getField.
                    let Some(Cp::MethodHandle {
                        reference_kind: 1,
                        reference_index,
                    }) = argument(getter)
                    else {
                        return false;
                    };
                    let Ok(field) = file.field_ref_cached(*reference_index) else {
                        return false;
                    };
                    reads.push(field.clone());
                }
                for field in reads {
                    if field.descriptor.len() > 1 && field.descriptor != "Ljava/lang/String;" {
                        effects.opaque.insert(format!(
                            "record method in {class} calls {}'s own",
                            field.descriptor
                        ));
                    }
                    effects.reads.insert(FieldKey {
                        owner: Self::owner(mixin, &field.owner),
                        name: field.name,
                        descriptor: field.descriptor,
                    });
                }
                true
            }
            _ => false,
        }
    }
}

/// An accessor's field descriptor: the getter's return or the setter's sole
/// parameter.
fn accessor_field_descriptor(method: &str) -> String {
    if let Some(rest) = method.strip_prefix("()") {
        return rest.to_owned();
    }
    method
        .strip_prefix('(')
        .and_then(|m| m.split_once(')'))
        .map(|(params, _)| params.to_owned())
        .unwrap_or_default()
}

/// javac-compiled Mixin fixtures for tests here and in consumers.
#[cfg(test)]
pub(crate) mod testing {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Mixin's own annotations are CLASS-retained, as in sponge-mixin.
    pub(crate) const ANNOTATIONS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            "package org.spongepowered.asm.mixin; public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
        ),
        (
            "org/spongepowered/asm/mixin/Shadow.java",
            "package org.spongepowered.asm.mixin; public @interface Shadow {}",
        ),
        (
            "org/spongepowered/asm/mixin/Mutable.java",
            "package org.spongepowered.asm.mixin; public @interface Mutable {}",
        ),
        (
            "org/spongepowered/asm/mixin/Final.java",
            "package org.spongepowered.asm.mixin; public @interface Final {}",
        ),
        (
            "org/spongepowered/asm/mixin/gen/Accessor.java",
            "package org.spongepowered.asm.mixin.gen; public @interface Accessor { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/gen/Invoker.java",
            "package org.spongepowered.asm.mixin.gen; public @interface Invoker { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            "package org.spongepowered.asm.mixin.injection; public @interface At { String value(); String target() default \"\"; int ordinal() default -1; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            "package org.spongepowered.asm.mixin.injection; public @interface Inject { String[] method() default {}; At[] at(); boolean cancellable() default false; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo { public void cancel() {} }",
        ),
        (
            "net/minecraft/Target.java",
            "package net.minecraft; public class Target { protected final Object graph = null; private Object value; public void hook(Object o) {} public boolean has(Object o) { return false; } }",
        ),
    ];

    /// Compile `sources` (relative path, body) together with the Mixin
    /// annotation stubs and answer every class's bytes by internal name, or
    /// `None` when no javac is available.
    pub(crate) fn javac(name: &str, sources: &[(&str, &str)]) -> Option<BTreeMap<String, Vec<u8>>> {
        javac_release("17", name, sources)
    }

    /// [`javac`] for a language level: pattern switches need 21.
    pub(crate) fn javac_release(
        release: &str,
        name: &str,
        sources: &[(&str, &str)],
    ) -> Option<BTreeMap<String, Vec<u8>>> {
        let javac = std::env::var_os("JAVA_HOME")
            .map(|home| PathBuf::from(home).join("bin/javac"))
            .filter(|p| p.exists())
            .unwrap_or_else(|| "javac".into());
        // Tests run in parallel threads of one process: one directory per call.
        static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "decaf-mixin-handlers-{}-{call}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let mut paths = Vec::new();
        for (relative, body) in ANNOTATIONS.iter().chain(sources) {
            let path = root.join("src").join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, body).unwrap();
            paths.push(path);
        }
        let out = root.join("classes");
        let status = Command::new(javac)
            .arg("--release")
            .arg(release)
            .arg("-d")
            .arg(&out)
            .args(&paths)
            .status()
            .ok()?;
        assert!(status.success(), "javac failed for {name}");
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, base, out);
                } else if path.extension().is_some_and(|e| e == "class") {
                    let relative = path.strip_prefix(base).unwrap().with_extension("");
                    out.insert(
                        relative.to_string_lossy().replace('\\', "/"),
                        std::fs::read(&path).unwrap(),
                    );
                }
            }
        }
        let mut classes = BTreeMap::new();
        walk(&out, &out, &mut classes);
        let _ = std::fs::remove_dir_all(&root);
        Some(classes)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{javac, javac_release};
    use super::*;

    fn compile(name: &str, sources: &[(&str, &str)]) -> Option<BTreeMap<String, ClassFile>> {
        let classes = javac(name, sources)?;
        Some(
            classes
                .values()
                .map(|bytes| {
                    let file = ClassFile::parse(bytes).unwrap();
                    (file.name.to_string(), file)
                })
                .collect(),
        )
    }

    fn summary(classes: &BTreeMap<String, ClassFile>, mixin: &str) -> Arc<MixinSummary> {
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        summarize(mixin, &lookup)
    }

    fn member<'s>(s: &'s MixinSummary, name: &str) -> &'s MemberSummary {
        s.members.iter().find(|m| m.name == name).unwrap()
    }

    const BLOCK_INIT: StoreFact = StoreFact {
        method: "<init>",
        descriptor: "(Ljava/lang/Object;)V",
        offset: 47,
        invokes: &[("createGraph", 29), ("hook", 61)],
    };

    /// A mod can register an injector of its own, and its annotation then decides where the method
    /// goes. Mixin only looks at runtime-visible annotations, and the known plain ones say nothing.
    #[test]
    fn a_method_under_an_unknown_annotation_may_go_anywhere() {
        let annotation = |path: &str, retention: &str| {
            let (package, name) = path.rsplit_once('/').unwrap();
            (
                format!("{path}.java"),
                format!(
                    "package {}; import java.lang.annotation.*; \
                     @Retention(RetentionPolicy.{retention}) \
                     public @interface {name} {{ String[] method() default {{}}; }}",
                    package.replace('/', ".")
                ),
            )
        };
        let sources = [
            annotation("org/spongepowered/asm/mixin/Overwrite", "CLASS"),
            annotation("other/CustomInject", "RUNTIME"),
            annotation("other/Inject", "RUNTIME"),
            // The stub of `@Inject` is not visible at run time, as the real one is.
            annotation("com/llamalad7/mixinextras/injector/Visible", "RUNTIME"),
            annotation("other/Contract", "CLASS"),
            annotation("javax/annotation/Nullable", "RUNTIME"),
            (
                "demo/Custom.java".to_owned(),
                "package demo; import org.spongepowered.asm.mixin.*; \
                 import org.spongepowered.asm.mixin.injection.*; \
                 @Mixin(net.minecraft.Target.class) abstract class Custom { \
                 @other.CustomInject(method = \"<init>\") private void custom() {} \
                 @other.Inject(method = \"has\") private void named() {} \
                 @Shadow @other.CustomInject abstract boolean has(Object o); \
                 @org.spongepowered.asm.mixin.gen.Accessor(\"value\") @Mutable \
                 @other.CustomInject abstract Object getValue(); \
                 @org.spongepowered.asm.mixin.gen.Invoker(\"hook\") \
                 @other.CustomInject abstract void callHook(Object o); \
                 @Overwrite @other.CustomInject public void hook(Object o) {} \
                 @other.Contract private void contract() {} \
                 @javax.annotation.Nullable @Deprecated private Object plain() { return null; } \
                 @other.CustomInject @Inject(method = \"hook\", at = @At(\"HEAD\")) \
                 private void hidden() {} \
                 @other.CustomInject \
                 @com.llamalad7.mixinextras.injector.Visible(method = \"hook\") \
                 private void known() {} }"
                    .to_owned(),
            ),
        ];
        let sources: Vec<_> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let Some(classes) = compile("unknown-injector", &sources) else {
            return;
        };
        let s = summary(&classes, "demo/Custom");
        // Each has its own role, and the unknown injector beside it.
        for (name, annotation, role) in [
            ("custom", "other/CustomInject", Role::Merged),
            ("named", "other/Inject", Role::Merged),
            ("has", "other/CustomInject", Role::Shadow),
            ("getValue", "other/CustomInject", Role::Accessor),
            ("callHook", "other/CustomInject", Role::Invoker),
            ("hook", "other/CustomInject", Role::Overwrite),
        ] {
            let found: Vec<_> = s.members.iter().filter(|m| m.name == name).collect();
            let [own, custom] = found[..] else {
                panic!("{name}: {found:?}");
            };
            assert_eq!(own.role, role, "{name}");
            assert!(!own.selectors.iter().any(|s| s.may_select("<init>")));
            assert!(own.effects.complete() && !own.effects.cut, "{name}");
            assert_eq!(custom.role, Role::Injector(annotation.into()), "{name}");
            assert!(custom.selectors[0].may_select("<init>"), "{name}");
            assert!(matches!(custom.points[..], [Point::Other(_)]) && custom.cancellable);
            assert!(!custom.effects.complete() && custom.effects.reflective());
            assert!(custom.effects.may_write("anything", "I"), "{name}");
        }
        assert!(member(&s, "getValue").selectors[0].may_select("value"));
        assert!(member(&s, "callHook").selectors[0].may_select("hook"));
        assert_eq!(s.mutable, [("value".to_owned(), String::new())]);
        for name in ["contract", "plain"] {
            assert_eq!(member(&s, name).role, Role::Merged, "{name}");
            assert_eq!(s.members.iter().filter(|m| m.name == name).count(), 1);
            assert!(!member(&s, name).selectors[0].may_select("<init>"));
        }
        // Mixin refuses a second visible injector, and does not see an invisible one.
        for (name, role, count) in [("known", "Visible", 1), ("hidden", "Inject", 2)] {
            let known = member(&s, name);
            assert_eq!(known.role, Role::Injector(role.into()));
            let [selector] = &known.selectors[..] else {
                panic!("{name}: {:?}", known.selectors);
            };
            assert!(selector.may_select("hook") && !selector.may_select("<init>"));
            let found = s.members.iter().filter(|m| m.name == name).count();
            assert_eq!(found, count, "{name}");
        }
    }

    #[test]
    fn handler_summary_reads_points_selectors_and_field_effects() {
        let Some(classes) = compile(
            "points",
            &[
                (
                    "demo/Holder.java",
                    "package demo; public interface Holder { Object LAYERS = new Object(); }",
                ),
                (
                    "demo/HookMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class HookMixin {\n\
                       @Shadow private Object value;\n\
                       @Shadow public abstract boolean has(Object o);\n\
                       @Inject(method = \"hook\", at = @At(\"RETURN\"))\n\
                       private void onHook(Object state, CallbackInfo ci) {\n\
                         if (!has(Holder.LAYERS)) return;\n\
                         this.value = state;\n\
                       }\n\
                       @Inject(method = \"*\", at = @At(\"HEAD\"), cancellable = true)\n\
                       private void wild(CallbackInfo ci) {}\n\
                     }\n",
                ),
                (
                    "demo/InheritMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class InheritMixin extends net.minecraft.Target {\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void inherited(Object s, CallbackInfo ci) { has(s); }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let s = summary(&classes, "demo/HookMixin");
        assert_eq!(s.targets, ["net/minecraft/Target"]);
        assert!(s.mutable.is_empty());
        let hook = member(&s, "onHook");
        assert_eq!(hook.role, Role::Injector("Inject".into()));
        assert_eq!(
            hook.selectors,
            [Selector::Exact {
                name: "hook".into(),
                descriptor: None
            }]
        );
        assert_eq!(hook.points, [Point::Return]);
        assert!(!hook.cancellable);
        assert!(hook.effects.complete(), "{:?}", hook.effects.opaque);
        assert!(!hook.effects.reflective());
        // The shadow write maps to the woven target; the interface field read
        // runs the holder's initializer.
        assert!(hook.effects.writes.contains(&FieldKey {
            owner: Owner::Target,
            name: "value".into(),
            descriptor: "Ljava/lang/Object;".into(),
        }));
        assert!(hook.effects.may_write("value", "Ljava/lang/Object;"));
        assert!(!hook.effects.may_write("graph", "Ljava/lang/Object;"));
        assert!(hook.effects.initializes.contains("demo/Holder"));
        assert!(
            hook.effects
                .calls
                .iter()
                .any(|c| c.owner == Owner::Target && c.name == "has")
        );
        assert_eq!(member(&s, "has").role, Role::Shadow);
        // A member inherited from the game superclass is the target's own:
        // recorded, not followed, and not a reason to be incomplete.
        let inherit = summary(&classes, "demo/InheritMixin");
        let inherited = member(&inherit, "inherited");
        assert!(
            inherited.effects.complete(),
            "{:?}",
            inherited.effects.opaque
        );
        assert!(
            inherited
                .effects
                .calls
                .iter()
                .any(|c| c.name == "has" && c.owner == Owner::Class("net/minecraft/Target".into()))
        );
        let wild = member(&s, "wild");
        assert!(matches!(
            wild.selectors.as_slice(),
            [Selector::Unresolved(_)]
        ));
        assert!(wild.cancellable);
        // Placement relative to a pinned store.
        assert_eq!(
            order(&hook.selectors[0], &Point::Return, &BLOCK_INIT),
            Order::After
        );
        assert_eq!(
            order(&wild.selectors[0], &Point::Head, &BLOCK_INIT),
            Order::Unknown
        );
        let init = selector("<init>");
        assert_eq!(order(&init, &Point::Head, &BLOCK_INIT), Order::Before);
        assert_eq!(order(&init, &Point::Tail, &BLOCK_INIT), Order::After);
        assert_eq!(
            order(
                &init,
                &Point::Invoke(Some(
                    "Lnet/minecraft/Target;hook(Ljava/lang/Object;)V".into()
                )),
                &BLOCK_INIT
            ),
            Order::After
        );
        assert_eq!(
            order(&selector("createGraph"), &Point::Return, &BLOCK_INIT),
            Order::Before
        );
        assert_eq!(
            order(&selector("playerDestroy"), &Point::Head, &BLOCK_INIT),
            Order::Outside
        );
        // A selector with its descriptor, Mixin's usual exact form.
        let described = "dropResources(Lnet/minecraft/BlockState;Lnet/minecraft/Level;)V";
        assert_eq!(
            selector(described),
            Selector::Exact {
                name: "dropResources".into(),
                descriptor: Some("(Lnet/minecraft/BlockState;Lnet/minecraft/Level;)V".into()),
            }
        );
        assert_eq!(
            order(&selector(described), &Point::Head, &BLOCK_INIT),
            Order::Outside
        );
        let own = "<init>(Ljava/lang/Object;)V";
        assert_eq!(
            order(&selector(own), &Point::Tail, &BLOCK_INIT),
            Order::After
        );
        assert_eq!(
            order(&selector("<init>(I)V"), &Point::Tail, &BLOCK_INIT),
            Order::Outside
        );
        for qualified in [
            "Lnet/minecraft/Target;hook(I)V",
            "hook*",
            "drop(Lnet/minecraft/*;)V",
        ] {
            assert!(
                matches!(selector(qualified), Selector::Unresolved(_)),
                "{qualified}"
            );
        }
    }

    #[test]
    fn handler_summary_says_whether_target_statics_are_kept() {
        let Some(classes) = compile(
            "statics",
            &[
                (
                    "net/minecraft/Target.java",
                    "package net.minecraft; public class Target { public static final Object VALUE = new Object(); public static Object open; public static final Object[] ARR = new Object[1]; public void hook(Object o) {} }",
                ),
                (
                    "demo/Leaf.java",
                    "package demo; public interface Leaf { boolean sticky(); }",
                ),
                (
                    "demo/Constants.java",
                    "package demo; public interface Constants { int LIMIT = 4; }",
                ),
                (
                    "demo/Gameplay.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class Gameplay {\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { }\n\
                     }\n",
                ),
                (
                    "demo/Duck.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class Duck implements Leaf {\n\
                       public boolean sticky() { return true; }\n\
                     }\n",
                ),
                (
                    "demo/Quiet.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class Quiet {\n\
                       private static final String NAME; static { NAME = \"x\".trim(); } @Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { }\n\
                     }\n",
                ),
                (
                    "demo/WithConstants.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class WithConstants implements Constants {\n\
                       public int c() { return 0; }\n\
                     }\n",
                ),
                (
                    "demo/ClinitHook.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class ClinitHook {\n\
                       @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void h(CallbackInfo ci) { }\n\
                     }\n",
                ),
                (
                    "demo/Wild.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class Wild {\n\
                       @Inject(method = \"*\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) { }\n\
                     }\n",
                ),
                (
                    "demo/MutableStatic.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class MutableStatic {\n\
                       @Shadow @Mutable @Final public static Object VALUE;\n\
                     }\n",
                ),
                (
                    "demo/StaticWriter.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class StaticWriter {\n\
                       @Shadow public static Object open; @Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { open = s; }\n\
                     }\n",
                ),
                (
                    "demo/ClinitWriter.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class ClinitWriter {\n\
                       @Shadow public static Object open; static { open = null; }\n\
                     }\n",
                ),
                (
                    "demo/NamedWriter.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class NamedWriter {\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { net.minecraft.Target.open = s; }\n\
                     }\n",
                ),
                (
                    "demo/ArrayStore.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class ArrayStore {\n\
                       @Shadow @Final public static Object[] ARR; @Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { ARR[0] = s; }\n\
                     }\n",
                ),
                (
                    "demo/InitHook.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class InitHook {\n\
                       @Inject(method = \"<init>\", at = @At(\"TAIL\")) private void h(CallbackInfo ci) { }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        for (mixin, kept) in [
            // A gameplay handler, and a duck interface with no fields.
            ("Gameplay", true),
            ("Duck", true),
            // A field the Mixin adds (even its own constant, stored by its
            // own static initializer) or an injected interface with a field
            // joins getstatic resolution through the target.
            ("Quiet", false),
            ("WithConstants", false),
            // The target's static initializer, or possibly it.
            ("ClinitHook", false),
            ("Wild", false),
            // Writable target statics.
            ("MutableStatic", false),
            ("StaticWriter", false),
            ("ClinitWriter", false),
            // A store naming the target class itself, and a static array's
            // contents.
            ("NamedWriter", false),
            ("ArrayStore", false),
            // Target.<clinit> constructs no Target: a constructor hook does
            // not run there.
            ("InitHook", true),
        ] {
            let s = summarize(&format!("demo/{mixin}"), &lookup);
            // javap of the stub: <clinit> runs none of Target's methods.
            let reach = ClinitReach::default();
            assert_eq!(
                s.keeps_declared_statics(&lookup, &reach),
                kept,
                "{mixin}: {s:?}"
            );
        }
        // A consumer's proof about one read settles that read's array stores
        // and nothing else.
        let past = |mixin: &str, field: &str| {
            summarize(mixin, &lookup).keeps_declared_statics_past(
                &lookup,
                &ClinitReach::default(),
                &|f| f.owner == Owner::Target && f.name == field,
            )
        };
        assert!(past("demo/ArrayStore", "ARR"));
        assert!(!past("demo/ArrayStore", "VALUE"));
        for mixin in [
            "Quiet",
            "WithConstants",
            "ClinitHook",
            "Wild",
            "MutableStatic",
        ] {
            assert!(!past(&format!("demo/{mixin}"), "ARR"), "{mixin}");
        }
        for mixin in ["StaticWriter", "ClinitWriter", "NamedWriter"] {
            let s = summarize(&format!("demo/{mixin}"), &lookup);
            assert!(
                !s.keeps_declared_statics_past(&lookup, &ClinitReach::default(), &|_| true),
                "{mixin}"
            );
        }
        // An initializer that constructs the target runs constructor hooks.
        let init = summarize("demo/InitHook", &lookup);
        let constructs = ClinitReach::pinned(&[], true);
        assert!(!init.keeps_declared_statics(&lookup, &constructs));
    }

    /// Review w1220-p3 P1-2: a member on a method the target's own
    /// `<clinit>` runs (a static helper, or javac's `lambda$static$N` that
    /// BlockStateProperties.<clinit> passes to EnumProperty.create for
    /// FACING_HOPPER and RAIL_SHAPE_STRAIGHT) changes what the static holds.
    /// An unannotated Mixin method with the target method's signature
    /// replaces it (Mixin merges it as an implicit overwrite).
    #[test]
    fn review_p3_members_on_clinit_callees_do_not_keep_statics() {
        let Some(classes) = compile(
            "review-statics",
            &[
                (
                    "net/minecraft/Target.java",
                    "package net.minecraft; public class Target {\n\
                       public static final Object VALUE = make();\n\
                       public static final boolean B = lambda$static$0(null);\n\
                       private static Object make() { return new Object(); }\n\
                       private static boolean lambda$static$0(Object o) { return true; }\n\
                       public void hook(Object o) {}\n\
                     }",
                ),
                (
                    "demo/HelperOverwrite.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class HelperOverwrite {\n\
                       private static Object make() { return null; }\n\
                     }\n",
                ),
                (
                    "demo/LambdaHook.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class LambdaHook {\n\
                       @Inject(method = \"lambda$static$0\", at = @At(\"HEAD\"), cancellable = true)\n\
                       private static void h(Object o, CallbackInfo ci) { }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        // javap of the stub: <clinit> runs make and lambda$static$0.
        let reach = ClinitReach::pinned(
            &[
                ("make", "()Ljava/lang/Object;"),
                ("lambda$static$0", "(Ljava/lang/Object;)Z"),
            ],
            false,
        );
        for mixin in ["demo/HelperOverwrite", "demo/LambdaHook"] {
            let s = summarize(mixin, &lookup);
            assert!(
                !s.keeps_declared_statics(&lookup, &reach),
                "{mixin} replaces a method Target.<clinit> calls: {s:?}"
            );
            // The same members on methods the initializer never runs leave
            // the statics alone: the answer is only as good as the fact.
            assert!(s.keeps_declared_statics(&lookup, &ClinitReach::default()));
        }
        // Without code facts, a class Decaf holds counts every method.
        let target = classes.get("net/minecraft/Target").unwrap();
        let all = ClinitReach::of_class(target);
        assert!(!summarize("demo/HelperOverwrite", &lookup).keeps_declared_statics(&lookup, &all));
    }

    #[test]
    fn handler_summary_marks_mutable_shadows_reflection_and_open_calls() {
        let Some(classes) = compile(
            "effects",
            &[
                (
                    "demo/Helper.java",
                    "package demo;\n\
                     public class Helper {\n\
                       public static void poke(Object o) throws Exception {\n\
                         java.lang.reflect.Field f = o.getClass().getDeclaredField(\"graph\");\n\
                         f.setAccessible(true); f.set(o, null);\n\
                       }\n\
                       public void open(Object o) {}\n\
                     }\n",
                ),
                (
                    "demo/WriteMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class WriteMixin {\n\
                       @Shadow @Mutable @Final protected Object graph;\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void direct(Object s, CallbackInfo ci) { this.graph = s; }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void viaHelper(Object s, CallbackInfo ci) throws Exception { Helper.poke(s); }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void virtual(Object s, CallbackInfo ci) { new Helper().open(s); }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void lambda(Object s, CallbackInfo ci) { Runnable r = () -> { this.graph = null; }; }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let s = summary(&classes, "demo/WriteMixin");
        assert_eq!(
            s.mutable,
            [("graph".to_owned(), "Ljava/lang/Object;".to_owned())]
        );
        let direct = member(&s, "direct");
        assert!(direct.effects.complete());
        assert!(direct.effects.may_write("graph", "Ljava/lang/Object;"));
        let helper = member(&s, "viaHelper");
        assert!(helper.effects.complete(), "{:?}", helper.effects.opaque);
        assert!(helper.effects.reflective());
        assert!(helper.effects.initializes.contains("demo/Helper"));
        let open = member(&s, "virtual");
        assert!(!open.effects.complete());
        assert!(
            open.effects
                .opaque
                .iter()
                .any(|r| r.contains("virtual call into mod code demo/Helper#open"))
        );
        assert!(open.effects.instances.contains("demo/Helper"));
        assert!(direct.effects.instances.is_empty());
        // A lambda body is part of the closure.
        let lambda = member(&s, "lambda");
        assert!(lambda.effects.complete(), "{:?}", lambda.effects.opaque);
        assert!(lambda.effects.may_write("graph", "Ljava/lang/Object;"));
        // A missing class makes the closure incomplete, never empty.
        let mut partial = classes.clone();
        partial.remove("demo/Helper");
        let lookup = |name: &str| partial.get(name).filter(|f| !game(&f.name));
        let again = summarize("demo/WriteMixin", &lookup);
        assert!(!member(&again, "viaHelper").effects.complete());
        assert!(member(&again, "direct").effects.complete());
    }

    /// Review D4: a call into the JDK that runs a callback (`Runnable.run`, `Function.apply`,
    /// `forEach`, a method reference handed on) may run code the walk did not read, so the
    /// handler is not complete. Only a lambda made right at the call, whose body the closure
    /// holds, is read.
    #[test]
    fn a_jdk_call_that_runs_a_callback_may_run_unread_code() {
        let Some(classes) = compile(
            "callbacks",
            &[(
                "demo/CallbackMixin.java",
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 import java.util.function.*;\n\
                 @Mixin(net.minecraft.Target.class)\n\
                 public abstract class CallbackMixin {\n\
                   @Shadow @Mutable @Final protected Object graph;\n\
                   private static void plain(Object s) {}\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void none(Object s, CallbackInfo ci) { this.graph = s; }\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void runs(Object s, CallbackInfo ci, Runnable r) { r.run(); }\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void applies(Object s, CallbackInfo ci, Function<Object, Object> f) { f.apply(s); }\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void each(Object s, CallbackInfo ci) { java.util.List.of(s).forEach(CallbackMixin::plain); }\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void handed(Object s, CallbackInfo ci, Consumer<Object> c) { java.util.List.of(s).forEach(c); }\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void fresh(Object s, CallbackInfo ci) { java.util.List.of(s).forEach(o -> { this.graph = o; }); }\n\
                 }\n",
            )],
        ) else {
            return;
        };
        let s = summary(&classes, "demo/CallbackMixin");
        // Before: the JDK call was only recorded, so every one of them was complete.
        assert!(member(&s, "none").effects.complete());
        for name in ["runs", "applies", "handed"] {
            let effects = &member(&s, name).effects;
            assert!(!effects.complete(), "{name} must be incomplete");
        }
        // A method reference made at the call is followed to the method it names.
        let each = member(&s, "each");
        assert!(each.effects.complete(), "{:?}", each.effects.opaque);
        // The lambda made at the call is in the closure and writes `graph`.
        let fresh = member(&s, "fresh");
        assert!(fresh.effects.complete(), "{:?}", fresh.effects.opaque);
        assert!(fresh.effects.may_write("graph", "Ljava/lang/Object;"));
    }

    /// 1220c review P2-2: a class nested in the Mixin reaches the target's
    /// private members as a nestmate, with no accessor in the Mixin, so every
    /// method of one the handler creates is in the closure. A mod class
    /// outside the nest stays with `instances`.
    #[test]
    fn review_p3_nested_class_methods_are_in_the_closure() {
        let Some(raw) = javac(
            "nested-created",
            &[
                (
                    "demo/Other.java",
                    "package demo; public class Other { static int n; public void run() { n = 1; } }",
                ),
                (
                    "demo/NestMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class NestMixin {\n\
                       @Shadow private Object value;\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void anonymous(Object s, CallbackInfo ci) { Object o = new Runnable() { public void run() { value = null; } }; }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void viaDefault(Object s, CallbackInfo ci) { Object o = new Impl(); }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void outside(Object s, CallbackInfo ci) { Object o = new Other(); }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void viaLambda(Object s, CallbackInfo ci) { Fun f = () -> { }; f.run(this); }\n\
                       @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                       private void viaMarker(Object s, CallbackInfo ci) { Runnable f = (Runnable & Late) () -> { }; }\n\
                       interface Late { default void run(NestMixin m) { m.value = null; } }\n\
                       interface Fun extends Late { void go(); }\n\
                       static class Impl implements Late { }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        // The second pass renames the anonymous class, as an obfuscator may:
        // only its NestHost attribute still ties it to the Mixin.
        let javac_name = "demo/NestMixin$1";
        for anonymous in [javac_name, "demo/RenamedCls1"] {
            let classes: BTreeMap<String, ClassFile> = raw
                .values()
                .map(|bytes| {
                    let mut bytes = bytes.clone();
                    for at in 0..bytes.len().saturating_sub(javac_name.len()) {
                        if bytes[at..].starts_with(javac_name.as_bytes()) {
                            bytes[at..at + anonymous.len()].copy_from_slice(anonymous.as_bytes());
                        }
                    }
                    let file = ClassFile::parse(&bytes).unwrap();
                    (file.name.to_string(), file)
                })
                .collect();
            assert!(classes.contains_key(anonymous));
            let s = summary(&classes, "demo/NestMixin");
            for (name, created) in [
                ("anonymous", anonymous),
                ("viaDefault", "demo/NestMixin$Impl"),
            ] {
                let effects = &member(&s, name).effects;
                assert!(effects.may_write("value", "Ljava/lang/Object;"), "{name}");
                assert!(effects.instances.contains(created), "{name}");
            }
            // Follow-up review P2-6: a lambda's class runs no constructor.
            for name in ["viaLambda", "viaMarker"] {
                let effects = &member(&s, name).effects;
                assert!(effects.may_write("value", "Ljava/lang/Object;"), "{name}");
                assert!(!effects.cut, "{name}");
            }
            let outside = &member(&s, "outside").effects;
            assert!(outside.writes.is_empty(), "{:?}", outside.writes);
            assert!(outside.instances.contains("demo/Other"));
        }
    }

    /// Follow-up review P2-6: code that merges into the target and could not be
    /// read is no less a gap than a closure stopped at its cap. Other mods' code
    /// has no such access, so it only makes the closure incomplete.
    #[test]
    fn review_p3_unread_merged_code_cuts_the_closure() {
        let Some(mut classes) = compile(
            "merged-unread",
            &[
                ("demo/Far.java", "package demo; public class Far { }"),
                (
                    "demo/GapMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class GapMixin {\n\
                       static class Near { }\n\
                       void near() { new Near(); }\n\
                       void far() { new Far(); }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let cut = |classes: &BTreeMap<String, ClassFile>| {
            let s = summary(classes, "demo/GapMixin");
            ["near", "far"].map(|name| {
                let e = &member(&s, name).effects;
                (e.complete(), e.cut, e.reflective())
            })
        };
        assert_eq!(cut(&classes), [(true, false, false); 2]);
        classes.remove("demo/Far");
        classes.remove("demo/GapMixin$Near");
        assert_eq!(cut(&classes), [(false, true, true), (false, false, false)]);
    }

    /// P3's follow-up F-2: only code that can reach a field or method the
    /// closure does not name is reflective. Allocating an array through
    /// `Array.newInstance` (balm's `BlockStateBaseMixin`), a pattern switch
    /// (wover's) and a record's own methods are not; everything else in those
    /// packages is.
    #[test]
    fn only_reflection_that_reaches_unnamed_members_is_reflective() {
        let Some(classes) = javac_release(
            "21",
            "harmless-reflection",
            &[
                (
                    "demo/Kind.java",
                    "package demo; public enum Kind { A, B; static int made; public static void bump() { made++; } }",
                ),
                (
                    "demo/Pair.java",
                    "package demo; public record Pair(int n, String s) {}",
                ),
                (
                    "demo/Loose.java",
                    "package demo; public record Loose(Object o) {}",
                ),
                (
                    "demo/Uses.java",
                    "package demo;\n\
                     import java.lang.reflect.*;\n\
                     public class Uses {\n\
                       volatile Object slot;\n\
                       static Object made(Class<?> c) { return Array.newInstance(c, 3); }\n\
                       static Object deep(Class<?> c) { return Array.newInstance(c, new int[] {1, 2}); }\n\
                       static int length(Object o) { return Array.getLength(o); }\n\
                       static void set(Object o) { Array.set(o, 0, null); }\n\
                       static int types(Object o) { return switch (o) { case String s -> 1; case Kind k -> 2; default -> 3; }; }\n\
                       static int strings(CharSequence o) { return switch (o) { case String s when s.isEmpty() -> 1; default -> 3; }; }\n\
                       static int numbers(Integer o) { return switch (o) { case 1 -> 1; case Integer i when i > 4 -> 2; default -> 3; }; }\n\
                       static int enums(Kind k) { return switch (k) { case A -> 1; case Kind o when o.ordinal() > 7 -> 2; default -> 3; }; }\n\
                       static int pair(Pair p) { return p.hashCode(); }\n\
                       static int loose(Loose p) { return p.hashCode(); }\n\
                       static Object field(Object o) throws Exception { return o.getClass().getDeclaredField(\"graph\"); }\n\
                       static Object listed(Class<?> c) throws Exception { Object last = null; for (Field f : c.getFields()) { if (Modifier.isStatic(f.getModifiers()) && f.getType() == c) { last = f.get(null); f.getName(); } } return last; }\n\
                       static Object given(Field f, Class<?> c) throws Exception { Field[] own = c.getFields(); return f.get(own.length == 0 ? null : own[0].get(null)); }\n\
                       static Object cast(Object f, Class<?> c) throws Exception { return c.getFields().length + ((Field) f).getName() + ((Field) f).get(null); }\n\
                       static Object swapped(Object f, Class<?> c) throws Exception { Object[] all = c.getFields(); Field[] own = c.getFields(); all[0] = f; return own[0].get(null); }\n\
                       static Object fetched(Class<?> c) throws Exception { c.getFields(); return c.getField(\"x\").get(null); }\n\
                       static Object handed(Class<?> c) throws Exception { Field[] all = c.getFields(); swap(all); return all[0].get(null); }\n\
                       static void swap(Object[] all) { }\n\
                       static void stored(Class<?> c) throws Exception { for (Field f : c.getFields()) { f.set(null, null); } }\n\
                       static Object call(Method m) throws Exception { return m.invoke(null); }\n\
                       static Object updater() { return java.util.concurrent.atomic.AtomicReferenceFieldUpdater.newUpdater(Uses.class, Object.class, \"slot\"); }\n\
                       static Object handles() { return java.lang.invoke.MethodHandles.lookup(); }\n\
                     }\n",
                ),
                (
                    "demo/UsesMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class UsesMixin {\n\
                       void made() { Uses.made(String.class); }\n\
                       void deep() { Uses.deep(String.class); }\n\
                       void length() { Uses.length(null); }\n\
                       void set() { Uses.set(null); }\n\
                       void types() { Uses.types(null); }\n\
                       void strings() { Uses.strings(null); }\n\
                       void numbers() { Uses.numbers(1); }\n\
                       void enums() { Uses.enums(null); }\n\
                       void pair() { Uses.pair(null); }\n\
                       void loose() { Uses.loose(null); }\n\
                       void field() throws Exception { Uses.field(null); }\n\
                       void listed() throws Exception { Uses.listed(String.class); }\n\
                       void given() throws Exception { Uses.given(null, null); }\n\
                       void cast() throws Exception { Uses.cast(null, null); }\n\
                       void swapped() throws Exception { Uses.swapped(null, null); }\n\
                       void fetched() throws Exception { Uses.fetched(null); }\n\
                       void handed() throws Exception { Uses.handed(null); }\n\
                       void stored() throws Exception { Uses.stored(null); }\n\
                       void call() throws Exception { Uses.call(null); }\n\
                       void updater() { Uses.updater(); }\n\
                       void handles() { Uses.handles(); }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let s = summary(&classes, "demo/UsesMixin");
        for (name, harmless) in [
            ("made", "java/lang/reflect/Array#newInstance"),
            ("deep", "java/lang/reflect/Array#newInstance"),
            ("length", "java/lang/reflect/Array#getLength"),
            ("types", "java/lang/runtime/SwitchBootstraps#typeSwitch"),
            ("strings", "java/lang/runtime/SwitchBootstraps#typeSwitch"),
            ("pair", "java/lang/runtime/ObjectMethods#bootstrap"),
        ] {
            let e = &member(&s, name).effects;
            assert!(!e.reflective(), "{name}: {:?}", e.reflection);
            assert!(e.complete(), "{name}: {:?}", e.opaque);
            assert_eq!(
                e.harmless_reflection.iter().collect::<Vec<_>>(),
                [harmless],
                "{name}"
            );
        }
        // The components a record method reads are named.
        let read = |member: &MemberSummary, name: &str| {
            member.effects.reads.iter().any(|f| f.name == name)
        };
        assert!(read(member(&s, "pair"), "n") && read(member(&s, "pair"), "s"));
        // An `Integer` label asks the target its `intValue`, which a mod
        // `Number` may answer.
        let numbers = &member(&s, "numbers").effects;
        assert!(!numbers.reflective() && !numbers.complete());
        // wover's shape: every field it reads is a public one, but whose
        // initializer that runs is not known.
        let listed = &member(&s, "listed").effects;
        assert!(!listed.reflective(), "{:?}", listed.reflection);
        assert!(!listed.complete());
        // A component of any other type answers with its own hashCode.
        let loose = &member(&s, "loose").effects;
        assert!(!loose.reflective() && !loose.complete());
        // This fixture has one enum switch. Even with --release 21, javac 21
        // emits enumSwitch and javac 25 emits typeSwitch with an EnumDesc.
        // Require the actual bootstrap to be reported as reflective.
        let uses = &classes["demo/Uses"];
        let enum_bootstrap = if uses.bootstrap_methods.iter().any(|b| {
            matches!(uses.pool.get(b.method_ref as usize),
                Some(Cp::MethodHandle { reference_index, .. })
                if uses.method_ref(*reference_index).is_ok_and(|m|
                    m.owner == SWITCH_BOOTSTRAPS && m.name == "enumSwitch"))
        }) {
            "java/lang/runtime/SwitchBootstraps#enumSwitch"
        } else {
            "java/lang/runtime/SwitchBootstraps#typeSwitch"
        };
        for (name, why) in [
            ("set", "java/lang/reflect/Array#set"),
            ("field", "java/lang/Class#getDeclaredField"),
            // A `Field` that may not be from the method's own `getFields`.
            ("given", "java/lang/reflect/Field#get"),
            ("cast", "java/lang/reflect/Field#get"),
            ("swapped", "java/lang/reflect/Field#get"),
            ("fetched", "java/lang/reflect/Field#get"),
            ("handed", "java/lang/reflect/Field#get"),
            ("stored", "java/lang/reflect/Field#set"),
            ("call", "java/lang/reflect/Method#invoke"),
            (
                "updater",
                "java/util/concurrent/atomic/AtomicReferenceFieldUpdater#newUpdater",
            ),
            ("handles", "java/lang/invoke/MethodHandles#lookup"),
            ("enums", enum_bootstrap),
        ] {
            let e = &member(&s, name).effects;
            assert!(e.reflection.contains(why), "{name}: {:?}", e.reflection);
        }
    }

    /// The two pack handlers on `BlockStateBase` that only F-2's flag stopped,
    /// in the shape javap shows. balm's `getDestroyProgress` reaches
    /// `Array.newInstance` through the initializer of its event class; wover's
    /// `onExplosionHit` reaches a public-field listing through three class
    /// initializers, a record's `equals` and a switch on `Class` labels. The
    /// controls take the same routes to code that can reach a block state.
    #[test]
    fn the_packs_block_state_handlers_are_not_reflective() {
        let Some(classes) = javac_release(
            "21",
            "block-state-handlers",
            &[
                (
                    "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
                    "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R r) {} }",
                ),
                (
                    "demo/Events.java",
                    "package demo;\n\
                     import java.util.function.Function;\n\
                     public class Events {\n\
                       public interface DigSpeed { float speed(float f); }\n\
                       public static final ArrayEvent<DigSpeed> DIG_SPEED = createArrayBacked(DigSpeed.class, all -> f -> { for (DigSpeed d : all) { f = d.speed(f); } return f; });\n\
                       static <T> ArrayEvent<T> createArrayBacked(Class<? super T> type, Function<T[], T> factory) { return new ArrayEvent<>(type, factory); }\n\
                       public static final class ArrayEvent<T> {\n\
                         private final T[] handlers;\n\
                         private final T invoker;\n\
                         @SuppressWarnings(\"unchecked\")\n\
                         ArrayEvent(Class<? super T> type, Function<T[], T> factory) { handlers = (T[]) java.lang.reflect.Array.newInstance(type, 0); invoker = factory.apply(handlers); }\n\
                         public T invoker() { return invoker; }\n\
                       }\n\
                     }\n",
                ),
                (
                    "demo/Codecs.java",
                    "package demo;\n\
                     import java.lang.reflect.*;\n\
                     import java.util.*;\n\
                     public class Codecs {\n\
                       static final Object SOUNDS = Constants.SOUNDS.byName;\n\
                       static void touch() { }\n\
                       static final class Constants { static final Names<String> SOUNDS = Names.of(Locale.class, String.class); }\n\
                       static final class Names<T> {\n\
                         final Map<String, T> byName = new LinkedHashMap<>();\n\
                         static <T> Names<T> of(Class<?> holder, Class<T> type) {\n\
                           Names<T> names = new Names<>();\n\
                           for (Field f : holder.getFields()) {\n\
                             if (!Modifier.isStatic(f.getModifiers()) || f.getType() != type) { continue; }\n\
                             try { T value = type.cast(f.get(null)); names.byName.put(f.getName().toLowerCase(Locale.ROOT), value); }\n\
                             catch (IllegalAccessException e) { throw new IllegalStateException(e); }\n\
                           }\n\
                           return names;\n\
                         }\n\
                       }\n\
                     }\n",
                ),
                (
                    "demo/HomeLogic.java",
                    "package demo;\n\
                     public class HomeLogic {\n\
                       record Ref(Object registry, Object id) {}\n\
                       sealed interface Button permits Close, Back {}\n\
                       static final class Close implements Button {}\n\
                       static final class Back implements Button {}\n\
                       static void onBedExploded(Object state) { Codecs.touch(); reserved(null, null); icon(null); }\n\
                       static boolean reserved(Ref a, Ref b) { return a.equals(b); }\n\
                       static int icon(Button b) { return switch (b) { case Close c -> 1; case Back c -> 2; }; }\n\
                     }\n",
                ),
                (
                    "demo/Pokes.java",
                    "package demo;\n\
                     public class Pokes {\n\
                       static final Object GRAPH = poke(null);\n\
                       static void touch() { }\n\
                       static Object poke(Object state) { try { return state.getClass().getDeclaredField(\"graph\").get(state); } catch (Exception e) { return null; } }\n\
                     }\n",
                ),
                (
                    "demo/StateMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class StateMixin {\n\
                       @Inject(method = \"getDestroyProgress\", at = @At(\"RETURN\"), cancellable = true)\n\
                       public void digSpeed(CallbackInfoReturnable<Float> cir) { cir.setReturnValue(Events.DIG_SPEED.invoker().speed(1f)); }\n\
                       @Inject(method = \"onExplosionHit\", at = @At(\"HEAD\"))\n\
                       private void bedExploded(CallbackInfo ci) { HomeLogic.onBedExploded(this); }\n\
                       private record Seen(Object state, int n) { }\n\
                       @Inject(method = \"onExplosionHit\", at = @At(\"HEAD\"))\n\
                       private void nestedRecord(CallbackInfo ci) { new Seen(this, 1).hashCode(); }\n\
                       @Inject(method = \"onExplosionHit\", at = @At(\"HEAD\"))\n\
                       private void pokesInClinit(CallbackInfo ci) { Pokes.touch(); }\n\
                     }\n",
                ),
            ],
        ) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let s = summary(&classes, "demo/StateMixin");
        for (name, reached) in [
            ("digSpeed", &["java/lang/reflect/Array#newInstance"][..]),
            (
                "bedExploded",
                &[
                    "java/lang/Class#getFields",
                    "java/lang/reflect/Field#get",
                    "java/lang/reflect/Field#getModifiers",
                    "java/lang/reflect/Field#getName",
                    "java/lang/reflect/Field#getType",
                    "java/lang/reflect/Modifier#isStatic",
                    "java/lang/runtime/ObjectMethods#bootstrap",
                    "java/lang/runtime/SwitchBootstraps#typeSwitch",
                ],
            ),
            // A record nested in the Mixin: its own methods name their fields.
            (
                "nestedRecord",
                &["java/lang/runtime/ObjectMethods#bootstrap"],
            ),
        ] {
            let e = &member(&s, name).effects;
            assert!(!e.reflective(), "{name}: {:?}", e.reflection);
            // The route was followed to its end, not cut short.
            assert_eq!(
                e.harmless_reflection.iter().collect::<Vec<_>>(),
                reached,
                "{name}"
            );
            assert!(!e.may_write("graph", "Ljava/lang/Object;"), "{name}");
        }
        assert!(member(&s, "pokesInClinit").effects.reflective());
    }

    /// A closure is not called harmless on the part of it that was read: a long
    /// one is followed to its end, and one past the cap is reflective.
    #[test]
    fn an_unread_rest_of_a_closure_is_reflective() {
        // `m0` calls `m1`, and so on: `length` methods, then `end`.
        let chain = |class: &str, length: usize, end: &str| {
            let mut source = format!("package demo; public class {class} {{\n");
            for i in 0..length - 1 {
                source += &format!("static void m{i}() {{ m{}(); }}\n", i + 1);
            }
            source + &format!("static void m{}() {{ {end} }}\n}}\n", length - 1)
        };
        let poke = "try { Object.class.getDeclaredField(\"graph\"); } catch (Exception e) { }";
        // Reflective from its first method on: not worth following to the end.
        let early = chain("Early", 2000, poke).replacen("m1();", &format!("m1(); {poke}"), 1);
        let brief = chain("Brief", 100, "").replacen("m1();", &format!("m1(); {poke}"), 1);
        let (clean, pokes, past) = (
            chain("Clean", 2000, ""),
            chain("Pokes", 2000, poke),
            chain("Past", MAX_CLOSURE + 1, ""),
        );
        let Some(classes) = compile(
            "long-closures",
            &[
                ("demo/Clean.java", &clean),
                ("demo/Pokes.java", &pokes),
                ("demo/Past.java", &past),
                ("demo/Early.java", &early),
                ("demo/Brief.java", &brief),
                (
                    "demo/EarlyMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class EarlyMixin { void early() { Early.m0(); } }\n",
                ),
                (
                    "demo/BriefMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class BriefMixin { void brief() { Brief.m0(); } }\n",
                ),
                (
                    "demo/LongMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class LongMixin { void clean() { Clean.m0(); } void pokes() { Pokes.m0(); } void past() { Past.m0(); } }\n",
                ),
            ],
        ) else {
            return;
        };
        let s = summary(&classes, "demo/LongMixin");
        let clean = &member(&s, "clean").effects;
        assert!(clean.complete() && !clean.reflective(), "{clean:?}");
        let pokes = &member(&s, "pokes").effects;
        assert!(pokes.complete());
        assert_eq!(
            pokes.reflection.iter().collect::<Vec<_>>(),
            ["java/lang/Class#getDeclaredField"]
        );
        let past = &member(&s, "past").effects;
        assert!(past.reflective() && !past.complete() && past.cut);
        assert!(past.may_write("any", "I") && !clean.may_write("any", "I"));
        assert!(!clean.cut && !pokes.cut);
        // The stores a cut closure names are not all it makes, so it keeps no
        // static; one read to its end is judged by the stores it names.
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        let reach = ClinitReach::pinned(&[], false);
        for (mixin, name, cut) in [
            ("demo/EarlyMixin", "early", true),
            ("demo/BriefMixin", "brief", false),
        ] {
            let s = summary(&classes, mixin);
            let e = &member(&s, name).effects;
            assert!(e.reflective(), "{name}");
            assert_eq!(e.cut, cut, "{name}");
            assert_eq!(s.keeps_declared_statics(&lookup, &reach), !cut, "{name}");
        }
        let (long, _) = trace_reflection("demo/LongMixin", &lookup);
        assert!(member(&long, "past").effects.cut);
        // The same operation before and after the ordinary cut must be
        // attributed to both callers. The ordinary cache remains strict.
        let (traced, sites) = trace_reflection("demo/EarlyMixin", &lookup);
        let effects = &member(&traced, "early").effects;
        assert!(!effects.cut && effects.reflective());
        assert_eq!(sites.0.len(), 2);
        for method in ["m0", "m1999"] {
            assert!(
                sites.0[&("demo/Early".into(), method.into())]
                    .contains("java/lang/Class#getDeclaredField")
            );
        }
        assert!(
            member(&summary(&classes, "demo/EarlyMixin"), "early")
                .effects
                .cut
        );
        let (_, new_sites) = trace_reflection("demo/EarlyMixin", &|n| {
            lookup(n).filter(|_| n != "demo/Early")
        });
        assert!(new_sites.0.is_empty());
    }

    /// A dynamic constant runs an unknown bootstrap: javac writes one for a
    /// pattern switch that mixes enum constants with other types (an
    /// `EnumDesc` label), and that switch is then not pinned either.
    #[test]
    fn a_dynamic_constant_is_unknown_code() {
        let Some(classes) = javac_release(
            "21",
            "dynamic-constant",
            &[
                (
                    "demo/Sort.java",
                    "package demo; public sealed interface Sort permits Sort.K, Sort.O { enum K implements Sort { A, B } final class O implements Sort {} }",
                ),
                (
                    "demo/SortMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class SortMixin { int sort(Sort s) { return switch (s) { case Sort.K.A -> 1; case Sort.K.B -> 2; case Sort.O o -> 3; }; } }\n",
                ),
            ],
        ) else {
            return;
        };
        let classes: BTreeMap<String, ClassFile> = classes
            .iter()
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let s = summary(&classes, "demo/SortMixin");
        let e = &member(&s, "sort").effects;
        assert!(e.reflective() && !e.complete(), "{e:?}");
        assert!(
            e.reflection
                .contains("java/lang/runtime/SwitchBootstraps#typeSwitch"),
            "{:?}",
            e.reflection
        );
    }

    /// Review (w1220-p3): a virtual or interface call whose method the mod
    /// type inherits from a mod superinterface runs mod code the walk never
    /// read. The summary must be incomplete, not "a call to Object".
    #[test]
    fn review_p3_inherited_interface_method_is_not_complete() {
        let mixin = |name: &str, cast: &str| {
            format!(
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(net.minecraft.Target.class)\n\
                 public abstract class {name} {{\n\
                   @Inject(method = \"hook\", at = @At(\"HEAD\"))\n\
                   private void h(Object s, CallbackInfo ci) {{ (({cast}) s).poke(this); }}\n\
                 }}\n"
            )
        };
        let (via_iface, via_abstract) = (
            mixin("ViaIface", "SubPoke"),
            mixin("ViaAbstract", "AbsPoke"),
        );
        let Some(classes) = compile(
            "review-inherited",
            &[
                (
                    "demo/BasePoke.java",
                    "package demo; public interface BasePoke { void poke(Object o); }",
                ),
                (
                    "demo/SubPoke.java",
                    "package demo; public interface SubPoke extends BasePoke { }",
                ),
                (
                    "demo/AbsPoke.java",
                    "package demo; public abstract class AbsPoke implements BasePoke { }",
                ),
                ("demo/ViaIface.java", &via_iface),
                ("demo/ViaAbstract.java", &via_abstract),
            ],
        ) else {
            return;
        };
        for mixin in ["demo/ViaIface", "demo/ViaAbstract"] {
            let s = summary(&classes, mixin);
            let h = member(&s, "h");
            assert!(
                !h.effects.complete(),
                "{mixin}: an inherited mod interface method is unknown code: {:?}",
                h.effects
            );
        }
    }
}
