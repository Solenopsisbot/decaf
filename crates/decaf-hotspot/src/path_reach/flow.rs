//! Where a value goes inside one method: an abstract run over the operand stack and the locals,
//! a few flags a word. Joins only add uses, so the uses found are at least the real ones.
use super::class::{BootstrapArg, Class, Member, Method, STATIC, length, split, words};
use std::collections::BTreeSet;

/// What produces the followed value inside a method.
#[derive(Clone, Copy)]
pub(super) enum Origin<'a> {
    Text(&'a str),
    Call(&'a Member),
    Field(&'a Member),
}

/// One use of the followed value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Use {
    /// Returned to the method's callers.
    Return,
    /// Stored in this field.
    Field(Member),
    /// Handed to this member as word `n` of its parameters, the receiver first.
    Call(Member, usize),
    /// Handed so to a member of the library whose own code ends it. A class of the launch may have
    /// a body for it too.
    Shared(Member, usize),
    /// Asked of Fabric as the name of an entrypoint stage ([`asks_for_stage`]). No path comes of it.
    Stage,
    /// Stored where it is not followed, or handed to code not known: it may name anything. The
    /// text says where.
    Unknown(String),
}

/// What a library call does with a value it is given.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Library {
    /// It ends there: a comparison, a log line, an id lookup.
    Ends,
    /// It names the entrypoint stage Fabric is asked for.
    Stage,
    /// The answer may hold it.
    Answer,
    Unknown,
}

/// What is known of one word.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Word {
    /// It may hold the followed value.
    held: bool,
    /// It may be an array made in this method, and it is one nothing else holds yet.
    array: bool,
    own: bool,
}

