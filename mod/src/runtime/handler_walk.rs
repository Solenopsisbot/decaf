//! What the code of a selected Mixin's member does, when all of it is understood.
//!
//! The walk is an allow-list and it fails closed. A member is [`Walked`] with [`Effects`] only
//! if every instruction of its body, and of every method it runs, is one this module lists and
//! understands. One instruction outside the list makes the member [`Unread`], and an unread
//! member may do anything. There is no answer in between: [`Walked::read`] is the only way to
//! the effects, so a consumer cannot ask an unread member what it writes.
//!
//! # What is on the list
//!
//! * The instructions that only move, compute, compare, test and branch, and `athrow`.
//! * Field reads and writes. The owner is the class that declares the field, as far as the mods'
//!   own classes say, so a field inherited from a game class is named by the game class.
//! * A store into an array the same method created.
//! * `new` of a mod's class, or of a JDK class whose constructor is in [`JDK`].
//! * A call whose target is known at the call site: `invokestatic`, `invokespecial`, and a
//!   virtual or interface call whose method is `private` or `final`, whose class is `final`, or
//!   whose receiver was made with `new` in walked code and has not left it. The target is walked
//!   under the same rules, with the arguments of this call site, or it is one of [`JDK`].
//! * The methods of the `CallbackInfo` an injector is handed ([`CALLBACK`]).
//! * `LambdaMetafactory.metafactory`, when the method it names is walked and the function object
//!   stays in walked code, and `StringConcatFactory` over values of [`JDK_FINAL`] classes.
//!
//! # What is not, and why nothing excuses it
//!
//! Decaf has no game bytecode at run time, so a game method is a missing class file: it may
//! dispatch into any mod's override. A call on an object whose class is not known may run any
//! mod's code. So may a JDK method that is handed an object of a class a mod can write: it can
//! call `equals`, `hashCode`, `toString` or `compareTo` on it, or run it. A class that some
//! selected Mixin edits is not the code that runs (`lookup` answers none for it,
//! [`crate::runtime::mixin_handlers`]).
//!
//! An object the walk follows (one of a mod's class, or a lambda) must stay where the walk sees
//! it. When it is stored, returned, thrown or handed to the JDK, its methods run where this walk
//! does not look, with the private access of the Mixin when its class is nested there.
//!
//! [`Effects::stops`] says that the code may not return normally. A consumer that lets a member
//! run inside the method it answers for must ask it.
use crate::runtime::mixin_handlers::{CallKey, FieldKey, Lookup, Owner, game, jdk};
use crate::runtime::reference_identity::{fixed_effect, successors, words};
use crate::runtime::{ClassFile, Cp, MethodRef, class_name, descriptor_arguments, return_desc};
use std::collections::{BTreeMap, BTreeSet};

/// The most methods (with the kinds of their arguments) one member's walk may visit.
const MAX_METHODS: usize = 1024;
/// The most instructions one member's walk may interpret.
const MAX_STEPS: usize = 1 << 20;
/// How many reasons an unread member keeps. The first is enough to refuse. The others say what
/// else a longer list would have to cover.
const MAX_REASONS: usize = 8;

const CALLBACK_INFO: &str = "org/spongepowered/asm/mixin/injection/callback/CallbackInfo";
const CALLBACK_RETURNABLE: &str =
    "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable";
const STRING: &str = "java/lang/String";
const STRING_BUILDER: &str = "java/lang/StringBuilder";
const CLASS: &str = "java/lang/Class";

/// Everything a member's code may do. See the module docs: it exists only for code that was read
/// to its end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub writes: BTreeSet<FieldKey>,
    pub reads: BTreeSet<FieldKey>,
    /// Every call, followed or on a list.
    pub calls: BTreeSet<CallKey>,
    /// Mod classes the code may initialize. Their initializers are walked.
    pub initializes: BTreeSet<String>,
    /// Mod classes the code instantiates. No instance leaves walked code.
    pub instances: BTreeSet<String>,
    /// Whether the code may not return normally: it may throw, or not end.
    pub stops: bool,
}

impl Effects {
    fn absorb(&mut self, other: &Effects) {
        self.writes.extend(other.writes.iter().cloned());
        self.reads.extend(other.reads.iter().cloned());
        self.calls.extend(other.calls.iter().cloned());
        self.initializes.extend(other.initializes.iter().cloned());
        self.instances.extend(other.instances.iter().cloned());
        self.stops |= other.stops;
    }
}

/// Why a member was not read: each instruction that is not on the list, as
/// `class#method(descriptor)@offset instruction: why`. Never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread(BTreeSet<String>);

impl Unread {
    pub fn reasons(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut reasons = self.reasons();
        f.write_str(reasons.next().unwrap_or("not read"))?;
        match reasons.count() {
            0 => Ok(()),
            more => write!(f, " (and {more} more)"),
        }
    }
}

/// The result of walking one member. The one way to its effects is [`Self::read`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Walked(Result<Effects, Unread>);

impl Walked {
    /// What the code does, or why it may do anything.
    pub fn read(&self) -> Result<&Effects, &Unread> {
        self.0.as_ref()
    }

    /// A member without code of its own: a shadow, an accessor or an invoker.
    pub(crate) fn no_code() -> Self {
        Self(Ok(Effects::default()))
    }

    pub(crate) fn of(effects: Effects) -> Self {
        Self(Ok(effects))
    }

    pub(crate) fn unread(why: impl Into<String>) -> Self {
        Self(Err(Unread(BTreeSet::from([why.into()]))))
    }

    /// `None` without a reason: an unread member always says why.
    pub(crate) fn unread_for(reasons: BTreeSet<String>) -> Option<Self> {
        (!reasons.is_empty()).then_some(Self(Err(Unread(reasons))))
    }

    /// Whether the code may store to a field named `name` with `descriptor`, whatever the owner:
    /// a consumer that asks about a field it protects should not depend on how a reference
    /// spells it. Code that was not read may.
    pub fn may_write(&self, name: &str, descriptor: &str) -> bool {
        self.read().map_or(true, |effects| {
            effects
                .writes
                .iter()
                .any(|f| f.name == name && f.descriptor == descriptor)
        })
    }

    /// Both, one after the other: unread if either is.
    pub(crate) fn and(self, other: &Walked) -> Self {
        match (self.0, &other.0) {
            (Ok(mut mine), Ok(theirs)) => {
                mine.absorb(theirs);
                Self(Ok(mine))
            }
            (Err(mut mine), Err(theirs)) => {
                mine.0.extend(theirs.0.iter().cloned());
                Self(Err(mine))
            }
            (Err(mine), Ok(_)) => Self(Err(mine)),
            (Ok(_), Err(theirs)) => Self(Err(theirs.clone())),
        }
    }
}

/// JDK classes that are `final`, whose instances only JDK code makes, and none of whose methods
/// calls an object of another class that a mod can write. So a value of one of these types can be
/// handed to any JDK method in [`JDK`] without a callback.
const JDK_FINAL: &[&str] = &[
    "java/lang/Boolean",
    "java/lang/Byte",
    "java/lang/Character",
    CLASS,
    "java/lang/Double",
    "java/lang/Float",
    "java/lang/Integer",
    "java/lang/Long",
    "java/lang/Short",
    STRING,
    STRING_BUILDER,
    "java/util/Locale",
    "java/util/UUID",
];

/// What the arguments of a [`JDK`] method may be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Args {
    /// Primitives, `null`, and values of [`JDK_FINAL`] classes. The method may call them.
    Known,
    /// Anything: the method calls nothing on them. A followed object still may not be handed
    /// over.
    Untouched,
}

/// The JDK methods a walked member may call: owner, names, what the arguments may be, whether the
/// method always returns normally, and why it runs no code of a mod. JDK 25 source. An instance
/// method needs a receiver of exactly the owner class: the owner is `final`, the method is, or
/// the receiver was made in walked code.
///
/// `*` stands for every method of the class: only where every method is pure for [`Args::Known`],
/// less [`NOT_PURE`].
const JDK: &[(&[&str], &[&str], Args, bool, &str)] = &[
    (
        &["java/lang/Object", "java/lang/Record"],
        &["<init>"],
        Args::Known,
        true,
        "the constructor is empty",
    ),
    (
        &["java/lang/Object"],
        &["getClass"],
        Args::Untouched,
        false,
        "final and native: it reads the object's header",
    ),
    (
        &["java/lang/Enum"],
        &["<init>"],
        Args::Known,
        true,
        "it stores the name and the ordinal",
    ),
    (
        &["java/lang/Enum"],
        &["ordinal", "name", "hashCode", "equals", "getDeclaringClass"],
        Args::Untouched,
        false,
        "final: a field read, an identity comparison, or Class.getSuperclass",
    ),
    (
        &["java/util/Objects"],
        &["requireNonNull", "isNull", "nonNull"],
        Args::Untouched,
        false,
        "a null check. The overload that takes a Supplier is in NOT_PURE",
    ),
    (
        &["java/lang/Math", "java/lang/StrictMath"],
        &["*"],
        Args::Known,
        false,
        "static functions of primitives",
    ),
    (
        &[
            "java/lang/Boolean",
            "java/lang/Byte",
            "java/lang/Character",
            "java/lang/Double",
            "java/lang/Float",
            "java/lang/Integer",
            "java/lang/Long",
            "java/lang/Short",
        ],
        &["*"],
        Args::Known,
        false,
        "a final class over one primitive. With known arguments every method computes on \
         primitives and strings",
    ),
    (
        &[STRING, STRING_BUILDER],
        &["*"],
        Args::Known,
        false,
        "a final class over its own characters. With known arguments the only code it can call is \
         toString, equals and the CharSequence methods of a JDK_FINAL class",
    ),
    (
        &[CLASS],
        &[
            "getName",
            "getSimpleName",
            "desiredAssertionStatus",
            "isInstance",
            "isAssignableFrom",
            "isInterface",
            "isArray",
            "hashCode",
            "equals",
        ],
        Args::Untouched,
        false,
        "it reads the class's own data. It loads and initializes nothing, and isInstance asks the \
         object's header",
    ),
    (
        &["java/lang/System"],
        &["nanoTime", "currentTimeMillis", "identityHashCode"],
        Args::Untouched,
        true,
        "native: a clock, or the object's header",
    ),
    (
        &[
            "java/lang/ThreadLocal",
            "java/util/ArrayDeque",
            "java/util/ArrayList",
            "java/util/HashMap",
            "java/util/HashSet",
            "java/util/IdentityHashMap",
            "java/util/LinkedHashMap",
            "java/util/LinkedHashSet",
            "java/util/LinkedList",
            "java/util/TreeMap",
            "java/util/TreeSet",
            "java/util/WeakHashMap",
            "java/util/concurrent/ConcurrentHashMap",
            "java/util/concurrent/ConcurrentLinkedQueue",
            "java/util/concurrent/CopyOnWriteArrayList",
            "java/util/concurrent/atomic/AtomicBoolean",
            "java/util/concurrent/atomic/AtomicInteger",
            "java/util/concurrent/atomic/AtomicLong",
            "java/util/concurrent/atomic/AtomicReference",
        ],
        &["<init>"],
        Args::Known,
        false,
        "an empty holder, or one with a known capacity or first value. No known argument is a \
         collection or a comparator, so there is no element to call. ThreadLocal takes a number \
         from a counter of its own",
    ),
    (
        &[
            "java/lang/AssertionError",
            "java/lang/IllegalArgumentException",
            "java/lang/IllegalStateException",
            "java/lang/IndexOutOfBoundsException",
            "java/lang/NullPointerException",
            "java/lang/RuntimeException",
            "java/lang/UnsupportedOperationException",
        ],
        &["<init>"],
        Args::Known,
        false,
        "it stores the message and walks the stack natively. A cause is no known argument",
    ),
];

