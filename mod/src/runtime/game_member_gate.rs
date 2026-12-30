//! One question in front of every answer a model gives for a game member: may a selected Mixin,
//! class tweaker, or reflective/bytecode store have changed it?
//!
//! A model answers a game member as 26.3's own code does. A selected Mixin may change the member,
//! what it calls, a field it reads, or the method a virtual call selects; a class tweaker or
//! reflective/`VarHandle`/`Lookup`/`Unsafe` store may mutate a field it reads. Every member passes
//! through this gate by default before any model runs, and a model's own rule can only refuse
//! more.
//!
//! # Fail-closed rules (walker-closed-3)
//!
//! `game_member_runs_26_3.tsv` (`tools/generate_game_member_runs.py`, from Mojang's 26.3 jars)
//! binds itself to a game version and input jar SHA-256 digests. A member is answered only when
//! ALL of these hold:
//!
//! * the runtime `game_version` equals the table's version (`"26.3"`), and any declared
//!   `game_jar_sha256` matches one of the table's jar digests;
//! * the member has a complete row in the table (not absent and not `u` "left out");
//! * every Mixin on every class reached by the row is certain (`!selection.is_uncertain`) and read;
//!   an uncertain Mixin is treated as both applied and not applied (the member counts);
//! * no Mixin on a reached class has code in, or in place of, the method or initializer
//!   (`Role::Injector`, `Role::Overwrite`, `Role::Merged`, `Role::Accessor`, `Role::Invoker`,
//!   `Role::Initializer`, `Role::StaticInitializer`). Only a pure-reading `@Inject` at known
//!   injection points (`only_reads`), or an `initializer_safe` `<init>`/`<clinit>` initializer
//!   touching only its own added fields, is allowed through;
//! * for a virtual call (`v`), no Mixin on any class in the slot's cone OR any ancestor of a class
//!   in the cone (including sibling interfaces) may supply/modify the method;
//! * nothing stores a field that is read (`f`, `g`, `s`, `t`): no Mixin member on the owner or a
//!   subclass, and no class in [`crate::runtime::FieldScan`] (direct bytecode stores on open fields, or
//!   reflective/`VarHandle`/`Lookup`/`Atomic*FieldUpdater`/`Unsafe` stores on ANY field including
//!   final instance fields);
//! * no Mixin is on a library class that is called (`x`).
use crate::runtime::game_mixin_gate::SelectedMixin;
use crate::runtime::game_mixin_gate::{bounded, initializer_safe, may_run_in, plain_inject};
use crate::runtime::helper_mixins::{BUILD_PINS, pinned};
use crate::runtime::host_ids::RESOURCE_KEY;
use crate::runtime::host_registry::MAPPED_REGISTRY;
use crate::runtime::mixin_handlers::{MemberSummary, Point, Role};
use crate::runtime::voxel_shape_gate::is_shape_class;
use crate::runtime::{GameMixins, MethodRef, Selection, StdHost, Value};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";

pub(crate) const TABLE: &str = crate::runtime::vendored_game_member_runs_26_3_tsv::VENDORED_DATA;

/// The table, parsed. Classes, words and nodes are sorted, so each is found by bisection.
struct Runs {
    version: &'static str,
    client_jar: &'static str,
    server_jar: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    external: Vec<&'static str>,
    classes: Vec<Class>,
    words: Vec<&'static str>,
    intrusive_first: Vec<(u32, u32)>,
    nodes: Vec<Node>,
    edges: Vec<u32>,
}

struct Class {
    name: String,
    /// Its superclass and interfaces.
    above: Vec<u32>,
    /// The table has a row for each of its members of an asked name.
    rooted: bool,
    interface: bool,
}

struct Node {
    kind: u8,
    class: u32,
    name: u32,
    descriptor: u32,
    edges: std::ops::Range<u32>,
}

impl Node {
    /// The letter the node is sorted under.
    fn sorted(&self) -> u8 {
        match self.kind {
            b'g' => b'f',
            b't' => b's',
            kind => kind,
        }
    }
}

fn runs() -> &'static Runs {
    static RUNS: OnceLock<Runs> = OnceLock::new();
    RUNS.get_or_init(|| parse(TABLE).expect("the generated member table is well formed"))
}

/// Whether `jar_sha256` matches the table's digest for `side` (`"CLIENT"` or `"SERVER"`).
/// `None` (no jar digest proven for this launch) and cross-side digests return `false`.
pub(crate) fn jar_matches_side(side: &str, jar_sha256: Option<&str>) -> bool {
    let Some(digest) = jar_sha256 else {
        return false;
    };
    let runs = runs();
    match side {
        "CLIENT" => digest == runs.client_jar,
        "SERVER" => digest == runs.server_jar,
        _ => false,
    }
}

#[cfg(test)]
pub(crate) fn server_jar_sha256() -> &'static str {
    runs().server_jar
}

#[cfg(test)]
pub(crate) fn external_allowlist() -> &'static [&'static str] {
    &runs().external
}

