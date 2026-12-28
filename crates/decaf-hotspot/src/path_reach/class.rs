//! The part of a class file the path proof reads: constant pool, hierarchy, method code and
//! bootstrap arguments. A class that does not parse makes the whole proof unavailable
//! ([`super::PathReach`]), so nothing here guesses.
use std::collections::HashSet;

#[derive(Clone, Debug)]
enum Entry {
    Utf8(String),
    /// `Class`, `String`, `MethodType`, `Module` or `Package`, with its tag.
    Name(u8, u16),
    /// `Fieldref`, `Methodref` or `InterfaceMethodref`.
    Member(u16, u16),
    NameType(u16, u16),
    Handle(u8, u16),
    /// `Dynamic` or `InvokeDynamic`: bootstrap row, name and type.
    Dynamic(u16, u16),
    Other,
}

/// A member as an instruction or a method handle names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Member {
    pub owner: String,
    /// Name and descriptor in one text, as `name(args)ret`; a field's is its name alone.
    pub key: String,
}

impl std::fmt::Display for Member {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.owner, self.key)
    }
}

#[derive(Clone, Debug)]
pub(super) enum BootstrapArg {
    Handle(u8, Member),
    Text(String),
    Other,
}

#[derive(Clone, Debug)]
pub(super) struct Bootstrap {
    pub method: Member,
    pub args: Vec<BootstrapArg>,
}

#[derive(Clone, Debug)]
pub(super) struct Method {
    pub access: u16,
    pub key: String,
    pub code: Vec<u8>,
    /// Start, end and handler of each exception range.
    pub handlers: Vec<(usize, usize, usize)>,
    pub locals: usize,
    /// In a Mixin: the methods of its targets the method is woven into, as its annotation names
    /// them. None for a method of the Mixin's own. Empty when the annotation does not say.
    pub woven: Option<Vec<String>>,
    /// In a Mixin: `@Unique`, so it never takes the place of a method of its targets.
    pub unique: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Class {
    pool: Vec<Entry>,
    pub access: u16,
    pub name: String,
    pub parents: Vec<String>,
    pub methods: Vec<Method>,
    /// Name and text of the fields with a constant text.
    pub constants: Vec<(String, String)>,
    /// The texts in the class's annotations and those of its members.
    pub notes: Vec<String>,
    pub bootstraps: Vec<Bootstrap>,
    /// The classes a `@Mixin` names.
    pub mixin: Option<Vec<String>>,
    /// [`Method::woven`] of the member that is read.
    woven: Option<Vec<String>>,
    unique: bool,
}

const UNIQUE: &str = "Lorg/spongepowered/asm/mixin/Unique;";
/// Annotations that leave a Mixin's method its own.
const OWN: [&str; 12] = [
    "Lorg/spongepowered/asm/mixin/Shadow;",
    UNIQUE,
    "Lorg/spongepowered/asm/mixin/Final;",
    "Lorg/spongepowered/asm/mixin/Mutable;",
    "Lorg/spongepowered/asm/mixin/gen/Accessor;",
    "Lorg/spongepowered/asm/mixin/gen/Invoker;",
    "Ljava/lang/Deprecated;",
    "Lnet/fabricmc/api/Environment;",
    "Lorg/jetbrains/annotations/Nullable;",
    "Lorg/jetbrains/annotations/NotNull;",
    "Lorg/jspecify/annotations/Nullable;",
    "Ljavax/annotation/Nullable;",
];
/// Those of a method that takes the place of the target's method of its name.
const REPLACES: [&str; 2] = [
    "Lorg/spongepowered/asm/mixin/Overwrite;",
    "Lorg/spongepowered/asm/mixin/Intrinsic;",
];

pub(super) const STATIC: u16 = 8;
pub(super) const INTERFACE: u16 = 0x200;

struct Reader<'a>(&'a [u8], usize);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let bytes = self.0.get(self.1..self.1.checked_add(n)?)?;
        self.1 += n;
        Some(bytes)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<usize> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
    }
}

/// What the index keeps of every class.
pub(super) struct Outline {
    pub name: String,
    pub parents: Vec<String>,
    /// The targets of its `@Mixin`.
    pub mixin: Option<Vec<String>>,
    /// Every class the pool names, arrays as their element class.
    pub classes: HashSet<String>,
    pub texts: Vec<String>,
    /// Name and descriptor of every method the pool names whose answer [`super::flow::keeps`].
    pub answers: Vec<String>,
}

