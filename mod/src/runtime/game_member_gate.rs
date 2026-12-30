//! One question in front of every answer a model gives for a game member: may a selected Mixin
//! have changed it?
//!
//! A model answers a game member as 26.3's own code does. A selected Mixin may change the member,
//! what it calls, a field it reads, or the method a virtual call selects. Rules for single models
//! are in `game_mixin_gate.rs` and beside the models; the review of `hotspot-fullpack-walker-closed`
//! found models without one (`SoundEvent.getRange`, the getters of `Identifier`,
//! `ResourceKey.create`). So the question is asked here for every member, by default, before any
//! model runs, and a model's own rule can only refuse more.
//!
//! # What is asked
//!
//! `game_member_runs_26_3.tsv` says what 26.3 runs to answer a member
//! (`tools/generate_game_member_runs.py`, from the game's own class files). The member is
//! answered when each of these holds for every node its row reaches:
//!
//! * no Mixin that may be on the class has code in, or in place of, the method: no injector,
//!   overwrite, merged method, accessor or invoker of its name ([`may_run_in`]). An injector that
//!   only reads (it cannot cancel, touches no local, returns, and writes no field) is let through.
//!   One that writes a mod's own field is not: a model runs no handler, so the mod would miss it;
//! * for a constructor that only made an object which is asked now, no Mixin changes what it was
//!   called with or ends it early (`a` rows, [`leaves_arguments`]). What the object holds is asked
//!   of its fields;
//! * for a virtual call, no Mixin gives a class below the named one a method that the call would
//!   then select, or an interface with such a method. An interface nobody read may have one;
//! * nothing stores a field that is read, but what 26.3 stores: no member of a Mixin on the class,
//!   and, for a field that is not final or that a class tweaker opens, no class of any mod
//!   ([`crate::runtime::FieldScan`]);
//! * no Mixin is on a library class that is called.
//!
//! For what a static field holds, an `@Inject` into the class's initializer that runs at its
//! return is let through too: the class has stored the field by then. What such a handler does to
//! the object in the field is no part of the field's answer.
//!
//! A handler that does nothing unless its argument is one static field ([`MemberSummary::guard`], or
//! a MixinExtras expression that needs it) changes what was made from that field alone. So it is let
//! through below a static field whose row does not reach the one it needs, and nowhere else: a
//! caller may pass anything.
//!
//! A row says what 26.3 does with an object, and not what a caller put in it. For a vanilla block or
//! item that is asked beside it: the static field of `Blocks` or `Items` that made it must be
//! admitted too ([`StdHost::admits_game_call`]).
//!
//! A member without a row, a row the table leaves out, a class the selection may not know whole,
//! a Mixin that was not read and a launch whose selection is pending all count. So a new name in
//! the table's source list, or a new model, can only make the gate refuse until the table is
//! written again.
//!
//! # What may stand in for the rule
//!
//! A shape call whose answers were compared with the real game's under the pinned shape Mixins is
//! not asked about those ([`Asker::Shape`]).
//!
//! [`read_in_full`]: the Mixins on two classes, and on `MappedRegistry` for a registration, whose
//! files were read whole and are pinned by their hash (`helper_mixins.rs`). A static field may also
//! pass by [`StdHost::game_static_exact`], which knows which calls of an initializer make it.
//!
//! # Where it is asked
//!
//! [`StdHost::admits_game_member`] is asked by `HostSession::dispatch`, by the interpreter's three
//! host calls, and by decaf-hotspot's bridge where a call enters and again where it is
//! dispatched (`bridge/member_gate.rs`).
//!
//! # What this does not see
//!
//! A method the table asks about without what it runs (`d`): one call deep below a class's
//! initializer, below a method other than a constructor that stores a field, and below a slot with
//! many overrides. A lambda that a constructor or an initializer makes is asked about, and not
//! followed. A member reached by reflection from inside the game is not an edge.
//!
//! What an unread handler does elsewhere when its method runs. A call that runs the method counts,
//! so what follows is the caller's of a counted call. But the game runs some methods at startup with
//! no call that a mod makes, and what a handler there does to an object is asked of no one.
use crate::runtime::game_mixin_gate::SelectedMixin;
use crate::runtime::game_mixin_gate::{bounded, initializer_safe, may_run_in, plain_inject};
use crate::runtime::helper_mixins::{BUILD_PINS, pinned};
use crate::runtime::host_ids::{IDENTIFIER, RESOURCE_KEY};
use crate::runtime::host_registry::MAPPED_REGISTRY;
use crate::runtime::mixin_handlers::{MemberSummary, Point, Role};
use crate::runtime::voxel_shape_gate::is_shape_class;
use crate::runtime::{GameMixins, MethodRef, Selection, StdHost, Value};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};

const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";

const TABLE: &str = crate::runtime::vendored_game_member_runs_26_3_tsv::VENDORED_DATA;

