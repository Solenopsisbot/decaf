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
//!   `cancellable`, and what its code does, [`Walked`].
//! * [`Walked`] is over the member's own body and everything it runs. It is an allow-list that
//!   fails closed ([`crate::runtime::handler_walk`]): either every instruction was understood, and
//!   [`Walked::read`] gives the [`Effects`], or the member may do anything. No consumer can ask
//!   an unread member anything else.
//! * Field and method owners that name the Mixin itself are reported as
//!   [`Owner::Target`]: Mixin rewrites them to whichever target the member is
//!   woven into. A field is named by the class that declares it.
//! * A Mixin that cannot be read as a whole has one member that may select anything and do
//!   anything ([`MixinSummary::opaque`]).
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
use crate::runtime::{Annotation, AnnotationValue, ClassFile};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use crate::runtime::handler_walk::{Effects, Unread, Walked};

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
    /// What its code and everything it runs does, if all of it was understood.
    pub walked: Walked,
    /// The fields its own instructions store, whatever class they name. A final field of the
    /// target takes no store from any other code. `None`: not known.
    pub(crate) puts: Option<BTreeSet<(String, String)>>,
    /// The static field that one of its arguments must be, or it returns at once ([`guard`]).
    pub(crate) guard: Option<(String, String, String)>,
}

/// The static field (owner, name, descriptor) of a handler that begins
/// `if (argument != Owner.FIELD) return;`, or is one `if (argument == Owner.FIELD)`.
fn guard(file: &ClassFile, code: &[u8]) -> Option<(String, String, String)> {
    let load = |at: usize| match *code.get(at)? {
        0x19 => Some(at + 2),
        0x2a..=0x2d => Some(at + 1),
        _ => None,
    };
    let field = |at: usize| {
        (*code.get(at)? == 0xb2).then_some(())?;
        let index = u16::from_be_bytes([*code.get(at + 1)?, *code.get(at + 2)?]);
        Some((at + 3, file.field_ref(index).ok()?))
    };
    let (jump, field) = if let Some(next) = load(0) {
        field(next)?
    } else {
        let (next, field) = field(0)?;
        (load(next)?, field)
    };
    let offset = i16::from_be_bytes([*code.get(jump + 1)?, *code.get(jump + 2)?]);
    let target = jump.checked_add_signed(isize::from(offset))?;
    // Where it goes when the two differ.
    let other = match *code.get(jump)? {
        0xa5 => jump + 3,
        0xa6 => target,
        _ => return None,
    };
    (*code.get(other)? == 0xb1).then_some((field.owner, field.name, field.descriptor))
}

/// The fields `code` stores, by name and descriptor.
fn puts(file: &ClassFile, code: &[u8]) -> Option<BTreeSet<(String, String)>> {
    let (mut out, mut pc) = (BTreeSet::new(), 0);
    while pc < code.len() {
        if matches!(code[pc], 0xb3 | 0xb5) {
            let index = u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]);
            let field = file.field_ref(index).ok()?;
            out.insert((field.name, field.descriptor));
        }
        pc += crate::runtime::reference_identity::instruction_length(code, pc)?;
    }
    Some(out)
}

impl MemberSummary {
    /// Whether this stands for what an annotation nobody here knows may make of the member
    /// ([`custom_injector`]).
    pub(crate) fn of_unknown_injector(&self) -> bool {
        matches!(&self.role, Role::Injector(name) if name.contains('/'))
    }
}

/// The interfaces a Mixin adds to its target, with all they extend.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Brought {
    /// The instance methods they declare. An abstract one hides a default above it too.
    pub methods: BTreeSet<(String, String)>,
    /// Those with no class file here, a game interface say. Nothing is known of their methods.
    pub unread: Vec<String>,
}

/// One selected Mixin class. See the module contract.
#[derive(Clone, Debug)]
pub struct MixinSummary {
    pub mixin: String,
    pub targets: Vec<String>,
    pub interfaces: Vec<String>,
    /// What those bring to the target.
    pub(crate) brought: Brought,
    /// Fields the Mixin adds (neither `@Shadow` nor inherited).
    pub added_fields: Vec<(String, String)>,
    /// `@Shadow @Mutable` fields and `@Mutable` accessors: target fields made
    /// non-final for every class.
    pub mutable: Vec<(String, String)>,
    pub members: Vec<MemberSummary>,
    /// Why the class as a whole could not be read, or may be other than it was read. The members
    /// then have one that may do anything ([`Self::unread`]).
    pub opaque: Option<String>,
}

