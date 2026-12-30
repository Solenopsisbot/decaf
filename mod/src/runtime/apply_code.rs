//! What the mods' own code may do while real Fabric applies Mixins to a class.
//!
//! Loading a class runs none of its code (JVMS 5.5: only initialization does). Loading a game class
//! through Knot does run code of the mods', because Mixin applies its Mixins there: the config
//! plugins' `preApply` and `postApply`, extensions, error handlers, injection points and a
//! transformer a mod put in Mixin's place. Decaf applies no Mixin to a game class, so it never runs
//! that code. Whoever holds back what the bootstrap pass did to the files (decaf-hotspot's
//! `bootstrap_hold.rs`) therefore asks here whether a mere load could have changed a file or
//! initialized a game class.
//!
//! # The walk
//!
//! It starts at both hooks of every selected config plugin and at every method of a pack class that
//! extends or implements something of Mixin's own packages. From there it follows calls, in code
//! that can be reached inside each method:
//!
//! - a call goes to the method it resolves to and, unless it binds exactly, to every override in a
//!   pack subtype;
//! - a method handle of an `invokedynamic` is called where it is made;
//! - `new`, a static call and a static field access run the class's initializer and its
//!   superclasses';
//! - an object made on the way may be called back by a library. So if its class has a parent
//!   outside the pack, all its instance methods count as called. Otherwise `toString`, `equals`
//!   and `hashCode` do.
//!
//! `if (name.equals("a.b.C"))` on a `String` parameter is false when no jar of the pack holds
//! `a.b.C`: the names handed to this code are those of classes and Mixins that exist.
//!
//! # The answer
//!
//! [`ApplyCode::unproven`] is empty when nothing on the way can change a file or run game code. The
//! one exception is a method whose every path is built from `getGameDir()` or `getConfigDir()` and
//! a constant first name, as a debug export's is: then only [`ApplyCode::folders`] may have
//! changed. Text appended after the constant is taken to stay below it.
//!
//! Not followed, and named, so that whoever needs a proof can refuse:
//!
//! - a call through reflection or a method handle ([`ApplyCode::reflective`]);
//! - a callable that may have been made before this code runs ([`ApplyCode::callbacks`]): one of
//!   the JDK's functional types read from a field or cast to, or a call of a pack interface's only
//!   abstract method, which any lambda may stand behind. A stored `Runnable` is the usual case.
//!
//! Not followed and not named: an object of a pack class that was made earlier and that this code
//! knows only as another JDK type, such as a mod's own `List`.

use crate::runtime::game_mixin_gate::Selection;
use crate::runtime::plugin_edits::{fold_name_tests, plugin_hooks};
use crate::runtime::reference_identity::{instruction_length, successors};
use crate::runtime::{ClassFile, Cp, Method, MethodRef, PackScan, PluginConfigs};
use std::collections::{BTreeMap, BTreeSet};

type Lookup<'a> = dyn Fn(&str) -> Option<&'a ClassFile> + 'a;

/// Mixin's own packages, whose types a mod extends to have code run while Mixins are applied.
const MIXIN: &str = "org/spongepowered/asm/";
/// Its hooks are followed from the plugins the selection names. The rest of it really runs.
const CONFIG_PLUGIN: &str = "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin";
const LOADER: &str = "net/fabricmc/loader/api/FabricLoader";
const PATH: &str = "Ljava/nio/file/Path;";
const FILE: &str = "Ljava/io/File;";
/// The most methods one walk may visit, and the most reasons and reflective calls it keeps.
const MAX_METHODS: usize = 50_000;
const MAX_KEPT: usize = 16;

/// What [`Selection::judge_apply_code`] found (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyCode {
    /// Why applying Mixins may change a file or run game code. Empty when it cannot.
    pub unproven: BTreeSet<String>,
    /// First names below the game folder (`config/x` below its config folder) it may change.
    pub folders: BTreeSet<String>,
    /// Methods on the way that call something by reflection. What they call is not known.
    pub reflective: BTreeSet<String>,
    /// Methods on the way that take or call a callable that other code may have made.
    pub callbacks: BTreeSet<String>,
    /// How many methods were read.
    pub methods: usize,
}

impl Default for ApplyCode {
    fn default() -> Self {
        Self {
            unproven: BTreeSet::from(["the pack was not read".to_owned()]),
            folders: BTreeSet::new(),
            reflective: BTreeSet::new(),
            callbacks: BTreeSet::new(),
            methods: 0,
        }
    }
}

pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    sink(b"apply-code-v2");
}

impl Selection {
    /// Record what the mods' code may do while Mixins are applied. `scan` has read the whole pack.
    pub fn judge_apply_code<'a>(
        &mut self,
        plugins: &PluginConfigs,
        lookup: &Lookup<'a>,
        scan: &PackScan,
    ) {
        self.apply_code = judge(plugins, lookup, scan);
    }

    pub fn apply_code(&self) -> &ApplyCode {
        &self.apply_code
    }
}

