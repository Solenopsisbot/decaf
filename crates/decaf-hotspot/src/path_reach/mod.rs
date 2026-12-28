//! Which config paths code that did not run can have touched (docs/hotspot/sandbox.md, "Paths
//! the root mark spares").
//!
//! A counted call, or a Mixin handler the launch did not run, leaves the whole file tree unknown:
//! nobody knows what the skipped code did to it. Most config files belong to one mod, though, and
//! only code that names a file can change it. For a path below `config` this module finds the code
//! that can put its name together and everything that can lead there. When none of that is code
//! Decaf skips, the file is still what the launch itself made of it until the entrypoint that
//! leads there starts. After that something of the entrypoint's may hold the file, so it is known
//! until the next piece of skipped code.
//!
//! **Naming.** A method names the file when it holds a string constant that is the file's name, or
//! a leading part of it that ends at a `.`, `-`, `_` or space, and that text may end in a path.
//! `flow.rs` follows it through locals, fields, parameters, answers, string concatenation,
//! loggers and identifiers. A use it cannot follow counts as naming.
//!
//! **Leading there.** [`Search::callers`] over-approximates the callers of a method over every
//! class of the launch. A method that code outside the launch may call through a supertype is led
//! to by whatever creates an object of its class instead. Class constants, class names in strings
//! and service files count as a use of every method of the class.
//!
//! **What refuses the proof.** A method of a Mixin that may apply on this side, a class only
//! Fabric's metadata or a service file of a library names, a class that does not parse, and any
//! search that grows past its bound. Then the root mark covers the path as before. So does a call
//! from an entrypoint the proof did not find: a name built from data the constants do not show.
mod class;
mod flow;

use class::{BootstrapArg, Class, INTERFACE, Member, Method, Outline, STATIC, length};
use flow::{Origin, Use};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zip::ZipArchive;

const CONFIG: &str = "/horizon/game/config/";
const PRIVATE: u16 = 2;
/// Bounds of one path's search. Past them it is not proved.
const METHODS: usize = 20_000;
const VALUES: usize = 4_000;
/// Classes looked through, each as often as it is.
const LOOKS: usize = 800_000;
/// The stages Fabric Loader itself runs.
const LOADER_STAGES: [&str; 4] = ["preLaunch", "main", "client", "server"];

/// The entrypoints and config plugins that lead to a name.
type Roots = BTreeSet<String>;
/// The package of the interfaces Fabric Loader calls entrypoints through.
const API: &str = "net/fabricmc/api/";
const LOADER: &str = "net/fabricmc/loader/";
const PLUGIN: &str = "<config plugin>";
/// What Fabric calls on an entrypoint, once.
const INITIALIZERS: [&str; 4] = [
    "onPreLaunch()V",
    "onInitialize()V",
    "onInitializeServer()V",
    "onInitializeClient()V",
];
/// Stands for Fabric's call of an entrypoint.
const ENTRY: &str = "<entrypoint>";
/// Stands for whatever reads a class's annotations.
const ANNOTATIONS: &str = "<annotations>";

/// A launch's classes and what has run so far.
pub(crate) struct PathReach {
    jars: Vec<PathBuf>,
    /// The entrypoint classes this launch runs.
    entries: HashSet<String>,
    server: bool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// `None` until the first question; `Some(None)` when a jar could not be read.
    index: Option<Option<Arc<Index>>>,
    names: HashMap<String, Result<Roots, String>>,
    /// Pieces of skipped code so far, and how many there were when each entrypoint started.
    skipped: u64,
    started: HashMap<String, u64>,
    /// The entrypoint class that runs, [`PLUGIN`] before the first one and empty between two.
    current: Option<String>,
    /// Paths a counted call changed in a way nobody knows.
    changed: BTreeSet<String>,
    /// Directories a counted call may have made, with those above them.
    made: BTreeSet<String>,
    asked: BTreeMap<String, String>,
    spared: bool,
}

impl PathReach {
    pub fn new(paths: &[String], entries: impl IntoIterator<Item = String>, server: bool) -> Self {
        Self {
            jars: paths.iter().map(PathBuf::from).collect(),
            entries: entries.into_iter().map(|e| e.replace('.', "/")).collect(),
            server,
            state: Mutex::default(),
        }
    }

    /// Fabric is about to run the entrypoint class `entry`.
    pub fn entrypoint_starts(&self, entry: &str) {
        let mut state = self.lock();
        let entry = entry.replace('.', "/");
        let skipped = state.skipped;
        state.started.entry(entry.clone()).or_insert(skipped);
        state.current = Some(entry);
    }

    /// The entrypoint is over. One that did not return left code of its own out.
    pub fn entrypoint_ends(&self, returned: bool) {
        let mut state = self.lock();
        state.skipped += u64::from(!returned);
        state.current = Some(String::new());
    }

    /// Whether an answer relied on the proof. The launch then counts what the proof leaves out.
    pub fn spared(&self) -> bool {
        self.lock().spared
    }

    /// Every path asked about, with the reason it is known or not.
    pub fn report(&self) -> BTreeMap<String, String> {
        self.lock().asked.clone()
    }

    /// [`horizon_native_java::SkippedCode::spares`] for the dispatch thread, or for a mod thread.
    fn spares_for(&self, path: &str, mod_thread: bool) -> bool {
        let mut state = self.lock();
        // "Nothing skipped so far" is a statement about the entrypoint the dispatch thread runs. A
        // mod thread asks at a moment nobody fixes, for a mod that may be another one.
        let answer = if mod_thread && state.current.is_some() {
            Err("a mod thread asks while entrypoints run".into())
        } else {
            self.known(&mut state, path)
        };
        let spared = answer.is_ok();
        state.spared |= spared;
        let text = answer.err().unwrap_or_else(|| "known".into());
        // Which thread asked first is not fixed either, so each has its own row.
        let row = if mod_thread {
            format!("{path} (mod thread)")
        } else {
            path.to_owned()
        };
        // The first refusal says more than a later one.
        let row = state.asked.entry(row).or_default();
        if row.is_empty() || row == "known" {
            *row = text;
        }
        spared
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn known(&self, state: &mut State, path: &str) -> Result<(), String> {
        let names = path.strip_prefix(CONFIG).filter(|rest| !rest.is_empty());
        let names = names.ok_or("not below config")?;
        if state.changed.iter().any(|changed| {
            std::path::Path::new(path).starts_with(changed)
                || std::path::Path::new(changed).starts_with(path)
        }) {
            return Err("a counted call may have changed it".into());
        }
        let made = |made: &String| std::path::Path::new(made).starts_with(path);
        if state.made.iter().any(made) {
            return Err("a counted call may have made it".into());
        }
        // The entrypoint that runs has to be one that leads there, so what is skipped since it
        // started decides without a search.
        let current = state.current.as_deref().unwrap_or(PLUGIN).to_owned();
        let since = match current.as_str() {
            PLUGIN => 0,
            current => state.started.get(current).copied().unwrap_or(0),
        };
        if since != state.skipped {
            return Err(format!("code was skipped after {current} started"));
        }
        // Nothing gets below a folder without naming it.
        let name = names.split('/').next().unwrap_or(names);
        let roots = self.roots(state, name)?;
        if !roots.contains(&current) {
            return Err(format!("{current} is not known to lead to {name}"));
        }
        let started = roots.iter().filter_map(|root| match root.as_str() {
            PLUGIN => Some(0),
            root => state.started.get(root).copied(),
        });
        if started.min() != Some(state.skipped) {
            return Err(format!("code was skipped after {name} was first in reach"));
        }
        Ok(())
    }

    fn roots(&self, state: &mut State, name: &str) -> Result<Roots, String> {
        if let Some(found) = state.names.get(name) {
            return found.clone();
        }
        let index = state
            .index
            .get_or_insert_with(|| Index::read(&self.jars, self.server).map(Arc::new))
            .clone()
            .ok_or("the launch's classes could not be read")?;
        let found = Search::new(self, &index).roots(name);
        state.names.insert(name.to_owned(), found.clone());
        found
    }
}

impl std::fmt::Debug for PathReach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathReach")
            .field("jars", &self.jars.len())
            .finish_non_exhaustive()
    }
}

