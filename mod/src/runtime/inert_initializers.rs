//! Whether the initializers a Mixin merges into its target do nothing the game could see.
//!
//! sponge-mixin 0.17.5 copies what follows the super call of a Mixin's constructor into the
//! target's constructors, and appends the Mixin's `<clinit>` to the target's. Mixins initialize
//! the fields they add there, but that code may as well store a field of the game, hand the object
//! under construction to anything, or call a method that does.
//!
//! So such code is inert only when each of its instructions is known to be, on every path. It may
//! compute with constants, make a fresh object of one of the [`FRESH`] classes, call one of the
//! [`FUNCTIONS`], write literal text to a log, and store the results in fields its own Mixin
//! adds. Everything else is refused: any other call (the Mixin's own methods too), any call
//! given `this`, `null` or something whose origin is not known, any field that is not the
//! Mixin's, lambdas, arrays, casts, loops, exception handlers, and arithmetic that can throw.
use crate::runtime::{ClassFile, Cp, Method, descriptor_arguments, return_desc, utf8};
use std::collections::{BTreeMap, BTreeSet};

/// The most instructions one initializer may take over all its paths.
const MAX_STEPS: usize = 4096;
/// The largest capacity a collection may be made with. A larger one could exhaust the heap.
const MAX_CAPACITY: i32 = 1 << 16;

/// The JDK's (javap, 25) and fastutil 8.5.18's constructors that only set up the object they are
/// called on. An `(I)V` one takes a capacity or an atomic's value.
const FRESH: &[(&str, &[&str])] = &[
    (
        "it/unimi/dsi/fastutil/objects/Object2ObjectOpenHashMap",
        &["()V"],
    ),
    ("java/lang/Object", &["()V"]),
    ("java/lang/ThreadLocal", &["()V"]),
    ("java/util/ArrayDeque", &["()V", "(I)V"]),
    ("java/util/ArrayList", &["()V", "(I)V"]),
    ("java/util/BitSet", &["()V"]),
    ("java/util/HashMap", &["()V", "(I)V"]),
    ("java/util/HashSet", &["()V", "(I)V"]),
    ("java/util/IdentityHashMap", &["()V", "(I)V"]),
    ("java/util/LinkedHashMap", &["()V", "(I)V"]),
    ("java/util/LinkedHashSet", &["()V", "(I)V"]),
    ("java/util/LinkedList", &["()V"]),
    ("java/util/TreeMap", &["()V"]),
    ("java/util/TreeSet", &["()V"]),
    ("java/util/WeakHashMap", &["()V", "(I)V"]),
    ("java/util/concurrent/ConcurrentHashMap", &["()V", "(I)V"]),
    ("java/util/concurrent/ConcurrentLinkedDeque", &["()V"]),
    ("java/util/concurrent/ConcurrentLinkedQueue", &["()V"]),
    ("java/util/concurrent/CopyOnWriteArrayList", &["()V"]),
    (
        "java/util/concurrent/atomic/AtomicBoolean",
        &["()V", "(Z)V"],
    ),
    (
        "java/util/concurrent/atomic/AtomicInteger",
        &["()V", "(I)V"],
    ),
    ("java/util/concurrent/atomic/AtomicLong", &["()V", "(J)V"]),
    ("java/util/concurrent/atomic/AtomicReference", &["()V"]),
    ("java/util/concurrent/locks/ReentrantLock", &["()V"]),
    (
        "java/util/concurrent/locks/ReentrantReadWriteLock",
        &["()V"],
    ),
];