/// The table, parsed. Classes, words and nodes are sorted, so each is found by bisection.
struct Runs {
    classes: Vec<Class>,
    words: Vec<&'static str>,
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

fn parse(table: &'static str) -> Option<Runs> {
    let mut lines = table.lines().filter(|line| !line.starts_with('#'));
    let count = |lines: &mut dyn Iterator<Item = &'static str>, what: &str| {
        let line = lines.next()?;
        line.strip_prefix(what)?.trim().parse::<usize>().ok()
    };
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
        classes,
        words,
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

/// Every field of the table that some class may store, as `owner#name:descriptor`: for
/// [`crate::runtime::FieldScan`].
pub fn storable_fields() -> impl Iterator<Item = String> {
    let runs = runs();
    runs.nodes
        .iter()
        .filter(|node| matches!(node.kind, b'g' | b't'))
        .map(|node| {
            let (name, descriptor) = (node.name as usize, node.descriptor as usize);
            let (name, descriptor) = (runs.words[name], runs.words[descriptor]);
            format!("{}#{name}:{descriptor}", runs.name(node.class))
        })
}

/// Whether `owner` is a class of the game itself. Its other `com/mojang` packages are libraries.
fn game_class(owner: &str) -> bool {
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

/// Whether `m`, on `class`, is a file that was read whole and found to leave every method and
/// field of the class with an equal answer (`helper_mixins.rs`, [`BUILD_PINS`]):
///
/// * `Identifier`: a listed Mixin keeps the text of `toString`, adds a method of its own name, or
///   swaps the two strings for equal ones;
/// * `ResourceKey`: keys are kept for good, and equal ones are one object as before;
/// * `MappedRegistry`, for a registration only: what it returns and what it stores. What the
///   listeners of its handlers do is `fabric_registry.rs`' question ("Registration effects").
///   Lookups and `freeze` are not covered.
fn read_in_full(selection: &Selection, class: &str, m: &SelectedMixin, asked: Asker) -> bool {
    (matches!(class, IDENTIFIER | RESOURCE_KEY)
        || asked == Asker::Registration && class == MAPPED_REGISTRY)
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

/// An injector whose handler leaves the method, its fields and every mod as they were.
fn only_reads(member: &MemberSummary) -> bool {
    matches!(&member.role, Role::Injector(kind) if plain_inject(member, kind))
        && bounded(member).is_some_and(|effects| effects.writes.is_empty())
}

/// Whether `member` may have code in `owner.name(descriptor)`, its class's initializers included.
fn runs_in(m: &SelectedMixin, member: &MemberSummary, owner: &str, name: &str, desc: &str) -> bool {
    match member.role {
        Role::Initializer => name == "<init>" && !initializer_safe(&m.summary, member),
        Role::StaticInitializer => name == "<clinit>" && !initializer_safe(&m.summary, member),
        // Like a merged initializer, a handler in one may fill the fields its own Mixin adds.
        Role::Injector(ref kind)
            if matches!(name, "<init>" | "<clinit>") && plain_inject(member, kind) =>
        {
            may_run_in(member, owner, name, desc) && !initializer_safe(&m.summary, member)
        }
        _ => may_run_in(member, owner, name, desc) && !only_reads(member),
    }
}

/// Whether `member`, in a constructor, leaves what the constructor was called with, and lets it
/// store that. A handler that was not read may throw, but then there is no object to ask.
fn leaves_arguments(member: &MemberSummary) -> bool {
    match &member.role {
        Role::Initializer => true,
        Role::Injector(kind) => {
            plain_inject(member, kind) && !member.walked.read().is_ok_and(|e| e.stops)
        }
        _ => false,
    }
}

/// Whether the handler only runs once the method it is in has done all it does.
fn runs_after(member: &MemberSummary) -> bool {
    matches!(&member.role, Role::Injector(kind) if plain_inject(member, kind))
        && !member.points.is_empty()
        && (member.points.iter()).all(|point| matches!(point, Point::Return | Point::Tail))
}

/// A field a row asks about.
struct Field<'a> {
    name: &'a str,
    descriptor: &'a str,
    fixed: bool,
    /// Whether any class may store it: it is not final, or a class tweaker opens it.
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
    let written = |member: &MemberSummary| member.walked.may_write(field.name, field.descriptor);
    s.members
        .iter()
        .find(|member| match member.role {
            Role::Accessor => {
                member.descriptor.ends_with(")V")
                    && (member.selectors.iter()).any(|sel| sel.may_select(field.name))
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
    /// member of no game class, and for every one where no selection applies (`Absent`).
    pub fn admits_game_member(&self, m: &MethodRef) -> bool {
        let m = self.inherited_members.get(m).unwrap_or(m);
        if !m.owner.starts_with("net/minecraft/") && !m.owner.starts_with("com/mojang/") {
            return true;
        }
        let selection = match self.game_mixins() {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        if selection.type_targets().next().is_none() && selection.covers(&[]) {
            return true;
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
        if matches!(self.game_mixins(), GameMixins::Absent) || m.name.starts_with('<') {
            return true;
        }
        if !self.admits_maker(handle.key()) {
            return false;
        }
        if m.owner.starts_with("net/minecraft/") || !m.descriptor.starts_with('(') {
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
    /// `Items` passes. A row of its member asks what its constructor and its builder do, and
    /// cannot say what the class's initializer handed them.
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
        let member = |name: String| MethodRef {
            owner: owner.into(),
            name,
            descriptor: descriptor.into(),
        };
        match field.map(member) {
            Some(field) if runs().roots(&field).is_ok() => self.admits_game_member(&field),
            // One of a family that no field of its own holds.
            _ => {
                let initializer = |m: &SelectedMixin| {
                    let mut members = m.summary.members.iter();
                    members
                        .find(|member| {
                            runs_in(m, member, owner, "<clinit>", "()V") && !runs_after(member)
                        })
                        .map(crate::runtime::game_mixin_gate::describe)
                };
                self.member_toucher(owner, &initializer).is_none()
            }
        }
    }

    /// The same for a member that a mod class inherits from the first of `above` to have it.
    pub(crate) fn admits_inherited_member(&self, above: &[String], m: &MethodRef) -> bool {
        if matches!(self.game_mixins(), GameMixins::Absent) {
            return true;
        }
        let game: Vec<MethodRef> = above
            .iter()
            .filter(|class| game_class(class))
            .map(|class| MethodRef {
                owner: class.clone(),
                ..m.clone()
            })
            .collect();
        let known: Vec<&MethodRef> = game.iter().filter(|m| runs().roots(m).is_ok()).collect();
        game.is_empty() || !known.is_empty() && known.iter().all(|m| self.admits_game_member(m))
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
            read_in_full(selection, class, m, asker)
                || asker == Asker::Shape && self.shape_mixin_proven(class, &m.summary.mixin)
        };
        let runs_there = |class: &str, arguments: bool| {
            self.member_toucher(class, &|m| {
                if read(class, m) {
                    return None;
                }
                m.summary
                    .members
                    .iter()
                    .filter(|member| runs_in(m, member, class, name, descriptor))
                    .filter(|member| !arguments || !leaves_arguments(member))
                    .find_map(|member| {
                        let why = crate::runtime::game_mixin_gate::describe(member);
                        excuse(m, member, why, &mut unless.borrow_mut())
                    })
            })
        };
        match node.kind {
            b'x' => self.library_blocker(owner),
            b'm' | b'd' | b'i' => runs_there(owner, false),
            // The arguments: a plain handler changes none.
            b'a' => runs_there(owner, true),
            b'v' => {
                let targets = targets(selection, runs);
                let above = runs.ancestors(node.class);
                targets.iter().find_map(|(target, ancestors)| {
                    let below = ancestors.contains(&node.class);
                    if !below && !above.contains(target) {
                        return None;
                    }
                    let class = runs.name(*target);
                    runs_there(class, false)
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
                if open && selection.stored(owner, name, descriptor) {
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
                if open && !fixed {
                    // A Mixin below may store what its target inherits.
                    let below = targets(selection, runs).iter().find_map(|(target, above)| {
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
                // What makes a static field's value is the class's initializer.
                let made_unless = std::cell::RefCell::new(Vec::new());
                let made = self.member_toucher(owner, &|m| {
                    m.summary
                        .members
                        .iter()
                        .filter(|member| {
                            matches!(member.role, Role::Injector(_) | Role::Merged)
                                && runs_in(m, member, owner, "<clinit>", "()V")
                                && !runs_after(member)
                        })
                        .find_map(|member| {
                            let why = crate::runtime::game_mixin_gate::describe(member);
                            excuse(m, member, why, &mut made_unless.borrow_mut())
                        })
                });
                let made_unless = made_unless.into_inner();
                if made.is_none() && made_unless.is_empty()
                    || self.game_static_exact(owner, name, descriptor)
                    || owner == BLOCKS && self.game_block_static_exact(name)
                {
                    return None;
                }
                unless.borrow_mut().extend(made_unless);
                made
            }
            _ => Some("an unknown kind of row".into()),
        }
    }

    /// Why a Mixin that may be on `class` touches what is asked, or why that is not known.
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
        mixins.find_map(|m| selection.chain_blocker(m, touches, 8))
    }
}

/// Every class a Mixin of the launch may be on, as far as the table knows it. It has every class
/// below a slot, so one it does not know is below none.
fn targets(selection: &Selection, runs: &Runs) -> Vec<(u32, BTreeSet<u32>)> {
    let Ok(mut answers) = selection.asked.0.lock() else {
        return Vec::new();
    };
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
        .clone()
}

#[cfg(test)]
#[path = "game_member_gate_tests.rs"]
mod tests;