impl horizon_native_java::SkippedCode for PathReach {
    fn spares(&self, path: &str) -> bool {
        self.spares_for(path, crate::bridge::off_dispatch())
    }

    fn note_skipped(&self) {
        self.lock().skipped += 1;
    }

    fn note_refused(&self) {
        self.lock().skipped += 1;
    }

    fn note_changed(&self, paths: &[String]) {
        let mut state = self.lock();
        // Nobody knows which path. Whoever could name a file asked about has started, if it is one.
        state.skipped += u64::from(paths.is_empty());
        state.changed.extend(paths.iter().cloned());
    }

    fn note_made(&self, paths: &[String]) {
        self.lock().made.extend(paths.iter().cloned());
    }
}

struct Row {
    jar: usize,
    entry: usize,
    name: String,
    parents: Vec<String>,
    mixin: Option<Vec<String>>,
}

/// What a class's jar says about it outside its bytes.
#[derive(Default)]
struct Metadata {
    /// Entrypoint class to its stages.
    stages: HashMap<String, BTreeSet<String>>,
    /// Entrypoint classes of which a member is the entrypoint, or that a language adapter makes:
    /// an object may be made for any type asked for.
    adapted: HashSet<String>,
    /// Service provider to the interfaces it is listed under.
    services: HashMap<String, BTreeSet<String>>,
    /// The Mixin configurations of `fabric.mod.json`, and whether each is for the client only.
    applied: HashMap<String, bool>,
    configs: HashMap<String, Option<Config>>,
    /// [`Metadata::settle`]'s answers. Config plugins that run.
    plugins: HashSet<String>,
    /// Mixins that may apply on this side.
    mixins: HashSet<String>,
    /// Packages of applied configurations whose plugin may add Mixins, `/` at the end.
    packages: Vec<String>,
    /// Those a server's configurations keep for the client.
    unused: HashSet<String>,
    /// Applied configurations that could not be read: any Mixin may be in one.
    unread: BTreeSet<String>,
    /// Every other text of `fabric.mod.json`, where a class may be named for a library.
    named: HashSet<String>,
}

/// A Mixin configuration.
struct Config {
    package: String,
    plugin: Option<String>,
    client: Vec<String>,
    /// Its `mixins` and `server` rows.
    other: Vec<String>,
}

/// Every class of the launch, without its code.
struct Index {
    jars: Vec<PathBuf>,
    rows: Vec<Row>,
    by_name: HashMap<String, usize>,
    /// Class name to the rows that name it, and to its direct subtypes.
    users: HashMap<String, Vec<u32>>,
    children: HashMap<String, Vec<String>>,
    /// Classes with a library collection, or anything else of its package, above them.
    collections: BTreeSet<String>,
    /// Hash of a constant text, of a part of it a path can hold, or of a method that answers an
    /// identifier, to the rows with it.
    texts: Vec<(u64, u32)>,
    metadata: Metadata,
    /// [`Search::requests`], found once.
    requests: std::sync::OnceLock<Result<Requests, String>>,
}

fn hash(kind: u8, text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (kind, text).hash(&mut hasher);
    hasher.finish()
}

/// The parts of a constant that can stand alone in a path, and whether more text can follow one.
/// `\u{1}` marks an operand of a string concatenation.
fn parts(text: &str) -> impl Iterator<Item = (String, bool)> + '_ {
    text.split_inclusive(['/', '\\', '\u{1}'])
        .map(|part| {
            let name = part.trim_end_matches(['/', '\\', '\u{1}']);
            (name.to_lowercase(), !part.ends_with(['/', '\\']))
        })
        .filter(|(part, _)| !part.is_empty())
}

/// `name` and its leading parts, lower case.
fn pieces(name: &str) -> BTreeSet<String> {
    let name = name.to_lowercase();
    name.match_indices(['.', '-', '_', ' '])
        .map(|(at, _)| name[..at].to_owned())
        .chain([name.clone()])
        .filter(|piece| !piece.is_empty())
        .collect()
}

type Read1 = (Vec<(usize, Outline)>, Metadata);