/// Static methods that answer a value and change nothing: boxes, clocks and the empty or literal
/// immutable collections. `List.of` and `Set.of` are in [`literal_collection`].
const FUNCTIONS: &[(&str, &str, &str)] = &[
    ("java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;"),
    ("java/lang/Byte", "valueOf", "(B)Ljava/lang/Byte;"),
    ("java/lang/Character", "valueOf", "(C)Ljava/lang/Character;"),
    ("java/lang/Double", "valueOf", "(D)Ljava/lang/Double;"),
    ("java/lang/Float", "valueOf", "(F)Ljava/lang/Float;"),
    ("java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"),
    ("java/lang/Long", "valueOf", "(J)Ljava/lang/Long;"),
    ("java/lang/Short", "valueOf", "(S)Ljava/lang/Short;"),
    ("java/lang/System", "currentTimeMillis", "()J"),
    ("java/lang/System", "nanoTime", "()J"),
    ("java/util/Collections", "emptyList", "()Ljava/util/List;"),
    ("java/util/Collections", "emptyMap", "()Ljava/util/Map;"),
    ("java/util/Collections", "emptySet", "()Ljava/util/Set;"),
    ("java/util/Map", "of", "()Ljava/util/Map;"),
    ("java/util/Optional", "empty", "()Ljava/util/Optional;"),
];

const LOGGER: &str = "org/slf4j/Logger";
/// What makes a logger: of a literal name, of a class constant, or of the calling class.
const LOGGERS: &[(&str, &str, &str)] = &[
    (
        "com/mojang/logging/LogUtils",
        "getLogger",
        "()Lorg/slf4j/Logger;",
    ),
    (
        "org/slf4j/LoggerFactory",
        "getLogger",
        "(Ljava/lang/Class;)Lorg/slf4j/Logger;",
    ),
    (
        "org/slf4j/LoggerFactory",
        "getLogger",
        "(Ljava/lang/String;)Lorg/slf4j/Logger;",
    ),
];
const LOG_METHODS: [&str; 5] = ["debug", "error", "info", "trace", "warn"];

/// The initializers of one Mixin. Each is `None` unless it is inert, and else names the fields it
/// stores that are not `@Unique`: Mixin merges such a field into one of the target's that has its
/// name, so the reader must know that the target has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Initializers {
    /// What every target constructor runs besides its own code.
    pub instance: Option<BTreeSet<(String, String)>>,
    /// What the target's class initialization runs besides its own: the Mixin's `<clinit>`, and
    /// that of any interface it adds.
    pub class: Option<BTreeSet<(String, String)>>,
}

impl Initializers {
    pub(crate) fn of<'a>(file: &ClassFile, lookup: &dyn Fn(&str) -> Option<&'a ClassFile>) -> Self {
        // Either kind of annotation, as in the summary.
        let shadows: Option<BTreeSet<String>> = crate::runtime::game_hooks::member_annotation_values(file)
            .ok()
            .map(|(fields, _)| {
                let shadow = |tags: &[crate::runtime::Annotation]| {
                    tags.iter()
                        .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Shadow;")
                };
                fields
                    .into_iter()
                    .filter(|(_, tags)| shadow(tags))
                    .map(|(key, _)| key)
                    .collect()
            });
        let Some(shadows) = shadows else {
            return Self::default();
        };
        let mixin = Mixin { file, shadows };
        let merged = |name: &str| {
            let mut stores = BTreeSet::new();
            file.methods
                .iter()
                .filter(|m| m.name == name)
                .try_for_each(|m| Path::run(&mixin, m, &mut stores))
                .map(|()| stores)
        };
        Self {
            instance: merged("<init>"),
            class: merged("<clinit>").filter(|_| {
                file.interfaces()
                    .iter()
                    .all(|name| initializes_nothing(name, lookup, 16))
            }),
        }
    }
}

/// Whether neither the interface `name` nor one it extends has code to run at its initialization,
/// which a class that gets the interface may cause (JVMS 5.5).
fn initializes_nothing<'a>(
    name: &str,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
    depth: usize,
) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    match lookup(name) {
        Some(file) => {
            !file.methods.iter().any(|m| m.name == "<clinit>")
                && file
                    .interfaces()
                    .iter()
                    .all(|parent| initializes_nothing(parent, lookup, depth))
        }
        // The game's interfaces that Mixins name again on a class that has them.
        None => GAME_INTERFACES.contains(&name) || name.starts_with("java/"),
    }
}