fn parse(table: &'static str) -> Option<Runs> {
    let mut lines = table.lines().filter(|line| !line.starts_with('#'));
    let version = lines.next()?.strip_prefix("version ")?.trim();
    if version.is_empty() {
        return None;
    }
    let client_jar = lines.next()?.strip_prefix("client_jar ")?.trim();
    let server_jar = lines.next()?.strip_prefix("server_jar ")?.trim();
    if client_jar.is_empty() || server_jar.is_empty() {
        return None;
    }
    let count = |lines: &mut dyn Iterator<Item = &'static str>, what: &str| {
        let line = lines.next()?;
        line.strip_prefix(what)?.trim().parse::<usize>().ok()
    };
    let external_count = count(&mut lines, "external")?;
    let mut external = Vec::with_capacity(external_count);
    for _ in 0..external_count {
        let entry = lines.next()?.trim();
        if !entry.contains('#') || !entry.contains('(') {
            return None;
        }
        external.push(entry);
    }
    let mut classes: Vec<Class> = Vec::new();
    for _ in 0..count(&mut lines, "classes")? {
        let mut parts = lines.next()?.split(' ');
        let shared: usize = parts.next()?.parse().ok()?;
        let suffix = parts.next()?;
        let above = parts.next()?;
        let rooted = above.ends_with('*');
        let above = above.trim_end_matches('*');
        let interface = above.ends_with('i');
        let above = above.trim_end_matches('i');
        let last = classes.last().map_or("", |class| class.name.as_str());
        classes.push(Class {
            name: format!("{}{suffix}", last.get(..shared)?),
            above: match above {
                "x" | "" => Vec::new(),
                above => above
                    .split(',')
                    .map(|i| i.parse().ok())
                    .collect::<Option<_>>()?,
            },
            rooted,
            interface,
        });
    }
    let words = count(&mut lines, "words")?;
    let words: Vec<&str> = lines.by_ref().take(words).collect();
    let intrusive_count = count(&mut lines, "intrusive_first")?;
    let mut intrusive_first = Vec::with_capacity(intrusive_count);
    for _ in 0..intrusive_count {
        let mut parts = lines.next()?.split(' ');
        let class: u32 = parts.next()?.parse().ok()?;
        let desc: u32 = parts.next()?.parse().ok()?;
        let field: u32 = parts.next()?.parse().ok()?;
        if (class as usize) >= classes.len()
            || (desc as usize) >= words.len()
            || (field as usize) >= words.len()
        {
            return None;
        }
        intrusive_first.push((class, desc));
    }
    let total = count(&mut lines, "nodes")?;
    let (mut nodes, mut edges) = (Vec::with_capacity(total), Vec::new());
    for line in lines {
        let mut parts = line.get(1..)?.split(' ').map(|n| n.parse::<u32>().ok());
        let (class, name, descriptor) = (parts.next()??, parts.next()??, parts.next()??);
        let start = edges.len() as u32;
        for edge in parts {
            edges.push(edge.filter(|&edge| (edge as usize) < total)?);
        }
        nodes.push(Node {
            kind: *line.as_bytes().first()?,
            class,
            name,
            descriptor,
            edges: start..edges.len() as u32,
        });
    }
    let whole = nodes.len() == total
        && nodes.iter().all(|n| {
            (n.class as usize) < classes.len()
                && (n.name as usize) < words.len()
                && (n.descriptor as usize) < words.len()
        });
    whole.then_some(Runs {
        version,
        client_jar,
        server_jar,
        external,
        classes,
        words,
        intrusive_first,
        nodes,
        edges,
    })
}

impl Runs {
    fn class(&self, name: &str) -> Option<u32> {
        let at = self.classes.binary_search_by(|c| c.name.as_str().cmp(name));
        at.ok().map(|at| at as u32)
    }

    fn word(&self, text: &str) -> Option<u32> {
        self.words.binary_search(&text).ok().map(|at| at as u32)
    }

    fn node(&self, kind: u8, class: u32, name: u32, descriptor: u32) -> Option<u32> {
        let key = (kind, class, name, descriptor);
        self.nodes
            .binary_search_by_key(&key, |n| (n.sorted(), n.class, n.name, n.descriptor))
            .ok()
            .map(|at| at as u32)
    }

    fn name(&self, class: u32) -> &str {
        &self.classes[class as usize].name
    }

    /// The class and everything it extends or implements in the game.
    fn ancestors(&self, class: u32) -> BTreeSet<u32> {
        let (mut out, mut todo) = (BTreeSet::new(), vec![class]);
        while let Some(class) = todo.pop() {
            if out.insert(class) {
                todo.extend(&self.classes[class as usize].above);
            }
        }
        out
    }