impl MixinSummary {
    /// A Mixin that could not be read as a whole. Its one member stands for all it may have: it
    /// may select anything and do anything, so a consumer that only looks at the members refuses.
    pub(crate) fn unread(mixin: &str, reason: String) -> Self {
        let mut summary = Self {
            mixin: mixin.to_owned(),
            targets: Vec::new(),
            interfaces: Vec::new(),
            brought: Brought::default(),
            added_fields: Vec::new(),
            mutable: Vec::new(),
            members: Vec::new(),
            opaque: None,
        };
        summary.refuse(reason);
        summary
    }

    /// Mark the whole Mixin as one that may do anything, for `reason`. See [`Self::unread`].
    pub(crate) fn refuse(&mut self, reason: String) {
        self.members.push(MemberSummary {
            name: "<unread>".into(),
            descriptor: "()V".into(),
            access: 0,
            role: Role::Injector("unread/Mixin".into()),
            selectors: vec![Selector::Unresolved("<unread>".into())],
            points: vec![Point::Other("<unread>".into())],
            cancellable: true,
            walked: Walked::unread(reason.clone()),
            puts: None,
            guard: None,
        });
        self.opaque.get_or_insert(reason);
    }

    /// Mark every member with code as unread, for `why`. The Mixin's shape stays known.
    pub(crate) fn refuse_members(&mut self, why: &str) {
        for member in &mut self.members {
            if !matches!(member.role, Role::Shadow | Role::Accessor | Role::Invoker) {
                member.walked = member.walked.clone().and(&Walked::unread(why));
                (member.puts, member.guard) = (None, None);
            }
        }
    }