/// Interfaces of 26.3 that, like all they extend, have no `<clinit>` or are the target's own
/// already (javap).
const GAME_INTERFACES: [&str; 1] = ["net/minecraft/core/WritableRegistry"];

/// What the walk knows of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Known {
    /// The object under construction.
    This,
    /// Made by `new` at this instruction, its constructor not yet called.
    Raw(usize, String),
    Int(i32),
    /// Any other primitive, or an `int` that is not a literal.
    Number,
    Text(String),
    Class,
    Logger,
    /// A fresh or immutable object of the JDK's or fastutil's.
    Object,
    Null,
}

struct Mixin<'a> {
    file: &'a ClassFile,
    /// `name|descriptor` of the fields that are the target's.
    shadows: BTreeSet<String>,
}

#[derive(Clone)]
struct Path {
    pc: usize,
    stack: Vec<Known>,
    /// What this path stored in the Mixin's own fields.
    fields: BTreeMap<(String, String), Known>,
}

impl Path {
    /// Walk every path of the initializer `m`. `None` when one of them does anything that is not
    /// known to be inert. The fields it stores without `@Unique` go to `stores`.
    fn run(mixin: &Mixin<'_>, m: &Method, stores: &mut BTreeSet<(String, String)>) -> Option<()> {
        let file = mixin.file;
        let is_static = m.name == "<clinit>";
        if !file.meta.reparsable
            || m.is_static() != is_static
            || !file
                .exception_handlers(&m.name, &m.descriptor)
                .ok()?
                .is_empty()
        {
            return None;
        }
        let code: &[u8] = m.code.as_deref()?;
        let start = if is_static {
            0
        } else {
            after_super(file, code)?
        };
        let mut paths = vec![Path {
            pc: start,
            stack: Vec::new(),
            fields: BTreeMap::new(),
        }];
        let mut steps = 0;
        while let Some(mut path) = paths.pop() {
            loop {
                steps += 1;
                if steps > MAX_STEPS {
                    return None;
                }
                match path.step(mixin, code, is_static, stores)? {
                    Next::Return => break,
                    Next::Go(pc) => path.pc = pc,
                    Next::Either(pc, other) => {
                        paths.push(Path {
                            pc: other,
                            ..path.clone()
                        });
                        path.pc = pc;
                    }
                }
            }
        }
        Some(())
    }

    fn pop(&mut self, count: usize) -> Option<()> {
        for _ in 0..count {
            // A reference among the operands of arithmetic is no bytecode a verifier passes.
            matches!(self.stack.pop()?, Known::Int(_) | Known::Number).then_some(())?;
        }
        Some(())
    }