    /// The rows that answer `m`: its own class's, else the nearest above it, on every way up.
    fn roots(&self, m: &MethodRef) -> Result<Vec<u32>, &'static str> {
        const NONE: &str = "the member table has no row for it";
        let start = self
            .class(&m.owner)
            .ok_or("the member table has no such class")?;
        if !self.classes[start as usize].rooted {
            return Err("the member table does not list the class's members");
        }
        let (name, descriptor) = self
            .word(&m.name)
            .zip(self.word(&m.descriptor))
            .ok_or(NONE)?;
        let kinds: &[u8] = if m.descriptor.starts_with('(') {
            b"vm"
        } else {
            b"sf"
        };
        let (mut out, mut seen) = (Vec::new(), HashSet::from([start]));
        let mut todo = VecDeque::from([start]);
        while let Some(class) = todo.pop_front() {
            if self.node(b'u', class, name, descriptor).is_some() {
                return Err("the member table leaves it out");
            }
            let row = kinds
                .iter()
                .find_map(|&kind| self.node(kind, class, name, descriptor));
            match row {
                Some(row) => out.push(row),
                None => todo.extend(
                    self.classes[class as usize]
                        .above
                        .iter()
                        .filter(|&&above| seen.insert(above)),
                ),
            }
        }
        if out.is_empty() { Err(NONE) } else { Ok(out) }
    }

    /// Whether the class whose ancestors these are has a body for the slot from a class above it,
    /// or of its own. No interface that a Mixin adds then changes the method the call selects.
    fn slot_has_body(&self, slot: &Node, ancestors: &BTreeSet<u32>) -> bool {
        if matches!(
            self.words[slot.name as usize],
            "equals" | "hashCode" | "toString"
        ) {
            // `Object`'s. No interface may have a default of one.
            return true;
        }
        let edges = slot.edges.start as usize..slot.edges.end as usize;
        self.edges[edges].iter().any(|&edge| {
            let node = &self.nodes[edge as usize];
            node.name == slot.name
                && node.descriptor == slot.descriptor
                && ancestors.contains(&node.class)
                && !self.classes[node.class as usize].interface
        })
    }

    /// Whether `class` is an interface that declares the slot's method.
    fn interface_declares(&self, slot: &Node, class: u32) -> bool {
        let edges = slot.edges.start as usize..slot.edges.end as usize;
        self.classes[class as usize].interface
            && self.edges[edges].iter().any(|&edge| {
                let node = &self.nodes[edge as usize];
                (node.class, node.name, node.descriptor) == (class, slot.name, slot.descriptor)
            })
    }

    /// Every class `c` in the table whose ancestors include `root` (the subtype cone), plus all
    /// ancestors of every class in that cone (including sibling interfaces of subclasses).
    fn cone_ancestors(&self, root: u32) -> BTreeSet<u32> {
        let mut out = self.ancestors(root);
        for c in 0..self.classes.len() as u32 {
            let anc = self.ancestors(c);
            if anc.contains(&root) {
                out.extend(anc);
            }
        }
        out
    }

    fn is_intrusive_first(&self, owner: &str, descriptor: &str) -> bool {
        let Some(class) = self.class(owner) else {
            return false;
        };
        let Some(desc) = self.word(descriptor) else {
            return false;
        };
        self.intrusive_first.binary_search(&(class, desc)).is_ok()
    }

    fn text(&self, node: &Node) -> String {
        let (name, descriptor) = (
            self.words[node.name as usize],
            self.words[node.descriptor as usize],
        );
        let separator = if descriptor.starts_with('(') { "" } else { ":" };
        format!("{}.{name}{separator}{descriptor}", self.name(node.class))
    }
}

/// The class `name` and all it extends or implements, by the table. `None`: it does not know the
/// class.
pub(crate) fn game_ancestors(name: &str) -> Option<Vec<&'static str>> {
    let runs = runs();
    let class = runs.class(name)?;
    Some(
        runs.ancestors(class)
            .into_iter()
            .map(|c| runs.name(c))
            .collect(),
    )
}

/// Every field of the table that some class may store (final or non-final, instance or static),
/// as `owner#name:descriptor`: for [`crate::runtime::FieldScan`].
pub fn storable_fields() -> impl Iterator<Item = String> {
    let runs = runs();
    runs.nodes
        .iter()
        .filter(|node| matches!(node.kind, b'f' | b'g' | b's' | b't'))
        .map(|node| {
            let (name, descriptor) = (node.name as usize, node.descriptor as usize);
            let (name, descriptor) = (runs.words[name], runs.words[descriptor]);
            format!("{}#{name}:{descriptor}", runs.name(node.class))
        })
}

/// Whether `owner` is a class of the game itself. Its other `com/mojang` packages are libraries.
pub(crate) fn game_class(owner: &str) -> bool {
    [
        "net/minecraft/",
        "com/mojang/blaze3d/",
        "com/mojang/math/",
        "com/mojang/renderpearl/",
        "com/mojang/realmsclient/",
    ]
    .iter()
    .any(|package| owner.starts_with(package))
}

/// What one selection has been asked so far. The selection never changes once it is installed.
#[derive(Debug, Default)]
pub(crate) struct Asked(Mutex<Answers>);

#[derive(Debug, Default)]
struct Answers {
    members: HashMap<MethodRef, bool>,
    nodes: HashMap<u32, Verdict>,
    /// Each target of a Mixin the table knows, with its ancestors.
    targets: Option<Vec<(u32, BTreeSet<u32>)>>,
}

/// `Registry.register` and `registerForHolder`, as far as `MappedRegistry` runs them.
fn registration(root: &MethodRef) -> bool {
    matches!(root.name.as_str(), "register" | "registerForHolder")
        && matches!(
            root.owner.as_str(),
            crate::runtime::entity_builder::REGISTRY | MAPPED_REGISTRY
        )
}