    /// Whether any code of the Mixin may store to a field of this name and type.
    pub fn may_write(&self, name: &str, descriptor: &str) -> bool {
        self.opaque.is_some()
            || self
                .members
                .iter()
                .any(|member| member.walked.may_write(name, descriptor))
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
    ///   stores a target field, may not return, or was not read;
    /// * any member that was not read, or stores a target field, however the
    ///   owner is spelled (a non-final static is writable). A read member
    ///   stores into no array but its own, so a static array keeps its contents.
    ///
    /// Resolution (JVMS 5.4.3.2: the class's own fields, then its
    /// superinterfaces, then its superclass) changes when the Mixin adds a
    /// field, or adds an interface that is not a linked leaf interface
    /// without fields. `lookup` resolves those interfaces. An unreadable
    /// summary keeps nothing. Reflection and `Unsafe` from code that runs
    /// later are the global hazard any mod code is, not a property of the
    /// Mixin.
    pub fn keeps_declared_statics(&self, lookup: &Lookup<'_, '_>, reach: &ClinitReach) -> bool {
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
            let Ok(effects) = member.walked.read() else {
                return false;
            };
            if effects.writes.iter().any(target_field) {
                return false;
            }
            match member.role {
                // Its summary names `<clinit>` because that is where it is
                // merged: judged by its body, not its selector.
                Role::StaticInitializer => return !effects.stops,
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

pub(crate) type Lookup<'l, 'a> = dyn Fn(&str) -> Option<&'a ClassFile> + 'l;

type SummaryEntry = (Vec<(String, Option<ClassFile>)>, Arc<MixinSummary>);
type SummaryCache = std::cell::RefCell<BTreeMap<String, SummaryEntry>>;

thread_local! {
    static CACHE: SummaryCache = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn same(a: Option<&ClassFile>, b: Option<&ClassFile>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(&a.0, &b.0),
        (None, None) => true,
        _ => false,
    }
}

/// Summarize one Mixin class. `lookup` resolves mod and Mixin classes by internal name. Game and
/// JDK classes are never asked for.
///
/// `lookup` must answer none for a mod class that a selected Mixin edits, except the Mixin
/// itself: the code in its jar is then not the code that runs ([`beside_edits`]).
pub fn summarize(mixin: &str, lookup: &Lookup<'_, '_>) -> Arc<MixinSummary> {
    let cached = CACHE.with(|cache| {
        let cache = cache.borrow();
        let (read, summary) = cache.get(mixin)?;
        read.iter()
            .all(|(name, file)| same(lookup(name), file.as_ref()))
            .then(|| Arc::clone(summary))
    });
    if let Some(summary) = cached {
        return summary;
    }
    let mut walk = Walk {
        lookup,
        read: BTreeMap::new(),
        shadows: BTreeSet::new(),
    };
    let summary = Arc::new(walk.mixin(mixin));
    let read = walk.read.into_iter().collect();
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() > 4096 {
            cache.clear();
        }
        cache.insert(mixin.to_owned(), (read, Arc::clone(&summary)));
    });
    summary
}

/// `lookup` for the summary of `mixin`, without the classes `edited` says some Mixin edits.
pub(crate) fn beside_edits<'l, 'a>(
    mixin: &'l str,
    lookup: &'l Lookup<'l, 'a>,
    edited: &'l dyn Fn(&str) -> bool,
) -> impl Fn(&str) -> Option<&'a ClassFile> + use<'l, 'a> {
    move |name| lookup(name).filter(|_| name == mixin || !edited(name))
}

struct Walk<'l, 'a> {
    lookup: &'l Lookup<'l, 'a>,
    /// Every class asked for, with the answer, for the cache check.
    read: BTreeMap<String, Option<ClassFile>>,
    /// The summarized Mixin's `@Shadow` methods: calls to them are calls to
    /// the target's own member, never into the Mixin's placeholder body.
    shadows: BTreeSet<(String, String)>,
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

/// The other names Mixin may bind the `@Shadow` member `name` to, or `None` when it can only be
/// the target's member of that name. Mixin tries the name and then each of the `aliases`
/// (`TargetClassContext.findAliasedField`, sponge-mixin 0.17.5), and takes a `prefix`, `shadow$`
/// unless it is given, off a method. Which one the target has is the game's to say.
fn other_names(name: &str, tags: &[Annotation]) -> Result<Option<Vec<String>>, &'static str> {
    let Some(tag) = tags.iter().find(|a| a.descriptor.as_str() == SHADOW) else {
        return Ok(None);
    };
    let aliases = match tag.values.get("aliases") {
        None => Vec::new(),
        // One that cannot be read may be any name: mark the Mixin opaque rather than guessing.
        value => strings(value).ok_or("unreadable @Shadow aliases")?,
    };
    let prefixed = tag.values.contains_key("prefix") || name.starts_with("shadow$");
    Ok((prefixed || !aliases.is_empty()).then_some(aliases))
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
    custom.walked = Walked::unread(format!("unknown injector @{name}"));
    (custom.puts, custom.guard) = (None, None);
    custom
}

pub(crate) fn game(owner: &str) -> bool {
    owner.starts_with("net/minecraft/") || owner.starts_with("com/mojang/")
}

pub(crate) fn jdk(owner: &str) -> bool {
    owner.starts_with("java/")
        || owner.starts_with("javax/")
        || owner.starts_with("jdk/")
        || owner.starts_with("sun/")
        || owner.starts_with("com/sun/")
}

/// Feed every policy constant of this module into the persistent selection cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"mixin_handlers-v8");
    for name in PLAIN_ANNOTATIONS {
        sink(name.as_bytes());
    }
    crate::runtime::handler_walk::feed_cache_schema(sink);
}

impl Walk<'_, '_> {
    fn class(&mut self, name: &str) -> Option<ClassFile> {
        let file = (self.lookup)(name).cloned();
        self.read.insert(name.to_owned(), file.clone());
        file
    }

