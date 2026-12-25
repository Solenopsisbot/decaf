//! Selected game-target Mixins as an input to the host's answers (w1220-p1b, review P2-1).
//!
//! Real Fabric weaves every selected Mixin into its game target. Decaf's HotSpot launch weaves
//! none of them (game classes are shims; `decaf-hotspot` `mixin/mod.rs`), so a selected handler
//! on a game class is code the real game runs and Decaf never does. An answer about such a class
//! is exact only while no selected handler could have changed it. This module holds the launch's
//! selection and the gates the captured vanilla answers check before they answer:
//!
//! * [`GameMixins`]: the selection state on [`StdHost`]. `Absent` (no Mixin selection applies:
//!   the interpreter, which refuses packs with Mixin, and unit tests) answers as before;
//!   `Pending` (a HotSpot launch whose selection is not read yet) counts every gated answer;
//!   `Selected` holds one [`SelectedMixin`] per selected game-target Mixin, summarized from its
//!   bytecode by [`mixin_handlers::summarize`]. The HotSpot launcher installs it
//!   (`decaf-hotspot` `mixin::game`) from the one selection every proof reads, the runtime index
//!   once it follows the launch's plugin decisions (`Runtime::selected_game_mixins`; M1,
//!   docs/hotspot/mixin.md, "Plugin decisions"). It lists every Mixin real Mixin applies, those
//!   Decaf cannot run, and those whose plugin's decision is not certain, which may apply.
//!   Decided against real Fabric's selection it is a superset: a known plugin decision is exact,
//!   a Mixin whose target does not exist on this side may still be listed.
//! * [`StdHost::game_static_exact`]: may a selected handler change the value of `static final`
//!   `owner.field`? Owners with a pinned fact table ([`FACTS`]) get a per-handler proof; any
//!   other owner gets [`statics_kept`]: P3's `keeps_declared_statics` against the class's
//!   pinned `ClinitReach` (a duck Mixin keeps the statics), or class-level for a class with
//!   none: any selected Mixin on it that does more than shadow, read fields through getter
//!   accessors, add `@Unique` members or initialize its own fields, or that adds an
//!   interface, makes the answer count.
//! * [`StdHost::game_method_exact`]: may a selected handler run in, replace or reshape
//!   `owner.name(descriptor)` (the builder setters, `TagKey#hashCode`)?
//!
//! # The static-field proof
//!
//! A `static final` field is stored once, in its class's `<clinit>`; after that only `Unsafe` or
//! JNI can replace it (JVMS `putstatic`: a final field only from the declaring class's
//! `<clinit>`; `Field.set` and `VarHandle` refuse static finals). A selected handler can still
//! change the stored value:
//!
//! * by making it non-final (`@Mutable`) or storing it from a merged static initializer;
//! * by replacing or reshaping a method the value is produced in: the field's *producers*, the
//!   owner's `<clinit>` and every owner method the store's dataflow reaches (helpers, lambdas);
//! * from inside `<clinit>`, with a value-altering injector (`@ModifyArg`, `@Redirect`,
//!   `@WrapOperation`, `@ModifyExpressionValue`, ...) or a cancellable `@Inject`, at an
//!   instruction on the store's dataflow.
//!
//! [`FACTS`] pins, from javap of the 26.3 server, each answered field's producers and every call
//! and field read on its dataflow (`Blocks.<clinit>` uses no locals: each statement's value is
//! built on the stack between two `putstatic`s, and lambdas and helpers are followed, as are the
//! owner fields they read). A value-altering `<clinit>` handler is then proven harmless only when
//! every instruction it can target is named (a literal `INVOKE`/`FIELD` target, or a MixinExtras
//! expression made only of defined calls and field reads) and none of them lies on the dataflow.
//! A non-cancellable `@Inject` cannot change a value on the stack or in a local (MixinExtras
//! sugar references are refused) nor skip the store; it must not reach reflection, and outside
//! `<clinit>`'s `TAIL`/`RETURN` its closure must be complete and construct no mod object, as in
//! `hotspot_api/blocks/hooks.rs`. At `TAIL`/`RETURN` every store has happened: the remaining
//! write path is `Unsafe`/JNI through code the walk could not follow (report residual R1).
//!
//! The proof covers the owner's own classes: what the value's *factory* class does (`TagKey`,
//! `ResourceKey`, `Identifier`) is the same exposure the earlier `Registries.*` answers have
//! (report residual R2).
use crate::runtime::array_alias::{ArrayAccessor, PackScan};
use crate::runtime::mixin_handlers::{
    self, CallKey, ClinitReach, FieldKey, MemberSummary, MixinSummary, Owner, Point, Role, Selector,
};
use crate::runtime::{Annotation, AnnotationValue, ClassFile, MethodRef, NativeError, StdHost, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// Per answered field, javap of the 26.3 server (`hj-scratch/w1220-p1b/capture/deps.py` over
/// `javap -c -p -v`): `owner \t kind \t key \t fields`, where `kind` is `producer` (an owner
/// method whose run may change the field: `<clinit>`, lambdas, helpers), `super-producer` (a
/// superclass method, `class.method`), `call` (a method invoked on the field's dataflow,
/// `owner.name:descriptor`) or `read` (a field read on it, `owner.name:descriptor`), and `fields`
/// the comma-separated fields the row applies to.
const FACTS: &str = crate::runtime::vendored_clinit_inputs_26_3_tsv::VENDORED_DATA;

const CLINIT: &str = "<clinit>";
/// The package of the block state graph classes ([`Selection::array_accessors`]).
const STATE_CLASSES: &str = "net/minecraft/world/level/block/state/";
/// w1220-p1b: the enum whose constants `game_enum_constants` lists from javap of 26.3.
pub(crate) const DIRECTION_PLANE: &str = "net/minecraft/core/Direction$Plane";
const EXPRESSION_POINT: &str = "MIXINEXTRAS:EXPRESSION";
const DEFINITION: &str = "Lcom/llamalad7/mixinextras/expression/Definition;";
const DEFINITIONS: &str = "Lcom/llamalad7/mixinextras/expression/Definitions;";
const EXPRESSION: &str = "Lcom/llamalad7/mixinextras/expression/Expression;";
const EXPRESSIONS: &str = "Lcom/llamalad7/mixinextras/expression/Expressions;";
const UNIQUE: &str = "Lorg/spongepowered/asm/mixin/Unique;";
/// MixinExtras sugar (`LocalRef`, `Share`): a handler that calls into it may write the target
/// method's locals.
const SUGAR: &str = "com/llamalad7/mixinextras/sugar/";

/// The launch's selected game-target Mixins. See the module docs.
#[derive(Debug, Default, Clone)]
pub enum GameMixins {
    /// No Mixin selection applies: every gate answers as before.
    #[default]
    Absent,
    /// A launch with a selection not read yet: every gate counts.
    Pending,
    Selected(Arc<Selection>),
}

/// One selected Mixin with game targets, as the weaver lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SelectedRow {
    pub mod_id: String,
    /// Internal name.
    pub mixin: String,
    /// Internal names of its game targets.
    pub targets: Vec<String>,
}

/// The selected game-target Mixins, by target.
#[derive(Debug, Default)]
pub struct Selection {
    by_target: BTreeMap<String, Vec<Arc<SelectedMixin>>>,
    rows: BTreeSet<SelectedRow>,
    /// Weaver rows the selection has not: see [`Self::unlisted`].
    unlisted: Vec<SelectedRow>,
    /// The weaver's list changed after this selection was read (a late config): counted once.
    late: AtomicBool,
    /// Accessor getters whose array nothing in the pack stores into ([`Self::prove_arrays`]).
    arrays_kept: BTreeSet<ArrayAccessor>,
    /// Which graph Mixins and config plugins change no answer ([`Self::judge_graph`]).
    pub(crate) graph: crate::runtime::graph_mixins::GraphVerdicts,
    /// Methods [`StdHost::game_method_exact`] refused, each logged once with its Mixin.
    refused: std::sync::Mutex<BTreeSet<String>>,
}

/// One selected Mixin: its handler summary and the annotation facts the summary does not keep.
#[derive(Debug)]
pub struct SelectedMixin {
    pub mod_id: String,
    pub summary: Arc<MixinSummary>,
    /// Per member with a MixinExtras expression: every member its definitions name, or `None`
    /// when an expression may match anything else (literals, operators, `new`, captures).
    expressions: BTreeMap<(String, String), Option<Vec<Target>>>,
    /// `@Unique` members: they never replace a target method.
    unique: BTreeSet<(String, String)>,
    /// Per target with a pinned [`ClinitReach`] ([`clinit_reach`]): P3's
    /// [`MixinSummary::keeps_declared_statics`] against it, or [`keeps_with_own_fields`].
    statics_kept: BTreeMap<String, bool>,
}

/// A method or field a point or a definition names, with the owner and descriptor it gives.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    owner: Option<String>,
    name: String,
    descriptor: Option<String>,
    field: bool,
}

impl Target {
    /// `Lowner;name(desc)ret`, `name(desc)ret`, `Lowner;name:desc` or a bare name. Wildcards,
    /// regexes and dotted forms are not a literal member: `None`.
    fn parse(raw: &str, field: bool) -> Option<Self> {
        let raw = raw.trim();
        let (owner, rest) = match raw.strip_prefix('L').and_then(|r| r.split_once(';')) {
            Some((owner, rest)) => (Some(owner.to_owned()), rest),
            None if raw.contains(';') => return None,
            None => (None, raw),
        };
        let (name, descriptor) = if field {
            match rest.split_once(':') {
                Some((name, desc)) => (name, Some(desc.to_owned())),
                None => (rest, None),
            }
        } else {
            match rest.find('(') {
                Some(i) => (&rest[..i], Some(rest[i..].to_owned())),
                None => (rest, None),
            }
        };
        let plain = matches!(name, "<init>" | "<clinit>")
            || (!name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')));
        if !plain
            || descriptor
                .as_deref()
                .is_some_and(|d| d.contains(['*', ' ']))
        {
            return None;
        }
        Some(Self {
            owner,
            name: name.to_owned(),
            descriptor,
            field,
        })
    }

    /// Whether this may name `key` (`(owner, name, descriptor)`): a missing owner or
    /// descriptor matches any.
    fn may_name(&self, key: &(String, String, String)) -> bool {
        self.name == key.1
            && self.owner.as_ref().is_none_or(|o| *o == key.0)
            && self.descriptor.as_ref().is_none_or(|d| *d == key.2)
    }
}

/// One answered field's pinned facts. See [`FACTS`].
#[derive(Debug, Default)]
struct FieldFact {
    producers: BTreeSet<String>,
    super_producers: Vec<(String, String)>,
    calls: Vec<(String, String, String)>,
    reads: Vec<(String, String, String)>,
}

/// `owner.name:descriptor` → `(owner, name, descriptor)`.
fn fact_key(key: &str) -> Option<(String, String, String)> {
    let (member, descriptor) = key.split_once(':')?;
    let (owner, name) = member.rsplit_once('.')?;
    Some((owner.to_owned(), name.to_owned(), descriptor.to_owned()))
}

/// owner → field → its fact.
type FactTable = BTreeMap<&'static str, BTreeMap<&'static str, FieldFact>>;

fn facts() -> &'static FactTable {
    static FACT_TABLE: OnceLock<FactTable> = OnceLock::new();
    FACT_TABLE.get_or_init(|| {
        let mut out = FactTable::new();
        for line in FACTS.lines() {
            let mut row = line.split('\t');
            let (Some(owner), Some(kind), Some(key), Some(fields)) =
                (row.next(), row.next(), row.next(), row.next())
            else {
                continue;
            };
            for field in fields.split(',') {
                let fact = out.entry(owner).or_default().entry(field).or_default();
                match kind {
                    "producer" => {
                        fact.producers.insert(key.to_owned());
                    }
                    "super-producer" => {
                        if let Some((class, method)) = key.rsplit_once('.') {
                            fact.super_producers
                                .push((class.to_owned(), method.to_owned()));
                        }
                    }
                    "call" => fact.calls.extend(fact_key(key)),
                    "read" => fact.reads.extend(fact_key(key)),
                    _ => {}
                }
            }
        }
        out
    })
}