/// The JDK classes whose listed constructors call no method of the object, so a mod's class may
/// extend them.
const SUBCLASSED: &[&str] = &["java/lang/Object", "java/lang/Record", "java/lang/Enum"];

/// The methods of the classes above that are not pure for the arguments their row allows.
const NOT_PURE: &[(&str, &str, &str)] = &[
    // They read the system properties, which `System.setProperties` can make a mod's object.
    ("java/lang/Boolean", "getBoolean", "*"),
    ("java/lang/Integer", "getInteger", "*"),
    ("java/lang/Long", "getLong", "*"),
    // A charset by name asks the `CharsetProvider`s, which a mod's jar can name.
    (STRING, "getBytes", "(Ljava/lang/String;)[B"),
    // The Supplier is a mod's code.
    (
        "java/util/Objects",
        "requireNonNull",
        "(Ljava/lang/Object;Ljava/util/function/Supplier;)Ljava/lang/Object;",
    ),
];

/// The methods of the `CallbackInfo` Mixin hands an `@Inject` handler: the owner, the name,
/// whether it always returns normally on a cancellable callback, and why it runs no other code.
/// sponge-mixin 0.17.5. Mixin's own generated code makes the object, so its class is exact.
const CALLBACK: &[(&str, &str, bool, &str)] = &[
    (
        CALLBACK_INFO,
        "cancel",
        true,
        "it sets a flag of its own, or throws",
    ),
    (CALLBACK_INFO, "isCancelled", true, "it reads the flag"),
    (CALLBACK_INFO, "isCancellable", true, "it reads a flag"),
    (CALLBACK_INFO, "getId", true, "it reads the method's name"),
    (
        CALLBACK_RETURNABLE,
        "setReturnValue",
        true,
        "it cancels and stores the value in a field of its own",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValue",
        true,
        "it reads the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueB",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueC",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueD",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueF",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueI",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueJ",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueS",
        false,
        "it unboxes the field",
    ),
    (
        CALLBACK_RETURNABLE,
        "getReturnValueZ",
        false,
        "it unboxes the field",
    ),
];

/// JDK classes whose static fields a member may read: their initializers run JDK code only, and
/// the values are the JDK's own.
const JDK_STATICS: &[&str] = &[
    "java/lang/Boolean",
    "java/lang/Byte",
    "java/lang/Character",
    "java/lang/Double",
    "java/lang/Float",
    "java/lang/Integer",
    "java/lang/Long",
    "java/lang/Short",
    "java/util/Locale",
];

/// Feed every rule of the walk into a cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"handler-walk-v1");
    for limit in [MAX_METHODS, MAX_STEPS, MAX_REASONS] {
        sink(&(limit as u64).to_be_bytes());
    }
    for name in JDK_FINAL.iter().chain(JDK_STATICS) {
        sink(name.as_bytes());
        sink(&[0]);
    }
    for (owners, names, args, total, _) in JDK {
        for name in owners.iter().chain(*names) {
            sink(name.as_bytes());
            sink(&[0]);
        }
        sink(&[u8::from(*args == Args::Known), u8::from(*total)]);
    }
    for (owner, name, descriptor) in NOT_PURE {
        for part in [owner, name, descriptor] {
            sink(part.as_bytes());
            sink(&[0]);
        }
    }
    for (owner, name, total, _) in CALLBACK {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(&[u8::from(*total)]);
    }
}

/// What the walk knows of one local or stack word.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    /// A reference it knows nothing of, or a slot no verified code uses.
    Any,
    Primitive,
    /// One of the two words of a `long` or `double`.
    Wide,
    Null,
    /// `null` or an instance of one of [`JDK_FINAL`].
    Known(String),
    /// Made with `new` in walked code: never `null`, and exactly this class.
    New(String),
    /// `new` before its constructor returned: the class, and the offset of the `new`, or
    /// [`THIS`] for the object a constructor is running on.
    Raw(String, usize),
    /// A function object made in walked code, by the one method it implements. The code behind it
    /// was walked where it was made.
    Lambda(String, String),
    /// One of these, or something else.
    Mixed,
    /// An array made in the same method.
    Array,
    /// The woven target itself, in a Mixin's own instance method.
    This,
    /// The `CallbackInfo` the injector handed the handler.
    Callback,
}

const THIS: usize = usize::MAX;

impl Value {
    fn typed(descriptor: &str) -> Self {
        match descriptor.as_bytes().first() {
            Some(b'J' | b'D') => Value::Wide,
            Some(b'L') => match &descriptor[1..descriptor.len() - 1] {
                class if JDK_FINAL.contains(&class) => Value::Known(class.to_owned()),
                _ => Value::Any,
            },
            Some(b'[') => Value::Any,
            _ => Value::Primitive,
        }
    }

    /// An object whose methods the walk answers for: it may not leave walked code.
    fn followed(&self) -> bool {
        match self {
            Value::New(class) => !jdk(class),
            Value::Raw(..) | Value::Lambda(..) | Value::Mixed => true,
            _ => false,
        }
    }

    fn known(&self) -> bool {
        match self {
            Value::Primitive | Value::Wide | Value::Null | Value::Known(_) => true,
            Value::New(class) => JDK_FINAL.contains(&class.as_str()),
            _ => false,
        }
    }

    fn never_null(&self) -> bool {
        matches!(
            self,
            Value::New(_)
                | Value::Raw(..)
                | Value::Lambda(..)
                | Value::Array
                | Value::This
                | Value::Callback
        )
    }

    fn join(&self, other: &Value) -> Value {
        match (self, other) {
            (a, b) if a == b => a.clone(),
            (a, b) if a.followed() || b.followed() => Value::Mixed,
            (Value::Null, Value::Known(class)) | (Value::Known(class), Value::Null) => {
                Value::Known(class.clone())
            }
            _ => Value::Any,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Frame {
    locals: Vec<Value>,
    stack: Vec<Value>,
}

/// Bytecode this parser cannot read, or that no verifier would accept.
struct Malformed;

impl Frame {
    fn pop(&mut self) -> Result<Value, Malformed> {
        self.stack.pop().ok_or(Malformed)
    }

    /// The top `n` words, first pushed first.
    fn take(&mut self, n: usize) -> Result<Vec<Value>, Malformed> {
        let at = self.stack.len().checked_sub(n).ok_or(Malformed)?;
        Ok(self.stack.split_off(at))
    }

    fn push(&mut self, descriptor: &str) {
        for _ in 0..words(descriptor) {
            self.stack.push(Value::typed(descriptor));
        }
    }

    fn load(&mut self, slot: usize, wide: bool) -> Result<(), Malformed> {
        for at in slot..=slot + usize::from(wide) {
            self.stack
                .push(self.locals.get(at).cloned().ok_or(Malformed)?);
        }
        Ok(())
    }

    fn store(&mut self, slot: usize, wide: bool) -> Result<(), Malformed> {
        let words = self.take(1 + usize::from(wide))?;
        for (at, value) in words.into_iter().enumerate() {
            *self.locals.get_mut(slot + at).ok_or(Malformed)? = value;
        }
        Ok(())
    }

    /// Join `other` in. Whether anything changed.
    fn join(&mut self, other: &Frame) -> Result<bool, Malformed> {
        if self.stack.len() != other.stack.len() || self.locals.len() != other.locals.len() {
            return Err(Malformed);
        }
        let mut changed = false;
        let mine = self.locals.iter_mut().chain(&mut self.stack);
        for (a, b) in mine.zip(other.locals.iter().chain(&other.stack)) {
            let joined = a.join(b);
            changed |= joined != *a;
            *a = joined;
        }
        Ok(changed)
    }

    fn replace(&mut self, old: &Value, new: &Value) {
        for value in self.locals.iter_mut().chain(&mut self.stack) {
            if value == old {
                *value = new.clone();
            }
        }
    }
}

/// One method to walk, with what is known of each argument word, the receiver first.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Work {
    class: String,
    name: String,
    descriptor: String,
    arguments: Vec<Value>,
}

/// Where a method reference leads.
enum Found {
    /// A mod's class that declares the method.
    Code(ClassFile, u16),
    /// The first class of the superclass chain that is the JDK's.
    Jdk(String),
    /// Why it cannot be told.
    Unknown(String),
}

/// The Mixin a walk is for: what its other members need to know of it.
pub(crate) struct Member<'s> {
    pub(crate) mixin: &'s str,
    pub(crate) name: &'s str,
    pub(crate) descriptor: &'s str,
    /// The Mixin's `@Shadow` methods: a call of one runs the target's own.
    pub(crate) shadows: &'s BTreeSet<(String, String)>,
    /// Whether Mixin's code hands this member a `CallbackInfo`: it is an `@Inject` handler.
    pub(crate) injected: bool,
    /// Whether that `CallbackInfo` can be cancelled.
    pub(crate) cancellable: bool,
}

/// Walk one member and everything it runs. `read` gets each class asked for, with the answer.
pub(crate) fn walk<'a>(
    member: &Member<'_>,
    lookup: &Lookup<'_, 'a>,
    read: &mut BTreeMap<String, Option<ClassFile>>,
) -> Walked {
    let mut walk = Walk {
        member,
        lookup,
        read,
        effects: Effects::default(),
        reasons: BTreeSet::new(),
        queue: Vec::new(),
        calls: BTreeMap::new(),
        steps: 0,
    };
    walk.run();
    match Walked::unread_for(walk.reasons) {
        Some(unread) => unread,
        None => Walked::of(walk.effects),
    }
}