impl Index {
    fn read(jars: &[PathBuf], server: bool) -> Option<Self> {
        let workers = crate::loader::fabric::resolve_worker_count(jars.len()).min(4);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let read: Mutex<Vec<Option<Read1>>> = Mutex::new((0..jars.len()).map(|_| None).collect());
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(jar) = jars.get(i) else { break };
                        let one = Self::read_jar(jar);
                        read.lock().unwrap_or_else(|p| p.into_inner())[i] = one;
                    }
                });
            }
        });
        let read = read.into_inner().unwrap_or_else(|p| p.into_inner());
        let mut index = Index {
            jars: jars.to_vec(),
            rows: Vec::new(),
            by_name: HashMap::new(),
            users: HashMap::new(),
            children: HashMap::new(),
            collections: BTreeSet::new(),
            texts: Vec::new(),
            metadata: Metadata::default(),
            requests: std::sync::OnceLock::new(),
        };
        let mut named = Vec::new();
        for (jar, one) in read.into_iter().enumerate() {
            let (classes, metadata) = one?;
            index.metadata.join(metadata);
            for (entry, class) in classes {
                let row = u32::try_from(index.rows.len()).ok()?;
                for text in &class.texts {
                    index.texts.push((hash(0, text), row));
                    for (part, _) in parts(text) {
                        index.texts.push((hash(1, &part), row));
                    }
                }
                for key in &class.answers {
                    index.texts.push((hash(2, key), row));
                }
                for parent in &class.parents {
                    index
                        .children
                        .entry(parent.clone())
                        .or_default()
                        .push(class.name.clone());
                }
                index
                    .by_name
                    .entry(class.name.clone())
                    .or_insert(row as usize);
                named.push(class.classes);
                index.rows.push(Row {
                    jar,
                    entry,
                    name: class.name,
                    parents: class.parents,
                    mixin: class.mixin,
                });
            }
        }
        for (row, classes) in named.into_iter().enumerate() {
            for class in classes {
                if index.by_name.contains_key(&class) || class.starts_with(LOADER) {
                    index.users.entry(class).or_default().push(row as u32);
                }
            }
        }
        let library = |parent: &&String| parent.starts_with("java/util/");
        for parent in index.children.keys().filter(library) {
            index.collections.extend(index.subtypes(parent));
        }
        index.texts.sort_unstable();
        index.texts.dedup();
        let mut metadata = std::mem::take(&mut index.metadata);
        // Code can add a configuration by its name.
        metadata.settle(server, |name| {
            index.rows_with(hash(0, name)).next().is_some()
        });
        index.metadata = metadata;
        Some(index)
    }

    fn read_jar(jar: &PathBuf) -> Option<Read1> {
        let mut zip = ZipArchive::new(BufReader::new(File::open(jar).ok()?)).ok()?;
        let mut classes = Vec::new();
        let mut metadata = Metadata::default();
        let mut bytes = Vec::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).ok()?;
            let name = entry.name().ok()?.into_owned();
            let class = name.ends_with(".class")
                && !name.starts_with("META-INF/")
                && !name.ends_with("module-info.class");
            let service = name.strip_prefix("META-INF/services/");
            let json = [".json", ".json5", ".jsonc"]
                .iter()
                .any(|end| name.ends_with(end))
                && (!name.contains('/') || name.contains("mixin"));
            if !(class || json || service.is_some()) || entry.is_dir() {
                continue;
            }
            bytes.clear();
            entry.read_to_end(&mut bytes).ok()?;
            if class {
                classes.push((i, Class::outline(&bytes)?));
            } else if let Some(service) = service {
                metadata.service(service, &String::from_utf8_lossy(&bytes));
            } else {
                metadata.json(&name, &String::from_utf8_lossy(&bytes));
            }
        }
        Some((classes, metadata))
    }

    fn rows_with(&self, hash: u64) -> impl Iterator<Item = u32> + '_ {
        let from = self.texts.partition_point(|row| row.0 < hash);
        self.texts[from..]
            .iter()
            .take_while(move |row| row.0 == hash)
            .map(|row| row.1)
    }

    fn row(&self, class: &str) -> Option<&Row> {
        self.by_name.get(class).map(|row| &self.rows[*row])
    }

    /// `class` and its supertypes. The flag: one of them, `Object` aside, is not in the launch.
    fn supers(&self, class: &str) -> (BTreeSet<String>, bool) {
        let mut found = BTreeSet::new();
        let mut outside = false;
        let mut work = vec![class.to_owned()];
        while let Some(class) = work.pop() {
            match self.row(&class) {
                Some(row) => {
                    if found.insert(class) {
                        work.extend(row.parents.iter().cloned());
                    }
                }
                None => outside |= class != "java/lang/Object",
            }
        }
        (found, outside)
    }

    fn subtypes(&self, class: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut work = vec![class.to_owned()];
        while let Some(class) = work.pop() {
            work.extend(self.children.get(&class).into_iter().flatten().cloned());
            found.insert(class);
        }
        found
    }
}

impl Metadata {
    fn join(&mut self, other: Metadata) {
        for (class, stages) in other.stages {
            self.stages.entry(class).or_default().extend(stages);
        }
        self.adapted.extend(other.adapted);
        for (class, services) in other.services {
            self.services.entry(class).or_default().extend(services);
        }
        for (config, client) in other.applied {
            *self.applied.entry(config).or_insert(client) &= client;
        }
        for (name, config) in other.configs {
            // Two configurations of one name: only one is read, and not known which.
            self.configs
                .entry(name)
                .and_modify(|config| *config = None)
                .or_insert(config);
        }
        self.named.extend(other.named);
    }

    /// Which Mixins and plugins the launch has. `named`: whether some class has the text.
    fn settle(&mut self, server: bool, named: impl Fn(&str) -> bool) {
        for (name, config) in &self.configs {
            let client = match self.applied.get(name) {
                Some(client) => *client,
                None if named(name) => false,
                None => continue,
            };
            if client && server {
                continue;
            }
            let Some(config) = config else {
                self.unread.insert(name.clone());
                continue;
            };
            if server {
                self.unused.extend(config.client.iter().cloned());
            }
            if let Some(plugin) = &config.plugin {
                self.plugins.insert(plugin.clone());
                self.packages.push(config.package.clone());
            }
            let client = config.client.iter().filter(|_| !server);
            self.mixins.extend(client.chain(&config.other).cloned());
        }
        for (name, client) in &self.applied {
            if !(*client && server) && !self.configs.contains_key(name) {
                self.unread.insert(name.clone());
            }
        }
    }

    /// Whether the Mixin `class` for `targets` may apply. A server has no client class.
    fn applies(&self, class: &str, targets: &[String], server: bool) -> bool {
        const CLIENT: [&str; 2] = ["net/minecraft/client/", "com/mojang/blaze3d/"];
        let client = |target: &String| CLIENT.iter().any(|package| target.starts_with(package));
        if server && !targets.is_empty() && targets.iter().all(client) {
            return false;
        }
        let added = |package: &String| class.starts_with(package);
        !self.unread.is_empty()
            || self.mixins.contains(class)
            || (!self.unused.contains(class) && self.packages.iter().any(added))
    }

    fn service(&mut self, service: &str, text: &str) {
        for line in text.lines() {
            let class = line.split('#').next().unwrap_or_default().trim();
            if !class.is_empty() {
                self.services
                    .entry(class.replace('.', "/"))
                    .or_default()
                    .insert(service.replace('.', "/"));
            }
        }
    }