impl Class {
    fn pool(r: &mut Reader) -> Option<Vec<Entry>> {
        if r.take(4)? != [0xca, 0xfe, 0xba, 0xbe] {
            return None;
        }
        r.take(4)?;
        let n = r.u16()? as usize;
        let mut pool = vec![Entry::Other];
        while pool.len() < n {
            let tag = r.u8()?;
            let entry = match tag {
                1 => {
                    let n = r.u16()? as usize;
                    // Modified UTF-8 differs from UTF-8 only outside what a file name here holds.
                    Entry::Utf8(String::from_utf8_lossy(r.take(n)?).into_owned())
                }
                7 | 8 | 16 | 19 | 20 => Entry::Name(tag, r.u16()?),
                9..=11 => Entry::Member(r.u16()?, r.u16()?),
                12 => Entry::NameType(r.u16()?, r.u16()?),
                15 => Entry::Handle(r.u8()?, r.u16()?),
                17 | 18 => Entry::Dynamic(r.u16()?, r.u16()?),
                3 | 4 => {
                    r.take(4)?;
                    Entry::Other
                }
                5 | 6 => {
                    r.take(8)?;
                    Entry::Other
                }
                _ => return None,
            };
            pool.push(entry);
            if matches!(tag, 5 | 6) {
                // A wide constant takes two places.
                pool.push(Entry::Other);
            }
        }
        Some(pool)
    }

    /// Names, parents and texts, without the code.
    pub fn outline(bytes: &[u8]) -> Option<Outline> {
        let class = Self::read(bytes, false)?;
        let mut classes = HashSet::new();
        let mut texts = Vec::new();
        let mut answers = Vec::new();
        for entry in &class.pool {
            match entry {
                Entry::Name(7, i) => {
                    let name = class.utf8(*i)?;
                    let name = match name.strip_prefix('[') {
                        None => name,
                        Some(rest) => match rest.trim_start_matches('[').strip_prefix('L') {
                            Some(rest) => rest.trim_end_matches(';'),
                            None => continue,
                        },
                    };
                    classes.insert(name.to_owned());
                }
                Entry::Name(8, i) => texts.push(class.utf8(*i)?.to_owned()),
                Entry::Member(_, nt) => {
                    let (name, ty) = class.name_type(*nt)?;
                    if super::flow::keeps(ty) {
                        answers.push([name, ty].concat());
                    }
                }
                // The interface a lambda is made for is named only by its call site's type.
                Entry::Dynamic(_, nt) => {
                    let made = class.name_type(*nt)?.1.rsplit(")L").next();
                    classes.extend(made.and_then(|t| t.strip_suffix(';')).map(str::to_owned));
                }
                _ => {}
            }
        }
        texts.extend(class.notes);
        Some(Outline {
            name: class.name,
            parents: class.parents,
            mixin: class.mixin,
            classes,
            texts,
            answers,
        })
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        Self::read(bytes, true)
    }