struct Walk<'w, 'l, 'a> {
    member: &'w Member<'w>,
    lookup: &'l Lookup<'l, 'a>,
    read: &'w mut BTreeMap<String, Option<ClassFile>>,
    effects: Effects,
    reasons: BTreeSet<String>,
    queue: Vec<Work>,
    /// Each walked method, and those it runs.
    calls: BTreeMap<Work, BTreeSet<Work>>,
    steps: usize,
}

/// The instruction being interpreted, for the reasons.
struct At<'c> {
    work: &'c Work,
    file: &'c ClassFile,
    pc: usize,
}

const OPS: &[(u8, &str)] = &[
    (0x53, "aastore"),
    (0xb0, "areturn"),
    (0xb2, "getstatic"),
    (0xb3, "putstatic"),
    (0xb4, "getfield"),
    (0xb5, "putfield"),
    (0xb6, "invokevirtual"),
    (0xb7, "invokespecial"),
    (0xb8, "invokestatic"),
    (0xb9, "invokeinterface"),
    (0xba, "invokedynamic"),
    (0xbb, "new"),
    (0xbf, "athrow"),
    (0xc2, "monitorenter"),
    (0xc3, "monitorexit"),
];

const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
const LAMBDA: &str = "java/lang/invoke/LambdaMetafactory";
const CONCAT: &str = "java/lang/invoke/StringConcatFactory";
const PRIVATE: u16 = 0x0002;
const STATIC: u16 = 0x0008;
const FINAL: u16 = 0x0010;
const SYNCHRONIZED: u16 = 0x0020;
const NATIVE: u16 = 0x0100;
const ABSTRACT: u16 = 0x0400;

fn is_mixin(file: &ClassFile) -> bool {
    file.annotations.iter().any(|a| a.descriptor == MIXIN)
}