fn judge<'a>(plugins: &PluginConfigs, lookup: &Lookup<'a>, scan: &PackScan) -> ApplyCode {
    let parents = match scan.hierarchy() {
        Ok(parents) => parents,
        Err(why) => {
            return ApplyCode {
                unproven: BTreeSet::from([why]),
                ..ApplyCode::default()
            };
        }
    };
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (child, supers) in parents {
        for parent in supers {
            children.entry(parent).or_default().push(child);
        }
    }
    let mut walk = Walk {
        lookup,
        children,
        seen: BTreeSet::new(),
        work: Vec::new(),
        made: BTreeSet::new(),
        found: ApplyCode {
            unproven: BTreeSet::new(),
            folders: BTreeSet::new(),
            reflective: BTreeSet::new(),
            callbacks: BTreeSet::new(),
            methods: 0,
        },
    };
    walk.roots(plugins);
    while let Some((file, method)) = walk.work.pop() {
        if walk.found.methods == MAX_METHODS {
            walk.fail("more methods than are followed".into());
            break;
        }
        walk.found.methods += 1;
        walk.method(file, method);
    }
    walk.found
}

struct Walk<'l, 'a> {
    lookup: &'l Lookup<'a>,
    /// Direct pack subtypes of every type.
    children: BTreeMap<&'l str, Vec<&'l str>>,
    seen: BTreeSet<(String, String, String)>,
    work: Vec<(&'a ClassFile, &'a Method)>,
    /// Classes whose objects a library may call back.
    made: BTreeSet<String>,
    found: ApplyCode,
}

/// What a call to something no mod jar holds may do.
#[derive(Debug, PartialEq, Eq)]
enum Outside {
    Nothing,
    ChangesFiles,
    RunsTheGame,
    Reflects,
}