    fn json(&mut self, name: &str, text: &str) {
        let parsed =
            serde_json::from_str(text).or_else(|_| serde_json::from_str(&without_comments(text)));
        let json = match parsed {
            Ok(serde_json::Value::Object(json)) => json,
            // Not a Mixin configuration, nor metadata Fabric takes.
            Ok(value) => return self.name_all(&value),
            Err(_) => {
                self.configs.insert(name.to_owned(), None);
                for text in text.split('"') {
                    self.named.insert(text.replace('.', "/"));
                }
                return;
            }
        };
        if name == "fabric.mod.json" {
            for (key, value) in &json {
                if key == "mixins" {
                    for config in value.as_array().into_iter().flatten() {
                        let name = config.as_str().or_else(|| config.get("config")?.as_str());
                        let client = config.get("environment").and_then(|e| e.as_str());
                        self.applied.insert(
                            name.unwrap_or_default().to_owned(),
                            client == Some("client"),
                        );
                    }
                }
                if key != "entrypoints" {
                    self.name_all(value);
                    continue;
                }
                for (stage, entries) in value.as_object().into_iter().flatten() {
                    for entry in entries.as_array().into_iter().flatten() {
                        let text = entry.as_str().or_else(|| entry.get("value")?.as_str());
                        let text = text.unwrap_or_default();
                        let class = text.split("::").next().unwrap_or_default();
                        let class = class.replace('.', "/");
                        if text.contains("::") || entry.get("adapter").is_some() {
                            self.adapted.insert(class.clone());
                        }
                        self.stages.entry(class).or_default().insert(stage.clone());
                    }
                }
            }
            return;
        }
        let Some(package) = json.get("package").and_then(|p| p.as_str()) else {
            // Not a Mixin configuration, or one that takes its package from another.
            if json.contains_key("parent") {
                self.configs.insert(name.to_owned(), None);
            }
            return;
        };
        let rows = |key: &str| -> Vec<String> {
            let rows = json
                .get(key)
                .and_then(|m| m.as_array())
                .into_iter()
                .flatten();
            rows.filter_map(|row| row.as_str())
                .map(|row| format!("{package}.{row}").replace('.', "/"))
                .collect()
        };
        // One with a parent may take its plugin from there.
        let plugin = json.get("plugin").and_then(|p| p.as_str());
        let plugin = plugin.or(json.get("parent").map(|_| ""));
        let config = Config {
            package: format!("{}/", package.replace('.', "/")),
            plugin: plugin.map(|p| p.replace('.', "/")),
            client: rows("client"),
            other: [rows("mixins"), rows("server")].concat(),
        };
        self.configs.insert(name.to_owned(), Some(config));
    }

    fn name_all(&mut self, value: &serde_json::Value) {
        match value {
            serde_json::Value::String(text) => {
                self.named.insert(text.replace('.', "/"));
            }
            serde_json::Value::Array(all) => all.iter().for_each(|v| self.name_all(v)),
            serde_json::Value::Object(all) => all.iter().for_each(|(key, v)| {
                self.named.insert(key.replace('.', "/"));
                self.name_all(v);
            }),
            _ => {}
        }
    }
}

/// JSON as Mixin's lenient reader takes it, without the comments that fill their line and the
/// commas before a closing bracket.
fn without_comments(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        if line.starts_with([']', '}']) && out.ends_with(',') {
            out.pop();
        }
        out += line;
    }
    out
}

/// A method: its class and its name with descriptor.
type Node = (String, String);

/// What one method's code refers to.
#[derive(Default)]
struct Refs {
    calls: HashSet<Member>,
    /// Classes a static call, a static field, a `new` or a method handle initializes.
    touches: HashSet<String>,
    news: HashSet<String>,
    literals: HashSet<String>,
    texts: HashSet<String>,
    fields: HashSet<Member>,
    /// Those of `calls` the method calls itself, and those a method handle holds, for whoever
    /// calls it.
    direct: HashSet<Member>,
    handed: HashSet<Member>,
}

struct Parsed {
    class: Class,
    refs: Vec<Refs>,
}

struct Search<'a> {
    reach: &'a PathReach,
    index: &'a Index,
    parsed: HashMap<u32, Arc<Parsed>>,
    zips: HashMap<usize, ZipArchive<BufReader<File>>>,
    looks: usize,
}

/// The types a method asks Fabric for entrypoints of. `None`: not all of them are constants.
type Types = Option<BTreeSet<String>>;

/// What asks Fabric Loader for the entrypoints of which stage.
#[derive(Default)]
struct Requests {
    by_stage: HashMap<String, HashMap<Node, Types>>,
    /// These ask for a stage whose name is data.
    any: HashMap<Node, Types>,
}

fn join(found: &mut HashMap<Node, Types>, node: &Node, types: &Types) {
    let row = found
        .entry(node.clone())
        .or_insert_with(|| Some(BTreeSet::new()));
    match (row.as_mut(), types) {
        (Some(row), Some(types)) => row.extend(types.iter().cloned()),
        _ => *row = None,
    }
}

/// A followed value: where it enters which method.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Value {
    Parameter(Node, usize),
    /// What this method answers its callers.
    Answer(Node),
    Field(Member),
}

type Found<T> = Result<T, String>;

/// Where the target of a Mixin takes a method of it.
enum Woven {
    Own,
    /// Into these methods of the targets, as the Mixin selects them.
    Into(Vec<String>),
}

impl<'a> Search<'a> {
    fn new(reach: &'a PathReach, index: &'a Index) -> Self {
        Self {
            reach,
            index,
            parsed: HashMap::new(),
            zips: HashMap::new(),
            looks: 0,
        }
    }