/// Whether `m`, on `class`, is a certain, read-in-full pin (`helper_mixins.rs`, [`BUILD_PINS`])
/// that preserves value and object identity:
///
/// * `ResourceKey`: keys are interned as before and equal ones are one object;
/// * `MappedRegistry`, for a registration only: what it returns and what it stores.
///
/// `Identifier` is intentionally excluded (B-W6): C2ME's `MixinIdentifier` caches `toString()`
/// and ModernFix's `MixinIdentifier` deduplicates `namespace`/`path`, changing `String` `==`
/// identity relative to vanilla. Uncertain Mixins are never waived.
fn read_in_full(selection: &Selection, class: &str, m: &SelectedMixin, asked: Asker) -> bool {
    if selection.is_uncertain(class, &m.summary.mixin) {
        return false;
    }
    (class == RESOURCE_KEY || asked == Asker::Registration && class == MAPPED_REGISTRY)
        && pinned(BUILD_PINS, selection, class, &m.summary).is_some()
}

/// The two kinds of member for which more is known of some classes than for the rest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asker {
    Any,
    /// [`registration`].
    Registration,
    /// A shape call whose answer was compared with the real game's under the pinned shape Mixins
    /// (`voxel_shape_gate.rs`, which decides about those by itself).
    Shape,
}

impl Asker {
    fn of(root: &MethodRef) -> Self {
        if registration(root) {
            Self::Registration
        } else if crate::runtime::voxel_shape_gate::compared_call(root) {
            Self::Shape
        } else {
            Self::Any
        }
    }

    /// Whether a verdict on `class` is for this kind of member only.
    fn own_verdict(self, class: &str) -> bool {
        match self {
            Self::Any => false,
            Self::Registration => class == MAPPED_REGISTRY,
            Self::Shape => is_shape_class(class),
        }
    }
}

/// Whether every injection point of `member` is a known point that Mixin places deterministically.
/// An empty point list, `Point::Other`, `Point::Invoke(None)`, or `Point::Field(None)` fails closed.
fn known_points(member: &MemberSummary) -> bool {
    !member.points.is_empty()
        && member.points.iter().all(|point| {
            matches!(
                point,
                Point::Head
                    | Point::Tail
                    | Point::Return
                    | Point::Invoke(Some(_))
                    | Point::Field(Some(_))
            )
        })
}

/// An injector whose handler is at known points and leaves the method, its fields and every mod as
/// they were (no writes, no stops, non-cancellable `@Inject`).
fn only_reads(member: &MemberSummary) -> bool {
    matches!(&member.role, Role::Injector(kind) if plain_inject(member, kind))
        && known_points(member)
        && bounded(member).is_some_and(|effects| effects.writes.is_empty())
}

/// Whether `member` may have code in `owner.name(descriptor)`, its class's initializers included.
/// Every unknown role or writing `@Inject` handler counts (no `leaves_arguments` or `<clinit>`
/// `TAIL`/`RETURN` waivers).
fn runs_in(m: &SelectedMixin, member: &MemberSummary, owner: &str, name: &str, desc: &str) -> bool {
    match member.role {
        Role::Shadow => false,
        Role::Initializer => name == "<init>" && !initializer_safe(&m.summary, member),
        Role::StaticInitializer => name == "<clinit>" && !initializer_safe(&m.summary, member),
        Role::Overwrite => may_run_in(member, owner, name, desc),
        Role::Injector(_) => may_run_in(member, owner, name, desc) && !only_reads(member),
        Role::Merged | Role::Accessor | Role::Invoker => may_run_in(member, owner, name, desc),
    }
}

/// A field a row asks about.
struct Field<'a> {
    name: &'a str,
    descriptor: &'a str,
    fixed: bool,
    /// Whether any class may store it by bytecode: it is not final, or a class tweaker opens it.
    open: bool,
}

/// Why `m` may store `field` of a class it is on, or below when the field is open.
fn stores(m: &SelectedMixin, field: &Field) -> Option<String> {
    let s = &*m.summary;
    let named =
        |(n, d): &(String, String)| n == field.name && (d.is_empty() || d == field.descriptor);
    if s.opaque.is_some() {
        return Some("it was not read".into());
    }
    if s.mutable.iter().any(named) {
        return Some("it takes final off".into());
    }
    if s.added_fields.iter().any(named) {
        return Some("it adds a field of that name".into());
    }
    let is_array = field.descriptor.starts_with('[');
    let written = |member: &MemberSummary| member.walked.may_write(field.name, field.descriptor);
    s.members
        .iter()
        .find(|member| match member.role {
            Role::Accessor => {
                (is_array || member.descriptor.ends_with(")V"))
                    && (member.selectors.iter()).any(|sel| sel.may_select(field.name))
            }
            // Any non-read-only Mixin member on the owner of an array-typed field can obtain
            // the array via @Shadow or direct access and mutate its elements without putfield/putstatic.
            _ if is_array => {
                !matches!(member.role, Role::Shadow | Role::Accessor)
                    && !only_reads(member)
                    && !matches!(
                        member.role,
                        Role::Initializer | Role::StaticInitializer
                            if initializer_safe(s, member)
                    )
            }
            _ if field.open => written(member),
            // The JVM lets a final field be stored by the instructions of its class's own
            // initializer of the same kind, and by no method that one calls.
            Role::Initializer | Role::StaticInitializer => {
                field.fixed == (member.role == Role::StaticInitializer)
                    && (member.puts.as_ref()).is_none_or(|puts| puts.iter().any(named))
            }
            _ => false,
        })
        .map(crate::runtime::game_mixin_gate::describe)
}