impl Walk<'_, '_, '_> {
    fn class(&mut self, name: &str) -> Option<ClassFile> {
        let file = (self.lookup)(name).cloned();
        self.read.insert(name.to_owned(), file.clone());
        file
    }

    fn refuse(&mut self, at: &At<'_>, what: &str, why: &str) {
        let op = at
            .file
            .method(&at.work.name, &at.work.descriptor)
            .and_then(|m| m.code.as_deref()?.get(at.pc).copied())
            .unwrap_or_default();
        let op = OPS
            .iter()
            .find(|(code, _)| *code == op)
            .map_or_else(|| format!("0x{op:02x}"), |(_, name)| (*name).to_owned());
        self.refuse_method(at.work, &format!("@{} {op} {what}: {why}", at.pc));
    }

    fn refuse_method(&mut self, work: &Work, why: &str) {
        if self.reasons.len() < MAX_REASONS {
            self.reasons.insert(format!(
                "{}#{}{}{why}",
                work.class, work.name, work.descriptor
            ));
        }
    }

    fn run(&mut self) {
        let member = self.member;
        let mut start = Work {
            class: member.mixin.to_owned(),
            name: member.name.to_owned(),
            descriptor: member.descriptor.to_owned(),
            arguments: Vec::new(),
        };
        let Some(file) = self.class(member.mixin) else {
            self.refuse_method(&start, ": no class file");
            return;
        };
        let access = file
            .method(member.name, member.descriptor)
            .map_or(0, |m| m.access);
        if access & STATIC == 0 {
            start.arguments.push(if member.name == "<init>" {
                Value::Raw(member.mixin.to_owned(), THIS)
            } else {
                Value::This
            });
        }
        let mut handed = member.injected;
        for argument in descriptor_arguments(member.descriptor) {
            let class = argument.strip_prefix('L').and_then(|a| a.strip_suffix(';'));
            let callback = matches!(class, Some(CALLBACK_INFO | CALLBACK_RETURNABLE));
            if callback && handed {
                // The first one: Mixin puts it right after the target's own arguments.
                handed = false;
                start.arguments.push(Value::Callback);
                continue;
            }
            for _ in 0..words(&argument) {
                start.arguments.push(Value::typed(&argument));
            }
        }
        self.queue.push(start);
        while let Some(work) = self.queue.pop() {
            if self.calls.contains_key(&work) {
                continue;
            }
            if self.calls.len() >= MAX_METHODS {
                self.refuse_method(
                    &work,
                    &format!(": the walk ends after {MAX_METHODS} methods"),
                );
                return;
            }
            if self.reasons.len() >= MAX_REASONS {
                return;
            }
            self.calls.insert(work.clone(), BTreeSet::new());
            if self.method(&work).is_err() {
                self.refuse_method(&work, ": undecodable bytecode");
            }
        }
        self.effects.stops |= self.recursive();
    }

    /// Whether a walked method may run itself again.
    fn recursive(&self) -> bool {
        // Take away the methods that run none of the rest, until none is left that does not.
        let mut runs: BTreeMap<&Work, usize> = BTreeMap::new();
        let mut run_by: BTreeMap<&Work, Vec<&Work>> = BTreeMap::new();
        for (work, calls) in &self.calls {
            runs.insert(work, calls.len());
            for call in calls {
                run_by.entry(call).or_default().push(work);
            }
        }
        let mut leaves: Vec<&Work> = runs
            .iter()
            .filter(|(_, calls)| **calls == 0)
            .map(|(work, _)| *work)
            .collect();
        let mut gone = 0;
        while let Some(leaf) = leaves.pop() {
            gone += 1;
            for caller in run_by.remove(leaf).unwrap_or_default() {
                if let Some(left) = runs.get_mut(caller) {
                    *left -= 1;
                    if *left == 0 {
                        leaves.push(caller);
                    }
                }
            }
        }
        gone < runs.len()
    }

    fn follow(&mut self, from: &Work, work: Work) {
        if let Some(calls) = self.calls.get_mut(from) {
            calls.insert(work.clone());
        }
        self.queue.push(work);
    }

    fn method(&mut self, work: &Work) -> Result<(), Malformed> {
        let Some(file) = self.class(&work.class) else {
            self.refuse_method(work, ": no class file");
            return Ok(());
        };
        let Some(method) = file.method(&work.name, &work.descriptor) else {
            self.refuse_method(work, ": no such method");
            return Ok(());
        };
        if method.access & NATIVE != 0 {
            self.refuse_method(work, ": native");
            return Ok(());
        }
        if method.access & SYNCHRONIZED != 0 {
            self.refuse_method(work, ": it takes a lock");
            return Ok(());
        }
        let Some(code) = method.code.as_deref() else {
            self.refuse_method(work, ": no code");
            return Ok(());
        };
        let handlers = file
            .exception_handlers(&work.name, &work.descriptor)
            .map_err(|_| Malformed)?;
        let size = usize::from(method.max_locals).max(work.arguments.len());
        let mut locals = work.arguments.clone();
        locals.resize(size, Value::Any);
        let mut frames = BTreeMap::from([(
            0usize,
            Frame {
                locals,
                stack: Vec::new(),
            },
        )]);
        let mut queue = vec![0usize];
        while let Some(pc) = queue.pop() {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                self.refuse_method(
                    work,
                    &format!(": the walk ends after {MAX_STEPS} instructions"),
                );
                return Ok(());
            }
            let before = frames.get(&pc).cloned().ok_or(Malformed)?;
            let mut arrive = |to: usize, frame: &Frame| -> Result<(), Malformed> {
                let changed = match frames.get_mut(&to) {
                    Some(known) => known.join(frame)?,
                    None => {
                        frames.insert(to, frame.clone());
                        true
                    }
                };
                if changed {
                    queue.push(to);
                }
                Ok(())
            };
            for handler in &handlers {
                if (usize::from(handler.start_pc)..usize::from(handler.end_pc)).contains(&pc) {
                    let caught = Frame {
                        locals: before.locals.clone(),
                        stack: vec![Value::Any],
                    };
                    arrive(usize::from(handler.handler_pc), &caught)?;
                }
            }
            let mut after = before;
            let at = At {
                work,
                file: &file,
                pc,
            };
            self.step(&at, code, &mut after)?;
            for next in successors(code, pc).ok_or(Malformed)? {
                // A jump back may be a loop that does not end.
                self.effects.stops |= next <= pc;
                arrive(next, &after)?;
            }
        }
        Ok(())
    }

    fn step(&mut self, at: &At<'_>, code: &[u8], frame: &mut Frame) -> Result<(), Malformed> {
        let pc = at.pc;
        let op = *code.get(pc).ok_or(Malformed)?;
        let u1 = |by: usize| code.get(pc + by).copied().ok_or(Malformed);
        let u2 = |by: usize| Ok::<u16, Malformed>(u16::from_be_bytes([u1(by)?, u1(by + 1)?]));
        // Kinds 1 and 3 of a typed load or store are `long` and `double`.
        let wide = |kind: u8| matches!(kind, 1 | 3);
        match op {
            0x01 => frame.stack.push(Value::Null),
            0x12..=0x14 => {
                let index = if op == 0x12 {
                    u16::from(u1(1)?)
                } else {
                    u2(1)?
                };
                match at.file.pool.get(usize::from(index)) {
                    Some(Cp::Integer(_) | Cp::Float(_)) if op != 0x14 => {
                        frame.stack.push(Value::Primitive);
                    }
                    Some(Cp::Long(_) | Cp::Double(_)) if op == 0x14 => frame.push("J"),
                    Some(Cp::String(_) | Cp::LossyString) if op != 0x14 => {
                        frame.stack.push(Value::Known(STRING.into()));
                    }
                    Some(Cp::Class(_)) if op != 0x14 => {
                        frame.stack.push(Value::Known(CLASS.into()));
                    }
                    _ => {
                        self.refuse(at, "constant", "a handle or a dynamic constant");
                        frame.push(if op == 0x14 {
                            "J"
                        } else {
                            "Ljava/lang/Object;"
                        });
                    }
                }
            }
            0x15..=0x19 => frame.load(usize::from(u1(1)?), wide(op - 0x15))?,
            0x1a..=0x2d => {
                frame.load(usize::from((op - 0x1a) % 4), wide((op - 0x1a) / 4))?;
            }
            0x32 => {
                frame.take(2)?;
                frame.stack.push(Value::Any);
                self.effects.stops = true;
            }
            0x2e..=0x31 | 0x33..=0x35 => {
                self.effects.stops = true;
                numeric(op, frame)?;
            }
            0x36..=0x3a => frame.store(usize::from(u1(1)?), wide(op - 0x36))?,
            0x3b..=0x4e => {
                frame.store(usize::from((op - 0x3b) % 4), wide((op - 0x3b) / 4))?;
            }
            0x4f..=0x56 => {
                self.effects.stops = true;
                let value = frame.take(1 + usize::from(matches!(op, 0x50 | 0x52)))?;
                frame.pop()?;
                if frame.pop()? != Value::Array {
                    self.refuse(at, "", "it stores into an array the method did not make");
                }
                self.kept(at, "an array", &value);
            }
            0x57 => drop(frame.take(1)?),
            0x58 => drop(frame.take(2)?),
            // dup, dup_x1, dup_x2, dup2, dup2_x1, dup2_x2.
            0x59..=0x5e => {
                let copied = 1 + usize::from(op >= 0x5c);
                let under = usize::from((op - 0x59) % 3);
                let top = frame.take(copied)?;
                let below = frame.take(under)?;
                frame.stack.extend(top.iter().cloned());
                frame.stack.extend(below);
                frame.stack.extend(top);
            }
            0x5f => {
                let top = frame.pop()?;
                let below = frame.pop()?;
                frame.stack.extend([top, below]);
            }
            0xac..=0xb1 => {
                let words = match op {
                    0xb1 => 0,
                    0xad | 0xaf => 2,
                    _ => 1,
                };
                let value = frame.take(words)?;
                self.kept(at, "the caller", &value);
            }
            0xb2..=0xb5 => self.field(at, op, u2(1)?, frame)?,
            0xb6..=0xb9 => {
                let site = at.file.method_site(u2(1)?).map_err(|_| Malformed)?;
                let callee = site.method.clone();
                self.call(at, op, &callee, frame)?;
            }
            0xba => self.dynamic(at, u2(1)?, frame)?,
            0xbb => {
                let class = class_name(&at.file.pool, u2(1)?).map_err(|_| Malformed)?;
                if game(&class) {
                    self.refuse(at, &class, "a game class: its code is not here");
                } else if !jdk(&class) {
                    self.effects.instances.insert(class.clone());
                    self.initialize(at, &class);
                    self.finalized(at, &class);
                }
                frame.stack.push(Value::Raw(class, pc));
            }
            // newarray, anewarray. A negative length throws.
            0xbc | 0xbd => {
                self.effects.stops = true;
                frame.pop()?;
                frame.stack.push(Value::Array);
            }
            0xc5 => {
                self.effects.stops = true;
                frame.take(usize::from(u1(3)?))?;
                frame.stack.push(Value::Array);
            }
            0xbe => {
                let array = frame.pop()?;
                self.effects.stops |= !array.never_null();
                frame.stack.push(Value::Primitive);
            }
            0xbf => {
                self.effects.stops = true;
                let thrown = frame.pop()?;
                self.kept(at, "whoever catches it", &[thrown]);
            }
            0xc0 => {
                // Loading the class it names runs no initializer (JVMS 5.5).
                let value = frame.pop()?;
                let class = class_name(&at.file.pool, u2(1)?).map_err(|_| Malformed)?;
                let same = matches!(&value, Value::Known(c) | Value::New(c) if *c == class);
                self.effects.stops |= !same && value != Value::Null;
                frame.stack.push(match value {
                    Value::Any if JDK_FINAL.contains(&class.as_str()) => Value::Known(class),
                    value => value,
                });
            }
            0xc1 => {
                frame.pop()?;
                frame.stack.push(Value::Primitive);
            }
            0xc4 => {
                let slot = usize::from(u2(2)?);
                match u1(1)? {
                    inner @ 0x15..=0x19 => frame.load(slot, wide(inner - 0x15))?,
                    inner @ 0x36..=0x3a => frame.store(slot, wide(inner - 0x36))?,
                    0x84 => {}
                    _ => return Err(Malformed),
                }
            }
            // Arithmetic, conversions, comparisons, constants and branches. An integer division
            // can throw.
            0x00 | 0x02..=0x11 | 0x60..=0xa7 | 0xaa | 0xab | 0xc6..=0xc8 => {
                self.effects.stops |= matches!(op, 0x6c | 0x6d | 0x70 | 0x71);
                numeric(op, frame)?;
            }
            _ => {
                self.refuse(at, "", "not an instruction the walk lists");
                numeric(op, frame)?;
            }
        }
        Ok(())
    }

    /// Refuse when a followed object goes to `place`.
    fn kept(&mut self, at: &At<'_>, place: &str, values: &[Value]) {
        if let Some(value) = values.iter().find(|v| v.followed()) {
            let what = match value {
                Value::New(class) | Value::Raw(class, _) => format!("an instance of {class}"),
                Value::Lambda(name, _) => format!("a lambda for {name}"),
                _ => "an object or lambda made in walked code".to_owned(),
            };
            self.refuse(
                at,
                "",
                &format!("{what} goes to {place}, where its methods run unwalked"),
            );
        }
    }

    /// The first class of `owner`'s chain that declares the field, or the first that is not a
    /// mod's.
    fn field_owner(&mut self, owner: &str, field: &MethodRef) -> Option<String> {
        let mut classes = vec![owner.to_owned()];
        let mut outside = None;
        for _ in 0..256 {
            let Some(class) = classes.pop() else {
                return outside;
            };
            if game(&class) || jdk(&class) {
                // `Object` declares no field: it only ends the chain.
                if class != "java/lang/Object" {
                    outside.get_or_insert(class);
                }
                continue;
            }
            let file = self.class(&class)?;
            let declares = |f: &crate::runtime::Field| f.name == field.name.as_str();
            if file
                .fields
                .iter()
                .any(|f| declares(f) && f.descriptor == field.descriptor.as_str())
            {
                // A field of another Mixin is one of its target, or merged into it.
                return (class == self.member.mixin || !is_mixin(&file)).then_some(class);
            }
            // JVMS 5.4.3.2: the superinterfaces come before the superclass.
            if !file.super_name.is_empty() {
                classes.push(file.super_name.clone());
            }
            classes.extend(file.meta.interfaces.iter().rev().cloned());
        }
        None
    }

    fn field(
        &mut self,
        at: &At<'_>,
        op: u8,
        index: u16,
        frame: &mut Frame,
    ) -> Result<(), Malformed> {
        let field = at
            .file
            .field_ref_cached(index)
            .map_err(|_| Malformed)?
            .clone();
        let what = format!("{}#{}:{}", field.owner, field.name, field.descriptor);
        let is_static = matches!(op, 0xb2 | 0xb3);
        let is_store = matches!(op, 0xb3 | 0xb5);
        if is_store {
            let value = frame.take(words(&field.descriptor))?;
            self.kept(at, "a field", &value);
        }
        if !is_static {
            let receiver = frame.pop()?;
            self.effects.stops |= !receiver.never_null();
        }
        if !is_store {
            frame.push(&field.descriptor);
        }
        let mixin = self.member.mixin;
        let owner = match self.field_owner(&field.owner, &field) {
            Some(owner) if owner == mixin => Owner::Target,
            Some(owner) => Owner::Class(owner),
            None => {
                self.refuse(at, &what, "the class that declares it cannot be found");
                return Ok(());
            }
        };
        if is_static {
            if jdk(&field.owner) {
                if is_store || !JDK_STATICS.contains(&field.owner.as_str()) {
                    self.refuse(at, &what, "no JDK class whose statics the walk lists");
                }
            } else {
                self.initialize(at, &field.owner);
                if let Owner::Class(declaring) = &owner {
                    self.initialize(at, declaring);
                }
            }
        }
        let key = FieldKey {
            owner,
            name: field.name,
            descriptor: field.descriptor,
        };
        if is_store {
            self.effects.writes.insert(key);
        } else {
            self.effects.reads.insert(key);
        }
        Ok(())
    }

    /// The code runs the initializer of `class`, unless it already runs in that class: then the
    /// class, or for a Mixin its target, is initialized.
    fn initialize(&mut self, at: &At<'_>, class: &str) {
        if class == at.work.class
            || class == self.member.mixin
            || jdk(class)
            || !self.effects.initializes.insert(class.to_owned())
        {
            return;
        }
        if game(class) {
            self.effects.initializes.remove(class);
            self.refuse(
                at,
                class,
                "it may initialize a game class: its code is not here",
            );
            return;
        }
        let Some(file) = self.class(class) else {
            self.refuse(
                at,
                class,
                "it may initialize a class with no class file, or one a Mixin edits",
            );
            return;
        };
        // JVMS 5.5: the superclass first, and each superinterface with a default method.
        if file.super_name != "java/lang/Object" && !file.super_name.is_empty() {
            self.initialize(at, &file.super_name);
        }
        let mut interfaces = file.meta.interfaces.clone();
        let mut seen = BTreeSet::new();
        while let Some(name) = interfaces.pop() {
            if jdk(&name) || !seen.insert(name.clone()) {
                continue;
            }
            let Some(interface) = self.class(&name).filter(|_| !game(&name)) else {
                self.refuse(
                    at,
                    &name,
                    "it may initialize an interface with no class file",
                );
                continue;
            };
            interfaces.extend(interface.meta.interfaces.iter().cloned());
            if interface
                .methods
                .iter()
                .any(|m| m.access & (ABSTRACT | STATIC) == 0)
            {
                self.initializer(at, &interface);
            }
        }
        self.initializer(at, &file);
    }

    fn initializer(&mut self, at: &At<'_>, file: &ClassFile) {
        if file.method("<clinit>", "()V").is_some() {
            self.follow(
                at.work,
                Work {
                    class: file.name.clone(),
                    name: "<clinit>".into(),
                    descriptor: "()V".into(),
                    arguments: Vec::new(),
                },
            );
        }
    }

    /// Refuse an object whose class, or a superclass of it, has a finalizer: the JVM runs it on
    /// a thread of its own.
    fn finalized(&mut self, at: &At<'_>, class: &str) {
        let mut class = class.to_owned();
        for _ in 0..64 {
            if jdk(&class) || game(&class) {
                return;
            }
            let Some(file) = self.class(&class) else {
                return;
            };
            if file.method("finalize", "()V").is_some() {
                self.refuse(at, &class, "it has a finalizer");
                return;
            }
            class = file.super_name.clone();
        }
        self.refuse(at, &class, "its superclasses do not end");
    }

    /// The class from `start` up that declares the method. With `select`, for a virtual call on
    /// an object of exactly the class `start`: a private or static method is no override.
    fn find(&mut self, start: &str, callee: &MethodRef, select: bool) -> Found {
        let mut class = start.to_owned();
        let mut interfaces: Vec<String> = Vec::new();
        for _ in 0..64 {
            if game(&class) {
                return Found::Unknown(format!(
                    "a method of the game class {class}: its code is not here"
                ));
            }
            if jdk(&class) {
                return if self.interface_declares(&interfaces, callee) {
                    Found::Unknown("a mod's interface may declare it".into())
                } else {
                    Found::Jdk(class)
                };
            }
            let Some(file) = self.class(&class) else {
                return Found::Unknown(format!(
                    "{class} has no class file here, or a Mixin edits it"
                ));
            };
            if let Some(found) = file
                .method(&callee.name, &callee.descriptor)
                .filter(|m| !select || m.access & (PRIVATE | STATIC) == 0)
            {
                let access = found.access;
                return Found::Code(file, access);
            }
            interfaces.extend(file.meta.interfaces.iter().cloned());
            class = file.super_name.clone();
        }
        Found::Unknown("the superclasses do not end".into())
    }

    /// Whether a mod interface among `roots` and their superinterfaces may declare `callee`.
    fn interface_declares(&mut self, roots: &[String], callee: &MethodRef) -> bool {
        let mut queue = roots.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(name) = queue.pop() {
            if jdk(&name) || !seen.insert(name.clone()) {
                continue;
            }
            let Some(file) = self.class(&name).filter(|_| !game(&name)) else {
                return true;
            };
            if file.method(&callee.name, &callee.descriptor).is_some() {
                return true;
            }
            queue.extend(file.meta.interfaces.iter().cloned());
        }
        false
    }

    fn call(
        &mut self,
        at: &At<'_>,
        op: u8,
        callee: &MethodRef,
        frame: &mut Frame,
    ) -> Result<(), Malformed> {
        let count: usize = descriptor_arguments(&callee.descriptor)
            .iter()
            .map(|a| words(a))
            .sum();
        let arguments = frame.take(count + usize::from(op != 0xb8))?;
        let raw = match arguments.first() {
            Some(raw @ Value::Raw(..)) if op == 0xb7 && callee.name == "<init>" => {
                Some(raw.clone())
            }
            _ => None,
        };
        // A builder's methods answer the builder.
        let builder = arguments
            .first()
            .filter(|v| matches!(v, Value::New(class) if class == STRING_BUILDER))
            .filter(|_| {
                callee.owner == STRING_BUILDER
                    && return_desc(&callee.descriptor) == "Ljava/lang/StringBuilder;"
            })
            .cloned();
        let array = self.invoke(at, op, callee, arguments);
        if let Some(Value::Raw(class, made)) = &raw {
            let ready = if *made == THIS && class == self.member.mixin {
                Value::This
            } else {
                Value::New(class.clone())
            };
            frame.replace(&Value::Raw(class.clone(), *made), &ready);
        }
        if array {
            frame.stack.push(Value::Array);
        } else if let Some(builder) = builder {
            frame.stack.push(builder);
        } else {
            frame.push(return_desc(&callee.descriptor));
        }
        Ok(())
    }

    /// Follow or check one call. Whether its result is an array nothing else holds.
    fn invoke(&mut self, at: &At<'_>, op: u8, callee: &MethodRef, arguments: Vec<Value>) -> bool {
        let what = format!("{}#{}{}", callee.owner, callee.name, callee.descriptor);
        let mixin = self.member.mixin;
        let named = if callee.owner == mixin {
            Owner::Target
        } else {
            Owner::Class(callee.owner.clone())
        };
        self.effects.calls.insert(CallKey {
            opcode: op,
            owner: named,
            name: callee.name.clone(),
            descriptor: callee.descriptor.clone(),
        });
        let receiver = (op != 0xb8).then(|| arguments[0].clone());
        if let Some(receiver) = &receiver {
            self.effects.stops |= !receiver.never_null();
        }
        if callee.owner.starts_with('[') {
            if callee.name == "clone" {
                return true;
            }
            self.refuse(at, &what, "a method of an array other than clone");
            return false;
        }
        if receiver == Some(Value::Callback) {
            match CALLBACK
                .iter()
                .find(|(owner, name, ..)| *name == callee.name && callee_of(callee, owner))
            {
                Some((_, name, total, _)) => {
                    let cancels = matches!(*name, "cancel" | "setReturnValue");
                    self.effects.stops |= !total || cancels && !self.member.cancellable;
                    self.kept(at, "the CallbackInfo", &arguments[1..]);
                }
                None => self.refuse(at, &what, "no method of a CallbackInfo the walk lists"),
            }
            return false;
        }
        if let Some(Value::Lambda(name, descriptor)) = &receiver
            && *name == callee.name
            && *descriptor == callee.descriptor
        {
            // Its code was walked where the lambda was made, for any argument it knows nothing of.
            self.kept(at, "a lambda", &arguments[1..]);
            return false;
        }
        // The Mixin's constructor calls its superclass's. Mixin merges only what follows it.
        if at.work.class == mixin
            && at.work.name == "<init>"
            && callee.name == "<init>"
            && matches!(&receiver, Some(Value::Raw(class, THIS)) if class == mixin)
        {
            if callee.owner == mixin {
                self.refuse(at, &what, "a Mixin with more than one constructor");
            }
            return false;
        }
        let virtual_call = matches!(op, 0xb6 | 0xb9);
        let mut found = self.find(&callee.owner, callee, false);
        let private = matches!(&found, Found::Code(_, access) if access & PRIVATE != 0);
        let mut exact = !virtual_call || private;
        if virtual_call
            && !private
            && let Some(Value::New(class)) = &receiver
        {
            let declared = match &found {
                Found::Code(file, access) => Some((package(&file.name).to_owned(), *access)),
                _ => None,
            };
            found = self.find(class, callee, true);
            exact = true;
            // A package-private method is overridden in its own package only.
            if let (Some((from, access)), Found::Code(file, _)) = (declared, &found)
                && access & 0x0007 == 0
                && package(&file.name) != from
            {
                found = Found::Unknown("a package-private method of another package".into());
            }
        }
        match found {
            Found::Unknown(why) => self.refuse(at, &what, &why),
            Found::Jdk(class) => {
                let target = MethodRef {
                    owner: class,
                    ..callee.clone()
                };
                match self.jdk_call(&target, receiver.as_ref(), exact, &arguments) {
                    Ok(total) => self.effects.stops |= !total,
                    Err(why) => self.refuse(at, &what, &why),
                }
            }
            Found::Code(file, access) => {
                let shadowed = file.name == mixin
                    && self
                        .member
                        .shadows
                        .contains(&(callee.name.clone(), callee.descriptor.clone()));
                if shadowed {
                    self.refuse(at, &what, "a @Shadow method: the game's code is not here");
                    return false;
                }
                if file.name != mixin && is_mixin(&file) {
                    self.refuse(
                        at,
                        &what,
                        "a member of another Mixin, woven into its target",
                    );
                    return false;
                }
                // Another Mixin may replace one of the same name, and so may a subclass. Mixin
                // renames a private one, or puts it in the place of the target's.
                if file.name == mixin && callee.name != "<init>" && access & PRIVATE == 0 {
                    self.refuse(at, &what, "a merged method that is not private");
                    return false;
                }
                // `final` says nothing of a method Mixin merges into another class.
                let fixed = file.name != mixin
                    && (access & FINAL != 0 || file.access_flags().is_some_and(|a| a & FINAL != 0));
                if !exact && !fixed {
                    self.refuse(at, &what, "the class of the receiver is not known");
                    return false;
                }
                if op == 0xb8 {
                    self.initialize(at, &callee.owner);
                    self.initialize(at, &file.name);
                }
                self.follow(
                    at.work,
                    Work {
                        class: file.name.clone(),
                        name: callee.name.clone(),
                        descriptor: callee.descriptor.clone(),
                        arguments: arguments
                            .into_iter()
                            .map(|value| match value {
                                Value::Raw(class, _) => Value::Raw(class, THIS),
                                // The callee does not know who else holds it.
                                Value::Array => Value::Any,
                                value => value,
                            })
                            .collect(),
                    },
                );
            }
        }
        false
    }

    /// Whether a call of the JDK method `callee` runs no code of a mod, and then whether it always
    /// returns normally.
    fn jdk_call(
        &self,
        callee: &MethodRef,
        receiver: Option<&Value>,
        exact: bool,
        arguments: &[Value],
    ) -> Result<bool, String> {
        let listed = JDK.iter().find(|(owners, names, ..)| {
            owners.contains(&callee.owner.as_str())
                && (names.contains(&callee.name.as_str()) || names[0] == "*")
        });
        let excluded = NOT_PURE.iter().any(|(owner, name, descriptor)| {
            *owner == callee.owner
                && *name == callee.name
                && (*descriptor == "*" || *descriptor == callee.descriptor)
        });
        let Some((_, _, args, total, _)) = listed.filter(|_| !excluded) else {
            return Err("not on the list of JDK methods that run no mod code".into());
        };
        let handed = &arguments[usize::from(receiver.is_some())..];
        // A constructor may call a method the subclass overrides (`Throwable` does).
        if callee.name == "<init>"
            && !SUBCLASSED.contains(&callee.owner.as_str())
            && receiver.is_some_and(|r| !matches!(r, Value::Raw(class, _) if jdk(class)))
        {
            return Err("the constructor runs on an object of a mod's class".into());
        }
        // Its own text is state no field write shows.
        if callee.owner == STRING_BUILDER
            && !matches!(receiver, Some(Value::New(_) | Value::Raw(..)))
        {
            return Err("it changes a StringBuilder made elsewhere".into());
        }
        // `getClass` and the listed methods of `Enum` are final: any receiver runs the JDK's.
        let is_final = matches!(callee.owner.as_str(), "java/lang/Object" | "java/lang/Enum");
        if !exact && !is_final && !JDK_FINAL.contains(&callee.owner.as_str()) {
            return Err("the class of the receiver is not known".into());
        }
        if handed.iter().any(Value::followed) {
            return Err("it is handed an object the walk follows".into());
        }
        if *args == Args::Known && !handed.iter().all(Value::known) {
            return Err("it is handed an object that may be of a mod's class".into());
        }
        // Without arguments a listed constructor has nothing to refuse.
        Ok(*total || callee.name == "<init>" && callee.descriptor == "()V")
    }

    fn dynamic(&mut self, at: &At<'_>, index: u16, frame: &mut Frame) -> Result<(), Malformed> {
        let file = at.file;
        let site = file
            .invoke_dynamic_descriptor(index)
            .map_err(|_| Malformed)?;
        let name = file.invoke_dynamic_name(index).map_err(|_| Malformed)?;
        let captured = descriptor_arguments(&site).iter().map(|a| words(a)).sum();
        let captured = frame.take(captured)?;
        let result = return_desc(&site);
        let Some(Cp::InvokeDynamic { bootstrap, .. }) = file.pool.get(usize::from(index)) else {
            return Err(Malformed);
        };
        let bootstrap = file
            .bootstrap_methods
            .get(usize::from(*bootstrap))
            .ok_or(Malformed)?;
        let factory = match file.pool.get(usize::from(bootstrap.method_ref)) {
            Some(Cp::MethodHandle {
                reference_kind: 6,
                reference_index,
            }) => file.method_ref(*reference_index).map_err(|_| Malformed)?,
            _ => return Err(Malformed),
        };
        let what = format!("{}#{}", factory.owner, factory.name);
        let argument = |at: usize| {
            bootstrap
                .arguments
                .get(at)
                .and_then(|i| file.pool.get(usize::from(*i)))
        };
        match (factory.owner.as_str(), factory.name.as_str()) {
            (CONCAT, "makeConcat" | "makeConcatWithConstants") => {
                // It converts each value with `String.valueOf`.
                let plain = bootstrap.arguments.iter().all(|i| {
                    matches!(
                        file.pool.get(usize::from(*i)),
                        Some(Cp::String(_) | Cp::LossyString | Cp::Integer(_) | Cp::Class(_))
                    )
                });
                if !plain || !captured.iter().all(Value::known) {
                    self.refuse(
                        at,
                        &what,
                        "it calls toString on an object that may be of a mod's class",
                    );
                }
                frame.push(result);
            }
            (LAMBDA, "metafactory") => {
                // The erased type of the one method the object implements.
                let erased = match argument(0) {
                    Some(Cp::MethodType { descriptor }) => {
                        crate::runtime::utf8(&file.pool, *descriptor).map_err(|_| Malformed)?
                    }
                    _ => return Err(Malformed),
                };
                let kind = file.invoke_dynamic_reference_kind(index);
                let target = file
                    .invoke_dynamic_target(index)
                    .map_err(|_| Malformed)?
                    .ok_or(Malformed)?;
                let interface = result
                    .strip_prefix('L')
                    .and_then(|r| r.strip_suffix(';'))
                    .ok_or(Malformed)?;
                // Making the object initializes an interface that has a default method.
                if !jdk(interface) {
                    self.initialize(at, interface);
                }
                self.lambda(at, kind, &target, captured);
                frame.stack.push(Value::Lambda(name, erased));
            }
            _ => {
                self.refuse(at, &what, "not a call site the walk lists");
                frame.push(result);
            }
        }
        Ok(())
    }

    /// Walk the method a lambda or method reference runs, for any argument it can be given.
    fn lambda(
        &mut self,
        at: &At<'_>,
        kind: Option<u8>,
        target: &MethodRef,
        mut captured: Vec<Value>,
    ) {
        let what = format!("{}#{}{}", target.owner, target.name, target.descriptor);
        let op = match kind {
            Some(5) => 0xb6,
            Some(6) => 0xb8,
            Some(7) => 0xb7,
            Some(8) => {
                // `Type::new` makes an object and returns it to whoever runs the lambda.
                self.refuse(at, &what, "a constructor reference hands the object out");
                return;
            }
            Some(9) => 0xb9,
            _ => {
                self.refuse(at, &what, "not a method handle the walk lists");
                return;
            }
        };
        let mut arguments = Vec::new();
        if op != 0xb8 {
            arguments.push(if captured.is_empty() {
                Value::Any
            } else {
                captured.remove(0)
            });
        }
        let mut captured = captured.into_iter();
        for argument in descriptor_arguments(&target.descriptor) {
            for _ in 0..words(&argument) {
                arguments.push(captured.next().unwrap_or_else(|| Value::typed(&argument)));
            }
        }
        // It may be run late, or many times: what it returns, and how it ends, is the caller's.
        self.effects.stops = true;
        self.invoke(at, op, target, arguments);
    }
}