    fn brought(&mut self, interfaces: &[String]) -> Brought {
        let mut out = Brought::default();
        let (mut todo, mut seen) = (interfaces.to_vec(), BTreeSet::new());
        while let Some(name) = todo.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(file) = self.class(&name) else {
                out.unread.push(name);
                continue;
            };
            let instance = file.methods.iter().filter(|m| m.access & 0x0008 == 0);
            let named = instance.map(|m| (m.name.to_string(), m.descriptor.to_string()));
            out.methods.extend(named);
            todo.extend(file.meta.interfaces.iter().cloned());
        }
        out
    }

    fn mixin(&mut self, mixin: &str) -> MixinSummary {
        let mut summary = MixinSummary {
            mixin: mixin.to_owned(),
            targets: Vec::new(),
            interfaces: Vec::new(),
            brought: Brought::default(),
            added_fields: Vec::new(),
            mutable: Vec::new(),
            members: Vec::new(),
            opaque: None,
        };
        let Some(file) = self.class(mixin) else {
            return MixinSummary::unread(mixin, format!("unresolved mixin {mixin}"));
        };
        let Some(tag) = file
            .annotations
            .iter()
            .find(|a| a.descriptor.as_str() == MIXIN)
        else {
            return MixinSummary::unread(mixin, format!("{mixin} has no @Mixin"));
        };
        summary.targets = crate::runtime::mixin_target_owners(tag);
        summary.interfaces = file.meta.interfaces.clone();
        summary.brought = self.brought(&summary.interfaces);
        let Ok((fields, methods)) = member_annotation_values(&file) else {
            return MixinSummary::unread(
                mixin,
                format!("unreadable member annotations in {mixin}"),
            );
        };
        let soft = &file.meta.soft_implements;
        let has = |tags: Option<&Vec<Annotation>>, d: &str| {
            tags.is_some_and(|t| t.iter().any(|a| a.descriptor.as_str() == d))
        };
        // Shadows that Mixin may bind to a target member of another name.
        let mut renamed = BTreeSet::new();
        for field in &file.fields {
            let tags = fields.get(&format!("{}|{}", field.name, field.descriptor));
            let key = (field.name.to_string(), field.descriptor.to_string());
            if has(tags, SHADOW) {
                let aliases = match tags.map(|tags| other_names(&field.name, tags)) {
                    Some(Ok(aliases)) => aliases,
                    Some(Err(why)) => {
                        summary.opaque = Some(why.into());
                        None
                    }
                    None => None,
                };
                if let Some(aliases) = &aliases {
                    renamed.insert(key.clone());
                    if has(tags, MUTABLE) {
                        let named = |name: &String| (name.clone(), key.1.clone());
                        summary.mutable.extend(aliases.iter().map(named));
                    }
                }
                if has(tags, MUTABLE) {
                    summary.mutable.push(key);
                }
            } else {
                summary.added_fields.push(key);
            }
        }
        for method in &file.methods {
            if let Some(tags) = methods.get(&format!("{}|{}", method.name, method.descriptor))
                && tagged(tags, SHADOW)
            {
                let key = (method.name.to_string(), method.descriptor.to_string());
                match other_names(&method.name, tags) {
                    Ok(Some(_)) => {
                        renamed.insert(key.clone());
                    }
                    Err(why) => {
                        summary.opaque = Some(why.into());
                        renamed.insert(key.clone());
                    }
                    Ok(None) => {}
                }
                self.shadows.insert(key);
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
                walked: Walked::no_code(),
                puts: Some(BTreeSet::new()),
                guard: None,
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
            if method.code.is_some() && member.role != Role::Shadow {
                let start = crate::runtime::handler_walk::Member {
                    mixin,
                    name: &member.name,
                    descriptor: &member.descriptor,
                    shadows: &self.shadows,
                    injected: matches!(&member.role, Role::Injector(kind) if kind == "Inject"),
                    cancellable: member.cancellable,
                };
                member.walked = crate::runtime::handler_walk::walk(&start, self.lookup, &mut self.read);
                if let Some(code) = method.code.as_deref() {
                    member.puts = puts(&file, code)
                        .filter(|fields| fields.iter().all(|field| !renamed.contains(field)));
                    if matches!(&member.role, Role::Injector(kind) if kind == "Inject") {
                        member.guard = guard(&file, code);
                    }
                }
            } else if method.access & 0x0100 != 0 {
                member.walked = Walked::unread(format!("{mixin}#{} is native", member.name));
            }
            if let Some(reason) = unreadable {
                member.walked = member.walked.and(&Walked::unread(format!(
                    "{reason} on {mixin}#{}{}",
                    member.name, member.descriptor
                )));
            }
            let custom = unknown_injector(method).map(|name| custom_injector(&member, name));
            summary.members.push(member);
            summary.members.extend(custom);
        }
        for member in &mut summary.members {
            let other = |owner: &Owner, name: &String, descriptor: &String| {
                *owner == Owner::Target && renamed.contains(&(name.clone(), descriptor.clone()))
            };
            let hit = member.walked.read().ok().and_then(|e| {
                let mut fields = e.reads.iter().chain(&e.writes);
                fields
                    .find(|f| other(&f.owner, &f.name, &f.descriptor))
                    .map(|f| f.name.clone())
                    .or_else(|| {
                        let mut calls = e.calls.iter();
                        calls
                            .find(|c| other(&c.owner, &c.name, &c.descriptor))
                            .map(|c| c.name.clone())
                    })
            });
            if let Some(name) = hit {
                member.walked = Walked::unread(format!(
                    "{mixin}#{} uses the @Shadow {name}, which may stand for a member of another name",
                    member.name
                ));
            }
        }
        summary
    }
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
            "package org.spongepowered.asm.mixin; public @interface Shadow { String prefix() default \"shadow$\"; String[] aliases() default {}; }",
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
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo { public void cancel() {} public boolean isCancelled() { return false; } public String getId() { return null; } }",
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
    use super::testing::javac;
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
            assert!(own.walked.read().is_ok(), "{name}");
            assert_eq!(custom.role, Role::Injector(annotation.into()), "{name}");
            assert!(custom.selectors[0].may_select("<init>"), "{name}");
            assert!(matches!(custom.points[..], [Point::Other(_)]) && custom.cancellable);
            assert!(custom.walked.read().is_err(), "{name}");
            assert!(custom.walked.may_write("anything", "I"), "{name}");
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
                         if (Holder.LAYERS == state) return;\n\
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
        let effects = hook.walked.read().unwrap();
        // The shadow write maps to the woven target; the interface field read
        // runs the holder's initializer.
        assert!(effects.writes.contains(&FieldKey {
            owner: Owner::Target,
            name: "value".into(),
            descriptor: "Ljava/lang/Object;".into(),
        }));
        assert!(hook.walked.may_write("value", "Ljava/lang/Object;"));
        assert!(!hook.walked.may_write("graph", "Ljava/lang/Object;"));
        assert!(effects.initializes.contains("demo/Holder"));
        assert!(!effects.stops);
        assert_eq!(member(&s, "has").role, Role::Shadow);
        // A member inherited from the game superclass is the target's own: its code is not here.
        let inherit = summary(&classes, "demo/InheritMixin");
        let inherited = member(&inherit, "inherited").walked.read().unwrap_err();
        assert!(
            inherited.to_string().contains("net/minecraft/Target"),
            "{inherited}"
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
    fn a_mutable_shadow_is_named() {
        let Some(classes) = compile(
            "mutable",
            &[(
                "demo/WriteMixin.java",
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 @Mixin(net.minecraft.Target.class)\n\
                 public abstract class WriteMixin { @Shadow @Mutable @Final protected Object graph; void m() { graph = null; } }\n",
            )],
        ) else {
            return;
        };
        let s = summary(&classes, "demo/WriteMixin");
        assert_eq!(
            s.mutable,
            [("graph".to_owned(), "Ljava/lang/Object;".to_owned())]
        );
        assert!(member(&s, "m").walked.read().is_ok());
        assert!(s.may_write("graph", "Ljava/lang/Object;"));
        assert!(!s.may_write("value", "Ljava/lang/Object;"));
    }

    /// The jar of a mod class that a selected Mixin edits is not the code that runs, and the
    /// Mixin's own class is still read.
    #[test]
    fn a_class_some_mixin_edits_is_not_read() {
        let Some(classes) = compile(
            "edited",
            &[
                (
                    "demo/Helper.java",
                    "package demo; public class Helper { static void help() { } }",
                ),
                (
                    "demo/CallMixin.java",
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(net.minecraft.Target.class)\n\
                     public abstract class CallMixin { void m() { Helper.help(); } }\n",
                ),
            ],
        ) else {
            return;
        };
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        let read = |edited: &str| {
            let edited = |name: &str| name == edited;
            let lookup = beside_edits("demo/CallMixin", &lookup, &edited);
            let s = summarize("demo/CallMixin", &lookup);
            member(&s, "m").walked.read().is_ok()
        };
        assert!(read("demo/Other"));
        assert!(read("demo/CallMixin"));
        assert!(!read("demo/Helper"));
    }

    /// A Mixin whose class cannot be read has a member that may do anything, so a rule over its
    /// members refuses without asking `opaque`.
    #[test]
    fn an_unreadable_mixin_has_an_unread_member() {
        let s = summarize("demo/Gone", &|_| None);
        assert!(s.opaque.is_some());
        assert!(s.members.iter().any(|m| {
            m.walked.read().is_err() && m.selectors.iter().any(|s| s.may_select("anything"))
        }));
        assert!(s.may_write("anything", "I"));
    }
}