    fn read(bytes: &[u8], code: bool) -> Option<Self> {
        let r = &mut Reader(bytes, 0);
        let mut class = Class {
            pool: Self::pool(r)?,
            access: 0,
            name: String::new(),
            parents: Vec::new(),
            methods: Vec::new(),
            constants: Vec::new(),
            notes: Vec::new(),
            bootstraps: Vec::new(),
            mixin: None,
            woven: None,
            unique: false,
        };
        class.access = r.u16()?;
        class.name = class.class_name(r.u16()?)?.to_owned();
        let parent = r.u16()?;
        if parent != 0 {
            class.parents.push(class.class_name(parent)?.to_owned());
        }
        for _ in 0..r.u16()? {
            let name = class.class_name(r.u16()?)?.to_owned();
            class.parents.push(name);
        }
        for method in [false, true] {
            for _ in 0..r.u16()? {
                let access = r.u16()?;
                let (name, ty) = (class.utf8(r.u16()?)?, class.utf8(r.u16()?)?);
                let key = if method {
                    [name, ty].concat()
                } else {
                    name.to_owned()
                };
                let mut row = Method {
                    access,
                    key,
                    code: Vec::new(),
                    handlers: Vec::new(),
                    locals: 0,
                    woven: None,
                    unique: false,
                };
                class.woven = None;
                class.unique = false;
                for _ in 0..r.u16()? {
                    let name = r.u16()?;
                    let n = r.u32()?;
                    let body = r.take(n)?;
                    let kind = class.utf8(name)?.to_owned();
                    match kind.as_str() {
                        "Code" if code && method => {}
                        "ConstantValue" => {
                            let text = class.text(Reader(body, 0).u16()?).map(str::to_owned);
                            class
                                .constants
                                .extend(text.map(|text| (row.key.clone(), text)));
                            continue;
                        }
                        kind => {
                            class.annotations(kind, body)?;
                            continue;
                        }
                    }
                    let b = &mut Reader(body, 0);
                    b.u16()?;
                    row.locals = b.u16()? as usize;
                    let n = b.u32()?;
                    row.code = b.take(n)?.to_vec();
                    for _ in 0..b.u16()? {
                        let (start, end) = (b.u16()?, b.u16()?);
                        let to = b.u16()?;
                        b.u16()?;
                        row.handlers.push((start.into(), end.into(), to.into()));
                    }
                }
                row.woven = class.woven.take();
                row.unique = class.unique;
                for own in row.woven.iter_mut().flatten().filter(|m| m.is_empty()) {
                    own.clone_from(&row.key);
                }
                if code && method {
                    class.methods.push(row);
                }
            }
        }
        for _ in 0..r.u16()? {
            let name = r.u16()?;
            let n = r.u32()?;
            let body = r.take(n)?;
            let kind = class.utf8(name)?.to_owned();
            match kind.as_str() {
                "BootstrapMethods" if code => {
                    let b = &mut Reader(body, 0);
                    for _ in 0..b.u16()? {
                        let (_, method) = class.handle(b.u16()?)?;
                        let mut args = Vec::new();
                        for _ in 0..b.u16()? {
                            let i = b.u16()?;
                            args.push(match class.pool.get(i as usize)? {
                                Entry::Handle(..) => {
                                    let (kind, member) = class.handle(i)?;
                                    BootstrapArg::Handle(kind, member)
                                }
                                Entry::Name(8, i) => BootstrapArg::Text(class.utf8(*i)?.to_owned()),
                                _ => BootstrapArg::Other,
                            });
                        }
                        class.bootstraps.push(Bootstrap { method, args });
                    }
                }
                kind => {
                    class.annotations(kind, body)?;
                }
            }
        }
        (r.1 == bytes.len()).then_some(class)
    }

    /// Keep the texts of an annotation attribute. Answers whether `kind` is one.
    fn annotations(&mut self, kind: &str, body: &[u8]) -> Option<bool> {
        let kind = kind
            .strip_prefix("RuntimeVisible")
            .or_else(|| kind.strip_prefix("RuntimeInvisible"));
        let r = &mut Reader(body, 0);
        let sets = match kind {
            Some("Annotations") => 1,
            Some("ParameterAnnotations") => r.u8()?,
            _ => return Some(false),
        };
        let woven = self.woven.clone();
        for _ in 0..sets {
            for _ in 0..r.u16()? {
                self.annotation(r)?;
            }
        }
        if kind == Some("ParameterAnnotations") {
            self.woven = woven;
        }
        Some(true)
    }

    fn annotation(&mut self, r: &mut Reader) -> Option<()> {
        let before = self.notes.len();
        // Kotlin's own description of the class: names of members, read by its reflection.
        let ty = self.utf8(r.u16()?)?.to_owned();
        let mut classes = Vec::new();
        let mut methods = Vec::new();
        for _ in 0..r.u16()? {
            let element = self.utf8(r.u16()?)? == "method";
            let from = self.notes.len();
            self.annotation_value(r, &mut classes)?;
            if element {
                methods.extend_from_slice(&self.notes[from..]);
            }
        }
        self.unique |= ty == UNIQUE;
        // An expression's definition names what it looks for, not where it goes.
        if !OWN.contains(&ty.as_str()) && !ty.contains("/expression/") {
            if REPLACES.contains(&ty.as_str()) {
                // Its own name, which the reader of the method knows.
                methods.push(String::new());
            }
            self.woven.get_or_insert_default().extend(methods);
        }
        if ty == "Lorg/spongepowered/asm/mixin/Mixin;" {
            classes.extend(self.notes.drain(before..).map(|t| t.replace('.', "/")));
            self.mixin = Some(classes);
        }
        if ty == "Lkotlin/Metadata;" {
            self.notes.truncate(before);
        }
        Some(())
    }

    /// `classes` gets the class constants.
    fn annotation_value(&mut self, r: &mut Reader, classes: &mut Vec<String>) -> Option<()> {
        match r.u8()? {
            b's' => {
                let text = self.utf8(r.u16()?)?.to_owned();
                self.notes.push(text);
            }
            b'e' => {
                r.take(4)?;
            }
            b'@' => self.annotation(r)?,
            b'[' => {
                for _ in 0..r.u16()? {
                    self.annotation_value(r, classes)?;
                }
            }
            b'c' => {
                let ty = self.utf8(r.u16()?)?;
                classes.push(ty.trim_start_matches('L').trim_end_matches(';').to_owned());
            }
            _ => {
                r.take(2)?;
            }
        }
        Some(())
    }