    fn parsed(&mut self, row: u32) -> Found<Arc<Parsed>> {
        self.looks += 1;
        if self.looks > LOOKS {
            return Err("too much code to look through".into());
        }
        if let Some(parsed) = self.parsed.get(&row) {
            return Ok(Arc::clone(parsed));
        }
        let Row {
            jar, entry, name, ..
        } = &self.index.rows[row as usize];
        let fail = || format!("{name} could not be read");
        let zip = match self.zips.entry(*jar) {
            std::collections::hash_map::Entry::Occupied(zip) => zip.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let file = File::open(&self.index.jars[*jar]).map_err(|_| fail())?;
                slot.insert(ZipArchive::new(BufReader::new(file)).map_err(|_| fail())?)
            }
        };
        let mut bytes = Vec::new();
        zip.by_index(*entry)
            .map_err(|_| fail())?
            .read_to_end(&mut bytes)
            .map_err(|_| fail())?;
        let class = Class::parse(&bytes)
            .filter(|c| &c.name == name)
            .ok_or_else(fail)?;
        let refs = class
            .methods
            .iter()
            .map(|m| refs(&class, m))
            .collect::<Option<_>>()
            .ok_or_else(fail)?;
        let parsed = Arc::new(Parsed { class, refs });
        self.parsed.insert(row, Arc::clone(&parsed));
        Ok(parsed)
    }

    /// The methods in `rows` whose references `keep` accepts.
    fn methods(
        &mut self,
        rows: impl IntoIterator<Item = u32>,
        found: &mut BTreeSet<Node>,
        keep: &dyn Fn(&Refs) -> bool,
    ) -> Found<()> {
        for row in rows {
            let parsed = self.parsed(row)?;
            for (method, refs) in parsed.class.methods.iter().zip(&parsed.refs) {
                if keep(refs) {
                    found.insert((parsed.class.name.clone(), method.key.clone()));
                }
            }
        }
        Ok(())
    }

    fn users(&self, class: &str) -> Vec<u32> {
        self.index.users.get(class).cloned().unwrap_or_default()
    }

    /// The methods with the exact text `text`.
    fn holders(&mut self, text: &str, found: &mut BTreeSet<Node>) -> Found<()> {
        let rows: Vec<u32> = self.index.rows_with(hash(0, text)).collect();
        self.methods(rows, found, &|refs| refs.texts.contains(text))
    }

    /// Uses of `class` as a value: a class constant, or its name in a string.
    fn literals(&mut self, class: &str, found: &mut BTreeSet<Node>) -> Found<()> {
        let mut uses = BTreeSet::new();
        self.methods(self.users(class), &mut uses, &|r| {
            r.literals.contains(class)
        })?;
        self.holders(&class.replace('/', "."), &mut uses)?;
        self.holders(class, &mut uses)?;
        found.extend(uses);
        Ok(())
    }

    /// What can make an object of `class` exist, a `new` aside.
    fn made_by_name(&mut self, class: &str, found: &mut BTreeSet<Node>) -> Found<()> {
        self.literals(class, found)?;
        let metadata = &self.index.metadata;
        for service in metadata.services.get(class).into_iter().flatten() {
            if self.index.row(service).is_none() {
                return Err(format!("a library's service file names {class}"));
            }
            self.literals(service, found)?;
        }
        for stage in metadata.stages.get(class).into_iter().flatten() {
            if !LOADER_STAGES.contains(&stage.as_str()) {
                found.extend(self.askers(stage, Some(class))?);
            }
        }
        if metadata.named.contains(class) {
            return Err(format!("mod metadata names {class}"));
        }
        Ok(())
    }

    /// Methods that ask Fabric for the entrypoints of `stage`, or may. Fabric makes an object of
    /// `made` only for one that asks for a type it has. Without one: any question loads the class.
    fn askers(&mut self, stage: &str, made: Option<&str>) -> Found<BTreeSet<Node>> {
        let index = self.index;
        let requests = match index.requests.get() {
            Some(requests) => requests,
            None => {
                let found = self.requests();
                index.requests.get_or_init(|| found)
            }
        };
        let requests = requests.as_ref().map_err(Clone::clone)?;
        let made = made.filter(|class| !index.metadata.adapted.contains(*class));
        let supers = made.map(|class| index.supers(class).0);
        let makes = |types: &Types| match (&supers, types) {
            (Some(supers), Some(types)) => types
                .iter()
                .any(|ty| supers.contains(ty) || index.row(ty).is_none()),
            _ => true,
        };
        let by_stage = requests.by_stage.get(stage).into_iter().flatten();
        Ok(by_stage
            .chain(&requests.any)
            .filter(|(_, types)| makes(types))
            .map(|(node, _)| node.clone())
            .collect())
    }

    /// Every question for a stage. Its name is a text of the method that asks, a parameter, whose
    /// callers are looked at the same way, or data.
    fn requests(&mut self) -> Found<Requests> {
        let index = self.index;
        let in_launch = |class: &str| index.by_name.contains_key(class);
        let mut found = Requests::default();
        let mut seen = HashSet::new();
        // The parameter that is a stage's name, with the types it is asked for. `None` is Fabric
        // Loader's own.
        let mut work: Vec<(Option<(Node, usize)>, Types)> = vec![(None, None)];
        while let Some((sink, types)) = work.pop() {
            let family = sink.as_ref().map(|((class, _), _)| self.family(class));
            let leads = |m: &Member| match (&sink, &family) {
                (Some(((_, key), _)), Some(family)) => m.key == *key && family.contains(&m.owner),
                _ => flow::asks_for_stage(m),
            };
            let hits = |uses: Option<BTreeSet<Use>>| {
                uses.is_none_or(|uses| {
                    uses.iter().any(|one| match (one, &sink) {
                        (Use::Stage, None) => true,
                        (Use::Call(m, word), Some((_, at))) => word == at && leads(m),
                        _ => false,
                    })
                })
            };
            let rows: BTreeSet<u32> = match &family {
                Some(family) => family.iter().flat_map(|c| self.users(c)).collect(),
                None => {
                    let loader = index.users.iter().filter(|(c, _)| c.starts_with(LOADER));
                    loader.flat_map(|(_, rows)| rows.iter().copied()).collect()
                }
            };
            for row in rows {
                let parsed = self.parsed(row)?;
                for (method, refs) in parsed.class.methods.iter().zip(&parsed.refs) {
                    if !refs.calls.iter().any(leads) {
                        continue;
                    }
                    let node = (parsed.class.name.clone(), method.key.clone());
                    let types = match &sink {
                        Some(_) => types.clone(),
                        None => asked_types(&parsed.class, method),
                    };
                    let uses = |parameters: &[usize], origin: &dyn Fn(Origin) -> bool| {
                        flow::uses(&parsed.class, method, parameters, origin, &in_launch)
                    };
                    let mut known = false;
                    for text in &refs.texts {
                        if hits(uses(&[], &|o| matches!(o, Origin::Text(t) if t == text))) {
                            let by = found.by_stage.entry(text.clone()).or_default();
                            join(by, &node, &types);
                            known = true;
                        }
                    }
                    let outside = self.called_from_outside(&node)?;
                    for word in (0..method.locals).filter(|n| flow::arrives(method, *n).is_some()) {
                        if hits(uses(&[word], &|_| false)) {
                            known = true;
                            if outside {
                                join(&mut found.any, &node, &types);
                            }
                            if seen.insert((node.clone(), word, types.clone())) {
                                work.push((Some((node.clone(), word)), types.clone()));
                            }
                        }
                    }
                    // Neither shows how the name gets there, or data can be it as well.
                    let data = |o: Origin| !matches!(o, Origin::Text(_));
                    // What a handle does not hold itself, its caller gives.
                    let handed = refs.handed.iter().any(leads) && refs.direct.iter().any(leads);
                    if !known || hits(uses(&[], &data)) || handed {
                        join(&mut found.any, &node, &types);
                    }
                }
            }
        }
        Ok(found)
    }

    /// The methods that read field `field` of `class`.
    fn readers(&mut self, class: &str, field: &str) -> Found<BTreeSet<Node>> {
        let mut readers = BTreeSet::new();
        for owner in self.family(class) {
            let rows = self.users(&owner);
            self.methods(rows, &mut readers, &|r| {
                r.fields.iter().any(|m| m.key == *field && m.owner == owner)
            })?;
        }
        Ok(readers)
    }

    /// Fabric makes an object of an entrypoint class, and Mixin one of a config plugin. What
    /// asks Fabric for the entrypoints of a stage may make them early.
    fn launched(&mut self, class: &str, made: bool, found: &mut BTreeSet<Node>) -> Found<()> {
        let metadata = &self.index.metadata;
        let stages = metadata.stages.get(class);
        if stages.is_some() || metadata.plugins.contains(class) {
            found.insert((class.to_owned(), "<init>()V".to_owned()));
        }
        for stage in stages.into_iter().flatten() {
            found.extend(self.askers(stage, made.then_some(class))?);
        }
        Ok(())
    }

    /// Those of [`Search::askers`] whose class also calls `key` on an entrypoint.
    fn recallers(&mut self, key: &str) -> Found<BTreeSet<Node>> {
        let outer = |class: &str| class.split('$').next().unwrap_or_default().to_owned();
        let calls = |m: &Member| m.key == key && m.owner.starts_with(API);
        let mut found = BTreeSet::new();
        for stage in LOADER_STAGES {
            for node in self.askers(stage, None)? {
                let row = self.index.by_name[&node.0] as u32;
                let nest = self.index.rows.iter().zip(0u32..);
                let nest = nest.filter(|(row, _)| outer(&row.name) == outer(&node.0));
                let mut callers = BTreeSet::new();
                self.methods(nest.map(|(_, row)| row).chain([row]), &mut callers, &|r| {
                    r.calls.iter().any(calls)
                })?;
                if !callers.is_empty() {
                    found.insert(node);
                }
            }
        }
        Ok(found)
    }

    fn access(&mut self, node: &Node) -> Found<u16> {
        let row = self.index.by_name.get(&node.0).copied();
        let row = row.ok_or_else(|| format!("{} is not in the launch", node.0))?;
        let parsed = self.parsed(row as u32)?;
        let method = parsed.class.methods.iter().find(|m| m.key == node.1);
        Ok(method.map_or(0, |m| m.access))
    }

    /// Whether code outside the launch may call `node` through a supertype.
    fn called_from_outside(&mut self, node: &Node) -> Found<bool> {
        if node.1.starts_with('<') || self.access(node)? & (STATIC | PRIVATE) != 0 {
            return Ok(false);
        }
        Ok(matches!(
            node.1.as_str(),
            "toString()Ljava/lang/String;"
                | "hashCode()I"
                | "equals(Ljava/lang/Object;)Z"
                | "clone()Ljava/lang/Object;"
                | "finalize()V"
        ) || self.index.supers(&node.0).1)
    }

    /// Every method one of which must run before `node` can.
    fn callers(&mut self, node: &Node) -> Found<BTreeSet<Node>> {
        let (class, key) = node;
        let mut found = BTreeSet::new();
        if key == ENTRY {
            // Fabric Loader.
        } else if key == ANNOTATIONS {
            // Read from the class, which an object of it gives too.
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut found, &|r| r.news.contains(&class))?;
                self.made_by_name(&class, &mut found)?;
                self.launched(&class, true, &mut found)?;
            }
        } else if key == "<clinit>()V" {
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut found, &|r| r.touches.contains(&class))?;
                self.launched(&class, false, &mut found)?;
            }
            self.literals(class, &mut found)?;
        } else if key.starts_with("<init>") {
            let member = Member {
                owner: class.clone(),
                key: key.clone(),
            };
            let rows = self.users(class);
            self.methods(rows, &mut found, &|r| r.calls.contains(&member))?;
            self.made_by_name(class, &mut found)?;
            self.launched(class, true, &mut found)?;
        } else if !self.in_mixin(class) && self.called_from_outside(node)? {
            let once = INITIALIZERS.contains(&key.as_str());
            let mut made = BTreeSet::new();
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut made, &|r| r.news.contains(&class))?;
                self.made_by_name(&class, &mut made)?;
                if !once {
                    self.launched(&class, true, &mut found)?;
                } else if self.index.metadata.stages.contains_key(&class) {
                    found.insert((class, ENTRY.to_owned()));
                }
            }
            if once {
                // Fabric calls an entrypoint once. A class that asks for entrypoints may again.
                made.extend(self.recallers(key)?);
            }
            found.extend(made);
        } else {
            self.literals(class, &mut found)?;
            for owner in self.family(class) {
                let rows = self.users(&owner);
                let named = |m: &Member| m.key == *key && m.owner == owner;
                self.methods(rows, &mut found, &|r| r.calls.iter().any(named))?;
            }
        }
        Ok(found)
    }

    fn in_mixin(&self, class: &str) -> bool {
        self.index.row(class).is_some_and(|row| row.mixin.is_some())
    }

    /// Where a Mixin's method goes. Mixin puts one without an annotation in the place of a target's
    /// method of its name and type. Only a method that cannot meet one is called like any other: a
    /// `@Unique` one, a lambda body, and a name with a `$` in it, which no method of the game has.
    fn woven(&mut self, node: &Node) -> Found<Woven> {
        if node.1 == ANNOTATIONS {
            return Ok(Woven::Into(Vec::new()));
        }
        let row = self.index.by_name[&node.0];
        let parsed = self.parsed(row as u32)?;
        let method = parsed.class.methods.iter().find(|m| m.key == node.1);
        let Some(method) = method.filter(|_| !node.1.starts_with('<')) else {
            return Ok(Woven::Into(vec![node.1.clone()]));
        };
        let name = node.1.split('(').next().unwrap_or_default();
        Ok(match &method.woven {
            Some(methods) => Woven::Into(methods.clone()),
            None if method.unique || name.find('$').is_some_and(|at| at > 0) => Woven::Own,
            None => Woven::Into(vec![node.1.clone()]),
        })
    }

    /// The types in the launch a member of `class` can be named through.
    fn family(&self, class: &str) -> BTreeSet<String> {
        let mut family = self.index.supers(class).0;
        family.extend(self.index.subtypes(class));
        family
    }

    /// The entrypoints and plugins that lead to a method naming `name`, or why that is not known.
    fn roots(&mut self, name: &str) -> Found<Roots> {
        let naming = self.naming(name)?;
        let mut work = VecDeque::from_iter(naming.keys().cloned());
        if work.is_empty() {
            return Err(format!("no constant names {name}"));
        }
        // Each method with the one it leads to.
        let mut seen: HashMap<Node, Option<Node>> =
            work.iter().map(|node| (node.clone(), None)).collect();
        let way = |seen: &HashMap<Node, Option<Node>>, node: &Node| {
            let mut text = String::new();
            let mut at = Some(node);
            let mut using = None;
            while let Some((class, key)) = at {
                using = naming.get(&(class.clone(), key.clone()));
                let method = key.split('(').next().unwrap_or_default();
                text += &format!("{class}.{method} > ");
                at = seen
                    .get(&(class.clone(), key.clone()))
                    .and_then(Option::as_ref);
            }
            format!("{text}{name} through {}", using.map_or("?", String::as_str))
        };
        let mut roots = Roots::default();
        while let Some(node) = work.pop_front() {
            let class = node.0.as_str();
            let metadata = &self.index.metadata;
            let row = self.index.row(class);
            if let Some(targets) = row.and_then(|row| row.mixin.as_deref()) {
                if !metadata.applies(class, targets, self.reach.server) {
                    continue;
                }
                if let Woven::Into(methods) = self.woven(&node)? {
                    let into = methods.join(" ");
                    let way = way(&seen, &node);
                    return Err(format!("may be skipped: {way} into {targets:?} {into}"));
                }
            }
            if self.reach.entries.contains(class) {
                roots.insert(class.to_owned());
            } else if metadata.stages.get(class).is_some_and(|stages| {
                let other = if self.reach.server {
                    "client"
                } else {
                    "server"
                };
                stages
                    .iter()
                    .any(|stage| LOADER_STAGES.contains(&stage.as_str()) && stage != other)
            }) {
                return Err(format!("does not run here: {}", way(&seen, &node)));
            }
            if metadata.plugins.contains(class) {
                roots.insert(PLUGIN.to_owned());
            }
            for caller in self.callers(&node)? {
                if !seen.contains_key(&caller) {
                    seen.insert(caller.clone(), Some(node.clone()));
                    work.push_back(caller);
                }
            }
            if seen.len() > METHODS {
                return Err(format!("too much code leads to {name}"));
            }
        }
        Ok(roots)
    }

    /// The methods that hold a constant from which the file's name can come, each with the use
    /// that is not followed.
    fn naming(&mut self, name: &str) -> Found<BTreeMap<Node, String>> {
        let pieces = pieces(name);
        let rows: BTreeSet<u32> = pieces
            .iter()
            .flat_map(|piece| self.index.rows_with(hash(1, piece)))
            .collect();
        // A part with a `/` after it is all of a name.
        let full = name.to_lowercase();
        let holds = |text: &str| {
            parts(text).any(|(part, open)| {
                if open {
                    pieces.contains(&part)
                } else {
                    part == full
                }
            })
        };
        let mut found = BTreeMap::new();
        for row in rows {
            let parsed = self.parsed(row)?;
            for (method, refs) in parsed.class.methods.iter().zip(&parsed.refs) {
                if refs.texts.iter().any(|text| holds(text))
                    && let Some(using) = self.may_name(&parsed.class, method, &holds)?
                {
                    found.insert((parsed.class.name.clone(), method.key.clone()), using);
                }
            }
            let class = &parsed.class;
            if class.notes.iter().any(|text| holds(text)) {
                let node = (class.name.clone(), ANNOTATIONS.to_owned());
                found.insert(node, "an annotation".into());
            }
            // A constant field is read as a field only where the compiler did not copy its text.
            for (field, _) in class.constants.iter().filter(|(_, text)| holds(text)) {
                let readers = self.readers(&class.name, field)?;
                found.extend(readers.into_iter().map(|n| (n, "a constant field".into())));
            }
        }
        Ok(found)
    }

    /// The use that is not followed, a file call among them, a text `holds` accepts in `method` can
    /// end in.
    fn may_name(
        &mut self,
        class: &Class,
        method: &Method,
        holds: &dyn Fn(&str) -> bool,
    ) -> Found<Option<String>> {
        let index = self.index;
        let in_launch = |class: &str| index.by_name.contains_key(class);
        let node = (class.name.clone(), method.key.clone());
        let origin = |o: Origin| matches!(o, Origin::Text(text) if holds(text));
        let Some(uses) = flow::uses(class, method, &[], &origin, &in_launch) else {
            return Ok(Some("code that is not followed".into()));
        };
        let mut seen = HashSet::new();
        let mut work = Vec::new();
        if let Some(using) = self.follow(&node, uses, &mut seen, &mut work)? {
            return Ok(Some(using));
        }
        while let Some(value) = work.pop() {
            if seen.len() > VALUES {
                return Ok(Some("too many values".into()));
            }
            let places: Vec<(Arc<Parsed>, usize, Vec<usize>)> = match &value {
                Value::Parameter(node, word) => {
                    let missing = || Some(format!("{}.{}", node.0, node.1));
                    let Some(row) = index.by_name.get(&node.0) else {
                        return Ok(missing());
                    };
                    let parsed = self.parsed(*row as u32)?;
                    let at = parsed.class.methods.iter().position(|m| m.key == node.1);
                    let Some(at) = at else { return Ok(missing()) };
                    if flow::arrives(&parsed.class.methods[at], *word).is_none() {
                        return Ok(missing());
                    }
                    vec![(parsed, at, vec![*word])]
                }
                Value::Answer(node) => {
                    let keeps = flow::keeps(&node.1);
                    if !keeps && self.called_from_outside(node)? {
                        return Ok(Some(format!("the answer of {}.{}", node.0, node.1)));
                    }
                    let mut places = Vec::new();
                    for owner in self.family(&node.0) {
                        for row in self.users(&owner) {
                            let parsed = self.parsed(row)?;
                            for (at, refs) in parsed.refs.iter().enumerate() {
                                if refs
                                    .calls
                                    .iter()
                                    .any(|m| m.key == node.1 && m.owner == owner)
                                {
                                    places.push((Arc::clone(&parsed), at, Vec::new()));
                                }
                            }
                        }
                    }
                    // A call may name a supertype the launch does not have.
                    let rows: BTreeSet<u32> = index.rows_with(hash(2, &node.1)).collect();
                    for row in rows {
                        let parsed = self.parsed(row)?;
                        for (at, refs) in parsed.refs.iter().enumerate() {
                            let outside = |m: &Member| m.key == node.1 && !in_launch(&m.owner);
                            if refs.calls.iter().any(outside) {
                                places.push((Arc::clone(&parsed), at, Vec::new()));
                            }
                        }
                    }
                    // A method handle's answer goes to whoever calls the handle.
                    if places.iter().any(|(parsed, _, _)| {
                        parsed.class.bootstraps.iter().any(|row| {
                            row.args
                                .iter()
                                .any(|a| matches!(a, BootstrapArg::Handle(_, m) if m.key == node.1))
                        })
                    }) {
                        return Ok(Some(format!("a handle of {}.{}", node.0, node.1)));
                    }
                    places
                }
                Value::Field(field) => {
                    let mut places = Vec::new();
                    for owner in self.family(&field.owner) {
                        for row in self.users(&owner) {
                            let parsed = self.parsed(row)?;
                            for at in 0..parsed.class.methods.len() {
                                places.push((Arc::clone(&parsed), at, Vec::new()));
                            }
                        }
                    }
                    places
                }
            };
            let family = match &value {
                Value::Answer(node) => self.family(&node.0),
                Value::Field(field) => self.family(&field.owner),
                Value::Parameter(..) => BTreeSet::new(),
            };
            for (parsed, at, parameters) in places {
                let method = &parsed.class.methods[at];
                let origin = |o: Origin| match (&value, o) {
                    (Value::Answer(node), Origin::Call(m)) => {
                        m.key == node.1 && (family.contains(&m.owner) || !in_launch(&m.owner))
                    }
                    (Value::Field(field), Origin::Field(m)) => {
                        m.key == field.key && family.contains(&m.owner)
                    }
                    _ => false,
                };
                let Some(uses) =
                    flow::uses(&parsed.class, method, &parameters, &origin, &in_launch)
                else {
                    return Ok(Some("code that is not followed".into()));
                };
                let node = (parsed.class.name.clone(), method.key.clone());
                if let Some(using) = self.follow(&node, uses, &mut seen, &mut work)? {
                    return Ok(Some(using));
                }
            }
        }
        Ok(None)
    }

    /// Queue where `uses` in `node` take the value. Answers the one that is not followed.
    fn follow(
        &mut self,
        node: &Node,
        uses: BTreeSet<Use>,
        seen: &mut HashSet<Value>,
        work: &mut Vec<Value>,
    ) -> Found<Option<String>> {
        for one in uses {
            let mut values = Vec::new();
            match one {
                Use::Unknown(using) => return Ok(Some(using)),
                Use::Stage => {}
                Use::Return => values.push(Value::Answer(node.clone())),
                Use::Field(field) => {
                    if self.index.row(&field.owner).is_none() {
                        return Ok(Some(field.to_string()));
                    }
                    values.push(Value::Field(field));
                }
                Use::Shared(member, word) => {
                    for class in &self.index.collections {
                        values.extend(self.body(class, &member, word)?);
                    }
                }
                Use::Call(member, word) => {
                    // Every body the call can reach. One the launch does not have is not followed.
                    for class in self.family(&member.owner) {
                        values.extend(self.body(&class, &member, word)?);
                    }
                    // A lambda's object may stand behind an interface of the launch.
                    let row = self.index.by_name.get(&member.owner).copied();
                    let interface = match row {
                        Some(row) => self.parsed(row as u32)?.class.access & INTERFACE != 0,
                        None => true,
                    };
                    if values.is_empty() || (interface && self.lambda_of(&member.owner)?) {
                        return Ok(Some(member.to_string()));
                    }
                }
            }
            for value in values {
                if seen.insert(value.clone()) {
                    work.push(value);
                }
            }
        }
        Ok(None)
    }

    /// The parameter `class`'s own body of `member` takes word `word` in, if it has one.
    fn body(&mut self, class: &str, member: &Member, word: usize) -> Found<Option<Value>> {
        let Some(row) = self.index.by_name.get(class).copied() else {
            return Ok(None);
        };
        let parsed = self.parsed(row as u32)?;
        let body = parsed.class.methods.iter().find(|m| m.key == member.key);
        let node = || (class.to_owned(), member.key.clone());
        Ok(body
            .filter(|m| !m.code.is_empty())
            .map(|_| Value::Parameter(node(), word)))
    }

    /// Whether a class of the launch makes a lambda of `interface`.
    fn lambda_of(&mut self, interface: &str) -> Found<bool> {
        for class in self.index.subtypes(interface) {
            for row in self.users(&class) {
                let parsed = self.parsed(row)?;
                if parsed
                    .refs
                    .iter()
                    .any(|r| r.news.contains(&format!("<lambda>{class}")))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// The types `method` asks Fabric Loader for, if each is a class constant right before the question
/// and nothing jumps in between.
fn asked_types(class: &Class, method: &Method) -> Types {
    let mut types = BTreeSet::new();
    let code = &method.code;
    let (mut at, mut last) = (0, None);
    let (mut asked, mut jumps) = (Vec::new(), Vec::new());
    while at < code.len() {
        let n = length(code, at)?;
        let operand = || u16::from_be_bytes([code[at + 1], code[at + 2]]);
        let mut constant = None;
        match code[at] {
            0x12 => constant = class.class_name(code[at + 1].into()),
            0x13 => constant = class.class_name(operand()),
            0x99..=0xa8 | 0xc6 | 0xc7 => {
                jumps.push(at.checked_add_signed((operand() as i16).into())?);
            }
            // A switch, or a wide jump.
            0xaa | 0xab | 0xc8 | 0xc9 => return None,
            0xb6..=0xb9 if flow::asks_for_stage(&class.member(operand())?.0) => {
                // `invokeEntrypoints` has one more argument after the type.
                types.insert(last?);
                asked.push(at);
            }
            _ => {}
        }
        last = constant.map(str::to_owned);
        at += n;
    }
    (!asked.iter().any(|at| jumps.contains(at))).then_some(types)
}

fn refs(class: &Class, method: &Method) -> Option<Refs> {
    let mut found = Refs::default();
    let code = &method.code;
    let mut at = 0;
    while at < code.len() {
        let n = length(code, at)?;
        let operand = || u16::from_be_bytes([code[at + 1], code[at + 2]]);
        match code[at] {
            op @ (0x12 | 0x13) => {
                let i = if op == 0x12 {
                    code[at + 1].into()
                } else {
                    operand()
                };
                if let Some(text) = class.text(i) {
                    found.texts.insert(text.to_owned());
                } else if let Some(name) = class.class_name(i) {
                    found.literals.insert(name.to_owned());
                }
            }
            op @ 0xb2..=0xb9 => {
                let member = class.member(operand())?.0;
                if matches!(op, 0xb2 | 0xb3 | 0xb8) {
                    found.touches.insert(member.owner.clone());
                }
                if op >= 0xb6 {
                    found.direct.insert(member.clone());
                    found.calls.insert(member);
                } else {
                    found.fields.insert(member);
                }
            }
            0xbb => {
                let name = class.class_name(operand())?;
                found.news.insert(name.to_owned());
                found.touches.insert(name.to_owned());
            }
            0xba => {
                let (row, ty) = class.dynamic(operand())?;
                // The type of the object a lambda expression makes.
                if let Some(made) = ty.rsplit(")L").next().and_then(|t| t.strip_suffix(';')) {
                    found.news.insert(format!("<lambda>{made}"));
                }
                for arg in &row.args {
                    match arg {
                        BootstrapArg::Handle(kind, member) => {
                            found.touches.insert(member.owner.clone());
                            if *kind == 8 {
                                found.news.insert(member.owner.clone());
                            }
                            if *kind >= 5 {
                                found.calls.insert(member.clone());
                                found.handed.insert(member.clone());
                            }
                        }
                        BootstrapArg::Text(text) => {
                            found.texts.insert(text.clone());
                        }
                        BootstrapArg::Other => {}
                    }
                }
            }
            _ => {}
        }
        at += n;
    }
    Some(found)
}

#[cfg(test)]
mod tests;