impl<'a> Walk<'_, 'a> {
    fn fail(&mut self, why: String) {
        if self.found.unproven.len() < MAX_KEPT {
            self.found.unproven.insert(why);
        }
    }

    fn callback(&mut self, from: &str) {
        if self.found.callbacks.len() < MAX_KEPT {
            self.found.callbacks.insert(from.to_owned());
        }
    }

    fn roots(&mut self, plugins: &PluginConfigs) {
        match plugins.named() {
            Ok(plugins) => {
                for plugin in plugins {
                    match plugin_hooks(self.lookup, plugin) {
                        Ok(hooks) => hooks.into_iter().for_each(|(f, m)| self.add(f, m)),
                        Err(why) => self.fail(why),
                    }
                }
            }
            Err(mixin) => self.fail(format!("{mixin} is in no known config")),
        }
        let types: Vec<&str> = self
            .children
            .keys()
            .copied()
            .filter(|name| name.starts_with(MIXIN) && *name != CONFIG_PLUGIN)
            .collect();
        let extensions: BTreeSet<String> = types
            .into_iter()
            .flat_map(|name| self.subtypes(name))
            .collect();
        for class in extensions {
            let Some(file) = (self.lookup)(&class) else {
                self.fail(format!("{class} cannot be read"));
                continue;
            };
            for method in &file.methods {
                self.add(file, method);
            }
        }
    }

    /// Every pack type below `name`, itself not included.
    fn subtypes(&self, name: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut work = vec![name.to_owned()];
        while let Some(at) = work.pop() {
            for child in self.children.get(at.as_str()).into_iter().flatten() {
                if out.insert((*child).to_owned()) {
                    work.push((*child).to_owned());
                }
            }
        }
        out
    }

    fn add(&mut self, file: &'a ClassFile, method: &'a Method) {
        let key = (
            file.name.to_string(),
            method.name.to_string(),
            method.descriptor.to_string(),
        );
        if self.seen.insert(key) {
            self.work.push((file, method));
        }
    }

    /// `class`'s initializer and its superclasses', as far as the pack holds them.
    fn initialize(&mut self, class: &str) {
        let mut at = class.to_owned();
        while let Some(file) = (self.lookup)(&at) {
            if let Some(method) = file.method("<clinit>", "()V") {
                self.add(file, method);
            }
            at = file.super_name.to_string();
        }
        if at.starts_with("net/minecraft/") {
            self.fail(format!("{class} is or extends a game class"));
        }
    }

    /// An object of `class` was made (module docs).
    fn make(&mut self, class: &str) {
        if !self.made.insert(class.to_owned()) {
            return;
        }
        let mut files = Vec::new();
        let mut outside = false;
        let mut work = vec![class.to_owned()];
        let mut seen = BTreeSet::new();
        while let Some(at) = work.pop() {
            if at == "java/lang/Object" || at.is_empty() || !seen.insert(at.clone()) {
                continue;
            }
            let Some(file) = (self.lookup)(&at) else {
                outside = true;
                continue;
            };
            work.push(file.super_name.to_string());
            work.extend(file.interfaces().iter().map(ToString::to_string));
            files.push(file);
        }
        for file in files {
            for method in &file.methods {
                let called = method.access & 0x000a == 0
                    && method.name != "<init>"
                    && (outside
                        || matches!(
                            (method.name.as_str(), method.descriptor.as_str()),
                            ("toString", "()Ljava/lang/String;")
                                | ("hashCode", "()I")
                                | ("equals", "(Ljava/lang/Object;)Z")
                        ));
                if called {
                    self.add(file, method);
                }
            }
        }
    }

    /// Where `call` resolves in the pack: `Err` with the first type outside it when nowhere.
    fn resolve(&self, call: &MethodRef) -> Result<(&'a ClassFile, &'a Method), String> {
        let mut outside = None;
        let mut interfaces = Vec::new();
        let mut at = call.owner.clone();
        loop {
            let Some(file) = (self.lookup)(&at) else {
                if at != "java/lang/Object" || outside.is_none() {
                    outside.get_or_insert(at);
                }
                break;
            };
            if let Some(method) = file.method(&call.name, &call.descriptor) {
                return Ok((file, method));
            }
            interfaces.extend(file.interfaces().iter().map(ToString::to_string));
            at = file.super_name.to_string();
        }
        let mut seen = BTreeSet::new();
        let mut library = None;
        while let Some(at) = interfaces.pop() {
            if !seen.insert(at.clone()) {
                continue;
            }
            let Some(file) = (self.lookup)(&at) else {
                library.get_or_insert(at);
                continue;
            };
            if let Some(method) = file.method(&call.name, &call.descriptor) {
                return Ok((file, method));
            }
            interfaces.extend(file.interfaces().iter().map(ToString::to_string));
        }
        Err(match outside {
            Some(class) if class != "java/lang/Object" => class,
            _ => library.unwrap_or_else(|| "java/lang/Object".into()),
        })
    }

    fn call(&mut self, from: &str, op: u8, call: &MethodRef) -> Outside {
        if call.owner.starts_with('[') {
            return Outside::Nothing;
        }
        if op == 0xb8 {
            self.initialize(&call.owner);
        }
        let mut effect = Outside::Nothing;
        let mut exact = matches!(op, 0xb7 | 0xb8);
        match self.resolve(call) {
            Ok((file, method)) => {
                // Private and final methods have no override.
                exact |= method.access & 0x0012 != 0;
                let abstracts = |m: &&Method| m.access & 0x0400 != 0;
                if file.access_flags().is_none_or(|flags| flags & 0x0200 != 0)
                    && abstracts(&method)
                    && file.methods.iter().filter(abstracts).count() == 1
                {
                    self.callback(from);
                }
                self.add(file, method);
            }
            Err(owner) => {
                effect = outside(&MethodRef {
                    owner,
                    ..call.clone()
                });
                if effect == Outside::Reflects && self.found.reflective.len() < MAX_KEPT {
                    self.found.reflective.insert(from.to_owned());
                }
            }
        }
        // A library's own type is overridden in a class the walk makes ([`Self::make`]).
        if !exact && (self.lookup)(&call.owner).is_some() {
            for class in self.subtypes(&call.owner) {
                if let Some(file) = (self.lookup)(&class)
                    && let Some(method) = file.method(&call.name, &call.descriptor)
                    && method.access & 0x000a == 0
                {
                    self.add(file, method);
                }
            }
        }
        effect
    }

    fn method(&mut self, file: &'a ClassFile, method: &'a Method) {
        let here = format!("{}#{}", file.name, method.name);
        let Some(code) = method.code.as_deref() else {
            if method.access & 0x0100 != 0 {
                self.fail(format!("{here} is native"));
            }
            return;
        };
        let Some((code, reached)) = self.reached(file, method, code) else {
            self.fail(format!("{here} cannot be read"));
            return;
        };
        let u2 = |at: usize| u16::from_be_bytes([code[at], code[at + 1]]);
        let mut paths = Paths::default();
        let mut changes = false;
        for &pc in &reached {
            let op = code[pc];
            match op {
                0x12 | 0x13 => {
                    let index = if op == 0x12 {
                        u16::from(code[pc + 1])
                    } else {
                        u2(pc + 1)
                    };
                    paths.constant(text(file, index));
                    continue;
                }
                0xb2..=0xb5 => {
                    let Ok(field) = file.field_ref_cached(u2(pc + 1)) else {
                        self.fail(format!("{here} cannot be read"));
                        return;
                    };
                    paths.other |= field.descriptor == PATH || field.descriptor == FILE;
                    let class = field.descriptor.strip_prefix('L');
                    if matches!(op, 0xb2 | 0xb4)
                        && class.is_some_and(|name| functional(name.trim_end_matches(';')))
                    {
                        self.callback(&here);
                    }
                    if op < 0xb4 {
                        if field.owner.starts_with("net/minecraft/") {
                            self.fail(format!("{here} reads {}#{}", field.owner, field.name));
                        }
                        let owner = field.owner.clone();
                        self.initialize(&owner);
                    }
                }
                0xb6..=0xb9 => {
                    let Ok(site) = file.method_site(u2(pc + 1)) else {
                        self.fail(format!("{here} cannot be read"));
                        return;
                    };
                    let call = site.method.clone();
                    let effect = self.call(&here, op, &call);
                    paths.call(pc, &call, effect == Outside::ChangesFiles);
                    changes |= effect == Outside::ChangesFiles;
                    if effect == Outside::RunsTheGame {
                        self.fail(format!("{here} calls {}#{}", call.owner, call.name));
                    }
                }
                0xba => {
                    let Some(handles) = handles(file, u2(pc + 1)) else {
                        self.fail(format!("{here} cannot be read"));
                        return;
                    };
                    for (kind, call) in handles {
                        // JVMS 4.4.8: 6 is invokeStatic, 7 and 8 bind exactly.
                        let op = match kind {
                            6 => 0xb8,
                            7 | 8 => 0xb7,
                            _ => 0xb6,
                        };
                        if kind == 8 {
                            self.initialize(&call.owner);
                            self.make(&call.owner);
                        }
                        match self.call(&here, op, &call) {
                            Outside::ChangesFiles => {
                                self.fail(format!("{here} hands out {}#{}", call.owner, call.name));
                            }
                            Outside::RunsTheGame => {
                                self.fail(format!("{here} calls {}#{}", call.owner, call.name));
                            }
                            Outside::Nothing | Outside::Reflects => {}
                        }
                    }
                }
                0xbb => {
                    if let Ok(class) = crate::runtime::class_name(&file.pool, u2(pc + 1)) {
                        self.initialize(&class);
                        self.make(&class);
                    }
                }
                0xc0 => {
                    if let Ok(class) = crate::runtime::class_name(&file.pool, u2(pc + 1)) {
                        paths.other |=
                            matches!(class.as_str(), "java/nio/file/Path" | "java/io/File");
                        if functional(&class) {
                            self.callback(&here);
                        }
                    }
                }
                _ => {}
            }
            paths.constant(None);
            paths.branched |= successors(&code, pc)
                .is_none_or(|next| next != [pc + instruction_length(&code, pc).unwrap_or(0)]);
        }
        if changes {
            let loops = reached.iter().any(|&pc| {
                paths.first.is_some_and(|first| pc >= first)
                    && successors(&code, pc).is_none_or(|next| next.iter().any(|&to| to <= pc))
            });
            let parameters = crate::runtime::descriptor_arguments(&method.descriptor);
            let handed = parameters.iter().any(|p| p == PATH || p == FILE);
            match paths.folders() {
                Some(folders) if !loops && !handed => self.found.folders.extend(folders),
                _ => self.fail(format!("{here} changes files")),
            }
        }
    }

    /// `method`'s code with the name tests decided, and the instructions that can run, in order.
    fn reached(
        &self,
        file: &ClassFile,
        method: &Method,
        code: &[u8],
    ) -> Option<(Vec<u8>, BTreeSet<usize>)> {
        // The slots of the `String` parameters.
        let mut slot = u16::from(method.access & 0x0008 == 0);
        let mut names = Vec::new();
        for parameter in crate::runtime::descriptor_arguments(&method.descriptor) {
            if parameter == "Ljava/lang/String;" {
                names.push(slot);
            }
            slot += if matches!(parameter.as_str(), "J" | "D") {
                2
            } else {
                1
            };
        }
        let absent = |_: u16, text: &str| {
            let shaped = text.contains('.')
                && text.split('.').all(|part| {
                    part.chars().next().is_some_and(char::is_alphabetic)
                        && part
                            .chars()
                            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                })
                && text
                    .rsplit('.')
                    .next()
                    .is_some_and(|n| n.starts_with(char::is_uppercase));
            (shaped && (self.lookup)(&text.replace('.', "/")).is_none()).then_some(false)
        };
        let code = fold_name_tests(file, method, code, &names, &absent);
        let handlers = file
            .exception_handlers(&method.name, &method.descriptor)
            .ok()?;
        let mut reached = BTreeSet::new();
        let mut work = vec![0];
        while let Some(pc) = work.pop() {
            if !reached.insert(pc) {
                continue;
            }
            let length = instruction_length(&code, pc)?;
            code.get(pc..pc + length)?;
            work.extend(successors(&code, pc)?);
            work.extend(
                handlers
                    .iter()
                    .filter(|h| (usize::from(h.start_pc)..usize::from(h.end_pc)).contains(&pc))
                    .map(|h| usize::from(h.handler_pc)),
            );
        }
        Some((code, reached))
    }
}