    fn step(
        &mut self,
        mixin: &Mixin<'_>,
        code: &[u8],
        is_static: bool,
        stores: &mut BTreeSet<(String, String)>,
    ) -> Option<Next> {
        let (file, pc) = (mixin.file, self.pc);
        let next = pc + crate::runtime::reference_identity::instruction_length(code, pc)?;
        let short = || {
            code.get(pc + 1..pc + 3)
                .map(|b| u16::from_be_bytes([b[0], b[1]]))
        };
        // Only forward, so every path ends.
        let branch = || {
            let target = pc.checked_add_signed(isize::from(short()? as i16))?;
            (target > pc).then_some(target)
        };
        let op = code[pc];
        match op {
            0x00 => {}
            0x01 => self.stack.push(Known::Null),
            0x02..=0x08 => self.stack.push(Known::Int(i32::from(op) - 3)),
            0x09..=0x0f => self.stack.push(Known::Number),
            0x10 => self
                .stack
                .push(Known::Int(i32::from(*code.get(pc + 1)? as i8))),
            0x11 => self.stack.push(Known::Int(i32::from(short()? as i16))),
            0x12 => self
                .stack
                .push(constant(file, u16::from(*code.get(pc + 1)?))?),
            0x13 | 0x14 => self.stack.push(constant(file, short()?)?),
            0x2a if !is_static => self.stack.push(Known::This),
            0x57 => {
                self.stack.pop()?;
            }
            0x59 => {
                let top = self.stack.last()?.clone();
                self.stack.push(top);
            }
            // add, sub, mul; float and double div and rem; neg; shifts, and, or, xor.
            0x60..=0x6b | 0x6e | 0x6f | 0x72 | 0x73 | 0x78..=0x83 => {
                self.pop(2)?;
                self.stack.push(Known::Number);
            }
            0x74..=0x77 | 0x85..=0x93 => {
                self.pop(1)?;
                self.stack.push(Known::Number);
            }
            0x94..=0x98 => {
                self.pop(2)?;
                self.stack.push(Known::Number);
            }
            0x99..=0x9e => {
                self.pop(1)?;
                return Some(Next::Either(next, branch()?));
            }
            0x9f..=0xa4 => {
                self.pop(2)?;
                return Some(Next::Either(next, branch()?));
            }
            0xa7 => return Some(Next::Go(branch()?)),
            0xb1 => return Some(Next::Return),
            0xb2 if is_static => {
                let field = file.field_ref_cached(short()?).ok()?;
                let key = (field.name.clone(), field.descriptor.clone());
                (field.owner == file.name).then_some(())?;
                let value = self.fields.get(&key)?.clone();
                self.stack.push(value);
            }
            0xb3 | 0xb5 if is_static == (op == 0xb3) => {
                let value = self.stack.pop()?;
                if matches!(value, Known::This | Known::Raw(..))
                    || !is_static && self.stack.pop()? != Known::This
                {
                    return None;
                }
                let field = file.field_ref_cached(short()?).ok()?;
                (field.owner == file.name).then_some(())?;
                let key = (field.name.clone(), field.descriptor.clone());
                if !mixin.added(&key, is_static)? {
                    stores.insert(key.clone());
                }
                self.fields.insert(key, value);
            }
            0xb6..=0xb9 => self.call(file, op, short()?)?,
            0xbb => {
                let class = crate::runtime::class_name(&file.pool, short()?).ok()?;
                FRESH.iter().find(|(name, _)| *name == class)?;
                self.stack.push(Known::Raw(pc, class));
            }
            _ => return None,
        }
        Some(Next::Go(next))
    }

    fn call(&mut self, file: &ClassFile, op: u8, index: u16) -> Option<()> {
        let callee = &file.method_site(index).ok()?.method;
        let count = descriptor_arguments(&callee.descriptor).len();
        let args = self.stack.split_off(self.stack.len().checked_sub(count)?);
        if args
            .iter()
            .any(|arg| matches!(arg, Known::This | Known::Null | Known::Raw(..)))
        {
            return None;
        }
        let (owner, name, descriptor) = (
            callee.owner.as_str(),
            callee.name.as_str(),
            callee.descriptor.as_str(),
        );
        let named = |table: &[(&str, &str, &str)]| table.contains(&(owner, name, descriptor));
        match op {
            0xb7 => {
                let Known::Raw(at, class) = self.stack.pop()? else {
                    return None;
                };
                let (_, constructors) = FRESH.iter().find(|(known, _)| *known == class)?;
                if name != "<init>" || owner != class || !constructors.contains(&descriptor) {
                    return None;
                }
                let atomic = owner.starts_with("java/util/concurrent/atomic/");
                if let [size] = args.as_slice()
                    && !atomic
                    && !matches!(size, Known::Int(0..=MAX_CAPACITY))
                {
                    return None;
                }
                for value in &mut self.stack {
                    if *value == Known::Raw(at, class.clone()) {
                        *value = Known::Object;
                    }
                }
            }
            0xb8 if named(LOGGERS) => {
                // Not a name or class this walk did not see as a constant.
                args.iter()
                    .all(|arg| matches!(arg, Known::Text(_) | Known::Class))
                    .then_some(())?;
                self.stack.push(Known::Logger);
            }
            0xb8 if named(FUNCTIONS) => self.stack.push(match return_desc(descriptor) {
                "J" => Known::Number,
                _ => Known::Object,
            }),
            0xb8 if literal_collection(owner, name, descriptor, &args) => {
                self.stack.push(Known::Object);
            }
            0xb9 if owner == LOGGER
                && LOG_METHODS.contains(&name)
                && descriptor == "(Ljava/lang/String;)V"
                && matches!(args[..], [Known::Text(_)]) =>
            {
                (self.stack.pop()? == Known::Logger).then_some(())?;
            }
            _ => return None,
        }
        Some(())
    }
}