    fn utf8(&self, i: u16) -> Option<&str> {
        match self.pool.get(i as usize)? {
            Entry::Utf8(text) => Some(text),
            _ => None,
        }
    }

    pub fn class_name(&self, i: u16) -> Option<&str> {
        match self.pool.get(i as usize)? {
            Entry::Name(7, i) => self.utf8(*i),
            _ => None,
        }
    }

    /// The text of a `String` constant.
    pub fn text(&self, i: u16) -> Option<&str> {
        match self.pool.get(i as usize)? {
            Entry::Name(8, i) => self.utf8(*i),
            _ => None,
        }
    }

    fn name_type(&self, i: u16) -> Option<(&str, &str)> {
        match self.pool.get(i as usize)? {
            Entry::NameType(name, ty) => Some((self.utf8(*name)?, self.utf8(*ty)?)),
            _ => None,
        }
    }

    /// The member at `i`, and its descriptor.
    pub fn member(&self, i: u16) -> Option<(Member, &str)> {
        let Entry::Member(owner, nt) = self.pool.get(i as usize)? else {
            return None;
        };
        let (name, ty) = self.name_type(*nt)?;
        let key = if ty.starts_with('(') {
            [name, ty].concat()
        } else {
            name.to_owned()
        };
        let owner = self.class_name(*owner)?;
        // A call on an array (`clone`) runs no class file's code.
        let owner = if owner.starts_with('[') {
            "java/lang/Object"
        } else {
            owner
        };
        Some((
            Member {
                owner: owner.to_owned(),
                key,
            },
            ty,
        ))
    }

    fn handle(&self, i: u16) -> Option<(u8, Member)> {
        match self.pool.get(i as usize)? {
            Entry::Handle(kind, member) => Some((*kind, self.member(*member)?.0)),
            _ => None,
        }
    }

    /// The bootstrap row, name and descriptor of the `invokedynamic` constant at `i`.
    pub fn dynamic(&self, i: u16) -> Option<(&Bootstrap, &str)> {
        match self.pool.get(i as usize)? {
            Entry::Dynamic(row, nt) => {
                Some((self.bootstraps.get(*row as usize)?, self.name_type(*nt)?.1))
            }
            _ => None,
        }
    }
}

/// The length of the instruction at `at`, operands included.
pub(super) fn length(code: &[u8], at: usize) -> Option<usize> {
    let int = |at: usize| {
        code.get(at..at + 4)
            .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let n = match *code.get(at)? {
        0x10 | 0x12 | 0x15..=0x19 | 0x36..=0x3a | 0xa9 | 0xbc => 2,
        0x11
        | 0x13
        | 0x14
        | 0x84
        | 0x99..=0xa8
        | 0xb2..=0xb8
        | 0xbb
        | 0xbd
        | 0xc0
        | 0xc1
        | 0xc6
        | 0xc7 => 3,
        0xb9 | 0xba | 0xc8 | 0xc9 => 5,
        0xc5 => 4,
        0xaa => {
            let base = (at + 4) & !3;
            let n = i64::from(int(base + 8)?) - i64::from(int(base + 4)?) + 1;
            base - at + 12 + 4 * usize::try_from(n).ok()?
        }
        0xab => {
            let base = (at + 4) & !3;
            base - at + 8 + 8 * usize::try_from(int(base + 4)?).ok()?
        }
        0xc4 => {
            if code.get(at + 1)? == &0x84 {
                6
            } else {
                4
            }
        }
        0..=0xc3 => 1,
        _ => return None,
    };
    (at + n <= code.len()).then_some(n)
}

/// The parameter types of `descriptor` and its return type.
pub(super) fn split(descriptor: &str) -> Option<(Vec<&str>, &str)> {
    let mut rest = descriptor.strip_prefix('(')?;
    let mut parameters = Vec::new();
    while !rest.starts_with(')') {
        let dims = rest.len() - rest.trim_start_matches('[').len();
        let n = match rest.as_bytes().get(dims)? {
            b'L' => dims + rest[dims..].find(';')? + 1,
            _ => dims + 1,
        };
        parameters.push(&rest[..n]);
        rest = &rest[n..];
    }
    Some((parameters, &rest[1..]))
}

/// Stack words of a value of type `ty`.
pub(super) fn words(ty: &str) -> usize {
    match ty {
        "V" => 0,
        "J" | "D" => 2,
        _ => 1,
    }
}