/// Where a method that changes files takes its paths from.
#[derive(Default)]
struct Paths {
    /// The constant the instruction before pushed.
    pushed: Option<String>,
    /// A path from anywhere but the Loader's two folders.
    other: bool,
    /// Something changed that no path operand names.
    unnamed: bool,
    /// Where the first folder is asked for.
    first: Option<usize>,
    /// Control may have split since the last folder was asked for.
    branched: bool,
    /// The folders asked for, each with the names appended to it.
    roots: Vec<(&'static str, Vec<Option<String>>)>,
    parents: usize,
}

impl Paths {
    fn constant(&mut self, text: Option<String>) {
        self.pushed = text;
    }

    fn call(&mut self, pc: usize, call: &MethodRef, changes: bool) {
        let from = match (call.owner.as_str(), call.name.as_str()) {
            (LOADER, "getGameDir") => Some(""),
            (LOADER, "getConfigDir") => Some("config/"),
            _ => None,
        };
        if let Some(from) = from {
            self.first.get_or_insert(pc);
            self.branched = false;
            self.roots.push((from, Vec::new()));
            return;
        }
        let path = call.owner == "java/nio/file/Path";
        if path && call.name == "resolve" && call.descriptor.starts_with("(Ljava/lang/String;)") {
            let name = self.pushed.take();
            match self.roots.last_mut() {
                Some((_, names)) if !self.branched => names.push(name),
                _ => self.other = true,
            }
            return;
        }
        if path && call.name == "getParent" {
            self.parents += 1;
            return;
        }
        let files = call.owner == "java/nio/file/Files";
        if changes {
            // Only these change what their first path names and nothing else.
            self.unnamed |= !files
                || !matches!(
                    call.name.as_str(),
                    "createDirectories"
                        | "createDirectory"
                        | "createFile"
                        | "write"
                        | "writeString"
                        | "delete"
                        | "deleteIfExists"
                );
            return;
        }
        let answers = call.descriptor.rsplit(')').next();
        self.other |= answers == Some(PATH) || answers == Some(FILE);
    }