enum Next {
    Return,
    Go(usize),
    Either(usize, usize),
}

/// `List.of` and `Set.of` of literal texts, up to ten. `Set.of` throws when two are equal.
fn literal_collection(owner: &str, name: &str, descriptor: &str, args: &[Known]) -> bool {
    let texts: BTreeSet<&str> = args
        .iter()
        .filter_map(|arg| match arg {
            Known::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let elements = "Ljava/lang/Object;".repeat(args.len());
    name == "of"
        && match owner {
            "java/util/List" => args.iter().all(|arg| matches!(arg, Known::Text(_))),
            "java/util/Set" => texts.len() == args.len(),
            _ => false,
        }
        && descriptor == format!("({elements})L{owner};")
}

fn constant(file: &ClassFile, index: u16) -> Option<Known> {
    Some(match file.pool.get(usize::from(index))? {
        Cp::Integer(value) => Known::Int(*value),
        Cp::Float(_) | Cp::Long(_) | Cp::Double(_) => Known::Number,
        Cp::String(text) => Known::Text(utf8(&file.pool, *text).ok()?.to_string()),
        Cp::Class(_) => Known::Class,
        _ => return None,
    })
}

/// Where the code Mixin copies starts: after a call of the superclass's constructor that is given
/// only `this`, parameters and `null`.
fn after_super(file: &ClassFile, code: &[u8]) -> Option<usize> {
    if code.first() != Some(&0x2a) {
        return None;
    }
    let mut pc = 1;
    while matches!(code.get(pc), Some(0x01 | 0x1a..=0x2d)) {
        pc += 1;
    }
    let index = match code.get(pc..pc + 3)? {
        &[0xb7, high, low] => u16::from_be_bytes([high, low]),
        _ => return None,
    };
    let callee = &file.method_site(index).ok()?.method;
    (callee.name == "<init>" && callee.owner == file.super_name).then_some(pc + 3)
}

impl Mixin<'_> {
    /// Whether `key` is a field this Mixin adds to its target whatever the target has: `@Unique`
    /// and not public, which Mixin renames when the name is taken (`attachFields`; it drops a
    /// public one and keeps its initializer). `Some(false)` for another one it declares, `None`
    /// for the target's own.
    fn added(&self, key: &(String, String), is_static: bool) -> Option<bool> {
        let field = self
            .file
            .fields
            .iter()
            .find(|f| f.name == key.0.as_str() && f.descriptor == key.1.as_str())?;
        if field.is_static() != is_static || self.shadows.contains(&format!("{}|{}", key.0, key.1))
        {
            return None;
        }
        // Mixin reads the visible annotations only.
        let unique = self
            .file
            .field_annotations(&key.0, &key.1)
            .iter()
            .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Unique;");
        Some(unique && field.access & 1 == 0)
    }
}

/// Feed every table a stored verdict depends on into a cache key.
pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"inert-initializers-v1");
    for (class, constructors) in FRESH {
        sink(class.as_bytes());
        for descriptor in *constructors {
            sink(descriptor.as_bytes());
        }
    }
    for (owner, name, descriptor) in FUNCTIONS.iter().chain(LOGGERS) {
        sink(owner.as_bytes());
        sink(name.as_bytes());
        sink(descriptor.as_bytes());
    }
    for name in GAME_INTERFACES.iter().chain(&LOG_METHODS) {
        sink(name.as_bytes());
    }
}