impl Word {
    fn held(held: bool) -> Self {
        Word {
            held,
            ..Word::default()
        }
    }
    /// Either of the two.
    fn or(self, other: Word) -> Word {
        Word {
            held: self.held | other.held,
            array: self.array | other.array,
            own: self.own & other.own,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Frame {
    locals: Vec<Word>,
    stack: Vec<Word>,
}

impl Frame {
    /// Take `n` words. Answers whether one may hold the value.
    fn pop(&mut self, n: usize) -> Option<bool> {
        let at = self.stack.len().checked_sub(n)?;
        Some(self.stack.drain(at..).any(|word| word.held))
    }
    /// Take `n` words that code out of sight may keep.
    fn give(&mut self, n: usize) -> Option<Vec<Word>> {
        let at = self.stack.len().checked_sub(n)?;
        let given: Vec<Word> = self.stack.drain(at..).collect();
        if given.iter().any(|word| word.array) {
            let words = self.locals.iter_mut().chain(&mut self.stack);
            words.for_each(|word| word.own = false);
        }
        Some(given)
    }
    fn push(&mut self, n: usize, held: bool) {
        self.stack.extend(std::iter::repeat_n(Word::held(held), n));
    }
    fn join(&mut self, other: &Frame) -> Option<bool> {
        if self.stack.len() != other.stack.len() {
            return None;
        }
        let mut changed = false;
        for (a, b) in self
            .locals
            .iter_mut()
            .chain(&mut self.stack)
            .zip(other.locals.iter().chain(&other.stack))
        {
            let both = a.or(*b);
            changed |= both != *a;
            *a = both;
        }
        Some(changed)
    }
}

/// Every use in `method` of the values `origin` accepts, and of the parameter words in
/// `parameters`. `None` when the code cannot be followed.
pub(super) fn uses(
    class: &Class,
    method: &Method,
    parameters: &[usize],
    origin: &dyn Fn(Origin) -> bool,
    in_launch: &dyn Fn(&str) -> bool,
) -> Option<BTreeSet<Use>> {
    let code = &method.code;
    let mut found = BTreeSet::new();
    if code.is_empty() {
        return Some(found);
    }
    let mut first = Frame {
        locals: vec![Word::default(); method.locals],
        stack: Vec::new(),
    };
    for word in parameters {
        first.locals.get_mut(*word)?.held = true;
    }
    let mut frames: Vec<Option<Frame>> = vec![None; code.len()];
    frames[0] = Some(first);
    let mut work = vec![0usize];
    while let Some(at) = work.pop() {
        let mut frame = frames[at].clone()?;
        // An exception can leave with the locals as they were before the instruction.
        for (_, _, to) in method.handlers.iter().filter(|h| h.0 <= at && at < h.1) {
            let state = Frame {
                locals: frame.locals.clone(),
                stack: vec![Word::default()],
            };
            enter(&mut frames, &mut work, *to, &state)?;
        }
        let mut next = Vec::new();
        let falls = step(
            class, code, at, &mut frame, &mut next, &mut found, origin, in_launch,
        )?;
        for (_, _, to) in method.handlers.iter().filter(|h| h.0 <= at && at < h.1) {
            let state = Frame {
                locals: frame.locals.clone(),
                stack: vec![Word::default()],
            };
            enter(&mut frames, &mut work, *to, &state)?;
        }
        if falls {
            next.push(at + length(code, at)?);
        }
        for to in next {
            enter(&mut frames, &mut work, to, &frame)?;
        }
    }
    Some(found)
}

fn enter(
    frames: &mut [Option<Frame>],
    work: &mut Vec<usize>,
    at: usize,
    state: &Frame,
) -> Option<()> {
    let slot = frames.get_mut(at)?;
    let changed = match slot {
        Some(old) => old.join(state)?,
        None => {
            *slot = Some(state.clone());
            true
        }
    };
    if changed && !work.contains(&at) {
        work.push(at);
    }
    Some(())
}

/// Runs the instruction at `at` on `f`. Answers whether the next one can follow; `next` gets the
/// branch targets.
#[allow(clippy::too_many_arguments)]
fn step(
    class: &Class,
    code: &[u8],
    at: usize,
    f: &mut Frame,
    next: &mut Vec<usize>,
    found: &mut BTreeSet<Use>,
    origin: &dyn Fn(Origin) -> bool,
    in_launch: &dyn Fn(&str) -> bool,
) -> Option<bool> {
    length(code, at)?;
    let op = code[at];
    let u8_at = |i: usize| code.get(at + i).copied().map(usize::from);
    let u16_at = |i: usize| {
        Some(u16::from_be_bytes([
            *code.get(at + i)?,
            *code.get(at + i + 1)?,
        ]))
    };
    let i32_at = |i: usize| {
        code.get(i..i + 4)
            .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let jump = |offset: i64| usize::try_from(i64::try_from(at).ok()? + offset).ok();
    let simple = |f: &mut Frame, pops: usize, pushes: usize| {
        f.pop(pops)?;
        f.push(pushes, false);
        Some(true)
    };
    let load = |f: &mut Frame, i: usize, n: usize| {
        let word = *f.locals.get(i)?;
        if n == 1 {
            f.stack.push(word);
        } else {
            f.push(n, false);
        }
        Some(true)
    };
    let store = |f: &mut Frame, i: usize, n: usize| {
        let word = *f.stack.last()?;
        f.pop(n)?;
        for k in 0..n {
            *f.locals.get_mut(i + k)? = if n == 1 { word } else { Word::default() };
        }
        Some(true)
    };
    match op {
        0x00 | 0x84 => Some(true),
        0x01..=0x08 | 0x0b..=0x0d | 0x10 | 0x11 | 0xbb => simple(f, 0, 1),
        0x09 | 0x0a | 0x0e | 0x0f | 0x14 => simple(f, 0, 2),
        0x12 | 0x13 => {
            let i = if op == 0x12 {
                u8_at(1)? as u16
            } else {
                u16_at(1)?
            };
            let flag = class.text(i).is_some_and(|text| origin(Origin::Text(text)));
            f.push(1, flag);
            Some(true)
        }
        0x15 | 0x17 | 0x19 => load(f, u8_at(1)?, 1),
        0x16 | 0x18 => load(f, u8_at(1)?, 2),
        0x1a..=0x2d => {
            let i = usize::from(op - 0x1a);
            load(f, i % 4, if matches!(i / 4, 1 | 3) { 2 } else { 1 })
        }
        0x32 => {
            let held = f.pop(2)?;
            f.push(1, held);
            Some(true)
        }
        0x2e | 0x30 | 0x33..=0x35 => simple(f, 2, 1),
        0x2f | 0x31 => simple(f, 2, 2),
        0x36 | 0x38 | 0x3a => store(f, u8_at(1)?, 1),
        0x37 | 0x39 => store(f, u8_at(1)?, 2),
        0x3b..=0x4e => {
            let i = usize::from(op - 0x3b);
            store(f, i % 4, if matches!(i / 4, 1 | 3) { 2 } else { 1 })
        }
        0x50 | 0x52 => simple(f, 4, 0),
        0x4f | 0x51 | 0x54..=0x56 => simple(f, 3, 0),
        0x53 => {
            let value = f.give(1)?[0];
            f.pop(1)?;
            let array = f.stack.pop()?;
            if value.held && !array.own {
                found.insert(Use::Unknown("an array".into()));
            } else if value.held {
                // Every word that may be the array now holds the value.
                let words = f.locals.iter_mut().chain(&mut f.stack);
                words.for_each(|word| word.held |= word.array);
            }
            Some(true)
        }
        0x57 => simple(f, 1, 0),
        0x58 => simple(f, 2, 0),
        0x59..=0x5e => {
            // Copy the top `n` words below the `under` words under them.
            let (n, under) = match op {
                0x59 => (1, 0),
                0x5a => (1, 1),
                0x5b => (1, 2),
                0x5c => (2, 0),
                0x5d => (2, 1),
                _ => (2, 2),
            };
            let len = f.stack.len();
            let top = f.stack.get(len.checked_sub(n)?..)?.to_vec();
            let to = len.checked_sub(n + under)?;
            f.stack.splice(to..to, top);
            Some(true)
        }
        0x5f => {
            let len = f.stack.len();
            let below = len.checked_sub(2)?;
            f.stack.swap(below, len - 1);
            Some(true)
        }
        0x60..=0x73 => match op % 2 {
            0 => simple(f, 2, 1),
            _ => simple(f, 4, 2),
        },
        0x74..=0x77 | 0x91..=0x93 | 0x86 | 0x8b => Some(true),
        0x78 | 0x7a | 0x7c | 0x7e | 0x80 | 0x82 | 0x95 | 0x96 => simple(f, 2, 1),
        0x79 | 0x7b | 0x7d => simple(f, 3, 2),
        0x7f | 0x81 | 0x83 => simple(f, 4, 2),
        0x85 | 0x87 | 0x8c | 0x8d => simple(f, 1, 2),
        0x88 | 0x89 | 0x8e | 0x90 => simple(f, 2, 1),
        0x8a | 0x8f => simple(f, 2, 2),
        0x94 | 0x97 | 0x98 => simple(f, 4, 1),
        0x99..=0x9e | 0xc6 | 0xc7 => {
            next.push(jump(i64::from(u16_at(1)? as i16))?);
            simple(f, 1, 0)
        }
        0x9f..=0xa6 => {
            next.push(jump(i64::from(u16_at(1)? as i16))?);
            simple(f, 2, 0)
        }
        0xa7 => {
            next.push(jump(i64::from(u16_at(1)? as i16))?);
            Some(false)
        }
        0xc8 => {
            next.push(jump(i64::from(i32_at(at + 1)?))?);
            Some(false)
        }
        0xaa | 0xab => {
            f.pop(1)?;
            let base = (at + 4) & !3;
            next.push(jump(i64::from(i32_at(base)?))?);
            let (from, by) = if op == 0xaa {
                (base + 12, 4)
            } else {
                (base + 12, 8)
            };
            let end = at + length(code, at)?;
            for i in (from..end).step_by(by) {
                next.push(jump(i64::from(i32_at(i)?))?);
            }
            Some(false)
        }
        0xac | 0xad | 0xae | 0xaf | 0xb1 => Some(false),
        0xb0 => {
            if f.give(1)?[0].held {
                found.insert(Use::Return);
            }
            Some(false)
        }
        0xbf => {
            f.pop(1)?;
            Some(false)
        }
        0xb2..=0xb5 => {
            let (field, ty) = class.member(u16_at(1)?)?;
            let n = words(ty);
            if matches!(op, 0xb3 | 0xb5) {
                if f.give(n)?.iter().any(|word| word.held) {
                    found.insert(Use::Field(field));
                }
                f.pop(usize::from(op == 0xb5))?;
            } else {
                f.pop(usize::from(op == 0xb4))?;
                f.push(n, origin(Origin::Field(&field)));
            }
            Some(true)
        }
        0xb6..=0xb9 => {
            let (member, ty) = class.member(u16_at(1)?)?;
            let (parameters, answer) = split(ty)?;
            let n = usize::from(op != 0xb8) + parameters.iter().map(|ty| words(ty)).sum::<usize>();
            let taken = f.give(n)?;
            let given: Vec<usize> = (0..n).filter(|i| taken[*i].held).collect();
            let mut flag = origin(Origin::Call(&member));
            if !given.is_empty() {
                if in_launch(&member.owner) {
                    found.extend(given.into_iter().map(|i| Use::Call(member.clone(), i)));
                } else {
                    if COLLECTIONS.contains(&member.owner.as_str()) {
                        let shared = given.iter().filter(|i| **i > 0);
                        found.extend(shared.map(|i| Use::Shared(member.clone(), *i)));
                    }
                    match library(&member, answer, op != 0xb8, &given) {
                        Library::Ends => {}
                        Library::Stage => {
                            found.insert(Use::Stage);
                        }
                        Library::Answer => flag = true,
                        Library::Unknown => {
                            found.insert(Use::Unknown(member.to_string()));
                        }
                    }
                }
            }
            f.push(words(answer), flag);
            Some(true)
        }
        0xba => {
            let (row, ty) = class.dynamic(u16_at(1)?)?;
            let (parameters, answer) = split(ty)?;
            let n = parameters.iter().map(|ty| words(ty)).sum::<usize>();
            let taken = f.give(n)?;
            let given: Vec<usize> = (0..n).filter(|i| taken[*i].held).collect();
            // A recipe's own text is part of the string made.
            let mut flag = row
                .args
                .iter()
                .any(|a| matches!(a, BootstrapArg::Text(text) if origin(Origin::Text(text))));
            if !given.is_empty() {
                match row.method.owner.as_str() {
                    "java/lang/invoke/StringConcatFactory" => flag = true,
                    "java/lang/invoke/LambdaMetafactory" => {
                        // What a lambda captures are the first parameters of its body.
                        let body = row.args.iter().find_map(|a| match a {
                            BootstrapArg::Handle(kind, member) => Some((*kind, member)),
                            _ => None,
                        });
                        match body {
                            Some((5 | 6 | 7 | 9, member)) if in_launch(&member.owner) => {
                                found.extend(
                                    given.into_iter().map(|i| Use::Call(member.clone(), i)),
                                );
                            }
                            _ => {
                                found.insert(Use::Unknown("a lambda".into()));
                            }
                        }
                    }
                    _ => {
                        found.insert(Use::Unknown(row.method.to_string()));
                    }
                }
            }
            f.push(words(answer), flag);
            Some(true)
        }
        0xbd => {
            f.pop(1)?;
            f.stack.push(Word {
                held: false,
                array: true,
                own: true,
            });
            Some(true)
        }
        0xbc | 0xbe | 0xc1 => simple(f, 1, 1),
        0xc0 => Some(true),
        0xc2 | 0xc3 => simple(f, 1, 0),
        0xc4 => {
            let i = usize::from(u16_at(2)?);
            match code[at + 1] {
                0x15 | 0x17 | 0x19 => load(f, i, 1),
                0x16 | 0x18 => load(f, i, 2),
                0x36 | 0x38 | 0x3a => store(f, i, 1),
                0x37 | 0x39 => store(f, i, 2),
                0x84 => Some(true),
                _ => None,
            }
        }
        0xc5 => simple(f, u8_at(3)?, 1),
        _ => None,
    }
}

/// The library's own collections. What a launch's class overrides is asked of that class.
const COLLECTIONS: [&str; 14] = [
    "java/lang/Iterable",
    "java/util/Collection",
    "java/util/Iterator",
    "java/util/List",
    "java/util/Set",
    "java/util/Map",
    "java/util/Map$Entry",
    "java/util/ArrayList",
    "java/util/HashSet",
    "java/util/LinkedHashSet",
    "java/util/HashMap",
    "java/util/LinkedHashMap",
    "java/util/concurrent/ConcurrentMap",
    "java/util/concurrent/ConcurrentHashMap",
];
const IDENTIFIER: &str = "Lnet/minecraft/resources/Identifier;";
const KEEPERS: [&str; 3] = [
    IDENTIFIER,
    "Lnet/minecraft/resources/ResourceKey;",
    "Lnet/minecraft/tags/TagKey;",
];

/// Whether a method of this descriptor answers a game identifier, which names a resource. Code
/// outside the launch makes no config path of one.
pub(super) fn keeps(ty: &str) -> bool {
    let answer = ty.rsplit(')').next();
    ty.contains(')') && answer.is_some_and(|answer| KEEPERS.contains(&answer))
}

/// Whether `member` asks Fabric Loader for the entrypoints of the stage its first argument names.
pub(super) fn asks_for_stage(member: &Member) -> bool {
    let name = member.key.split('(').next().unwrap_or_default();
    member.owner.starts_with("net/fabricmc/loader/")
        && member.key.contains("(Ljava/lang/String;")
        && matches!(
            name,
            "getEntrypoints" | "getEntrypointContainers" | "invokeEntrypoints"
        )
}

/// What a member outside the launch's own classes does with a value it is handed, as its receiver
/// or an argument. `given`: its words that hold the value, the `receiver` first if it has one.
/// `Ends` needs a reason: the member neither keeps the text where the launch's classes can read it
/// back nor turns it into a file. What an exception says is only ever printed.
fn library(member: &Member, answer: &str, receiver: bool, given: &[usize]) -> Library {
    use Library::{Answer, Ends, Unknown};
    let owner = member.owner.as_str();
    let name = member.key.split('(').next().unwrap_or_default();
    let number = matches!(answer, "Z" | "I" | "V");
    match owner {
        "java/lang/String" => match answer {
            "Ljava/lang/String;" => Answer,
            "Z" | "I" | "C" => Ends,
            _ => Unknown,
        },
        "java/lang/Object" => match name {
            "equals" | "hashCode" | "getClass" => Ends,
            "toString" => Answer,
            _ => Unknown,
        },
        "java/util/Objects" => match name {
            "equals" | "hashCode" => Ends,
            "requireNonNull" | "toString" => Answer,
            _ => Unknown,
        },
        "java/lang/Class" | "java/lang/ClassLoader"
            if matches!(
                name,
                "forName" | "loadClass" | "getResource" | "getResourceAsStream" | "getResources"
            ) =>
        {
            Ends
        }
        "java/lang/System" | "java/lang/Boolean" | "java/lang/Integer"
            if matches!(name, "getProperty" | "getBoolean" | "getInteger" | "getenv") =>
        {
            Ends
        }
        "org/slf4j/LoggerFactory" | "org/apache/logging/log4j/LogManager" => Answer,
        // A logger hands its name back.
        "org/slf4j/Logger" | "org/apache/logging/log4j/Logger" | "java/util/logging/Logger" => {
            if name == "getName" || name == "getLogger" {
                Answer
            } else {
                Ends
            }
        }
        "java/util/Optional" => match name {
            "isPresent" | "isEmpty" => Ends,
            "get" | "orElse" | "orElseThrow" | "of" | "ofNullable" => Answer,
            _ => Unknown,
        },
        _ if name == "<init>" && (owner.ends_with("Exception") || owner.ends_with("Error")) => Ends,
        "java/util/Map" | "java/util/List" | "java/util/Set"
            if !receiver && matches!(name, "of" | "entry") =>
        {
            Answer
        }
        _ if receiver && COLLECTIONS.contains(&owner) => match name {
            // The collection or its iterator holds the text and may hand it out.
            _ if given == [0]
                && !member.key.contains("Ljava/util/function/")
                && !member.key.contains("([") =>
            {
                if number {
                    Ends
                } else {
                    Answer
                }
            }
            // A question about the text, asked of a collection.
            "contains" | "containsKey" | "indexOf" => Ends,
            "get" | "getOrDefault" if owner.ends_with("Map") => {
                if given == [1] {
                    Ends
                } else {
                    Answer
                }
            }
            _ => Unknown,
        },
        "java/lang/invoke/MethodHandles$Lookup" if given == [2] => Ends,
        _ if asks_for_stage(member) => {
            if given.contains(&1) {
                Library::Stage
            } else {
                Ends
            }
        }
        _ if owner.starts_with("net/fabricmc/loader/api/") => match name {
            "isModLoaded" | "findPath" | "getRootPath" | "getRootPaths" => Ends,
            _ if number => Ends,
            _ => Answer,
        },
        _ if owner.starts_with("net/minecraft/") || owner.starts_with("com/mojang/") => {
            if member.key.contains("Ljava/nio/") || member.key.contains("Ljava/io/") {
                Unknown
            } else if KEEPERS.contains(&answer) {
                Answer
            } else if KEEPERS
                .iter()
                .any(|keeper| keeper[1..].strip_suffix(';') == Some(owner))
            {
                if number { Ends } else { Answer }
            } else {
                Ends
            }
        }
        _ => Unknown,
    }
}

/// The word a value handed over as word `n` arrives in, or none for a parameter `method` lacks.
pub(super) fn arrives(method: &Method, n: usize) -> Option<usize> {
    let total = usize::from(method.access & STATIC == 0)
        + split(method.key.get(method.key.find('(')?..)?)?
            .0
            .iter()
            .map(|ty| words(ty))
            .sum::<usize>();
    (n < total).then_some(n)
}