    /// The first names below which everything stays, or `None` when some path is not known.
    /// Without a loop each `getParent` runs once, so a path deeper than their number keeps its
    /// first name.
    fn folders(&self) -> Option<BTreeSet<String>> {
        if self.other || self.unnamed || self.roots.is_empty() {
            return None;
        }
        self.roots
            .iter()
            .map(|(from, names)| {
                let first = names.first()?.as_deref()?;
                let plain = !first.is_empty() && !first.contains('/') && !first.starts_with('.');
                (plain && names.len() > self.parents).then(|| format!("{from}{first}"))
            })
            .collect()
    }
}

/// The method handles of the `invokedynamic` at pool entry `index`, bootstrap method aside.
fn handles(file: &ClassFile, index: u16) -> Option<Vec<(u8, MethodRef)>> {
    let Some(Cp::InvokeDynamic { bootstrap, .. }) = file.pool.get(usize::from(index)) else {
        return None;
    };
    let method = file.bootstrap_methods.get(usize::from(*bootstrap))?;
    let mut out = Vec::new();
    for argument in &method.arguments {
        if let Some(Cp::MethodHandle {
            reference_kind,
            reference_index,
        }) = file.pool.get(usize::from(*argument))
            && *reference_kind >= 5
        {
            let site = file.method_site(*reference_index).ok()?;
            out.push((*reference_kind, site.method.clone()));
        }
    }
    Some(out)
}

/// The JDK's types that lambdas usually stand behind.
fn functional(class: &str) -> bool {
    class.starts_with("java/util/function/")
        || matches!(
            class,
            "java/lang/Runnable"
                | "java/util/concurrent/Callable"
                | "java/util/Comparator"
                | "java/lang/Iterable"
                | "java/util/stream/Collector"
        )
}

fn text(file: &ClassFile, index: u16) -> Option<String> {
    let Some(Cp::String(text)) = file.pool.get(usize::from(index)) else {
        return None;
    };
    match file.pool.get(usize::from(*text)) {
        Some(Cp::Utf8(text)) => Some(text.as_str().to_owned()),
        _ => None,
    }
}

/// What a member no mod jar holds may do. A library's method that is handed a file is taken to
/// change it.
fn outside(call: &MethodRef) -> Outside {
    let (owner, name) = (call.owner.as_str(), call.name.as_str());
    let takes = |what: &str| {
        crate::runtime::descriptor_arguments(&call.descriptor)
            .iter()
            .any(|p| p == what)
    };
    if owner.starts_with("net/minecraft/") {
        return Outside::RunsTheGame;
    }
    let reflects = matches!(
        (owner, name),
        ("java/lang/reflect/Method", "invoke")
            | ("java/lang/reflect/Constructor", "newInstance")
            | ("java/lang/Class", "newInstance" | "forName")
            | ("java/lang/ClassLoader", "loadClass")
            | ("java/util/ServiceLoader", _)
    ) || (owner == "java/lang/invoke/MethodHandle" && name.starts_with("invoke"));
    if reflects {
        return Outside::Reflects;
    }
    let changes = match owner {
        "java/nio/file/Files" => {
            !crate::runtime::io_epoch::read_only_file_member(owner, name)
                && !matches!(
                    name,
                    "newInputStream" | "newBufferedReader" | "lines" | "walk" | "find" | "list"
                )
        }
        "java/io/File" => {
            !matches!(
                name,
                "<init>"
                    | "exists"
                    | "isFile"
                    | "isDirectory"
                    | "isHidden"
                    | "isAbsolute"
                    | "canRead"
                    | "canWrite"
                    | "canExecute"
                    | "length"
                    | "lastModified"
                    | "list"
                    | "listFiles"
                    | "listRoots"
                    | "toString"
                    | "toPath"
                    | "toURI"
                    | "toURL"
                    | "compareTo"
                    | "equals"
                    | "hashCode"
            ) && !name.starts_with("get")
        }
        "java/io/FileOutputStream"
        | "java/io/FileWriter"
        | "java/io/RandomAccessFile"
        | "java/nio/channels/FileChannel"
        | "java/nio/channels/AsynchronousFileChannel"
        | "java/util/logging/FileHandler"
        | "java/lang/ProcessBuilder" => {
            // Over a descriptor nothing is opened: it is a standard stream's, or whoever opened
            // the file is found there.
            matches!(name, "<init>" | "open" | "start")
                && call.descriptor != "(Ljava/io/FileDescriptor;)V"
        }
        "java/io/PrintStream" | "java/io/PrintWriter" | "java/util/Formatter" => {
            name == "<init>" && (call.descriptor.starts_with("(Ljava/lang/String;") || takes(FILE))
        }
        "java/lang/Runtime" => matches!(name, "exec" | "load" | "loadLibrary" | "addShutdownHook"),
        "java/lang/System" => matches!(name, "load" | "loadLibrary"),
        "java/nio/file/FileSystems" => name.starts_with("newFileSystem"),
        "java/nio/file/spi/FileSystemProvider" => true,
        _ => !owner.starts_with("java/") && (takes(PATH) || takes(FILE)),
    };
    if changes {
        Outside::ChangesFiles
    } else {
        Outside::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::MixinConfig;
    use crate::runtime::mixin_handlers::testing::javac;

    /// Everything outside `demo/` is in no mod jar.
    const STUBS: &[(&str, &str)] = &[
        (
            "org/objectweb/asm/tree/ClassNode.java",
            "package org.objectweb.asm.tree; public class ClassNode { public String name; }",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinConfigPlugin { default void onLoad(String p) {} default void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} default void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} }",
        ),
        (
            "org/spongepowered/asm/mixin/transformer/ext/IExtension.java",
            "package org.spongepowered.asm.mixin.transformer.ext; public interface IExtension { void export(String name, byte[] bytes) throws Exception; }",
        ),
        (
            "net/fabricmc/loader/api/FabricLoader.java",
            "package net.fabricmc.loader.api; import java.nio.file.Path; public interface FabricLoader { static FabricLoader getInstance() { return null; } Path getGameDir(); Path getConfigDir(); }",
        ),
        (
            "net/minecraft/Block.java",
            "package net.minecraft; public class Block { public static Object AIR; public static void init() {} }",
        ),
        (
            "demo/mixin/BlockMixin.java",
            "package demo.mixin; @org.spongepowered.asm.mixin.Mixin(targets = \"net.minecraft.Block\") public class BlockMixin {}",
        ),
    ];