/// Why `member`, which has code in what is asked, may change it; `None` when that depends on a
/// static field, which `unless` then holds.
fn excuse(
    m: &SelectedMixin,
    member: &MemberSummary,
    why: String,
    unless: &mut Vec<((String, String, String), String)>,
) -> Option<String> {
    let needed = crate::runtime::game_mixin_gate::needed_static;
    match member.guard.clone().or_else(|| needed(m, member)) {
        Some(field) => unless.push((field, why)),
        None => return Some(why),
    }
    None
}

/// What one node says.
#[derive(Clone, Debug, Default)]
struct Verdict {
    /// Why a Mixin may change it.
    blocked: Option<String>,
    /// The static fields (owner, name, descriptor) a value must come from for some handler here
    /// to do anything ([`MemberSummary::guard`]), with what that handler is.
    unless: Vec<((String, String, String), String)>,
}

impl StdHost {
    /// Whether a model may answer the game member `m` in this launch (module docs). True for a
    /// member of no game class. Any game member queried while `game_mixins` is `Absent` or
    /// `Pending` counts (`Absent` means unknown, never "no Mixins").
    pub fn admits_game_member(&self, m: &MethodRef) -> bool {
        let m = self.inherited_members.get(m).unwrap_or(m);
        if !m.owner.starts_with("net/minecraft/") && !m.owner.starts_with("com/mojang/") {
            return true;
        }
        let runs = runs();
        if !jar_matches_side(
            self.environment_type.as_str(),
            self.game_jar_sha256.as_deref(),
        ) {
            return false;
        }
        let selection = match self.game_mixins() {
            GameMixins::Absent | GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        if self.game_version.as_deref() != Some(runs.version) {
            return false;
        }
        if !selection.covers(&[]) {
            return false;
        }
        let asked = &selection.asked.0;
        if let Ok(answers) = asked.lock()
            && let Some(&answer) = answers.members.get(m)
        {
            return answer;
        }
        let blocker = self.member_blocker(selection, m);
        if let Some(why) = &blocker {
            selection.note(&format!("{}.{}{}", m.owner, m.name, m.descriptor), why);
        }
        if let Ok(mut answers) = asked.lock() {
            answers.members.insert(m.clone(), blocker.is_none());
        }
        blocker.is_none()
    }

    /// [`Self::admits_game_member`] for a call on `receiver`. A method that the game inherits from
    /// the JDK or a library (`Object.hashCode`, `Iterable.iterator`) is the receiver's own class's.
    pub fn admits_game_call(&self, m: &MethodRef, receiver: Option<&Value>) -> bool {
        let m = self.inherited_members.get(m).unwrap_or(m);
        if !self.admits_game_member(m) {
            return false;
        }
        let Some(Value::Host(handle)) = receiver else {
            return true;
        };
        if m.name.starts_with('<') {
            return true;
        }
        if !self.admits_maker(handle.key()) {
            return false;
        }
        // `Object.getClass()` is `final native` in the JDK (cannot be overridden by any game class
        // or Mixin); `admits_maker` above already verified the handle's producer.
        if game_class(&m.owner)
            || !m.descriptor.starts_with('(')
            || (m.owner == "java/lang/Object"
                && m.name == "getClass"
                && m.descriptor == "()Ljava/lang/Class;")
        {
            return true;
        }
        crate::runtime::game_text::classes_with_text(handle)
            .into_iter()
            .all(|class| {
                self.admits_game_member(&MethodRef {
                    owner: class.into(),
                    ..m.clone()
                })
            })
    }

    /// Whether the vanilla block or item of this handle was made with what 26.3's `Blocks` or
    /// `Items` passes. Covers both `game/item/` and `client/item/`.
    fn admits_maker(&self, key: &str) -> bool {
        const ITEMS: &str = "net/minecraft/world/item/Items";
        let kinds = [
            (
                "game/block/",
                BLOCKS,
                "Lnet/minecraft/world/level/block/Block;",
            ),
            (
                "game/block-state/",
                BLOCKS,
                "Lnet/minecraft/world/level/block/Block;",
            ),
            (
                "game/default-block-state/",
                BLOCKS,
                "Lnet/minecraft/world/level/block/Block;",
            ),
            ("game/item/", ITEMS, "Lnet/minecraft/world/item/Item;"),
            ("client/item/", ITEMS, "Lnet/minecraft/world/item/Item;"),
        ];
        let Some((id, owner, descriptor)) = kinds
            .iter()
            .find_map(|&(kind, owner, ty)| Some((key.strip_prefix(kind)?, owner, ty)))
        else {
            return true;
        };
        let id = id.split('[').next().unwrap_or(id);
        let Some(path) = id.strip_prefix("minecraft:") else {
            return true;
        };
        let field = if owner == BLOCKS {
            crate::runtime::vanilla_blocks::id_field(id).map(str::to_owned)
        } else {
            Some(path.to_ascii_uppercase())
        };
        let Some(name) = field else {
            return false;
        };
        self.admits_game_member(&MethodRef {
            owner: owner.into(),
            name,
            descriptor: descriptor.into(),
        })
    }

    /// The same for a member that a mod class inherits from the first of `above` to have it.
    /// Fails closed if any game parent has a `u` row or is missing/incomplete in the table, or if
    /// any `com/mojang/*` library parent is blocked by a Mixin.
    pub(crate) fn admits_inherited_member(&self, above: &[String], m: &MethodRef) -> bool {
        if !jar_matches_side(
            self.environment_type.as_str(),
            self.game_jar_sha256.as_deref(),
        ) {
            return false;
        }
        match self.game_mixins() {
            GameMixins::Absent | GameMixins::Pending => return false,
            GameMixins::Selected(_) => {}
        }
        if self.game_version.as_deref() != Some(runs().version) {
            return false;
        }
        let mut saw_game = false;
        let mut resolved_game = false;
        for class in above {
            if game_class(class) {
                saw_game = true;
                let candidate = MethodRef {
                    owner: class.clone(),
                    ..m.clone()
                };
                match runs().roots(&candidate) {
                    Ok(_) => {
                        if !self.admits_game_member(&candidate) {
                            return false;
                        }
                        resolved_game = true;
                    }
                    // Class is rooted (`*`) and genuinely does not declare this member: continue up.
                    Err("the member table has no row for it") => {}
                    // Left out (`u`), missing class, or non-rooted class: fail closed.
                    Err(_) => return false,
                }
            } else if class.starts_with("com/mojang/") && self.library_blocker(class).is_some() {
                return false;
            }
        }
        !saw_game || resolved_game
    }

    /// Say that `member` names, by a class that inherits it, the member `declaration`.
    pub fn name_inherited_member(&mut self, member: MethodRef, declaration: &MethodRef) {
        let declaration = self
            .inherited_members
            .get(declaration)
            .unwrap_or(declaration);
        let declaration = declaration.clone();
        std::sync::Arc::make_mut(&mut self.inherited_members).insert(member, declaration);
    }

    /// Why a selected Mixin may change what `m` answers.
    fn member_blocker(&self, selection: &Selection, m: &MethodRef) -> Option<String> {
        if !game_class(&m.owner) {
            // A library's: 26.3's jars do not say what it runs, so the class must be as it is.
            return self.library_blocker(&m.owner);
        }
        let runs = runs();
        let roots = match runs.roots(m) {
            Ok(roots) => roots,
            Err(why) => return Some(why.into()),
        };
        let asker = Asker::of(m);
        // A static field was made from what its class's initializer says, and from nothing a
        // caller passes. So what is reached through one is walked last, and only there do the
        // static fields reached say what a handler is given.
        let mut seen: HashSet<u32> = roots.iter().copied().collect();
        let (mut todo, mut made): (VecDeque<u32>, VecDeque<u32>) = (roots.into(), VecDeque::new());
        let mut unless = Vec::new();
        while let Some((at, called)) = (todo.pop_front().map(|at| (at, true)))
            .or_else(|| made.pop_front().map(|at| (at, false)))
        {
            let node = &runs.nodes[at as usize];
            if called && matches!(node.kind, b's' | b't') {
                made.push_back(at);
                continue;
            }
            let verdict = self.node_verdict(selection, runs, at, asker);
            let guarded = called.then(|| verdict.unless.first().map(|(_, why)| why.clone()));
            if let Some(why) = verdict.blocked.or(guarded.flatten()) {
                return Some(format!("{}: {why}", runs.text(node)));
            }
            unless.extend(verdict.unless);
            let next = if called { &mut todo } else { &mut made };
            for &edge in &runs.edges[node.edges.start as usize..node.edges.end as usize] {
                if seen.insert(edge) {
                    next.push_back(edge);
                }
            }
        }
        unless
            .into_iter()
            .find_map(|((owner, name, descriptor), why)| {
                let given = seen.iter().any(|&at| {
                    let node = &runs.nodes[at as usize];
                    matches!(node.kind, b's' | b't')
                        && runs.name(node.class) == owner
                        && runs.words[node.name as usize] == name
                        && runs.words[node.descriptor as usize] == descriptor
                });
                given.then(|| format!("{owner}.{name}: {why}"))
            })
    }

    fn library_blocker(&self, owner: &str) -> Option<String> {
        self.member_toucher(owner, &|_| Some("it is on the library class".into()))
    }

    fn node_verdict(&self, selection: &Selection, runs: &Runs, at: u32, asker: Asker) -> Verdict {
        let kept = !asker.own_verdict(runs.name(runs.nodes[at as usize].class));
        let asked = &selection.asked.0;
        if kept
            && let Ok(answers) = asked.lock()
            && let Some(answer) = answers.nodes.get(&at)
        {
            return answer.clone();
        }
        let mut answer = Verdict::default();
        answer.blocked = self.judge_node(selection, runs, at, asker, &mut answer.unless);
        if kept && let Ok(mut answers) = asked.lock() {
            answers.nodes.insert(at, answer.clone());
        }
        answer
    }

    fn judge_node(
        &self,
        selection: &Selection,
        runs: &Runs,
        at: u32,
        asker: Asker,
        unless: &mut Vec<((String, String, String), String)>,
    ) -> Option<String> {
        let unless = std::cell::RefCell::new(unless);
        let node = &runs.nodes[at as usize];
        let owner = runs.name(node.class);
        let name = runs.words[node.name as usize];
        let descriptor = runs.words[node.descriptor as usize];
        let read = |class: &str, m: &SelectedMixin| {
            !selection.is_uncertain(class, &m.summary.mixin)
                && (read_in_full(selection, class, m, asker)
                    || asker == Asker::Shape && self.shape_mixin_proven(class, &m.summary.mixin))
        };
        let runs_there = |class: &str| {
            self.member_toucher(class, &|m| {
                if read(class, m) {
                    return None;
                }
                m.summary
                    .members
                    .iter()
                    .filter(|member| runs_in(m, member, class, name, descriptor))
                    .find_map(|member| {
                        let why = crate::runtime::game_mixin_gate::describe(member);
                        excuse(m, member, why, &mut unless.borrow_mut())
                    })
            })
        };
        match node.kind {
            b'u' => Some("the member table leaves it out".into()),
            b'x' => self.library_blocker(owner),
            b'm' | b'a' => runs_there(owner),
            b'v' => {
                // B3(d): a class tweaker marking the class or resolved method `extendable` allows
                // mod subclasses to override the virtual dispatch target.
                if selection.class_extendable(owner)
                    || runs
                        .ancestors(node.class)
                        .into_iter()
                        .any(|anc| selection.method_extendable(runs.name(anc), name, descriptor))
                {
                    return Some("a class tweaker makes it extendable".into());
                }
                let Some(targets) = targets(selection, runs) else {
                    return Some("target cache lock poisoned".into());
                };
                let cone_ancestors = runs.cone_ancestors(node.class);
                targets.iter().find_map(|(target, ancestors)| {
                    let below = ancestors.contains(&node.class);
                    if !below && !cone_ancestors.contains(target) {
                        return None;
                    }
                    let class = runs.name(*target);
                    runs_there(class)
                        .or_else(|| {
                            // A method that an interface has of its own hides one from above it.
                            let kept = runs.slot_has_body(node, ancestors)
                                || runs.interface_declares(node, *target);
                            (below && !kept)
                                .then(|| {
                                    let above: Vec<&str> =
                                        ancestors.iter().map(|&c| runs.name(c)).collect();
                                    self.member_toucher(class, &|m| {
                                        let brought = &m.summary.brought;
                                        let new = brought
                                            .unread
                                            .iter()
                                            .find(|i| !above.contains(&i.as_str()));
                                        let named = (name.to_owned(), descriptor.to_owned());
                                        let hides = brought.methods.contains(&named);
                                        if read(class, m) || new.is_none() && !hides {
                                            return None;
                                        }
                                        let added = new.or(m.summary.interfaces.first())?;
                                        Some(format!("it adds {added}"))
                                    })
                                })
                                .flatten()
                        })
                        .map(|why| format!("on {class}, {why}"))
                })
            }
            b'f' | b'g' | b's' | b't' => {
                let fixed = matches!(node.kind, b's' | b't');
                let final_ = matches!(node.kind, b'f' | b's');
                let open = !final_ || selection.opens(owner, name, descriptor);
                // Consult FieldScan for ALL fields (including final instance fields `b'f'` and
                // final static fields `b's'`): reflection / VarHandle / Lookup / Unsafe can mutate
                // final fields without any class tweaker.
                if selection.stored(owner, name, descriptor, open) {
                    return Some("a class of the launch may store it".into());
                }
                let stored = |class: &str| {
                    self.member_toucher(class, &|m| {
                        if read(class, m) {
                            return None;
                        }
                        let field = Field {
                            name,
                            descriptor,
                            fixed,
                            open,
                        };
                        stores(m, &field)
                    })
                };
                if let Some(why) = stored(owner) {
                    return Some(why);
                }
                if (open || descriptor.starts_with('[')) && !fixed {
                    // A Mixin below may store what its target inherits.
                    let Some(targets) = targets(selection, runs) else {
                        return Some("target cache lock poisoned".into());
                    };
                    let below = targets.iter().find_map(|(target, above)| {
                        (*target != node.class && above.contains(&node.class))
                            .then(|| stored(runs.name(*target)))
                            .flatten()
                    });
                    if below.is_some() {
                        return below;
                    }
                }
                if !fixed {
                    return None;
                }
                // What makes a static field's value is the class's initializer: every role
                // (including StaticInitializer, Overwrite, Injector, Merged, Accessor, Invoker)
                // with no `TAIL`/`RETURN` waiver and no `game_static_exact` bypass.
                let made_unless = std::cell::RefCell::new(Vec::new());
                let made = self.member_toucher(owner, &|m| {
                    if read(owner, m) {
                        return None;
                    }
                    m.summary
                        .members
                        .iter()
                        .filter(|member| runs_in(m, member, owner, "<clinit>", "()V"))
                        .find_map(|member| {
                            let why = crate::runtime::game_mixin_gate::describe(member);
                            excuse(m, member, why, &mut made_unless.borrow_mut())
                        })
                });
                let made_unless = made_unless.into_inner();
                if made.is_none() && made_unless.is_empty() {
                    return None;
                }
                unless.borrow_mut().extend(made_unless);
                made
            }
            _ => Some("an unknown kind of row".into()),
        }
    }

    /// B2: whether 26.3's generated table and the launch's settled Mixin selection prove that
    /// calling `member` post-freeze unconditionally throws `IllegalStateException("Registry is already frozen")`
    /// via `BuiltInRegistries.*.createIntrusiveHolder(this)` before any argument dereference,
    /// branch, or other exception. When NOT proven (e.g. `GameEvent`, `Block` where null
    /// `Properties` throws NPE first, during `preLaunch`, unknown jar/version, or a Mixin on the
    /// constructor chain or registry), returns `false` so the bridge counts instead of guessing.
    pub fn proves_post_freeze_intrusive_throw(&self, member: &MethodRef) -> bool {
        if member.name != "<init>" || self.before_bootstrap() {
            return false;
        }
        let runs = runs();
        if self.game_version.as_deref() != Some(runs.version)
            || !jar_matches_side(
                self.environment_type.as_str(),
                self.game_jar_sha256.as_deref(),
            )
            || !runs.is_intrusive_first(&member.owner, &member.descriptor)
        {
            return false;
        }
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        if !selection.covers(&[]) {
            return false;
        }
        // Check every class in the constructor's superclass chain (from `member.owner` up through
        // the intrusive-holder base class): no Mixin may touch `<init>` or `<clinit>` or be uncertain.
        let ancestors = runs
            .class(&member.owner)
            .map(|c| runs.ancestors(c))
            .unwrap_or_default();
        let chain_classes = if ancestors.is_empty() {
            vec![member.owner.as_str()]
        } else {
            ancestors.into_iter().map(|c| runs.name(c)).collect()
        };
        for class in chain_classes {
            if self
                .member_toucher(class, &|m| {
                    m.summary
                        .members
                        .iter()
                        .find(|mem| {
                            runs_in(m, mem, class, "<init>", &member.descriptor)
                                || runs_in(m, mem, class, "<clinit>", "()V")
                                || matches!(mem.role, Role::Initializer | Role::StaticInitializer)
                                    && !initializer_safe(&m.summary, mem)
                        })
                        .map(crate::runtime::game_mixin_gate::describe)
                })
                .is_some()
            {
                return false;
            }
        }
        // Also ensure no Mixin hooks MappedRegistry.createIntrusiveHolder / validateWrite (other
        // than Fabric's read-in-full registration pin) or BuiltInRegistries.<clinit>.
        if self
            .member_toucher("net/minecraft/core/registries/BuiltInRegistries", &|m| {
                m.summary
                    .members
                    .iter()
                    .find(|mem| {
                        runs_in(
                            m,
                            mem,
                            "net/minecraft/core/registries/BuiltInRegistries",
                            "<clinit>",
                            "()V",
                        )
                    })
                    .map(crate::runtime::game_mixin_gate::describe)
            })
            .is_some()
        {
            return false;
        }
        if self
            .member_toucher(MAPPED_REGISTRY, &|m| {
                if read_in_full(selection, MAPPED_REGISTRY, m, Asker::Registration) {
                    return None;
                }
                m.summary
                    .members
                    .iter()
                    .find(|mem| {
                        runs_in(
                            m,
                            mem,
                            MAPPED_REGISTRY,
                            "createIntrusiveHolder",
                            "(Ljava/lang/Object;)Lnet/minecraft/core/Holder$Reference;",
                        ) || runs_in(m, mem, MAPPED_REGISTRY, "validateWrite", "()V")
                    })
                    .map(crate::runtime::game_mixin_gate::describe)
            })
            .is_some()
        {
            return false;
        }
        true
    }

    /// Why a Mixin that may be on `class` touches what is asked, or why that is not known.
    /// Any uncertain Mixin on `class` (selection could not decide whether it applies) is treated
    /// as both applied and not applied, so it always counts.
    fn member_toucher(
        &self,
        class: &str,
        touches: &dyn Fn(&SelectedMixin) -> Option<String>,
    ) -> Option<String> {
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return Some("no settled selection".into());
        };
        if !selection.complete(class) {
            return Some("a Mixin on it may be unknown".into());
        }
        let mut mixins = selection.on(class).iter();
        mixins.find_map(|m| {
            if selection.is_uncertain(class, &m.summary.mixin) {
                return Some(format!("{}: selection is uncertain", m.summary.mixin));
            }
            selection.chain_blocker(m, touches, 8)
        })
    }
}

/// Every class a Mixin of the launch may be on, as far as the table knows it. Returns `None` if
/// the cache mutex is poisoned (caller fails closed).
fn targets(selection: &Selection, runs: &Runs) -> Option<Vec<(u32, BTreeSet<u32>)>> {
    let mut answers = selection.asked.0.lock().ok()?;
    Some(
        answers
            .targets
            .get_or_insert_with(|| {
                let mut targets: Vec<u32> = selection
                    .type_targets()
                    .filter_map(|target| runs.class(target))
                    .collect();
                targets.sort_unstable();
                targets.dedup();
                let ancestors = |&class: &u32| (class, runs.ancestors(class));
                targets.iter().map(ancestors).collect()
            })
            .clone(),
    )
}

#[cfg(test)]
#[path = "game_member_gate_tests.rs"]
mod tests;