/// Whether `callee` names a method of the callback class `owner`: the two classes are one chain.
fn callee_of(callee: &MethodRef, owner: &str) -> bool {
    callee.owner == owner || owner == CALLBACK_INFO && callee.owner == CALLBACK_RETURNABLE
}

fn package(class: &str) -> &str {
    class.rsplit_once('/').map_or("", |(package, _)| package)
}

/// Apply an instruction that only takes and makes numbers, or takes references and makes none.
fn numeric(op: u8, frame: &mut Frame) -> Result<(), Malformed> {
    let (pops, pushes) = fixed_effect(op).ok_or(Malformed)?;
    frame.take(pops)?;
    for _ in 0..pushes {
        frame.stack.push(if pushes == 2 {
            Value::Wide
        } else {
            Value::Primitive
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::{MixinSummary, Role, testing::javac_release};

    /// Mod classes the handlers below use.
    const MOD: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R r) {} public R getReturnValue() { return null; } }",
        ),
        (
            "demo/Helper.java",
            "package demo; public class Helper { static int n; static void help() { n = 1; } public void open() { } public final void shut() { } static native void nat(); static synchronized void lock() { } static void loop() { loop(); } }",
        ),
        (
            "demo/Sealed.java",
            "package demo; public final class Sealed { void open() { } }",
        ),
        (
            "demo/Poke.java",
            "package demo; public interface Poke { void poke(Object o); }",
        ),
        (
            "demo/Named.java",
            "package demo; public class Named { public String toString() { return \"n\"; } public int hashCode() { return 1; } }",
        ),
        (
            "demo/Quiet.java",
            "package demo; public class Quiet { static int n = 1; }",
        ),
        (
            "demo/Loud.java",
            "package demo; public class Loud { static int n = 1; static Runnable stored; static { stored.run(); } }",
        ),
        ("demo/Kind.java", "package demo; public enum Kind { A, B }"),
        (
            "demo/Left.java",
            "package demo; public class Left { protected void finalize() { } }",
        ),
        (
            "demo/OtherMixin.java",
            "package demo; @org.spongepowered.asm.mixin.Mixin(net.minecraft.Target.class) public class OtherMixin { static int added; static void merged() { } }",
        ),
    ];

    /// Compile a Mixin for each `(name, members)`. The handler under test is `h`.
    fn mixins(name: &str, bodies: &[(String, &str)]) -> Option<BTreeMap<String, ClassFile>> {
        let sources: Vec<(String, String)> = bodies
            .iter()
            .map(|(name, members)| {
                (
                    format!("demo/{name}.java"),
                    format!(
                        "package demo;\n\
                         import org.spongepowered.asm.mixin.*;\n\
                         import org.spongepowered.asm.mixin.injection.*;\n\
                         import org.spongepowered.asm.mixin.injection.callback.*;\n\
                         import java.util.*;\n\
                         import java.util.function.*;\n\
                         @Mixin(net.minecraft.Target.class)\n\
                         public abstract class {name} {{\n\
                           @Shadow private Object value;\n\
                           @Shadow public abstract boolean has(Object o);\n\
                           {members}\n\
                         }}\n"
                    ),
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = MOD
            .iter()
            .copied()
            .chain(sources.iter().map(|(path, body)| (&**path, &**body)))
            .collect();
        let classes = javac_release("21", name, &sources)?;
        Some(
            classes
                .iter()
                .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
                .collect(),
        )
    }

    fn summary(classes: &BTreeMap<String, ClassFile>, mixin: &str) -> std::sync::Arc<MixinSummary> {
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        crate::runtime::mixin_handlers::summarize(mixin, &lookup)
    }

    fn handler(classes: &BTreeMap<String, ClassFile>, mixin: &str) -> Walked {
        let summary = summary(classes, mixin);
        let handler = summary.members.iter().find(|m| m.name == "h").unwrap();
        assert!(matches!(&handler.role, Role::Injector(kind) if kind == "Inject"));
        handler.walked.clone()
    }

    const HEAD: &str =
        "@Inject(method = \"hook\", at = @At(\"HEAD\"), cancellable = true) private void h";

    /// One row per rule: a handler that is read, the same with the offending instruction, and
    /// what its reason has to say.
    #[test]
    fn each_rule_refuses_its_instruction_and_reads_the_handler_without_it() {
        let rows: &[(&str, &str, &str, &str)] = &[
            // Rule 1: a call is followed only if its target is known at the call site.
            (
                "a virtual call",
                "(Object s, CallbackInfo ci) { new Helper().open(); }",
                "(Helper s, CallbackInfo ci) { s.open(); }",
                "Helper#open()V: the class of the receiver is not known",
            ),
            (
                "a final method",
                "(Helper s, CallbackInfo ci) { s.shut(); }",
                "(Helper s, CallbackInfo ci) { s.open(); }",
                "the class of the receiver is not known",
            ),
            (
                "a final class",
                "(Sealed s, CallbackInfo ci) { s.open(); }",
                "(Helper s, CallbackInfo ci) { s.open(); }",
                "the class of the receiver is not known",
            ),
            (
                "an object that leaves",
                "(Object s, CallbackInfo ci) { Helper x = new Helper(); x.open(); }",
                "(Object s, CallbackInfo ci) { Helper x = new Helper(); this.value = x; x.open(); }",
                "an instance of demo/Helper goes to a field",
            ),
            (
                "one of two objects",
                "(Object s, CallbackInfo ci) { Helper x = new Helper(); x.open(); }",
                "(Helper s, CallbackInfo ci) { Helper x = s == null ? new Helper() : s; x.open(); }",
                "the class of the receiver is not known",
            ),
            (
                "a mod's interface",
                "(Object s, CallbackInfo ci) { Helper.help(); }",
                "(Object s, CallbackInfo ci) { ((Poke) s).poke(this); }",
                "the class of the receiver is not known",
            ),
            (
                "the callee, too",
                "(Object s, CallbackInfo ci) { own(null); } private static void own(Runnable r) { Helper.help(); }",
                "(Object s, CallbackInfo ci) { own(null); } private static void own(Runnable r) { r.run(); }",
                "#own(Ljava/lang/Runnable;)V@1 invokeinterface",
            ),
            (
                "a game method",
                "(Object s, CallbackInfo ci) { this.value = s; }",
                "(Object s, CallbackInfo ci) { has(s); }",
                "the game's code is not here",
            ),
            (
                "a game object",
                "(Object s, CallbackInfo ci) { Object o = new Helper(); }",
                "(Object s, CallbackInfo ci) { Object o = new net.minecraft.Target(); }",
                "a game class: its code is not here",
            ),
            (
                "a public merged method",
                "(Object s, CallbackInfo ci) { own(); } private void own() { }",
                "(Object s, CallbackInfo ci) { own(); } public void own() { }",
                "a merged method that is not private",
            ),
            (
                "another Mixin's code",
                "(Object s, CallbackInfo ci) { Helper.help(); }",
                "(Object s, CallbackInfo ci) { OtherMixin.merged(); }",
                "a member of another Mixin",
            ),
            // The JDK methods on the list, and what they may be handed.
            (
                "String.valueOf",
                "(String s, CallbackInfo ci) { String.valueOf(s); }",
                "(Object s, CallbackInfo ci) { String.valueOf(s); }",
                "it is handed an object that may be of a mod's class",
            ),
            (
                "Objects.equals",
                "(Object s, CallbackInfo ci) { Objects.requireNonNull(s); }",
                "(Object s, CallbackInfo ci) { Objects.equals(s, this); }",
                "not on the list of JDK methods that run no mod code",
            ),
            (
                "Objects.hashCode",
                "(String s, CallbackInfo ci) { s.hashCode(); }",
                "(Object s, CallbackInfo ci) { Objects.hashCode(s); }",
                "not on the list",
            ),
            (
                "a supplier for the message",
                "(Object s, CallbackInfo ci) { Objects.requireNonNull(s); }",
                "(Object s, CallbackInfo ci, Supplier<String> m) { Objects.requireNonNull(s, m); }",
                "not on the list",
            ),
            (
                "concatenation",
                "(String s, CallbackInfo ci) { String t = \"a\" + s + 1; }",
                "(Object s, CallbackInfo ci) { String t = \"a\" + s + 1; }",
                "String#valueOf(Ljava/lang/Object;)Ljava/lang/String;: it is handed an object that may",
            ),
            (
                "a new object's text",
                "(Object s, CallbackInfo ci) { new Named().toString(); }",
                "(Object s, CallbackInfo ci) { String t = \"a\" + new Named(); }",
                "it is handed an object the walk follows",
            ),
            (
                "a builder",
                "(String s, CallbackInfo ci) { new StringBuilder().append(s).append(1).toString(); }",
                "(CharSequence s, CallbackInfo ci) { new StringBuilder().append(s).append(1).toString(); }",
                "it is handed an object that may be of a mod's class",
            ),
            (
                "a set's element",
                "(Object s, CallbackInfo ci) { Object o = new HashSet<Object>(); }",
                "(Object s, CallbackInfo ci) { new HashSet<Object>().add(s); }",
                "not on the list",
            ),
            (
                "a map's key",
                "(Object s, CallbackInfo ci) { Object o = new HashMap<Object, Object>(); }",
                "(Map<Object, Object> s, CallbackInfo ci) { s.get(this); }",
                "not on the list",
            ),
            (
                "a collection of elements",
                "(Object s, CallbackInfo ci) { Object o = new HashSet<Object>(4); }",
                "(Collection<Object> s, CallbackInfo ci) { Object o = new HashSet<Object>(s); }",
                "it is handed an object that may be of a mod's class",
            ),
            (
                "sorting",
                "(String s, CallbackInfo ci) { s.compareTo(\"a\"); }",
                "(List<Named> s, CallbackInfo ci) { s.sort(null); }",
                "not on the list",
            ),
            (
                "a for loop over a collection",
                "(int[] s, CallbackInfo ci) { for (int i : s) { } }",
                "(Iterable<Object> s, CallbackInfo ci) { for (Object o : s) { } }",
                "not on the list",
            ),
            // Rule 2: anything else.
            (
                "a functional interface",
                "(Object s, CallbackInfo ci) { Runnable r = () -> { }; r.run(); }",
                "(Object s, CallbackInfo ci, Runnable r) { r.run(); }",
                "Runnable#run",
            ),
            (
                "a stored or a fresh lambda",
                "(Object s, CallbackInfo ci) { UnaryOperator<Object> f = o -> o; f.apply(s); }",
                "(UnaryOperator<Object> s, CallbackInfo ci) { UnaryOperator<Object> f = s != null ? s : o -> o; f.apply(this); }",
                "#apply",
            ),
            (
                "a lambda handed to the JDK",
                "(Object s, CallbackInfo ci) { Consumer<Object> c = o -> { }; c.accept(s); }",
                "(List<Object> s, CallbackInfo ci) { s.forEach(o -> { }); }",
                "List#forEach",
            ),
            (
                "a lambda that is kept",
                "(Object s, CallbackInfo ci) { Runnable r = () -> { }; }",
                "(Object s, CallbackInfo ci) { Runnable r = () -> { }; this.value = r; }",
                "a lambda for run goes to a field",
            ),
            (
                "the body of a lambda",
                "(Object s, CallbackInfo ci) { Runnable r = () -> { Helper.help(); }; }",
                "(Object s, CallbackInfo ci) { Runnable r = () -> { has(null); }; }",
                "a @Shadow method",
            ),
            (
                "a method reference",
                "(Object s, CallbackInfo ci) { Runnable r = Helper::help; r.run(); }",
                "(Helper s, CallbackInfo ci) { Runnable r = s::open; r.run(); }",
                "invokedynamic demo/Helper#open()V",
            ),
            (
                "a constructor reference",
                "(Object s, CallbackInfo ci) { new Helper(); }",
                "(Object s, CallbackInfo ci) { Supplier<Object> r = Helper::new; r.get(); }",
                "a constructor reference hands the object out",
            ),
            (
                "another bootstrap",
                "(Kind s, CallbackInfo ci) { s.ordinal(); }",
                "(Object s, CallbackInfo ci) { int i = switch (s) { case String t -> 1; default -> 2; }; }",
                "not a call site the walk lists",
            ),
            (
                "reflection",
                "(Object s, CallbackInfo ci) { s.getClass().getName(); }",
                "(Object s, CallbackInfo ci) throws Exception { s.getClass().getDeclaredField(\"value\"); }",
                "Class#getDeclaredField",
            ),
            (
                "a method handle",
                "(Object s, CallbackInfo ci) { }",
                "(Object s, CallbackInfo ci) { java.lang.invoke.MethodHandles.lookup(); }",
                "MethodHandles#lookup",
            ),
            (
                "a class by name",
                "(Object s, CallbackInfo ci) { Object o = Helper.class; }",
                "(Object s, CallbackInfo ci) throws Exception { Class.forName(\"demo.Helper\"); }",
                "Class#forName",
            ),
            (
                "native code",
                "(Object s, CallbackInfo ci) { Helper.help(); }",
                "(Object s, CallbackInfo ci) { Helper.nat(); }",
                "demo/Helper#nat()V: native",
            ),
            (
                "a synchronized method",
                "(Object s, CallbackInfo ci) { Helper.help(); }",
                "(Object s, CallbackInfo ci) { Helper.lock(); }",
                "it takes a lock",
            ),
            (
                "a monitor",
                "(Object s, CallbackInfo ci) { }",
                "(Object s, CallbackInfo ci) { synchronized (s) { } }",
                "monitorenter",
            ),
            (
                "an initializer",
                "(Object s, CallbackInfo ci) { int i = Quiet.n; }",
                "(Object s, CallbackInfo ci) { int i = Loud.n; }",
                "demo/Loud#<clinit>()V@",
            ),
            (
                "a finalizer",
                "(Object s, CallbackInfo ci) { Object o = new Helper(); }",
                "(Object s, CallbackInfo ci) { Object o = new Left(); }",
                "it has a finalizer",
            ),
            (
                "an array made elsewhere",
                "(Object s, CallbackInfo ci) { Object[] a = new Object[1]; a[0] = s; }",
                "(Object[] s, CallbackInfo ci) { s[0] = this; }",
                "it stores into an array the method did not make",
            ),
        ];
        let bodies: Vec<(String, String)> = rows
            .iter()
            .enumerate()
            .flat_map(|(i, (_, read, unread, _))| {
                [
                    (format!("Read{i}"), format!("{HEAD}{read}")),
                    (format!("Unread{i}"), format!("{HEAD}{unread}")),
                ]
            })
            .collect();
        let bodies: Vec<(String, &str)> = bodies
            .iter()
            .map(|(name, body)| (name.clone(), body.as_str()))
            .collect();
        let Some(classes) = mixins("walk-rules", &bodies) else {
            return;
        };
        let mut wrong = Vec::new();
        for (i, (rule, _, _, why)) in rows.iter().enumerate() {
            if let Err(unread) = handler(&classes, &format!("demo/Read{i}")).read() {
                wrong.push(format!("{rule}: the twin is unread: {unread}"));
            }
            match handler(&classes, &format!("demo/Unread{i}")).read() {
                Ok(effects) => wrong.push(format!("{rule}: read: {effects:?}")),
                Err(unread) if !unread.reasons().any(|r| r.contains(why)) => {
                    wrong.push(format!("{rule}: {:?}", unread.0));
                }
                Err(_) => {}
            }
            // What an unread handler stores is not known, whatever it names.
            assert!(handler(&classes, &format!("demo/Unread{i}")).may_write("any", "I"));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The effects a read handler has: those of everything it runs, and of nothing it does not.
    #[test]
    fn a_read_handler_names_the_effects_of_all_it_runs() {
        let bodies = [
            ("Plain", format!("{HEAD}(Object s, CallbackInfo ci) {{ ci.cancel(); }}")),
            (
                "Answers",
                format!("{HEAD}(Object s, CallbackInfoReturnable<Object> ci) {{ if (s == null) ci.setReturnValue(s); }}"),
            ),
            (
                "Runs",
                format!("{HEAD}(Object s, CallbackInfo ci) {{ Runnable r = () -> {{ this.value = s; }}; r.run(); Helper.help(); }}"),
            ),
            (
                "Nested",
                format!("{HEAD}(Object s, CallbackInfo ci) {{ new Impl().set(this); }} static final class Impl {{ void set(Nested m) {{ m.value = null; }} }}"),
            ),
            ("Throws", format!("{HEAD}(Object s, CallbackInfo ci) {{ throw new IllegalStateException(\"no\"); }}")),
            ("Loops", format!("{HEAD}(int s, CallbackInfo ci) {{ while (s != 1) s = s * 3; }}")),
            ("Recurses", format!("{HEAD}(Object s, CallbackInfo ci) {{ Helper.loop(); }}")),
            ("Divides", format!("{HEAD}(int s, CallbackInfo ci) {{ int i = 1 / s; }}")),
            (
                "NotCancellable",
                "@Inject(method = \"hook\", at = @At(\"HEAD\")) private void h(Object s, CallbackInfo ci) { ci.cancel(); }".to_owned(),
            ),
        ];
        let bodies: Vec<(String, &str)> = bodies
            .iter()
            .map(|(name, body)| ((*name).to_owned(), body.as_str()))
            .collect();
        let Some(classes) = mixins("walk-effects", &bodies) else {
            return;
        };
        let effects = |name: &str| {
            let walked = handler(&classes, &format!("demo/{name}"));
            walked
                .read()
                .unwrap_or_else(|why| panic!("{name}: {why}"))
                .clone()
        };
        let value = FieldKey {
            owner: Owner::Target,
            name: "value".into(),
            descriptor: "Ljava/lang/Object;".into(),
        };
        for name in ["Plain", "Answers"] {
            let e = effects(name);
            assert!(e.writes.is_empty() && !e.stops, "{name}: {e:?}");
        }
        let runs = effects("Runs");
        assert!(runs.writes.contains(&value), "{runs:?}");
        assert!(runs.writes.iter().any(|f| f.name == "n"));
        // A lambda may be run again, or by something that is run again.
        assert!(runs.stops);
        assert!(runs.initializes.contains("demo/Helper"));
        let nested = effects("Nested");
        assert!(nested.writes.contains(&value), "{nested:?}");
        assert!(nested.instances.contains("demo/Nested$Impl"));
        for name in ["Throws", "Loops", "Recurses", "Divides", "NotCancellable"] {
            assert!(effects(name).stops, "{name}");
        }
    }

    /// A class with no file, a walk that reaches its limit, and a class file gone from under an
    /// initializer.
    #[test]
    fn code_the_walk_cannot_reach_is_unread() {
        // In a class of its own: the Mixin's own methods are members, and walked one by one.
        let long = |methods: usize| {
            let mut source = format!(
                "{HEAD}(Object s, CallbackInfo ci) {{ Long.m1(); }} static class Long {{\n"
            );
            for i in 1..methods - 1 {
                source += &format!("static void m{i}() {{ m{}(); }}\n", i + 1);
            }
            source + &format!("static void m{}() {{ }} }}\n", methods - 1)
        };
        let (short, past) = (long(MAX_METHODS), long(MAX_METHODS + 1));
        let calls = format!("{HEAD}(Object s, CallbackInfo ci) {{ Helper.help(); }}");
        let Some(mut classes) = mixins(
            "walk-limits",
            &[
                ("Short".to_owned(), &short),
                ("Past".to_owned(), &past),
                ("Calls".to_owned(), &calls),
            ],
        ) else {
            return;
        };
        assert!(handler(&classes, "demo/Short").read().is_ok());
        let past = handler(&classes, "demo/Past");
        let why = past.read().unwrap_err();
        assert!(why.to_string().contains("the walk ends after"), "{why}");
        assert!(handler(&classes, "demo/Calls").read().is_ok());
        classes.remove("demo/Helper");
        let calls = handler(&classes, "demo/Calls");
        let why = calls.read().unwrap_err();
        assert!(
            why.to_string().contains("demo/Helper has no class file"),
            "{why}"
        );
    }

    /// Every row of the tables says why it may be there.
    #[test]
    fn every_listed_jdk_method_has_its_reason() {
        for (owners, names, _, _, why) in JDK {
            assert!(!why.is_empty(), "{owners:?} {names:?}");
            assert!(owners.iter().all(|owner| jdk(owner)));
        }
        for (owner, name, _, why) in CALLBACK {
            assert!(!why.is_empty(), "{owner} {name}");
        }
    }

    /// Run with `DECAF_WALK_JARS` naming a directory of mod jars. Prints every Mixin handler in
    /// them that is not read, one per line with a tab and the first reason, for choosing what the
    /// list has to cover.
    #[test]
    #[ignore = "a survey of a directory of mod jars"]
    fn survey_the_handlers_of_a_pack() {
        use std::io::Read;
        fn add(jar: &[u8], classes: &mut BTreeMap<String, ClassFile>) {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(jar)).unwrap();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                if name.ends_with(".jar") {
                    entry.read_to_end(&mut bytes).unwrap();
                    add(&bytes, classes);
                } else if let Some(class) = name.strip_suffix(".class") {
                    entry.read_to_end(&mut bytes).unwrap();
                    if let Ok(file) = ClassFile::parse(&bytes) {
                        classes.entry(class.to_owned()).or_insert(file);
                    }
                }
            }
        }
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_WALK_JARS").unwrap());
        let mut classes = BTreeMap::new();
        for entry in std::fs::read_dir(root).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "jar") {
                add(&std::fs::read(path).unwrap(), &mut classes);
            }
        }
        let lookup = |name: &str| classes.get(name).filter(|f| !game(&f.name));
        let mixins: Vec<&String> = classes
            .iter()
            .filter(|(_, file)| is_mixin(file))
            .map(|(name, _)| name)
            .collect();
        let edited: BTreeSet<String> = mixins
            .iter()
            .flat_map(|mixin| {
                crate::runtime::mixin_handlers::summarize(mixin, &lookup)
                    .targets
                    .clone()
            })
            .collect();
        let edited = |name: &str| edited.contains(name);
        for mixin in mixins {
            let lookup = crate::runtime::mixin_handlers::beside_edits(mixin, &lookup, &edited);
            let summary = crate::runtime::mixin_handlers::summarize(mixin, &lookup);
            for member in &summary.members {
                let (verdict, why) = match member.walked.read() {
                    Ok(_) => ("read", String::new()),
                    Err(why) => ("unread", why.reasons().collect::<Vec<_>>().join(" | ")),
                };
                println!(
                    "{verdict}\t{mixin}\t{}\t{}\t{:?}\t{}\t{why}",
                    member.name,
                    member.descriptor,
                    member.role,
                    summary.targets.join(",")
                );
            }
        }
    }
}
