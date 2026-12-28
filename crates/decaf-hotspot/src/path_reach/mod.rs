//! Which config paths code that did not run can have touched (docs/hotspot/sandbox.md, "Paths
//! the root mark spares").
//!
//! A counted call, or a Mixin handler the launch did not run, leaves the whole file tree unknown:
//! nobody knows what the skipped code did to it. Most config files belong to one mod, though, and
//! only code that names a file can change it. For a path below `config` this module finds the code
//! that can put its name together and everything that can lead there. When none of that is code
//! Decaf skips, the file is still what the launch itself made of it until the entrypoint that
//! leads there starts, and after that until the next piece of skipped code.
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
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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
/// The stages Fabric Loader itself runs.
const LOADER_STAGES: [&str; 4] = ["preLaunch", "main", "client", "server"];

/// The entrypoints and config plugins that lead to a name.
type Roots = BTreeSet<String>;
const PLUGIN: &str = "<config plugin>";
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
    /// Paths a counted call changed in a way nobody knows. An empty text is every path.
    changed: BTreeSet<String>,
    /// Directories a counted call may have made, with those above them.
    made: BTreeSet<String>,
    asked: BTreeMap<String, String>,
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
        state.current = Some(String::new());
        state.skipped += u64::from(!returned);
    }

    /// Every path asked about, with the reason it is known or not.
    pub fn report(&self) -> BTreeMap<String, String> {
        self.lock().asked.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn known(&self, state: &mut State, path: &str) -> Result<(), String> {
        let names = path.strip_prefix(CONFIG).filter(|rest| !rest.is_empty());
        let names = names.ok_or("not below config")?;
        if state.changed.iter().any(|changed| {
            changed.is_empty()
                || std::path::Path::new(path).starts_with(changed)
                || std::path::Path::new(changed).starts_with(path)
        }) {
            return Err("a counted call may have changed it".into());
        }
        let made = |made: &String| std::path::Path::new(made).starts_with(path);
        if state.made.iter().any(made) {
            return Err("a counted call may have made it".into());
        }
        for name in names.split('/') {
            let roots = self.roots(state, name)?;
            let first = roots
                .iter()
                .filter_map(|root| match root.as_str() {
                    PLUGIN => Some(0),
                    root => state.started.get(root).copied(),
                })
                .min();
            let current = state.current.as_deref().unwrap_or(PLUGIN);
            if !roots.contains(current) {
                return Err(format!("{current} is not known to lead to {name}"));
            }
            if first != Some(state.skipped) {
                return Err(format!("code was skipped after {name} was first in reach"));
            }
        }
        Ok(())
    }

    fn roots(&self, state: &mut State, name: &str) -> Result<Roots, String> {
        if let Some(found) = state.names.get(name) {
            return found.clone();
        }
        let index = state
            .index
            .get_or_insert_with(|| Index::read(&self.jars).map(Arc::new))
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
        let mut state = self.lock();
        let answer = self.known(&mut state, path);
        let spared = answer.is_ok();
        let text = answer.err().unwrap_or_else(|| "known".into());
        // The first refusal says more than a later one.
        let row = state.asked.entry(path.to_owned()).or_default();
        if row.is_empty() || row == "known" {
            *row = text;
        }
        spared
    }

    fn note_skipped(&self) {
        self.lock().skipped += 1;
    }

    fn note_changed(&self, paths: &[String]) {
        let mut state = self.lock();
        if paths.is_empty() {
            state.changed.insert(String::new());
        }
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
    mixin: bool,
}

/// What a class's jar says about it outside its bytes.
#[derive(Default)]
struct Metadata {
    /// Entrypoint class to its stages.
    stages: HashMap<String, BTreeSet<String>>,
    /// Service provider to the interfaces it is listed under.
    services: HashMap<String, BTreeSet<String>>,
    plugins: HashSet<String>,
    /// Mixins listed for the client only, and those listed for the server or both sides.
    client_mixins: HashSet<String>,
    mixins: HashSet<String>,
    /// Every other text of `fabric.mod.json`, where a class may be named for a library.
    named: HashSet<String>,
}

/// Every class of the launch, without its code.
struct Index {
    jars: Vec<PathBuf>,
    rows: Vec<Row>,
    by_name: HashMap<String, usize>,
    /// Class name to the rows that name it, and to its direct subtypes.
    users: HashMap<String, Vec<u32>>,
    children: HashMap<String, Vec<String>>,
    /// Hash of a constant text, or of a part of it a path can hold, to the rows with it.
    texts: Vec<(u64, u32)>,
    metadata: Metadata,
}

fn hash(kind: u8, text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (kind, text).hash(&mut hasher);
    hasher.finish()
}

/// The parts of a constant that can stand alone in a path. `\u{1}` marks an operand of a string
/// concatenation.
fn parts(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(['/', '\\', '\u{1}'])
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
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
    fn read(jars: &[PathBuf]) -> Option<Self> {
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
            texts: Vec::new(),
            metadata: Metadata::default(),
        };
        let mut named = Vec::new();
        for (jar, one) in read.into_iter().enumerate() {
            let (classes, metadata) = one?;
            index.metadata.join(metadata);
            for (entry, class) in classes {
                let row = u32::try_from(index.rows.len()).ok()?;
                for text in &class.texts {
                    index.texts.push((hash(0, text), row));
                    for part in parts(text) {
                        index.texts.push((hash(1, &part), row));
                    }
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
                if index.by_name.contains_key(&class) {
                    index.users.entry(class).or_default().push(row as u32);
                }
            }
        }
        index.texts.sort_unstable();
        index.texts.dedup();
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
                && !name.contains('/');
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
        for (class, services) in other.services {
            self.services.entry(class).or_default().extend(services);
        }
        self.plugins.extend(other.plugins);
        self.client_mixins.extend(other.client_mixins);
        self.mixins.extend(other.mixins);
        self.named.extend(other.named);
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
        let Ok(serde_json::Value::Object(json)) = serde_json::from_str(text) else {
            // A Mixin config that does not parse excuses none of its Mixins, but its plugin
            // must still not be taken for code nothing runs.
            for text in text.split('"') {
                self.named.insert(text.replace('.', "/"));
            }
            return;
        };
        if name == "fabric.mod.json" {
            for (key, value) in &json {
                if key != "entrypoints" {
                    self.name_all(value);
                    continue;
                }
                for (stage, entries) in value.as_object().into_iter().flatten() {
                    for entry in entries.as_array().into_iter().flatten() {
                        let text = entry.as_str().or_else(|| entry.get("value")?.as_str());
                        let class = text.unwrap_or_default().split("::").next();
                        self.stages
                            .entry(class.unwrap_or_default().replace('.', "/"))
                            .or_default()
                            .insert(stage.clone());
                    }
                }
            }
            return;
        }
        let Some(package) = json.get("package").and_then(|p| p.as_str()) else {
            return;
        };
        if let Some(plugin) = json.get("plugin").and_then(|p| p.as_str()) {
            self.plugins.insert(plugin.replace('.', "/"));
        }
        for key in ["client", "mixins", "server"] {
            let to = if key == "client" {
                &mut self.client_mixins
            } else {
                &mut self.mixins
            };
            for mixin in json
                .get(key)
                .and_then(|m| m.as_array())
                .into_iter()
                .flatten()
            {
                if let Some(mixin) = mixin.as_str() {
                    to.insert(format!("{package}.{mixin}").replace('.', "/"));
                }
            }
        }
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

impl<'a> Search<'a> {
    fn new(reach: &'a PathReach, index: &'a Index) -> Self {
        Self {
            reach,
            index,
            parsed: HashMap::new(),
            zips: HashMap::new(),
        }
    }

    fn parsed(&mut self, row: u32) -> Found<Arc<Parsed>> {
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
        self.methods(self.users(class), found, &|r| r.literals.contains(class))?;
        self.holders(&class.replace('/', "."), found)?;
        self.holders(class, found)
    }

    /// What can make an object of `class` exist, a `new` aside.
    fn made_by_name(&mut self, class: &str, found: &mut BTreeSet<Node>) -> Found<()> {
        self.literals(class, found)?;
        self.launched(class, found);
        let metadata = &self.index.metadata;
        for service in metadata.services.get(class).into_iter().flatten() {
            if self.index.row(service).is_none() {
                return Err(format!("a library's service file names {class}"));
            }
            self.literals(service, found)?;
        }
        for stage in metadata.stages.get(class).into_iter().flatten() {
            if !LOADER_STAGES.contains(&stage.as_str()) {
                self.holders(stage, found)?;
            }
        }
        if metadata.named.contains(class) {
            return Err(format!("mod metadata names {class}"));
        }
        Ok(())
    }

    /// Fabric makes an object of an entrypoint class, and Mixin one of a config plugin.
    fn launched(&self, class: &str, found: &mut BTreeSet<Node>) {
        let metadata = &self.index.metadata;
        if metadata.stages.contains_key(class) || metadata.plugins.contains(class) {
            found.insert((class.to_owned(), "<init>()V".to_owned()));
        }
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
        if key == ANNOTATIONS {
            // Read from the class, which an object of it gives too.
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut found, &|r| r.news.contains(&class))?;
                self.made_by_name(&class, &mut found)?;
            }
        } else if key == "<clinit>()V" {
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut found, &|r| r.touches.contains(&class))?;
                self.launched(&class, &mut found);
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
        } else if self.called_from_outside(node)? {
            for class in self.index.subtypes(class) {
                let rows = self.users(&class);
                self.methods(rows, &mut found, &|r| r.news.contains(&class))?;
                self.made_by_name(&class, &mut found)?;
            }
        } else {
            self.literals(class, &mut found)?;
            for owner in self.family(class) {
                let rows = self.users(&owner);
                self.methods(rows, &mut found, &|r| {
                    r.calls.iter().any(|m| m.key == *key && m.owner == owner)
                })?;
            }
        }
        Ok(found)
    }

    /// The types in the launch a member of `class` can be named through.
    fn family(&self, class: &str) -> BTreeSet<String> {
        let mut family = self.index.supers(class).0;
        family.extend(self.index.subtypes(class));
        family
    }

    /// The entrypoints and plugins that lead to a method naming `name`, or why that is not known.
    fn roots(&mut self, name: &str) -> Found<Roots> {
        let mut seen = self.naming(name)?;
        if seen.is_empty() {
            return Err(format!("no constant names {name}"));
        }
        let mut work: Vec<Node> = seen.iter().cloned().collect();
        let mut roots = Roots::new();
        while let Some(node) = work.pop() {
            let class = node.0.as_str();
            let metadata = &self.index.metadata;
            let row = self.index.row(class);
            if row.is_some_and(|row| row.mixin) {
                if self.reach.server
                    && metadata.client_mixins.contains(class)
                    && !metadata.mixins.contains(class)
                {
                    continue;
                }
                return Err(format!("{class} leads to {name}"));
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
                return Err(format!("{class} leads to {name} and does not run here"));
            }
            if metadata.plugins.contains(class) {
                roots.insert(PLUGIN.to_owned());
            }
            for caller in self.callers(&node)? {
                if seen.insert(caller.clone()) {
                    work.push(caller);
                }
            }
            if seen.len() > METHODS {
                return Err(format!("too much code leads to {name}"));
            }
        }
        Ok(roots)
    }

    /// The methods that hold a constant from which the file's name can come.
    fn naming(&mut self, name: &str) -> Found<BTreeSet<Node>> {
        let pieces = pieces(name);
        let rows: BTreeSet<u32> = pieces
            .iter()
            .flat_map(|piece| self.index.rows_with(hash(1, piece)))
            .collect();
        let holds = |text: &str| parts(text).any(|part| pieces.contains(&part));
        let mut found = BTreeSet::new();
        for row in rows {
            let parsed = self.parsed(row)?;
            for (method, refs) in parsed.class.methods.iter().zip(&parsed.refs) {
                if refs.texts.iter().any(|text| holds(text))
                    && self.may_name(&parsed.class, method, &holds)?
                {
                    found.insert((parsed.class.name.clone(), method.key.clone()));
                }
            }
            let class = &parsed.class;
            if class.notes.iter().any(|text| holds(text)) {
                found.insert((class.name.clone(), ANNOTATIONS.to_owned()));
            }
            // A constant field is read as a field only where the compiler did not copy its text.
            for (field, _) in class.constants.iter().filter(|(_, text)| holds(text)) {
                for owner in self.family(&class.name) {
                    let rows = self.users(&owner);
                    self.methods(rows, &mut found, &|r| {
                        r.fields.iter().any(|m| m.key == *field && m.owner == owner)
                    })?;
                }
            }
        }
        Ok(found)
    }

    /// Whether a text `holds` accepts in `method` can end in something that is not followed, a
    /// file call among them.
    fn may_name(
        &mut self,
        class: &Class,
        method: &Method,
        holds: &dyn Fn(&str) -> bool,
    ) -> Found<bool> {
        let index = self.index;
        let in_launch = |class: &str| index.by_name.contains_key(class);
        let node = (class.name.clone(), method.key.clone());
        let origin = |o: Origin| matches!(o, Origin::Text(text) if holds(text));
        let Some(uses) = flow::uses(class, method, &[], &origin, &in_launch) else {
            return Ok(true);
        };
        let mut seen = HashSet::new();
        let mut work = Vec::new();
        if !self.follow(&node, uses, &mut seen, &mut work)? {
            return Ok(true);
        }
        while let Some(value) = work.pop() {
            if seen.len() > VALUES {
                return Ok(true);
            }
            let places: Vec<(Arc<Parsed>, usize, Vec<usize>)> = match &value {
                Value::Parameter(node, word) => {
                    let Some(row) = index.by_name.get(&node.0) else {
                        return Ok(true);
                    };
                    let parsed = self.parsed(*row as u32)?;
                    let at = parsed.class.methods.iter().position(|m| m.key == node.1);
                    let Some(at) = at else { return Ok(true) };
                    if flow::arrives(&parsed.class.methods[at], *word).is_none() {
                        return Ok(true);
                    }
                    vec![(parsed, at, vec![*word])]
                }
                Value::Answer(node) => {
                    if self.called_from_outside(node)? {
                        return Ok(true);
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
                    // A method handle's answer goes to whoever calls the handle.
                    if places.iter().any(|(parsed, _, _)| {
                        parsed.class.bootstraps.iter().any(|row| {
                            row.args
                                .iter()
                                .any(|a| matches!(a, BootstrapArg::Handle(_, m) if m.key == node.1))
                        })
                    }) {
                        return Ok(true);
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
                        m.key == node.1 && family.contains(&m.owner)
                    }
                    (Value::Field(field), Origin::Field(m)) => {
                        m.key == field.key && family.contains(&m.owner)
                    }
                    _ => false,
                };
                let Some(uses) =
                    flow::uses(&parsed.class, method, &parameters, &origin, &in_launch)
                else {
                    return Ok(true);
                };
                let node = (parsed.class.name.clone(), method.key.clone());
                if !self.follow(&node, uses, &mut seen, &mut work)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Queue where `uses` in `node` take the value. `false` when one is not followed.
    fn follow(
        &mut self,
        node: &Node,
        uses: BTreeSet<Use>,
        seen: &mut HashSet<Value>,
        work: &mut Vec<Value>,
    ) -> Found<bool> {
        for one in uses {
            let mut values = Vec::new();
            match one {
                Use::Unknown => return Ok(false),
                Use::Return => values.push(Value::Answer(node.clone())),
                Use::Field(field) => {
                    if self.index.row(&field.owner).is_none() {
                        return Ok(false);
                    }
                    values.push(Value::Field(field));
                }
                Use::Call(member, word) => {
                    // Every body the call can reach. One the launch does not have is not followed.
                    for class in self.family(&member.owner) {
                        let Some(row) = self.index.by_name.get(&class).copied() else {
                            continue;
                        };
                        let parsed = self.parsed(row as u32)?;
                        let body = parsed.class.methods.iter().find(|m| m.key == member.key);
                        if body.is_some_and(|m| !m.code.is_empty()) {
                            values.push(Value::Parameter((class, member.key.clone()), word));
                        }
                    }
                    // A lambda's object may stand behind an interface of the launch.
                    let row = self.index.by_name.get(&member.owner).copied();
                    let interface = match row {
                        Some(row) => self.parsed(row as u32)?.class.access & INTERFACE != 0,
                        None => true,
                    };
                    if values.is_empty() || (interface && self.lambda_of(&member.owner)?) {
                        return Ok(false);
                    }
                }
            }
            for value in values {
                if seen.insert(value.clone()) {
                    work.push(value);
                }
            }
        }
        Ok(true)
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