    /// What applying Mixins may do in a pack of `demo/Plugin.java`, the config's plugin, and
    /// `body`, further members of the file. `None` without a javac.
    fn judged(source: &str) -> Option<ApplyCode> {
        let source = format!(
            "package demo;\n\
             import java.nio.file.*;\n\
             import java.util.*;\n\
             import net.fabricmc.loader.api.FabricLoader;\n\
             import net.minecraft.Block;\n\
             import org.objectweb.asm.tree.ClassNode;\n\
             import org.spongepowered.asm.mixin.extensibility.*;\n\
             import org.spongepowered.asm.mixin.transformer.ext.IExtension;\n\
             {source}\n"
        );
        let mut sources = STUBS.to_vec();
        sources.push(("demo/Plugin.java", &source));
        let compiled = javac("apply-code", &sources)?;
        let pack: Vec<(&String, &Vec<u8>)> = compiled
            .iter()
            .filter(|(name, _)| name.starts_with("demo/"))
            .collect();
        let classes: BTreeMap<String, ClassFile> = pack
            .iter()
            .map(|(name, bytes)| ((*name).clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| classes.get(name);
        let mut selection = Selection::build(
            &BTreeMap::from([(
                "demo/mixin/BlockMixin".into(),
                BTreeSet::from(["net/minecraft/Block".into()]),
            )]),
            Vec::new(),
            &lookup,
        );
        assert!(!selection.apply_code().unproven.is_empty(), "nothing read");
        let configs = [MixinConfig {
            path: "demo.mixins.json".into(),
            package: Some("demo.mixin".into()),
            mixins: Vec::new(),
            client: Vec::new(),
            server: Vec::new(),
            required: false,
            priority: None,
            mixin_priority: None,
            plugin: Some("demo.Plugin".into()),
            refmap: None,
        }];
        let plugins = selection.plugin_configs(&configs, &lookup);
        let mut halves = [0, 1].map(|_| PackScan::new([]).watch(plugins.watched()));
        for (index, (name, bytes)) in pack.iter().enumerate() {
            halves[index % 2].add(name, bytes);
        }
        let [mut scan, other] = halves;
        scan.merge(other);
        selection.judge_apply_code(&plugins, &lookup, &scan);
        Some(selection.apply_code().clone())
    }

    /// The config plugin with `body` in `postApply`, and `more` types beside it.
    fn hook(body: &str, more: &str) -> Option<ApplyCode> {
        judged(&format!(
            "public class Plugin implements IMixinConfigPlugin {{ public void postApply(String target, ClassNode node, String mixin, IMixinInfo info) {{ try {{ {body} }} catch (Exception e) {{ throw new RuntimeException(e); }} }} }}\n{more}"
        ))
    }

    const WRITE: &str = "Files.writeString(Path.of(\"config/other.toml\"), \"x\");";

    /// Whatever really runs at selection is no concern of a class load, and reading is no change.
    #[test]
    fn hooks_that_change_nothing_are_proven() {
        let load = format!(
            "public class Plugin implements IMixinConfigPlugin {{ public void onLoad(String p) {{ try {{ {WRITE} Block.init(); }} catch (Exception e) {{ }} }} }}"
        );
        let Some(found) = judged(&load) else {
            return;
        };
        assert_eq!(found.unproven, BTreeSet::new());
        let found = hook(
            "System.out.println(node.name + Files.exists(Path.of(\"x\"))); new java.io.FileOutputStream(java.io.FileDescriptor.out).write(1);",
            "",
        );
        let found = found.unwrap();
        assert_eq!(found.unproven, BTreeSet::new());
        assert_eq!(found.folders, BTreeSet::new());
        assert!(found.methods > 0);
    }

    /// Every way from a hook or an extension to a file change or to game code.
    #[test]
    fn what_a_load_may_run_is_found_wherever_it_is() {
        for (body, more) in [
            (WRITE.to_owned(), String::new()),
            ("new java.io.File(target).delete();".into(), String::new()),
            ("new java.io.FileOutputStream(target).close();".into(), String::new()),
            ("Block.init();".into(), String::new()),
            ("System.out.println(Block.AIR);".into(), String::new()),
            (
                "Holder.touch();".into(),
                "class Holder { static { Block.init(); } static void touch() {} }".into(),
            ),
            (
                "Base base = Made.of(); base.run(target);".into(),
                format!("class Base {{ void run(String t) throws Exception {{}} }} class Made extends Base {{ static Base of() {{ return new Made(); }} void run(String t) throws Exception {{ {WRITE} }} }}"),
            ),
            (
                "Runnable r = () -> Block.init(); r.run();".into(),
                String::new(),
            ),
            (
                "Runnable r = Block::init; r.run();".into(),
                String::new(),
            ),
            (
                "new Thread(new Task()).start();".into(),
                "class Task implements Runnable { public void run() { Block.init(); } }".into(),
            ),
            (
                "System.out.println(new Shown());".into(),
                "class Shown { public String toString() { Block.init(); return \"\"; } }".into(),
            ),
            (
                String::new(),
                format!("class Export implements IExtension {{ public void export(String name, byte[] bytes) throws Exception {{ {WRITE} }} }}"),
            ),
            (
                String::new(),
                "abstract class Mine implements IExtension {} class Deep extends Mine { public void export(String name, byte[] bytes) { Block.init(); } }".into(),
            ),
        ] {
            let Some(found) = hook(&body, &more) else {
                return;
            };
            assert!(!found.unproven.is_empty(), "{body} {more}");
        }
    }

    /// A branch for a class that is not installed never runs. One for a class that is, one for text
    /// that is no class name, and one on a name the hook replaced may.
    #[test]
    fn a_name_no_jar_holds_is_never_handed_over() {
        for (body, proven) in [
            (
                "if (mixin.equals(\"gone.mixin.KeyMixin\")) Block.init();",
                true,
            ),
            (
                "if (\"gone.mixin.KeyMixin\".equals(target)) Block.init();",
                true,
            ),
            (
                "if (mixin.equals(\"demo.mixin.BlockMixin\")) Block.init();",
                false,
            ),
            (
                "if (!mixin.equals(\"gone.mixin.KeyMixin\")) Block.init();",
                false,
            ),
            ("if (mixin.equals(\"some.text\")) Block.init();", false),
            (
                "mixin = System.getProperty(\"x\"); if (mixin.equals(\"gone.mixin.KeyMixin\")) Block.init();",
                false,
            ),
        ] {
            let Some(found) = hook(body, "") else {
                return;
            };
            assert_eq!(found.unproven.is_empty(), proven, "{body}: {found:?}");
        }
    }

    /// A debug export stays below the folder it names. Without that name, or with a way out of it,
    /// nothing is proven.
    #[test]
    fn an_export_names_the_only_folder_it_changes() {
        const GAME: &str = "FabricLoader.getInstance().getGameDir()";
        let write = |path: &str| {
            format!(
                "Path p = {path}; if (!Files.exists(p)) Files.createDirectories(p.getParent()); Files.write(p, new byte[0]);"
            )
        };
        for (body, folders) in [
            (
                write(&format!(
                    "{GAME}.resolve(\"tool\").resolve(\"out\").resolve(target + \".class\")"
                )),
                Some("tool"),
            ),
            (
                write(
                    "FabricLoader.getInstance().getConfigDir().resolve(\"tool\").resolve(target)",
                ),
                Some("config/tool"),
            ),
            // The parent is the game folder itself.
            (write(&format!("{GAME}.resolve(\"tool\")")), None),
            (
                write(&format!("{GAME}.resolve(target).resolve(\"tool\")")),
                None,
            ),
            (
                write(&format!("{GAME}.resolve(\"../tool\").resolve(target)")),
                None,
            ),
            (
                write("Path.of(\"tool\").resolve(\"out\").resolve(target)"),
                None,
            ),
            // Each round goes one folder up.
            (
                format!(
                    "Path p = {GAME}.resolve(\"a\").resolve(\"b\").resolve(\"c\"); while (p != null) {{ Files.deleteIfExists(p); p = p.getParent(); }}"
                ),
                None,
            ),
            (
                format!(
                    "Path p = {GAME}.resolve(\"a\"); if (node == null) p = p.resolve(\"b\"); Files.deleteIfExists(p.getParent());"
                ),
                None,
            ),
            (
                format!("Path p = {GAME}.resolve(\"a\").resolve(\"b\"); Files.move(p, p);"),
                None,
            ),
        ] {
            let Some(found) = hook(&body, "") else {
                return;
            };
            assert_eq!(
                found.unproven.is_empty(),
                folders.is_some(),
                "{body}: {found:?}"
            );
            let expected: BTreeSet<String> = folders.into_iter().map(str::to_owned).collect();
            assert_eq!(found.folders, expected, "{body}");
        }
    }

    /// What a reflective call runs is not known. The answer says where one is made.
    #[test]
    fn reflective_calls_are_named() {
        let Some(found) = hook("info.getClass().getMethod(\"x\").invoke(info);", "") else {
            return;
        };
        assert_eq!(found.unproven, BTreeSet::new());
        assert_eq!(
            found.reflective,
            BTreeSet::from(["demo/Plugin#postApply".to_owned()])
        );
    }

    /// Another mod may have stored the callable, and what it does is not known. One made in the
    /// hook is followed instead.
    #[test]
    fn a_callable_made_elsewhere_is_named() {
        for (body, more, named) in [
            (
                "Held.HOOK.run();",
                "class Held { static Runnable HOOK; }",
                true,
            ),
            (
                "for (Runnable r : Held.HOOKS) r.run();",
                "class Held { static final List<Runnable> HOOKS = new ArrayList<>(); }",
                true,
            ),
            (
                "Held.HOOK.go();",
                "interface Hook { void go(); } class Held { static Hook HOOK; }",
                true,
            ),
            (
                "Runnable r = () -> System.out.println(1); r.run();",
                "",
                false,
            ),
        ] {
            let Some(found) = hook(body, more) else {
                return;
            };
            assert_eq!(found.unproven, BTreeSet::new(), "{body}");
            let expected = BTreeSet::from(["demo/Plugin#postApply".to_owned()]);
            let expected = if named { expected } else { BTreeSet::new() };
            assert_eq!(found.callbacks, expected, "{body}");
        }
    }
}