fn fact(owner: &str, field: &str) -> Option<&'static FieldFact> {
    facts().get(owner)?.get(field)
}

fn strings(value: Option<&AnnotationValue>) -> Option<Vec<String>> {
    match value? {
        AnnotationValue::String(text) => Some(vec![text.to_string()]),
        AnnotationValue::Array(items) => items
            .iter()
            .map(|item| match item {
                AnnotationValue::String(text) => Some(text.to_string()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// One `@Definition`: its id and the members it names, or `None` for any other kind (`type`,
/// `local`, ...), which an expression could use to match something unnamed.
fn definition(tag: &Annotation, ids: &mut BTreeMap<String, Vec<Target>>) -> Option<()> {
    let id = strings(tag.values.get("id"))?.into_iter().next()?;
    let mut targets = Vec::new();
    for (key, value) in tag.values.iter() {
        match key {
            "id" | "remap" => {}
            "method" | "field" => {
                for raw in strings(Some(value))? {
                    targets.push(Target::parse(&raw, key == "field")?);
                }
            }
            _ => return None,
        }
    }
    if targets.is_empty() {
        return None;
    }
    ids.entry(id).or_default().extend(targets);
    Some(())
}

fn nested<'t>(tag: &'t Annotation, inner: &str) -> Option<Vec<&'t Annotation>> {
    match tag.values.get("value")? {
        AnnotationValue::Array(items) => items
            .iter()
            .map(|item| match item {
                AnnotationValue::Annotation(a) if a.descriptor.as_str() == inner => Some(&**a),
                _ => None,
            })
            .collect(),
        AnnotationValue::Annotation(a) if a.descriptor.as_str() == inner => Some(vec![&**a]),
        _ => None,
    }
}

/// The members a member's MixinExtras expressions can target: `None` unless each expression is
/// a call to a defined method whose text holds only defined names, `?` wildcards, argument
/// lists and member access (no literal, operator, `new`, cast, `this` or `@(...)` capture), so
/// every instruction it can match is a call or field read its definitions name.
fn expression_targets(tags: &[Annotation]) -> Option<Vec<Target>> {
    let mut ids = BTreeMap::new();
    let mut texts = Vec::new();
    for tag in tags {
        match tag.descriptor.as_str() {
            DEFINITION => definition(tag, &mut ids)?,
            DEFINITIONS => {
                for inner in nested(tag, DEFINITION)? {
                    definition(inner, &mut ids)?;
                }
            }
            EXPRESSION => texts.extend(strings(tag.values.get("value"))?),
            EXPRESSIONS => {
                for inner in nested(tag, EXPRESSION)? {
                    texts.extend(strings(inner.values.get("value"))?);
                }
            }
            _ => {}
        }
    }
    if texts.is_empty() {
        return None;
    }
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$');
    for text in &texts {
        if !text
            .chars()
            .all(|c| word(c) || matches!(c, '?' | '(' | ')' | ',' | '.' | ' ' | '\t'))
        {
            return None;
        }
        let text = text.trim_start();
        let root: String = text.chars().take_while(|&c| word(c)).collect();
        if root.is_empty()
            || !text[root.len()..].trim_start().starts_with('(')
            || !text
                .split(|c: char| !word(c))
                .all(|w| w.is_empty() || ids.contains_key(w))
        {
            return None;
        }
    }
    Some(ids.into_values().flatten().collect())
}

/// The annotation facts of `file` the summary drops: expressions and `@Unique` members.
fn member_facts(
    file: &ClassFile,
) -> (
    BTreeMap<(String, String), Option<Vec<Target>>>,
    BTreeSet<(String, String)>,
) {
    let mut expressions = BTreeMap::new();
    let mut unique = BTreeSet::new();
    // Unreadable: no expression is known and no member is unique, so every gate fails closed.
    let Ok((_, methods)) = crate::runtime::game_hooks::member_annotation_values(file) else {
        return (expressions, unique);
    };
    for method in &file.methods {
        let key = (method.name.to_string(), method.descriptor.to_string());
        let Some(tags) = methods.get(&format!("{}|{}", key.0, key.1)) else {
            continue;
        };
        if tags.iter().any(|a| a.descriptor.as_str() == UNIQUE) {
            unique.insert(key.clone());
        }
        if tags
            .iter()
            .any(|a| matches!(a.descriptor.as_str(), EXPRESSION | EXPRESSIONS))
        {
            expressions.insert(key, expression_targets(tags));
        }
    }
    (expressions, unique)
}

impl Selection {
    /// Summarize each Mixin of `selected` (`mixin → targets`, `Runtime::selected_game_mixins`).
    /// The weaver's `rows` select nothing: they name each Mixin's mod for the log, tell a list
    /// that grew later ([`StdHost::note_game_mixin_rows`]) and check `selected`
    /// ([`Self::unlisted`]). `lookup` resolves mod and Mixin classes by internal name
    /// ([`mixin_handlers::summarize`]); a class it cannot answer makes that Mixin's summary
    /// incomplete, which every gate treats as "may do anything".
    pub fn build<'a>(
        selected: &BTreeMap<String, BTreeSet<String>>,
        rows: Vec<SelectedRow>,
        lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    ) -> Self {
        let mods: BTreeMap<&str, &str> = rows
            .iter()
            .map(|row| (row.mixin.as_str(), row.mod_id.as_str()))
            .collect();
        let unlisted = rows
            .iter()
            .filter_map(|row| {
                let listed = selected.get(&row.mixin);
                let targets: Vec<String> = row
                    .targets
                    .iter()
                    .filter(|target| !listed.is_some_and(|l| l.contains(*target)))
                    .cloned()
                    .collect();
                (!targets.is_empty()).then(|| SelectedRow {
                    targets,
                    ..row.clone()
                })
            })
            .collect();
        let mut by_target: BTreeMap<String, Vec<Arc<SelectedMixin>>> = BTreeMap::new();
        for (mixin, targets) in selected {
            let mixin = mixin.as_str();
            let mod_id = mods.get(mixin).copied().unwrap_or("runtime");
            let targets: BTreeSet<&str> = targets.iter().map(String::as_str).collect();
            let summary = mixin_handlers::summarize(mixin, lookup);
            let (expressions, unique) = lookup(mixin).map(member_facts).unwrap_or_default();
            // The added fields that are static (javap of the Mixin's own flags); `None` for an
            // unreadable class, whose field set is unknown.
            let added_statics: Option<Vec<(String, String)>> = lookup(mixin).map(|file| {
                summary
                    .added_fields
                    .iter()
                    .filter(|(n, d)| {
                        file.fields.iter().any(|f| {
                            f.access & 0x0008 != 0
                                && f.name == n.as_str()
                                && f.descriptor == d.as_str()
                        })
                    })
                    .cloned()
                    .collect()
            });
            let statics_kept = targets
                .iter()
                .filter_map(|&target| {
                    let reach = clinit_reach(target)?;
                    Some((
                        target.to_owned(),
                        summary.keeps_declared_statics(lookup, &reach)
                            || keeps_with_own_fields(
                                &summary,
                                statics_unshadowed(target, added_statics.as_deref()),
                                &reach,
                            ),
                    ))
                })
                .collect();
            let selected = Arc::new(SelectedMixin {
                mod_id: mod_id.to_owned(),
                summary,
                expressions,
                unique,
                statics_kept,
            });
            for target in targets {
                by_target
                    .entry(target.to_owned())
                    .or_default()
                    .push(Arc::clone(&selected));
            }
        }
        Self {
            by_target,
            rows: rows.into_iter().collect(),
            unlisted,
            late: AtomicBool::new(false),
            arrays_kept: BTreeSet::new(),
            graph: Default::default(),
            refused: Default::default(),
        }
    }

    /// The selected accessor getters on a state-graph class that hand out an array
    /// [`PackScan`] can follow. Empty in most packs: then no scan is needed.
    pub fn array_accessors(&self) -> Vec<ArrayAccessor> {
        let mut out = BTreeSet::new();
        for (_, mixins) in self
            .by_target
            .iter()
            .filter(|(target, _)| target.starts_with(STATE_CLASSES))
        {
            for m in mixins {
                for member in &m.summary.members {
                    let accessor = ArrayAccessor {
                        mixin: m.summary.mixin.clone(),
                        name: member.name.clone(),
                        descriptor: member.descriptor.clone(),
                    };
                    if member.role == Role::Accessor && accessor.array().is_some() {
                        out.insert(accessor);
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// Record which of [`Self::array_accessors`] nothing in the pack stores through, from a
    /// scan of every class the launch can load ([`crate::runtime::array_alias`]). Answers why each
    /// other one is not proved.
    pub fn prove_arrays(&mut self, scan: &PackScan) -> Vec<(ArrayAccessor, String)> {
        let mut unproved = Vec::new();
        for accessor in self.array_accessors() {
            match scan.never_stored(&accessor) {
                Ok(()) => {
                    self.arrays_kept.insert(accessor);
                }
                Err(why) => unproved.push((accessor, why)),
            }
        }
        unproved
    }

    /// How many distinct Mixins were summarized.
    pub fn mixin_count(&self) -> usize {
        let mut seen = BTreeSet::new();
        for mixin in self.by_target.values().flatten() {
            seen.insert(Arc::as_ptr(mixin));
        }
        seen.len()
    }

    /// The internal name of every selected Mixin.
    pub(crate) fn mixins(&self) -> BTreeSet<String> {
        self.by_target
            .values()
            .flatten()
            .map(|m| m.summary.mixin.clone())
            .collect()
    }

    /// The selected Mixins that target `class`.
    pub fn on(&self, class: &str) -> &[Arc<SelectedMixin>] {
        self.by_target.get(class).map_or(&[], Vec::as_slice)
    }

    /// The weaver's rows, or their targets, that the selection lacks: a config a plugin added
    /// while Mixin selected, for one, which no jar declares. The selection then misses a Mixin
    /// real Fabric applies, so nothing may be answered from it.
    pub fn unlisted(&self) -> &[SelectedRow] {
        &self.unlisted
    }

    /// The `pack_mixin_targets` the host's older class-level gates read: each game target a
    /// selected Mixin may change the declared statics of ([`statics_kept`] fails, or the Mixin
    /// is unreadable), labelled `mod:mixin` (the mod-jar path's `selected_mixin_targets`
    /// filter).
    ///
    /// Every HotSpot reader of the map asks whether a class's declared statics are as vanilla
    /// declares them (the static aliases, `SoundType`/`MapColor`, P3's `mixed_sources` property
    /// sources, and P3's `created/enums.rs`, which also reads the enum's `getSerializedName`,
    /// pinned in `Direction`'s reach). P3's `mixed_sources` asks the same question of the
    /// runtime's own selection with the same rule (`keeps_declared_statics` against the class's
    /// pinned reach), but reads the map first, so an entry here overrides its proof. Listing
    /// every Mixin with an injector instead made classes P3 proves kept "mixed" after all, and
    /// their blocks' state declarations counted: the 198 pack at `ad7854684` lost mcwbridges,
    /// mcwfences and mcwfurnitures, all of which return with the map left unfilled.
    fn pack_targets(&self) -> BTreeMap<String, Vec<(String, bool)>> {
        let mut out: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
        for (target, mixins) in &self.by_target {
            for mixin in mixins {
                let s = &mixin.summary;
                if s.opaque.is_some() || !statics_kept(mixin, target) {
                    let label = (format!("{}:{}", mixin.mod_id, s.mixin), false);
                    let entry = out.entry(target.clone()).or_default();
                    if !entry.contains(&label) {
                        entry.push(label);
                    }
                }
            }
        }
        out
    }
}

/// A member's effects are bounded: every path followed, no reflection, no mod object made.
fn bounded(member: &MemberSummary) -> bool {
    let e = &member.effects;
    e.complete() && !e.reflective() && e.instances.is_empty()
}

/// A non-cancellable `@Inject` that touches no target-method local: it cannot change a value
/// on the stack or in a local, nor skip the rest of the method.
pub(crate) fn plain_inject(member: &MemberSummary, kind: &str) -> bool {
    kind == "Inject"
        && !member.cancellable
        && !member
            .effects
            .calls
            .iter()
            .any(|c| matches!(&c.owner, Owner::Class(o) if o.starts_with(SUGAR)))
}

/// A Mixin constructor (its field initializers run in every target constructor) that only
/// initializes the Mixin's own added fields.
fn initializer_safe(s: &MixinSummary, member: &MemberSummary) -> bool {
    bounded(member)
        && member.effects.writes.iter().all(|f| {
            f.owner == Owner::Target
                && s.added_fields
                    .iter()
                    .any(|(n, d)| *n == f.name && *d == f.descriptor)
        })
}

/// Class-level: the Mixin only shadows, reads fields, adds `@Unique` members or initializes
/// its own added fields.
fn class_safe(m: &SelectedMixin) -> bool {
    let s = &*m.summary;
    s.opaque.is_none()
        && s.mutable.is_empty()
        && s.members.iter().all(|member| match member.role {
            Role::Shadow => true,
            Role::Accessor => member.descriptor.starts_with("()") && member.descriptor != "()V",
            Role::Merged => m
                .unique
                .contains(&(member.name.clone(), member.descriptor.clone())),
            Role::Initializer => initializer_safe(s, member),
            _ => false,
        })
}

/// Whether `m` keeps `class`'s declared statics: P3's
/// [`MixinSummary::keeps_declared_statics`] (w1220-p3 e841fbafb, the fix for its review P1-2)
/// against the class's pinned [`ClinitReach`], or class-level: [`class_safe`] (only `@Unique`
/// merged methods, which never replace a target method) and no added interface (an
/// interface's field is found before a superclass's, JVMS 5.4.3.2, so it could shadow an
/// inherited static). A class with no pinned reach gets only the class-level rule: P3's rule
/// must not be asked without one.
fn statics_kept(m: &SelectedMixin, class: &str) -> bool {
    m.statics_kept.get(class).copied().unwrap_or(false)
        || (class_safe(m) && m.summary.interfaces.is_empty())
}

/// Every method (name, descriptor) the 26.3 server's classes declare, for the captured
/// statics' owners w1220-p3 pinned no reach for (tag classes, worldgen key holders,
/// `MapColor`, `SoundType`): javap `-p -s` (`hj-scratch/w1220-p1b/capture/reach.py`).
const DECLARED_METHODS: &str = crate::runtime::vendored_declared_methods_26_3_tsv::VENDORED_DATA;

/// The [`DECLARED_METHODS`] classes whose own code constructs them: javap `-c -p` of every
/// method of each has `new` of the class itself only in these two (`hj-scratch/w1220-p1b/
/// capture/reach.py` notes). No other one's `<clinit>` can run a Mixin's merged initializer.
const SELF_CONSTRUCTING: &[&str] = &[
    "net/minecraft/world/level/block/SoundType",
    "net/minecraft/world/level/material/MapColor",
];

/// `<clinit>` reaches w1220-p3 did not pin, in P3's form: the own methods and lambdas
/// `<clinit>` runs, transitively, and whether it constructs its own class (javap `-c -p -v`
/// of the 26.3 server, JDK 25: `hj-scratch/w1220-p1b/capture/clinit_closure.py` closes the own
/// `invoke*` sites and the own `LambdaMetafactory` handles from `<clinit>`).
///
/// * `TurtleEggBlock` and `WallBlock`, base-alias owners whose fields get the alias answers
///   (`vanilla_static_alias`). `TurtleEggBlock.<clinit>` copies `HATCH`/`EGGS` from
///   `BlockStateProperties` and builds its shapes with `Block.box` / `Block.column`;
///   `WallBlock.<clinit>` copies `UP`, the four sides and `WATERLOGGED` and builds its maps
///   and shapes with `Map.of`, Guava, `Block.column`/`boxZ` and `Shapes.rotateHorizontal`.
///   Neither runs an own method or lambda, nor constructs its own class.
/// * `Direction`, whose `EnumProperty` answers P3's `created/enums.rs` refuses while the class
///   is in the pack map. `<clinit>` constructs the six constants and runs `$values`, `values`
///   (the codec's supplier), `get3DDataValue`/`get2DDataValue` and `getAxis` (the id maps and
///   the sort), `from3DDataValue`/`from2DDataValue`, `verifyVertical` and the javac lambdas
///   their handles name. Lazily run handles are listed too: a superset is the conservative
///   side. So are the overrides game code may call back on a constant (`getSerializedName`,
///   which `EnumProperty` and `StringRepresentable.fromEnum` read, and `toString`); the other
///   interface methods (`Directional.getStep*`) are not run by any code `<clinit>` hands a
///   constant to.
const PINNED_REACH: &[(&str, bool, &[(&str, &str)])] = &[
    ("net/minecraft/world/level/block/TurtleEggBlock", false, &[]),
    ("net/minecraft/world/level/block/WallBlock", false, &[]),
    (
        DIRECTION,
        true,
        &[
            ("$values", "()[Lnet/minecraft/core/Direction;"),
            ("values", "()[Lnet/minecraft/core/Direction;"),
            ("from2DDataValue", "(I)Lnet/minecraft/core/Direction;"),
            ("from3DDataValue", "(I)Lnet/minecraft/core/Direction;"),
            ("get2DDataValue", "()I"),
            ("get3DDataValue", "()I"),
            ("getAxis", "()Lnet/minecraft/core/Direction$Axis;"),
            ("lambda$BY_2D_DATA$0", "(I)[Lnet/minecraft/core/Direction;"),
            ("lambda$BY_3D_DATA$0", "(I)[Lnet/minecraft/core/Direction;"),
            (
                "lambda$static$0",
                "(Lnet/minecraft/core/Direction;)Ljava/lang/Byte;",
            ),
            (
                "lambda$static$1",
                "(Lnet/minecraft/core/Direction;)Ljava/lang/Byte;",
            ),
            ("lambda$static$2", "(Lnet/minecraft/core/Direction;)I"),
            ("lambda$static$3", "(Lnet/minecraft/core/Direction;)Z"),
            ("lambda$static$4", "(Lnet/minecraft/core/Direction;)I"),
            ("lambda$verifyVertical$0", "()Ljava/lang/String;"),
            (
                "verifyVertical",
                "(Lnet/minecraft/core/Direction;)Lcom/mojang/serialization/DataResult;",
            ),
            ("getSerializedName", "()Ljava/lang/String;"),
            ("toString", "()Ljava/lang/String;"),
        ],
    ),
];

/// `net/minecraft/core/Direction`.
const DIRECTION: &str = "net/minecraft/core/Direction";

/// Every static field (name, descriptor) a `getstatic` through the class can resolve to: its own
/// and every superclass's and superinterface's, private ones included (JVMS 5.4.3.2 looks a
/// field up before checking access). From javap `-p -s` of the 26.3 server and the classes it
/// extends (`hj-scratch/w1220-p1b/capture/statics.py`). Only the classes a selected Mixin adds
/// statics to in the 198 pack are listed: `WallBlock` (modernfix's shape caches).
const RESOLVABLE_STATICS: &str = crate::runtime::vendored_resolvable_statics_26_3_tsv::VENDORED_DATA;

/// Whether the static fields a Mixin adds to `class` (`added`, `None` when unknown) leave every
/// `getstatic` through `class` resolving as declared: none, or none whose name and descriptor a
/// static the class declares or inherits has ([`RESOLVABLE_STATICS`]). Field resolution looks at
/// the class's own fields first, so an added static that shares a name and descriptor with an
/// inherited one would take over every access through the class and its subclasses; one that
/// shares neither changes no resolution.
fn statics_unshadowed(class: &str, added: Option<&[(String, String)]>) -> bool {
    let Some(added) = added else {
        return false;
    };
    if added.is_empty() {
        return true;
    }
    let mut known = false;
    let mut resolvable = BTreeSet::new();
    for line in RESOLVABLE_STATICS.lines() {
        let mut row = line.split('\t');
        if row.next() == Some(class) {
            known = true;
            resolvable.extend(row.next().zip(row.next()));
        }
    }
    known
        && added
            .iter()
            .all(|(n, d)| !resolvable.contains(&(n.as_str(), d.as_str())))
}

/// Whether `s`, woven into a target whose `<clinit>` runs `reach`, keeps the target's declared
/// statics, by P3's [`MixinSummary::keeps_declared_statics`] with two refusals narrowed. P3
/// refuses any added field (and so any merged static initializer, which only sets added
/// statics), and any member that may select `<init>` of a class `<clinit>` constructs. This
/// admits a Mixin that adds fields of its own and sets them only from its own initializers or a
/// constructor `@Inject`, and nothing else P3 refuses. Two shapes in the 198 pack need it:
/// lithium's `fast_blockpos.DirectionMixin` caches each constant's step in three added `int`s at
/// `<init>` `RETURN`; modernfix's `deduplicate_wall_shapes.WallBlockMixin` adds four `@Unique
/// static final` shape caches that its static initializer creates and its `makeShapes` wrappers
/// fill.
///
/// * No `@Mutable`, no added interface, and added statics only when `statics_unshadowed` (the
///   caller's [`statics_unshadowed`] for the target).
/// * No member writes a target field other than the Mixin's own added ones, nor stores into an
///   array it read from one.
/// * No member may select `<clinit>` or a `reach` method.
/// * A member that runs inside `<clinit>` is bounded (every path followed, no reflection, no
///   mod object made), writes only the Mixin's added fields and calls no target method. Those
///   members are the merged static initializer and, when `<clinit>` constructs the target, the
///   field initializers and any member that may select `<init>`; that last kind must be a plain
///   non-cancellable `@Inject` (no MixinExtras sugar).
///
/// Why that keeps the statics: in the classes this is asked of they are all `static final`
/// (javap: `Direction`, `WallBlock`), so only code merged into `<clinit>` can store them (JVMS
/// `putstatic`), and what `<clinit>` stores is built from the reach methods and the constructed
/// objects. The code this admits into `<clinit>` stores only the Mixin's own fields, which no
/// reach method, vanilla method or stored value reads, and runs no target code. An added field
/// changes no `getstatic` resolution. An instance field can only make a `getstatic` of its name
/// fail (`IncompatibleClassChangeError`), and the target's own statics already hold their names;
/// a static one is checked against every inherited static. A handler that throws fails
/// `<clinit>`, and with it the launch, which is never a clean run.
fn keeps_with_own_fields(s: &MixinSummary, statics_unshadowed: bool, reach: &ClinitReach) -> bool {
    if s.opaque.is_some()
        || !s.mutable.is_empty()
        || !statics_unshadowed
        || !s.interfaces.is_empty()
    {
        return false;
    }
    let added = |f: &FieldKey| {
        f.owner == Owner::Target
            && s.added_fields
                .iter()
                .any(|(n, d)| *n == f.name && *d == f.descriptor)
    };
    let target_field = |f: &FieldKey| {
        !added(f)
            && match &f.owner {
                Owner::Target => true,
                Owner::Class(owner) => s.targets.iter().any(|t| t == owner),
            }
    };
    let target_call = |c: &CallKey| match &c.owner {
        Owner::Target => true,
        Owner::Class(owner) => s.targets.iter().any(|t| t == owner),
    };
    let selects = |selector: &Selector, name: &str, descriptor: &str| match selector {
        Selector::Exact {
            name: n,
            descriptor: d,
        } => n == name && d.as_deref().is_none_or(|d| d == descriptor),
        Selector::Unresolved(_) => true,
    };
    // Runs inside `<clinit>`: stores only the Mixin's own fields and runs no target code.
    let in_clinit_safe = |member: &MemberSummary| {
        bounded(member)
            && member.effects.writes.iter().all(added)
            && !member.effects.calls.iter().any(target_call)
    };
    s.members.iter().all(|member| {
        let e = &member.effects;
        if e.cut
            || e.writes.iter().any(target_field)
            || (e.array_stores && e.reads.iter().any(target_field))
        {
            return false;
        }
        let kind = match &member.role {
            Role::Shadow | Role::Accessor | Role::Invoker => return true,
            Role::StaticInitializer => return in_clinit_safe(member),
            Role::Initializer => return initializer_safe(s, member) && in_clinit_safe(member),
            Role::Injector(kind) => Some(kind.as_str()),
            Role::Merged | Role::Overwrite => None,
        };
        member.selectors.iter().all(|selector| {
            if selector.may_select("<clinit>")
                || reach
                    .methods
                    .iter()
                    .any(|(name, descriptor)| selects(selector, name, descriptor))
            {
                return false;
            }
            !(reach.instantiates && selector.may_select("<init>"))
                || (kind.is_some_and(|kind| plain_inject(member, kind)) && in_clinit_safe(member))
        })
    })
}

/// What `class`'s `<clinit>` may run of itself: w1220-p3's javap-pinned fact for the block
/// classes property sources name, else [`PINNED_REACH`], else every method the class declares
/// (a superset, [`DECLARED_METHODS`]) and construction when its code constructs it
/// ([`SELF_CONSTRUCTING`]), else nothing known.
fn clinit_reach(class: &str) -> Option<ClinitReach> {
    if let Some(reach) = crate::runtime::hotspot_api::blocks::game_clinit_reach(class) {
        return Some(reach);
    }
    if let Some((_, instantiates, methods)) = PINNED_REACH.iter().find(|(name, ..)| *name == class)
    {
        return Some(ClinitReach::pinned(methods, *instantiates));
    }
    let rows: Vec<(&str, &str)> = DECLARED_METHODS
        .lines()
        .filter_map(|line| {
            let mut row = line.split('\t');
            (row.next()? == class).then_some(())?;
            Some((row.next()?, row.next()?))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    // `<clinit>` is refused by the rule itself and construction is `instantiates`: a
    // constructor row would make every Mixin's own (javac) constructor select it.
    let methods: Vec<(&str, &str)> = rows
        .into_iter()
        .filter(|(name, _)| !name.starts_with('<'))
        .collect();
    Some(ClinitReach::pinned(
        &methods,
        SELF_CONSTRUCTING.contains(&class),
    ))
}

/// Whether a value-altering handler's point in `<clinit>` provably misses `field`'s dataflow.
fn point_misses(
    m: &SelectedMixin,
    member: &MemberSummary,
    point: &Point,
    field: &str,
    fact: &FieldFact,
) -> bool {
    let misses = |t: &Target| {
        if t.field {
            t.name != field && !fact.reads.iter().any(|r| t.may_name(r))
        } else {
            !fact.calls.iter().any(|c| t.may_name(c))
        }
    };
    match point {
        Point::Invoke(Some(raw)) => Target::parse(raw, false).is_some_and(|t| misses(&t)),
        Point::Field(Some(raw)) => Target::parse(raw, true).is_some_and(|t| misses(&t)),
        Point::Other(value) if value == EXPRESSION_POINT => matches!(
            m.expressions.get(&(member.name.clone(), member.descriptor.clone())),
            Some(Some(targets)) if targets.iter().all(misses)
        ),
        _ => false,
    }
}

fn injector_static_safe(
    m: &SelectedMixin,
    member: &MemberSummary,
    kind: &str,
    field: &str,
    fact: &FieldFact,
) -> bool {
    let (mut in_clinit, mut elsewhere) = (false, false);
    for selector in &member.selectors {
        match selector {
            Selector::Unresolved(_) => (in_clinit, elsewhere) = (true, true),
            Selector::Exact { name, descriptor } if name == CLINIT => {
                in_clinit |= descriptor.as_deref().is_none_or(|d| d == "()V");
            }
            Selector::Exact { name, .. } => elsewhere |= fact.producers.contains(name),
        }
    }
    if !in_clinit && !elsewhere {
        return true;
    }
    let at_end = |member: &MemberSummary| {
        !member.points.is_empty()
            && member
                .points
                .iter()
                .all(|p| matches!(p, Point::Tail | Point::Return))
    };
    if plain_inject(member, kind) {
        return !member.effects.reflective() && ((!elsewhere && at_end(member)) || bounded(member));
    }
    if elsewhere || !bounded(member) {
        return false;
    }
    if kind == "Inject" {
        // Cancellable: cancelling at the very end skips nothing.
        return at_end(member);
    }
    !member.points.is_empty()
        && member
            .points
            .iter()
            .all(|p| point_misses(m, member, p, field, fact))
}

fn static_safe(
    m: &SelectedMixin,
    owner: &str,
    field: &str,
    descriptor: &str,
    fact: Option<&FieldFact>,
) -> bool {
    let s = &*m.summary;
    if s.opaque.is_some()
        || s.mutable
            .iter()
            .any(|(n, d)| n == field && (d.is_empty() || d == descriptor))
    {
        return false;
    }
    // No pinned dataflow: P3's rule against the class's pinned reach, else class-level.
    let Some(fact) = fact else {
        return statics_kept(m, owner);
    };
    s.members.iter().all(|member| {
        if member.effects.may_write(field, descriptor) {
            return false;
        }
        let own = (member.name.clone(), member.descriptor.clone());
        match &member.role {
            Role::Shadow | Role::Invoker => true,
            Role::Accessor => {
                !(member.descriptor.ends_with(")V")
                    && member.selectors.iter().any(|sel| sel.may_select(field)))
            }
            Role::Initializer => !fact.producers.contains("<init>") || initializer_safe(s, member),
            Role::StaticInitializer => bounded(member),
            Role::Merged => m.unique.contains(&own) || !fact.producers.contains(&member.name),
            Role::Overwrite => !fact.producers.contains(&member.name),
            Role::Injector(kind) => injector_static_safe(m, member, kind, field, fact),
        }
    })
}

/// Whether `m` provably leaves `owner.name(descriptor)` as vanilla runs it (`None`: every
/// method of that name).
fn method_safe(m: &SelectedMixin, owner: &str, name: &str, descriptor: Option<&str>) -> bool {
    method_blocker(m, owner, name, descriptor).is_none()
}

/// Why `m` may not leave `owner.name(descriptor)` as vanilla runs it, or `None` when it
/// provably does ([`method_safe`]).
///
/// A `@Mutable` shadow alone is no reason: it only lets the Mixin's own code store the final
/// field, and every member that runs in the method is checked below. A merged method of the
/// same name replaces the method; an injector on it must not write a target field; a field
/// initializer (which runs in every constructor) may only initialize the Mixin's own fields.
/// A merged method a mod calls by its own name (`modelId`, `arch$tab`) is that name's
/// question, and selects it here.
fn method_blocker(
    m: &SelectedMixin,
    owner: &str,
    name: &str,
    descriptor: Option<&str>,
) -> Option<String> {
    let s = &*m.summary;
    if let Some(reason) = &s.opaque {
        return Some(reason.clone());
    }
    s.members.iter().find_map(|member| {
        let selects = member.selectors.iter().any(|sel| match sel {
            Selector::Unresolved(_) => true,
            Selector::Exact {
                name: n,
                descriptor: d,
            } => {
                n == name
                    && d.as_deref()
                        .is_none_or(|d| descriptor.is_none_or(|want| want == d))
            }
        });
        let safe = match &member.role {
            Role::Shadow | Role::Accessor | Role::Invoker => true,
            // `@Unique` or not, a merged method of the asked name and descriptor is the
            // Mixin's code (a name vanilla also has is renamed when `@Unique`, so refusing it
            // only counts).
            Role::Merged => !selects,
            Role::Overwrite => !selects,
            // Field initializers run in every constructor, so in every receiver.
            Role::Initializer => initializer_safe(s, member),
            Role::StaticInitializer => bounded(member),
            Role::Injector(kind) => {
                let e = &member.effects;
                !selects
                    || (plain_inject(member, kind)
                        && bounded(member)
                        && e.writes.iter().all(|f| {
                            f.owner != Owner::Target
                                && !matches!(&f.owner, Owner::Class(o) if o == owner)
                        })
                        && !e.calls.iter().any(|c| {
                            c.owner == Owner::Target
                                || matches!(&c.owner, Owner::Class(o) if o == owner)
                        }))
            }
        };
        (!safe).then(|| {
            let e = &member.effects;
            let opaque = e.opaque.iter().next();
            format!(
                "{:?} {}{}{}{}{}",
                member.role,
                member.name,
                member.descriptor,
                opaque.map_or(String::new(), |o| format!(" ({o})")),
                if e.reflective() { " reflective" } else { "" },
                if e.instances.is_empty() {
                    ""
                } else {
                    " makes objects"
                },
            )
        })
    })
}

impl StdHost {
    /// Install the launch's selection (or [`GameMixins::Pending`] before it is read). A
    /// selection also fills the class-level `pack_mixin_targets` the older gates read, from
    /// the same rows ([`Selection::pack_targets`]: the targets whose statics a Mixin may
    /// change).
    pub fn install_game_mixins(&mut self, mixins: GameMixins) {
        if let GameMixins::Selected(selection) = &mixins {
            let mut targets = (*self.pack_mixin_targets).clone();
            let listed = selection.pack_targets();
            // Once per launch: the targets the older class-level gates now see as mixed.
            if !listed.is_empty() {
                let names: Vec<&str> = listed.keys().map(String::as_str).collect();
                eprintln!(
                    "decaf: game mixin gate: pack map lists {} targets: {}",
                    names.len(),
                    names.join(" ")
                );
            }
            for (target, configs) in listed {
                let entry = targets.entry(target).or_default();
                for config in configs {
                    if !entry.contains(&config) {
                        entry.push(config);
                    }
                }
            }
            self.pack_mixin_targets = Arc::new(targets);
        }
        self.game_mixins = Arc::new(mixins);
    }

    pub fn game_mixins(&self) -> &GameMixins {
        &self.game_mixins
    }

    /// The weaver's current rows, read again for the report: a selection that grew after it
    /// was installed (a config added late) leaves earlier answers unproven, so the first
    /// difference is one counted call. `true` when it differs.
    pub fn note_game_mixin_rows(&mut self, rows: &[SelectedRow]) -> bool {
        let GameMixins::Selected(selection) = &*self.game_mixins else {
            return false;
        };
        let now: BTreeSet<&SelectedRow> = rows.iter().collect();
        let then: BTreeSet<&SelectedRow> = selection.rows.iter().collect();
        if now == then {
            return false;
        }
        if !selection.late.swap(true, Ordering::Relaxed) {
            let _ = self.unknown_host_call(&MethodRef {
                owner: "decaf/GameMixins".into(),
                name: "<late selection>".into(),
                descriptor: "()V".into(),
            });
        }
        true
    }

    /// Whether no selected game Mixin may change the value of `static final owner.field`
    /// (module docs). `Absent`: true; `Pending`: false.
    pub fn game_static_exact(&self, owner: &str, field: &str, descriptor: &str) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let fact = fact(owner, field);
        selection
            .on(owner)
            .iter()
            .all(|m| static_safe(m, owner, field, descriptor, fact))
            && fact.is_none_or(|fact| {
                fact.super_producers.iter().all(|(class, method)| {
                    // A `@Mutable` shadow on a producing superclass also lets the Mixin's
                    // merged code change the stored object's final fields later.
                    selection.on(class).iter().all(|m| {
                        m.summary.mutable.is_empty() && method_safe(m, class, method, None)
                    })
                })
            })
    }

    /// [`Self::game_static_exact`] for a class with no pinned dataflow facts: whether every
    /// selected game Mixin on `class` passes [`statics_kept`]. `Absent`: true;
    /// `Pending`: false.
    pub fn game_class_statics_exact(&self, class: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                selection.on(class).iter().all(|m| statics_kept(m, class))
            }
        }
    }

    /// Whether nothing in the pack stores into the array the accessor getter
    /// `mixin.name(descriptor)` hands out ([`crate::runtime::array_alias`], P3's F-1). Only a launch that
    /// scanned the whole pack knows: false without a selection, even for `Absent`.
    pub(crate) fn game_array_kept(&self, mixin: &str, name: &str, descriptor: &str) -> bool {
        let GameMixins::Selected(selection) = &*self.game_mixins else {
            return false;
        };
        selection
            .arrays_kept
            .iter()
            .any(|a| a.mixin == mixin && a.name == name && a.descriptor == descriptor)
    }

    /// Whether no selected game Mixin on `owner` may run in, replace or reshape
    /// `owner.name(descriptor)`, nor change its receivers' fields from a constructor
    /// (module docs). `Absent`: true; `Pending`: false.
    pub fn game_method_exact(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                let blocker = selection.on(owner).iter().find_map(|m| {
                    method_blocker(m, owner, name, Some(descriptor))
                        .map(|why| (&m.summary.mixin, why))
                });
                let Some((mixin, why)) = blocker else {
                    return true;
                };
                // Once per method: which Mixin makes it counted, for the launch's log.
                let key = format!("{owner}.{name}{descriptor}");
                if let Ok(mut refused) = selection.refused.lock()
                    && refused.insert(key.clone())
                {
                    eprintln!("decaf: game mixin gate: {key} counted under {mixin}: {why}");
                }
                false
            }
        }
    }

    /// Class-level: whether every selected game Mixin on `class` only shadows, reads fields,
    /// adds `@Unique` members or initializes its own fields ([`class_safe`]). For answers about
    /// a value class's instances (record components, accessors, captured enum or record
    /// fields). `Absent`: true; `Pending`: false.
    pub fn game_class_exact(&self, class: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => selection.on(class).iter().all(|m| class_safe(m)),
        }
    }

    /// The enums w1220-p1 and p1b captured (`PushReaction`, `OffsetType`, `Direction$Plane`):
    /// their constants and `values()` stand while no selected game Mixin on the enum does more than
    /// [`class_safe`] allows. Every other modelled game enum answers as before.
    pub(crate) fn enum_constants_exact(&self, owner: &str) -> bool {
        !matches!(
            owner,
            crate::runtime::bootstrap_constants::PUSH_REACTION
                | crate::runtime::bootstrap_constants::OFFSET_TYPE
                | DIRECTION_PLANE
        ) || self.game_class_exact(owner)
    }

    /// A captured vanilla `TagKey`/`ResourceKey` static (`vanilla_values::captured_tag_static`,
    /// `vanilla_registry_keys::captured_key_static`): the interned key while
    /// [`Self::game_static_exact`] holds, else a counted call.
    pub(crate) fn captured_vanilla_static(
        &mut self,
        r: &MethodRef,
    ) -> Option<Result<Value, NativeError>> {
        let value = crate::runtime::vanilla_values::captured_tag_static(r)
            .or_else(|| crate::runtime::vanilla_registry_keys::captured_key_static(r))?;
        Some(
            if self.game_static_exact(&r.owner, &r.name, &r.descriptor) {
                Ok(value)
            } else {
                self.unknown_host_call(r)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;
    use crate::runtime::{Host, HostRef};

    const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
    const COLOR_DESC: &str = "Lnet/minecraft/world/level/block/ColorCollection;";
    const BLOCK_POS: &str = "net/minecraft/core/BlockPos";
    const PROPS: &str = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";

    /// The annotations these fixtures use beyond `mixin_handlers::testing::ANNOTATIONS`, and
    /// the mod classes their handlers call.
    const STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; public @interface Overwrite {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyArg { String[] method() default {}; At at(); int index() default -1; }",
        ),
        (
            "com/llamalad7/mixinextras/expression/Definition.java",
            "package com.llamalad7.mixinextras.expression; public @interface Definition { String id(); String[] method() default {}; String[] field() default {}; }",
        ),
        (
            "com/llamalad7/mixinextras/expression/Definitions.java",
            "package com.llamalad7.mixinextras.expression; public @interface Definitions { Definition[] value(); }",
        ),
        (
            "com/llamalad7/mixinextras/expression/Expression.java",
            "package com.llamalad7.mixinextras.expression; public @interface Expression { String[] value(); }",
        ),
        (
            "demo/Absent.java",
            "package demo; public class Absent { public static void call() {} }",
        ),
    ];

    /// debugify's `mc223153.BlocksMixin`, re-declared: one `@ModifyArg` on the `Properties` of
    /// `Blocks.register(BlockItemId, Properties)` for `RAW_COPPER_BLOCK` in `Blocks.<clinit>`.
    const COPPER_SOUND: (&str, &str) = (
        "demo/CopperSound.java",
        "package demo;\n\
         import org.spongepowered.asm.mixin.Mixin;\n\
         import org.spongepowered.asm.mixin.injection.*;\n\
         import com.llamalad7.mixinextras.expression.*;\n\
         @Mixin(targets = \"net.minecraft.world.level.block.Blocks\")\n\
         public class CopperSound {\n\
           @Definitions({\n\
             @Definition(id = \"register\", method = \"Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;\"),\n\
             @Definition(id = \"RAW_COPPER_BLOCK\", field = \"Lnet/minecraft/references/BlockItemIds;RAW_COPPER_BLOCK:Lnet/minecraft/references/BlockItemId;\")\n\
           })\n\
           @Expression(\"register(RAW_COPPER_BLOCK, ?)\")\n\
           @ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\"))\n\
           private static Object copper(Object properties) { return properties; }\n\
         }\n",
    );

    /// The same shape aimed at the call that builds `Blocks.WOOL`.
    const WOOL_ARG: (&str, &str) = (
        "demo/WoolArg.java",
        "package demo;\n\
         import org.spongepowered.asm.mixin.Mixin;\n\
         import org.spongepowered.asm.mixin.injection.*;\n\
         import com.llamalad7.mixinextras.expression.*;\n\
         @Mixin(targets = \"net.minecraft.world.level.block.Blocks\")\n\
         public class WoolArg {\n\
           @Definitions({\n\
             @Definition(id = \"registerBlocks\", method = \"Lnet/minecraft/world/level/block/ColorCollection;registerBlocks(Lnet/minecraft/world/level/block/ColorCollection;Lorg/apache/commons/lang3/function/TriFunction;Ljava/util/function/BiFunction;Ljava/util/function/Function;)Lnet/minecraft/world/level/block/ColorCollection;\"),\n\
             @Definition(id = \"WOOL\", field = \"Lnet/minecraft/references/BlockItemIds;WOOL:Lnet/minecraft/world/level/block/ColorCollection;\")\n\
           })\n\
           @Expression(\"registerBlocks(WOOL, ?, ?, ?)\")\n\
           @ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\"))\n\
           private static Object wool(Object factory) { return factory; }\n\
         }\n",
    );

    /// A literal `INVOKE` on the same call.
    const WOOL_INVOKE: (&str, &str) = (
        "demo/WoolInvoke.java",
        "package demo;\n\
         import org.spongepowered.asm.mixin.Mixin;\n\
         import org.spongepowered.asm.mixin.injection.*;\n\
         @Mixin(targets = \"net.minecraft.world.level.block.Blocks\")\n\
         public class WoolInvoke {\n\
           @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/ColorCollection;registerBlocks(Lnet/minecraft/world/level/block/ColorCollection;Lorg/apache/commons/lang3/function/TriFunction;Ljava/util/function/BiFunction;Ljava/util/function/Function;)Lnet/minecraft/world/level/block/ColorCollection;\"))\n\
           private static Object wool(Object factory) { return factory; }\n\
         }\n",
    );

    /// fabric registry-sync's `BlocksMixin` shape: a non-cancellable `<clinit>` handler whose
    /// closure the walk cannot follow (`demo/Absent` is left out of the lookup).
    fn listener(point: &str) -> (String, String) {
        let name = format!("Listener{point}");
        (
            format!("demo/{name}.java"),
            format!(
                "package demo;\n\
                 import org.spongepowered.asm.mixin.Mixin;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(targets = \"net.minecraft.world.level.block.Blocks\")\n\
                 public class {name} {{\n\
                   @Inject(method = \"<clinit>\", at = @At(\"{point}\"))\n\
                   private static void listen(CallbackInfo ci) {{ demo.Absent.call(); }}\n\
                 }}\n"
            ),
        )
    }

    /// lithium's `BlockPosMixin` shape (an `@Overwrite` of `above`), and a value-altering
    /// handler on the constructor call that builds `BlockPos.ZERO`.
    const POS_MIXINS: &[(&str, &str)] = &[
        (
            "demo/Above.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.core.BlockPos\")\n\
             public class Above { @Overwrite public Object above() { return null; } }\n",
        ),
        (
            "demo/ZeroArg.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             @Mixin(targets = \"net.minecraft.core.BlockPos\")\n\
             public class ZeroArg {\n\
               @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/core/BlockPos;<init>(III)V\"))\n\
               private static int x(int x) { return 1; }\n\
             }\n",
        ),
        (
            "demo/VecInit.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Vec3i\")\n\
             public class VecInit {\n\
               @Shadow private int x;\n\
               @Inject(method = \"<init>(III)V\", at = @At(\"RETURN\"))\n\
               private void init(int x, int y, int z, CallbackInfo ci) { this.x = 5; }\n\
             }\n",
        ),
        (
            "demo/StrengthHook.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\")\n\
             public class StrengthHook {\n\
               @Inject(method = \"strength\", at = @At(\"HEAD\"), cancellable = true)\n\
               private void strength(float f, CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/BlockId.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\")\n\
             public class BlockId {\n\
               @Shadow Object id;\n\
               @Unique public Object blockId() { return id; }\n\
             }\n",
        ),
        (
            "demo/MutableColor.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.world.level.material.MapColor\")\n\
             public class MutableColor { @Shadow @Mutable @Final public static Object STONE; }\n",
        ),
        (
            "demo/PlainsCancel.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.biome.Biomes\")\n\
             public class PlainsCancel {\n\
               @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true)\n\
               private static void stop(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/ChainCancel.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.ChainBlock\")\n\
             public class ChainCancel {\n\
               @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true)\n\
               private static void stop(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/EggStep.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.TurtleEggBlock\")\n\
             public class EggStep {\n\
               @Inject(method = \"stepOn\", at = @At(\"HEAD\"), cancellable = true)\n\
               private void stop(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/EggClinit.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.TurtleEggBlock\")\n\
             public class EggClinit {\n\
               @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true)\n\
               private static void stop(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/WallShapes.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.WallBlock\")\n\
             public class WallShapes {\n\
               @Inject(method = \"makeShapes\", at = @At(\"HEAD\"))\n\
               private void keep(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/DirSteps.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public class DirSteps {\n\
               private int offsetX;\n\
               @Inject(method = \"<init>\", at = @At(\"RETURN\"))\n\
               private void reinit(CallbackInfo ci) { this.offsetX = 1; }\n\
               @Overwrite public int getStepX() { return this.offsetX; }\n\
             }\n",
        ),
        (
            "demo/WallCache.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.WallBlock\")\n\
             public class WallCache {\n\
               @Unique private static final java.util.Map<Object, Object> SHAPE_CACHE = new java.util.HashMap<>();\n\
               @Inject(method = \"makeShapes\", at = @At(\"HEAD\"))\n\
               private void keep(CallbackInfo ci) { SHAPE_CACHE.size(); }\n\
             }\n",
        ),
        (
            "demo/WallShadowsStatic.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.WallBlock\")\n\
             public class WallShadowsStatic {\n\
               private static int UPDATE_ALL = 3;\n\
               @Inject(method = \"makeShapes\", at = @At(\"HEAD\"))\n\
               private void keep(CallbackInfo ci) { UPDATE_ALL++; }\n\
             }\n",
        ),
        (
            "demo/WallStaticCall.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.WallBlock\")\n\
             public class WallStaticCall {\n\
               @Shadow private static Object rotateTest() { return null; }\n\
               @Unique private static final Object SHAPE = rotateTest();\n\
             }\n",
        ),
        (
            "demo/DirCtorCall.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public abstract class DirCtorCall {\n\
               @Shadow public abstract int getStepX();\n\
               private int offsetX;\n\
               @Inject(method = \"<init>\", at = @At(\"RETURN\"))\n\
               private void reinit(CallbackInfo ci) { this.offsetX = getStepX(); }\n\
             }\n",
        ),
        (
            "demo/DirStaticCache.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public class DirStaticCache {\n\
               private static int[] cache;\n\
               private int offsetX;\n\
               @Inject(method = \"<init>\", at = @At(\"RETURN\"))\n\
               private void reinit(CallbackInfo ci) { this.offsetX = 1; }\n\
             }\n",
        ),
        (
            "demo/DirData.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public class DirData {\n\
               @Shadow private int data3d;\n\
               @Inject(method = \"<init>\", at = @At(\"RETURN\"))\n\
               private void reinit(CallbackInfo ci) { this.data3d = 0; }\n\
             }\n",
        ),
        (
            "demo/DirIdMap.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public class DirIdMap {\n\
               @Inject(method = \"get3DDataValue\", at = @At(\"HEAD\"))\n\
               private void seen(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/DirName.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction\")\n\
             public class DirName {\n\
               @Overwrite public String getSerializedName() { return \"x\"; }\n\
             }\n",
        ),
        (
            "demo/FenceRope.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.FenceBlock\")\n\
             public class FenceRope {\n\
               @Inject(method = \"connectsTo\", at = @At(\"HEAD\"), cancellable = true)\n\
               private void rope(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/ChainDuck.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             @Mixin(targets = \"net.minecraft.world.level.block.ChainBlock\")\n\
             public class ChainDuck implements Duck {\n\
               public Object decafDuck() { return null; }\n\
             }\n",
        ),
        (
            "demo/PlaneHook.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Direction$Plane\")\n\
             public class PlaneHook {\n\
               @Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
               private static void after(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/Duck.java",
            "package demo;\n\
             public interface Duck { Object decafDuck(); }\n",
        ),
        (
            "net/minecraft/resources/ResourceKey.java",
            "package net.minecraft.resources;\n\
             public class ResourceKey {}\n",
        ),
        (
            "demo/BiomesRegister.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import net.minecraft.resources.ResourceKey;\n\
             @Mixin(targets = \"net.minecraft.world.level.biome.Biomes\")\n\
             public class BiomesRegister {\n\
               private static ResourceKey register(String name) { return null; }\n\
             }\n",
        ),
        (
            "demo/BiomesUnique.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             @Mixin(targets = \"net.minecraft.world.level.biome.Biomes\")\n\
             public class BiomesUnique {\n\
               @Shadow public static Object PLAINS;\n\
               @Unique private static Object decafPlains() { return PLAINS; }\n\
             }\n",
        ),
        (
            "demo/BiomesDuck.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             @Mixin(targets = \"net.minecraft.world.level.biome.Biomes\")\n\
             public class BiomesDuck implements Duck {\n\
               public Object decafDuck() { return null; }\n\
             }\n",
        ),
    ];

    /// Compile `extra` with the stubs; `None` without javac.
    fn classes(extra: &[(String, String)]) -> Option<BTreeMap<String, ClassFile>> {
        let mut sources: Vec<(&str, &str)> = STUBS.to_vec();
        sources.extend([COPPER_SOUND, WOOL_ARG, WOOL_INVOKE]);
        sources.extend_from_slice(POS_MIXINS);
        sources.extend(extra.iter().map(|(p, b)| (p.as_str(), b.as_str())));
        let compiled = javac("game-mixin-gate", &sources)?;
        Some(
            compiled
                .values()
                .map(|bytes| {
                    let file = ClassFile::parse(bytes).unwrap();
                    (file.name.to_string(), file)
                })
                .filter(|(name, _)| name != "demo/Absent")
                .collect(),
        )
    }

    /// A host whose selection is `mixins` (internal name, game target).
    fn host(classes: &BTreeMap<String, ClassFile>, mixins: &[(&str, &str)]) -> StdHost {
        let lookup = |name: &str| classes.get(name);
        let mut selected: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (mixin, target) in mixins {
            let targets = selected.entry((*mixin).into()).or_default();
            targets.insert((*target).into());
        }
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
            &selected,
            Vec::new(),
            &lookup,
        ))));
        host
    }

    fn get(host: &mut StdHost, owner: &str, name: &str, descriptor: &str) -> (Value, usize) {
        let before = host.unknown_host_call_count();
        let value = host
            .get_static(&MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            })
            .unwrap();
        (value, host.unknown_host_call_count() - before)
    }

    /// A handler whose closure was cut short may store to the target past the cap, so the rule
    /// does not keep the class's statics on the stores it names.
    #[test]
    fn a_cut_closure_keeps_no_static() {
        use crate::runtime::mixin_handlers::Effects;
        let summary = |cut: bool| MixinSummary {
            mixin: "demo/M".into(),
            targets: vec!["net/minecraft/T".into()],
            interfaces: Vec::new(),
            added_fields: Vec::new(),
            mutable: Vec::new(),
            members: vec![MemberSummary {
                name: "h".into(),
                descriptor: "()V".into(),
                access: 0,
                role: Role::Injector("Inject".into()),
                selectors: vec![Selector::Exact {
                    name: "tick".into(),
                    descriptor: None,
                }],
                points: vec![Point::Head],
                cancellable: false,
                effects: Effects {
                    reflection: ["java/lang/Class#getDeclaredField".to_owned()].into(),
                    cut,
                    ..Effects::default()
                },
            }],
            opaque: None,
        };
        let reach = ClinitReach::pinned(&[], false);
        assert!(keeps_with_own_fields(&summary(false), true, &reach));
        assert!(!keeps_with_own_fields(&summary(true), true, &reach));
    }

    #[test]
    fn no_selection_answers_and_a_pending_one_counts() {
        let mut host = StdHost::new();
        assert!(host.game_static_exact(BLOCKS, "WOOL", COLOR_DESC));
        assert!(host.game_method_exact(PROPS, "strength", "(F)V"));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.game_static_exact(BLOCKS, "WOOL", COLOR_DESC));
        assert!(!host.game_static_exact(BLOCK_POS, "ZERO", "Lnet/minecraft/core/BlockPos;"));
        assert!(!host.game_method_exact(PROPS, "strength", "(F)V"));
        assert!(!host.game_class_exact("net/minecraft/world/level/block/ColorCollection"));
    }

    /// The facts pin the dataflow `debugify`'s expression must miss: the colour fields come from
    /// `ColorCollection.registerBlocks`, `COPPER_CHEST` from `WeatheringCopperCollection`, and
    /// none of them from `Blocks.register(BlockItemId, Properties)`.
    #[test]
    fn colour_field_facts_follow_the_clinit_dataflow() {
        let wool = fact(BLOCKS, "WOOL").unwrap();
        assert!(wool.producers.contains("<clinit>"));
        let register_blocks = (
            "net/minecraft/world/level/block/ColorCollection".to_owned(),
            "registerBlocks".to_owned(),
            "(Lnet/minecraft/world/level/block/ColorCollection;Lorg/apache/commons/lang3/function/TriFunction;Ljava/util/function/BiFunction;Ljava/util/function/Function;)Lnet/minecraft/world/level/block/ColorCollection;".to_owned(),
        );
        assert!(wool.calls.contains(&register_blocks));
        for field in [
            "BED",
            "WOOL",
            "WOOL_STAIRS",
            "WOOL_SLAB",
            "STAINED_GLASS",
            "DYED_TERRACOTTA",
            "STAINED_GLASS_PANE",
            "CARPET",
            "BANNER",
            "WALL_BANNER",
            "DYED_SHULKER_BOX",
            "GLAZED_TERRACOTTA",
            "CONCRETE",
            "CONCRETE_STAIRS",
            "CONCRETE_SLAB",
            "CONCRETE_POWDER",
            "DYED_CANDLE",
            "DYED_CANDLE_CAKE",
            "COPPER_CHEST",
        ] {
            let fact = fact(BLOCKS, field).unwrap_or_else(|| panic!("{field}"));
            assert!(
                !fact.calls.iter().any(|(_, name, desc)| name == "register"
                    && desc.starts_with("(Lnet/minecraft/references/BlockItemId;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)")),
                "{field}"
            );
            assert!(
                !fact
                    .reads
                    .iter()
                    .any(|(_, name, _)| name == "RAW_COPPER_BLOCK")
            );
        }
        // `DYED_CANDLE_CAKE`'s lambdas read `CANDLE_CAKE`, built by its own `register` call.
        let cake = fact(BLOCKS, "DYED_CANDLE_CAKE").unwrap();
        assert!(cake.reads.iter().any(|(_, name, _)| name == "CANDLE_CAKE"));
        assert!(
            fact(BLOCK_POS, "ZERO").unwrap().super_producers
                == [("net/minecraft/core/Vec3i".to_owned(), "<init>".to_owned())]
        );
        assert!(fact(BLOCKS, "STONE").is_none());
    }

    #[test]
    fn a_clinit_handler_off_the_dataflow_keeps_the_colour_fields() {
        let Some(classes) = classes(&[listener("TAIL"), listener("HEAD")]) else {
            return;
        };
        // debugify's shape and registry-sync's TAIL shape: every answered `Blocks` static stands.
        let host = host(
            &classes,
            &[("demo/CopperSound", BLOCKS), ("demo/ListenerTAIL", BLOCKS)],
        );
        for field in ["WOOL", "BED", "DYED_CANDLE_CAKE", "CONCRETE_POWDER"] {
            assert!(host.game_static_exact(BLOCKS, field, COLOR_DESC), "{field}");
        }
        assert!(host.game_static_exact(
            BLOCKS,
            "COPPER_CHEST",
            "Lnet/minecraft/world/level/block/WeatheringCopperCollection;"
        ));
        // A field without a fact table is class-level: debugify's handler counts it.
        assert!(!host.game_static_exact(
            BLOCKS,
            "STONE",
            "Lnet/minecraft/world/level/block/Block;"
        ));
        // The older class-level gates see debugify's injector too.
        assert!(!host.pack_mixin_configs(BLOCKS).is_empty());
    }

    #[test]
    fn a_clinit_handler_on_the_dataflow_counts_the_colour_fields() {
        let Some(classes) = classes(&[listener("TAIL"), listener("HEAD")]) else {
            return;
        };
        for mixin in ["demo/WoolArg", "demo/WoolInvoke"] {
            let host = host(&classes, &[(mixin, BLOCKS)]);
            assert!(
                !host.game_static_exact(BLOCKS, "WOOL", COLOR_DESC),
                "{mixin}"
            );
            // WOOL_STAIRS zips WOOL, so its dataflow holds the same call.
            assert!(
                !host.game_static_exact(BLOCKS, "WOOL_STAIRS", COLOR_DESC),
                "{mixin}"
            );
        }
        // The expression names `BlockItemIds.WOOL`: BED's dataflow reads `BlockItemIds.BED`, but
        // it calls `registerBlocks` too, so it counts as well.
        let wool_arg = host(&classes, &[("demo/WoolArg", BLOCKS)]);
        assert!(!wool_arg.game_static_exact(BLOCKS, "BED", COLOR_DESC));
        // A handler the walk cannot follow, before the stores: counted.
        let head = host(&classes, &[("demo/ListenerHEAD", BLOCKS)]);
        assert!(!head.game_static_exact(BLOCKS, "WOOL", COLOR_DESC));
    }

    #[test]
    fn block_pos_zero_counts_under_a_handler_on_its_constructor() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let zero = "Lnet/minecraft/core/BlockPos;";
        let mut plain = host(&classes, &[("demo/Above", BLOCK_POS)]);
        let (value, counted) = get(&mut plain, BLOCK_POS, "ZERO", zero);
        assert_eq!(counted, 0);
        assert!(matches!(&value, Value::Host(h) if h.static_root() == Some("BlockPos.ZERO")));
        for (mixin, target) in [
            ("demo/ZeroArg", BLOCK_POS),
            ("demo/VecInit", "net/minecraft/core/Vec3i"),
        ] {
            let mut mixed = host(&classes, &[(mixin, target)]);
            let (value, counted) = get(&mut mixed, BLOCK_POS, "ZERO", zero);
            assert_eq!(counted, 1, "{mixin}");
            assert!(
                !matches!(&value, Value::Host(h) if h.static_root().is_some()),
                "{mixin}"
            );
        }
    }

    #[test]
    fn captured_statics_count_under_a_mixin_on_their_class() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let biomes = "net/minecraft/world/level/biome/Biomes";
        let key = "Lnet/minecraft/resources/ResourceKey;";
        let map_color = "net/minecraft/world/level/material/MapColor";
        let color = "Lnet/minecraft/world/level/material/MapColor;";
        let mut plain = StdHost::new();
        assert_eq!(get(&mut plain, biomes, "PLAINS", key).1, 0);
        assert_eq!(get(&mut plain, map_color, "STONE", color).1, 0);
        let mut mixed = host(
            &classes,
            &[
                ("demo/PlainsCancel", biomes),
                ("demo/MutableColor", map_color),
            ],
        );
        assert_eq!(get(&mut mixed, biomes, "PLAINS", key).1, 1);
        // A @Mutable static shadow may change MapColor's statics: the pack map lists it too.
        assert!(!mixed.pack_mixin_configs(map_color).is_empty());
        assert_eq!(get(&mut mixed, map_color, "STONE", color).1, 1);
        // Class-level: every captured field of a mixed class counts, not only the one named.
        assert_eq!(get(&mut mixed, biomes, "SUNFLOWER_PLAINS", key).1, 1);
        assert_eq!(get(&mut mixed, map_color, "GRASS", color).1, 1);
        // Another class's captured fields stand.
        assert_eq!(
            get(
                &mut mixed,
                "net/minecraft/world/level/levelgen/presets/WorldPresets",
                "NORMAL",
                key
            )
            .1,
            0
        );
    }

    /// A Mixin of `@Shadow` and `@Unique` members keeps a class's statics, and so does a duck
    /// Mixin (a new method and a fieldless leaf interface: P3's `keeps_declared_statics`
    /// against `Biomes`' pinned reach); a plain method with the signature of one `<clinit>`
    /// runs (`register`, merged as an implicit overwrite) does not.
    #[test]
    fn a_selected_mixin_gates_by_what_it_does() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let biomes = "net/minecraft/world/level/biome/Biomes";
        let key = "Lnet/minecraft/resources/ResourceKey;";
        for (mixin, counted) in [
            ("demo/PlainsCancel", 1),
            ("demo/BiomesUnique", 0),
            ("demo/BiomesDuck", 0),
            ("demo/BiomesRegister", 1),
        ] {
            let mut host = host(&classes, &[(mixin, biomes)]);
            assert_eq!(get(&mut host, biomes, "PLAINS", key).1, counted, "{mixin}");
        }
    }

    /// The weaver's rows select nothing, and one the selection lacks is told.
    #[test]
    fn a_weaver_row_the_selection_lacks_is_unlisted() {
        let row = |mixin: &str, targets: &[&str]| SelectedRow {
            mod_id: "demo".into(),
            mixin: mixin.into(),
            targets: targets.iter().map(|t| (*t).into()).collect(),
        };
        let selected = BTreeMap::from([(
            "demo/A".to_owned(),
            BTreeSet::from(["net/minecraft/X".to_owned(), "net/minecraft/Y".to_owned()]),
        )]);
        let build = |rows| Selection::build(&selected, rows, &|_| None);
        let same = build(vec![row("demo/A", &["net/minecraft/X"])]);
        assert!(same.unlisted().is_empty());
        assert_eq!(same.on("net/minecraft/X")[0].mod_id, "demo");
        let more = build(vec![
            row("demo/A", &["net/minecraft/X", "net/minecraft/Z"]),
            row("demo/Added", &["net/minecraft/X"]),
        ]);
        assert_eq!(
            more.unlisted(),
            [
                row("demo/A", &["net/minecraft/Z"]),
                row("demo/Added", &["net/minecraft/X"])
            ]
        );
        assert_eq!(more.on("net/minecraft/X").len(), 1);
    }

    /// w1220-p3's stops: a base's static alias is the captured `BlockStateProperties` value,
    /// counted under a Mixin that may change the alias class's statics and kept under a duck
    /// Mixin (w1220-p3's pinned reach: carpet's on `ChainBlock`, slot 17); `Direction$Plane`'s constants are its enum markers, counted under any Mixin
    /// on the enum that does more than [`class_safe`] allows.
    #[test]
    fn base_aliases_and_plane_constants_follow_the_selection() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let block = "net/minecraft/world/level/block/";
        let properties = "Lnet/minecraft/world/level/block/state/properties/";
        let boolean = format!("{properties}BooleanProperty;");
        let enumeration = format!("{properties}EnumProperty;");
        let chain = format!("{block}ChainBlock");
        let property =
            |field: &str| Value::Host(HostRef::new(crate::runtime::HostKind::BlockStateProperty, field));
        let mut plain = StdHost::new();
        for (owner, name, desc, field) in [
            (chain.clone(), "WATERLOGGED", &boolean, "WATERLOGGED"),
            (
                format!("{block}DoorBlock"),
                "FACING",
                &enumeration,
                "HORIZONTAL_FACING",
            ),
            (
                format!("{block}ShulkerBoxBlock"),
                "FACING",
                &enumeration,
                "FACING",
            ),
        ] {
            assert_eq!(
                get(&mut plain, &owner, name, desc),
                (property(field), 0),
                "{owner}"
            );
        }
        let mut cancel = host(&classes, &[("demo/ChainCancel", &chain)]);
        assert_eq!(get(&mut cancel, &chain, "WATERLOGGED", &boolean).1, 1);
        let mut duck = host(&classes, &[("demo/ChainDuck", &chain)]);
        assert_eq!(
            get(&mut duck, &chain, "WATERLOGGED", &boolean),
            (property("WATERLOGGED"), 0)
        );

        let plane_desc = format!("L{DIRECTION_PLANE};");
        let marker = Value::Ref(Some(format!("enum/{DIRECTION_PLANE}/HORIZONTAL")));
        assert_eq!(
            get(&mut plain, DIRECTION_PLANE, "HORIZONTAL", &plane_desc),
            (marker, 0)
        );
        let mut hooked = host(&classes, &[("demo/PlaneHook", DIRECTION_PLANE)]);
        assert_eq!(
            get(&mut hooked, DIRECTION_PLANE, "HORIZONTAL", &plane_desc).1,
            1
        );
        assert!(!hooked.game_enum_exact(DIRECTION_PLANE));
    }

    /// `TurtleEggBlock`, `WallBlock` and `FenceBlock` have a pinned `<clinit>` reach
    /// ([`PINNED_REACH`]). A Mixin injecting into a method `<clinit>` never runs (axiom's and
    /// openpartiesandclaims' egg Mixins, modernfix's wall shapes, farmersdelight's `connectsTo`
    /// handler on `FenceBlock`, which has no `<clinit>`, all in the 198 pack) keeps `HATCH` and
    /// `UP` answered and leaves the pack map empty; a cancellable `<clinit>` handler counts them
    /// and is listed.
    #[test]
    fn alias_owners_with_a_pinned_reach_keep_their_statics() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let block = "net/minecraft/world/level/block/";
        let properties = "Lnet/minecraft/world/level/block/state/properties/";
        let (egg, wall) = (
            format!("{block}TurtleEggBlock"),
            format!("{block}WallBlock"),
        );
        let integer = format!("{properties}IntegerProperty;");
        let boolean = format!("{properties}BooleanProperty;");
        let mut plain = StdHost::new();
        let (hatch, counted) = get(&mut plain, &egg, "HATCH", &integer);
        assert!(matches!(hatch, Value::Host(_)) && counted == 0, "{hatch:?}");
        let (up, counted) = get(&mut plain, &wall, "UP", &boolean);
        assert!(matches!(up, Value::Host(_)) && counted == 0, "{up:?}");

        let fence = format!("{block}FenceBlock");
        let mut kept = host(
            &classes,
            &[
                ("demo/EggStep", &egg),
                ("demo/WallShapes", &wall),
                ("demo/FenceRope", &fence),
            ],
        );
        assert!(kept.pack_mixin_configs(&egg).is_empty());
        assert!(kept.pack_mixin_configs(&wall).is_empty());
        assert!(kept.pack_mixin_configs(&fence).is_empty());
        assert_eq!(get(&mut kept, &egg, "HATCH", &integer), (hatch, 0));
        assert_eq!(get(&mut kept, &wall, "UP", &boolean), (up, 0));

        let mut cancel = host(&classes, &[("demo/EggClinit", &egg)]);
        assert!(!cancel.pack_mixin_configs(&egg).is_empty());
        assert_eq!(get(&mut cancel, &egg, "HATCH", &integer).1, 1);
    }

    /// `Direction` has a pinned reach ([`PINNED_REACH`]) and [`keeps_with_own_fields`]:
    /// a Mixin that adds an instance field, sets it at `<init>` `RETURN` and overwrites a
    /// method `<clinit>` never runs (lithium's `fast_blockpos.DirectionMixin` in the 198
    /// pack) keeps `Direction` out of the pack map, so P3's `created/enums.rs` may answer
    /// `EnumProperty.create` over it. Adding a static (`Direction` has no pinned
    /// [`RESOLVABLE_STATICS`] to check it against), running target code or writing a
    /// vanilla field from the constructor, hooking a method `<clinit>` runs, or replacing
    /// `getSerializedName` (which `EnumProperty` reads) each keeps it listed and its statics
    /// counted.
    #[test]
    fn direction_keeps_its_statics_under_mixins_that_add_instance_fields() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let desc = format!("L{DIRECTION};");
        let kept = host(&classes, &[("demo/DirSteps", DIRECTION)]);
        assert!(kept.pack_mixin_configs(DIRECTION).is_empty());
        assert!(kept.game_static_exact(DIRECTION, "NORTH", &desc));
        for mixin in [
            "demo/DirStaticCache",
            "demo/DirCtorCall",
            "demo/DirData",
            "demo/DirIdMap",
            "demo/DirName",
        ] {
            let mixed = host(&classes, &[(mixin, DIRECTION)]);
            assert!(!mixed.pack_mixin_configs(DIRECTION).is_empty(), "{mixin}");
            assert!(
                !mixed.game_static_exact(DIRECTION, "NORTH", &desc),
                "{mixin}"
            );
        }
    }

    /// modernfix's `deduplicate_wall_shapes.WallBlockMixin` shape: `@Unique` static caches its
    /// static initializer creates, used from a handler in a method `WallBlock.<clinit>` never
    /// runs. [`keeps_with_own_fields`] keeps `WallBlock` out of the pack map and `UP` answered
    /// (the client's diagonalblocks and the server's mcwfences stop at a counted `WallBlock#UP`
    /// under it). An added static whose name and descriptor an inherited one has
    /// (`Block.UPDATE_ALL:I`), or a static initializer that runs target code, is listed and
    /// counts `UP`.
    #[test]
    fn wall_block_keeps_its_statics_under_static_caches_of_its_own() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let wall = "net/minecraft/world/level/block/WallBlock";
        let boolean = "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
        let (up, counted) = get(&mut StdHost::new(), wall, "UP", boolean);
        assert!(matches!(up, Value::Host(_)) && counted == 0, "{up:?}");
        let mut kept = host(&classes, &[("demo/WallCache", wall)]);
        assert!(kept.pack_mixin_configs(wall).is_empty());
        assert_eq!(get(&mut kept, wall, "UP", boolean), (up, 0));
        for mixin in ["demo/WallShadowsStatic", "demo/WallStaticCall"] {
            let mut mixed = host(&classes, &[(mixin, wall)]);
            assert!(!mixed.pack_mixin_configs(wall).is_empty(), "{mixin}");
            assert_eq!(get(&mut mixed, wall, "UP", boolean).1, 1, "{mixin}");
        }
    }

    #[test]
    fn a_setter_handler_counts_the_setter_and_the_builder() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let strength = format!("(F)L{PROPS};");
        let unique = host(&classes, &[("demo/BlockId", PROPS)]);
        assert!(unique.game_method_exact(PROPS, "strength", &strength));
        assert!(unique.game_class_exact(PROPS));
        let mut hooked = host(&classes, &[("demo/StrengthHook", PROPS)]);
        assert!(!hooked.game_method_exact(PROPS, "strength", &strength));
        assert!(hooked.game_method_exact(
            PROPS,
            "sound",
            "(Lnet/minecraft/world/level/block/SoundType;)V"
        ));
        let mut deltas = Vec::new();
        for host in [&mut StdHost::new(), &mut hooked] {
            let receiver = Value::Ref(Some("block-properties#gate".into()));
            let call = |name: &str, descriptor: &str| MethodRef {
                owner: PROPS.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            host.property_builder_call(&call("<init>", "()V"), &receiver, &[])
                .unwrap();
            let before = host.unknown_host_call_count();
            let answer = host
                .property_builder_call(
                    &call("strength", &strength),
                    &receiver,
                    &[Value::Float(1.5)],
                )
                .unwrap();
            assert_eq!(answer, Some(receiver.clone()));
            deltas.push(host.unknown_host_call_count() - before);
        }
        assert_eq!(deltas[1], deltas[0] + 1);
        assert!(
            !hooked
                .block_property_builders
                .contains_key("block-properties#gate")
        );
    }

    /// The shapes the 198 pack selects on the two Properties builders (fabric-item-api's
    /// `@Shadow @Mutable @Final model` with a merged `modelId`, architectury's `@Unique` tab
    /// fields, Kiwi's settings field, BetterNether's accessor interface, fabric-block-api's
    /// plain `blockId`) leave every vanilla builder method as vanilla runs it: none runs in it.
    /// The Mixins' own methods are theirs, `@Unique` or not, so asking about one counts.
    #[test]
    fn builder_mixins_that_only_add_members_keep_the_setters() {
        let item = "net/minecraft/world/item/Item$Properties";
        let source = |name: &str, target: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.Accessor;\n\
                     @Mixin(targets = \"{target}\")\n\
                     {body}\n"
                ),
            )
        };
        let item_dotted = "net.minecraft.world.item.Item$Properties";
        let props_dotted = "net.minecraft.world.level.block.state.BlockBehaviour$Properties";
        let Some(classes) = classes(&[
            source(
                "ItemModel",
                item_dotted,
                "public class ItemModel {\n\
                   @Shadow @Mutable @Final private Object model;\n\
                   @Shadow private Object id;\n\
                   public ItemModel modelId(Object name) { this.model = name; return this; }\n\
                   public Object itemId() { return id; }\n\
                 }",
            ),
            source(
                "ItemTab",
                item_dotted,
                "public class ItemTab {\n\
                   @Unique private Object tab;\n\
                   @Unique private Object tabSupplier;\n\
                   public ItemTab arch$tab(Object tab) { this.tab = tab; this.tabSupplier = null; return this; }\n\
                   public Object arch$getTab() { return tab; }\n\
                 }",
            ),
            source(
                "BlockSettings",
                props_dotted,
                "public class BlockSettings {\n\
                   @Unique private Object settings;\n\
                   public Object kiwi$getSettings() { return settings; }\n\
                   public void kiwi$setSettings(Object settings) { this.settings = settings; }\n\
                 }",
            ),
            source(
                "BlockOffsetAccess",
                props_dotted,
                "public interface BlockOffsetAccess {\n\
                   @Accessor(\"offsetFunction\") Object decaf$getOffsetFunction();\n\
                   @Accessor(\"offsetFunction\") void decaf$setOffsetFunction(Object f);\n\
                 }",
            ),
            source(
                "BlockIdPlain",
                props_dotted,
                "public class BlockIdPlain {\n\
                   @Shadow private Object id;\n\
                   public Object blockId() { return id; }\n\
                 }",
            ),
        ]) else {
            return;
        };
        let mut host = host(
            &classes,
            &[
                ("demo/ItemModel", item),
                ("demo/ItemTab", item),
                ("demo/BlockSettings", PROPS),
                ("demo/BlockOffsetAccess", PROPS),
                ("demo/BlockIdPlain", PROPS),
            ],
        );
        let key = "Lnet/minecraft/resources/ResourceKey;";
        for (owner, name, descriptor) in [
            (item, "<init>", "()V".to_owned()),
            (item, "setId", format!("({key})L{item};")),
            (item, "stacksTo", format!("(I)L{item};")),
            (PROPS, "setId", format!("({key})L{PROPS};")),
            (PROPS, "strength", format!("(F)L{PROPS};")),
            (
                PROPS,
                "mapColor",
                format!("(Lnet/minecraft/world/level/material/MapColor;)L{PROPS};"),
            ),
        ] {
            assert!(
                host.game_method_exact(owner, name, &descriptor),
                "{owner}.{name}{descriptor}"
            );
        }
        // The Mixins' own methods: counted, whatever the builder would answer for the name.
        assert!(!host.game_method_exact(item, "modelId", "(Ljava/lang/Object;)Ldemo/ItemModel;"));
        assert!(!host.game_method_exact(item, "arch$tab", "(Ljava/lang/Object;)Ldemo/ItemTab;"));
        assert!(!host.game_method_exact(PROPS, "blockId", "()Ljava/lang/Object;"));
        let unique = host_with_unique_block_id(&classes);
        assert!(!unique.game_method_exact(PROPS, "blockId", "()Ljava/lang/Object;"));
        // Class-level answers about the item builder stay counted under the @Mutable shadow.
        assert!(!host.game_class_exact(item));
        // The builder chain answers with no counted call, as with no Mixin at all.
        let mut deltas = Vec::new();
        for host in [&mut StdHost::new(), &mut host] {
            let receiver = Value::Ref(Some("block-properties#keep".into()));
            let call = |name: &str, descriptor: String| MethodRef {
                owner: PROPS.into(),
                name: name.into(),
                descriptor,
            };
            let before = host.unknown_host_call_count();
            host.property_builder_call(&call("<init>", "()V".into()), &receiver, &[])
                .unwrap();
            let answer = host
                .property_builder_call(
                    &call("strength", format!("(F)L{PROPS};")),
                    &receiver,
                    &[Value::Float(1.5)],
                )
                .unwrap();
            assert_eq!(answer, Some(receiver.clone()));
            assert!(
                host.block_property_builders
                    .contains_key("block-properties#keep")
            );
            deltas.push(host.unknown_host_call_count() - before);
        }
        assert_eq!(deltas[1], deltas[0]);
    }

    /// The `@Unique blockId` fixture alone.
    fn host_with_unique_block_id(classes: &BTreeMap<String, ClassFile>) -> StdHost {
        host(classes, &[("demo/BlockId", PROPS)])
    }

    #[test]
    fn expression_targets_need_only_defined_names() {
        let def = |id: &str, method: &str| Annotation {
            descriptor: DEFINITION.into(),
            values: [
                ("id", AnnotationValue::String(id.into())),
                (
                    "method",
                    AnnotationValue::Array(vec![AnnotationValue::String(method.into())].into()),
                ),
            ]
            .into(),
        };
        let expr = |text: &str| Annotation {
            descriptor: EXPRESSION.into(),
            values: [(
                "value",
                AnnotationValue::Array(vec![AnnotationValue::String(text.into())].into()),
            )]
            .into(),
        };
        let call = def("f", "La/B;f(I)V");
        assert!(expression_targets(&[call.clone(), expr("f(?)")]).is_some_and(|t| t.len() == 1));
        for text in [
            "f(1)",
            "f(?) + 1",
            "g(?)",
            "?",
            "new f(?)",
            "f(@(?))",
            "this.f(?)",
        ] {
            assert!(
                expression_targets(&[call.clone(), expr(text)]).is_none(),
                "{text}"
            );
        }
        assert!(Target::parse("Lnet/a/B;<init>(III)V", false).is_some());
        assert!(Target::parse("Lnet/a/B;*", false).is_none());
        assert!(Target::parse("net.a.B.f", false).is_none());
    }

    /// Review P3-4: a handle with a payload never becomes a static root, in any build.
    #[test]
    fn a_static_root_never_replaces_other_provenance() {
        let pig = HostRef::vanilla_entity_type("minecraft:pig").unwrap();
        assert!(pig.with_static_root("X").is_none());
        let plain = HostRef::new(
            crate::runtime::HostKind::GameRegistryObject,
            "game/block/minecraft:stone",
        );
        assert_eq!(
            plain.with_static_root("X").unwrap().static_root(),
            Some("X")
        );
    }
}
