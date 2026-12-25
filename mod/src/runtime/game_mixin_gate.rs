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
//!   (`decaf-hotspot` `mixin::game`) from the weaver's own `filtered_game_mixins`, the game
//!   Mixins of Fabric's configs before any config plugin's `shouldApplyMixin` is asked (a
//!   superset of what real Mixin applies: the weaver never applies one, so it never asks),
//!   together with the session runtime's own selection (w1220-p3's
//!   `Runtime::selected_mixins_targeting`, which also lists woven Mixins Decaf cannot run): a
//!   Mixin either one selects is gated on.
//! * [`StdHost::game_static_exact`]: may a selected handler change the value of `static final`
//!   `owner.field`? Owners with a pinned fact table ([`FACTS`]) get a per-handler proof; any
//!   other owner gets [`statics_kept`]: P3's `keeps_declared_statics` against the class's
//!   pinned `ClinitReach` (a duck Mixin keeps the statics), or class-level for a class with
//!   none: any selected Mixin on it that does more than shadow, read fields through getter
//!   accessors, add `@Unique` members or initialize its own fields, or that adds an
//!   interface, makes the answer count.
//! * [`StdHost::game_method_exact`]: may a selected handler run in, replace or reshape
//!   `owner.name(descriptor)` (`TagKey#hashCode`)?
//! * [`StdHost::game_builder_exact`]: the same for a method of the block or item `Properties`
//!   builder and every method of the builder it runs in turn ([`BUILDER_CALLS`]).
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
//! A handler off the dataflow by its instruction (`@ModifyVariable` at a named call) still writes a
//! local of `<clinit>`: that is harmless only because neither class with facts stores a local
//! there (javap of 26.3: no `*store` in `Blocks.<clinit>` or `BlockPos.<clinit>`). A class whose
//! `<clinit>` keeps a value in a local needs its own rule before it gets facts.
//!
//! The proof covers the owner's own classes: what the value's *factory* class does (`TagKey`,
//! `ResourceKey`, `Identifier`) is the same exposure the earlier `Registries.*` answers have
//! (report residual R2). A Mixin's refmap is not read either: 26.3 ships its own names, so a
//! refmap can only spell out a selector the annotation already gives.
use crate::runtime::array_alias::{ArrayAccessor, PackScan};
use crate::runtime::mixin_handlers::{
    self, CallKey, ClinitReach, FieldKey, MemberSummary, MixinSummary, Owner, Point, Role, Selector,
};
use crate::runtime::{Annotation, AnnotationValue, ClassFile, Cp, MethodRef, NativeError, StdHost, Value};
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

/// The game version every captured 26.3 table of this crate was read from: the inner server jar
/// with sha256 `a362163e...` (the `*_26_3.*` files, [`PINNED_REACH`], P3's pinned reaches). A
/// launch of another version must recapture them first; `decaf-hotspot`'s `real::MINECRAFT`, the
/// only version it launches, is tested against this.
pub const CAPTURED_GAME_VERSION: &str = "26.3";

/// For each method of the two `Properties` builders that runs others of its own class, those it
/// runs in turn: `owner \t name \t descriptor \t callee name \t callee descriptor`, closed over
/// the own `invoke*` sites and the own `LambdaMetafactory` handles (javap `-v -p` of the 26.3
/// server, JDK 25: `hj-scratch/w1220-p1b/capture/builder_calls.py`). `strength(F)` runs
/// `strength(FF)`, `destroyTime` and `explosionResistance`; `of` runs the constructor. The
/// lambdas are listed too, though the stored functions run later: a handler on one changes what
/// the builder holds.
const BUILDER_CALLS: &str = crate::runtime::vendored_builder_calls_26_3_tsv::VENDORED_DATA;

/// (owner, name, descriptor) → the own methods it runs, from [`BUILDER_CALLS`].
type BuilderCalls =
    BTreeMap<(&'static str, &'static str, &'static str), Vec<(&'static str, &'static str)>>;

fn builder_calls<'m>(
    owner: &'m str,
    name: &'m str,
    descriptor: &'m str,
) -> &'m [(&'static str, &'static str)] {
    static TABLE: OnceLock<BuilderCalls> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut out = BuilderCalls::new();
            for line in BUILDER_CALLS.lines() {
                let mut row = line.split('\t');
                if let (
                    Some(owner),
                    Some(name),
                    Some(descriptor),
                    Some(callee),
                    Some(callee_desc),
                ) = (row.next(), row.next(), row.next(), row.next(), row.next())
                {
                    out.entry((owner, name, descriptor))
                        .or_default()
                        .push((callee, callee_desc));
                }
            }
            out
        })
        .get(&(owner, name, descriptor))
        .map_or(&[], Vec::as_slice)
}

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
const IMPLEMENTS: &str = "Lorg/spongepowered/asm/mixin/Implements;";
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
    /// The weaver's list changed after this selection was read (a late config): counted once.
    late: AtomicBool,
    /// Accessor getters whose array nothing in the pack stores into ([`Self::prove_arrays`]).
    arrays_kept: BTreeSet<ArrayAccessor>,
    /// Methods [`StdHost::game_method_exact`] refused, each logged once with its Mixin.
    refused: std::sync::Mutex<BTreeSet<String>>,
    /// [`StdHost::game_property_values_exact`]'s answer, once asked.
    property_values: OnceLock<bool>,
}

/// One selected Mixin: its handler summary and the annotation facts the summary does not keep.
#[derive(Clone, Debug)]
pub(crate) struct SelectedMixin {
    pub(crate) mod_id: String,
    pub(crate) summary: Arc<MixinSummary>,
    /// Per member with a MixinExtras expression: every member its definitions name, or `None`
    /// when an expression may match anything else (literals, operators, `new`, captures).
    expressions: BTreeMap<(String, String), Option<Vec<Target>>>,
    /// `@Unique` members: they never replace a target method.
    unique: BTreeSet<(String, String)>,
    /// Per target with a pinned [`ClinitReach`] ([`clinit_reach`]): P3's
    /// [`MixinSummary::keeps_declared_statics`] against it, or [`keeps_with_own_fields`].
    statics_kept: BTreeMap<String, bool>,
}

impl SelectedMixin {
    /// Drop what was proved about the targets' statics.
    pub(crate) fn forget_statics(&mut self) {
        self.statics_kept.clear();
    }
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
    /// Summarize each selected Mixin: the weaver's `rows` (real Mixin's selection after every
    /// config plugin ran) together with the runtime's own selection (`runtime`, `mixin →
    /// targets`, P3's `Runtime::selected_game_mixins`: every jar's configs, woven Mixins Decaf
    /// cannot run included). A Mixin either one selects is gated on, for each target either
    /// one names. `lookup` resolves mod and Mixin classes by internal name
    /// ([`mixin_handlers::summarize`]); a class it cannot answer makes that Mixin's summary
    /// incomplete, which every gate treats as "may do anything".
    pub fn build<'a>(
        rows: Vec<SelectedRow>,
        runtime: &BTreeMap<String, BTreeSet<String>>,
        lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    ) -> Self {
        let mut merged: BTreeMap<&str, (&str, BTreeSet<&str>)> = BTreeMap::new();
        for row in &rows {
            let entry = merged
                .entry(&row.mixin)
                .or_insert((&row.mod_id, BTreeSet::new()));
            entry.1.extend(row.targets.iter().map(String::as_str));
        }
        for (mixin, targets) in runtime {
            let entry = merged.entry(mixin).or_insert(("runtime", BTreeSet::new()));
            entry.1.extend(targets.iter().map(String::as_str));
        }
        let mut by_target: BTreeMap<String, Vec<Arc<SelectedMixin>>> = BTreeMap::new();
        for (mixin, (mod_id, targets)) in merged {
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
            let mut selected = SelectedMixin {
                mod_id: mod_id.to_owned(),
                summary,
                expressions,
                unique,
                statics_kept,
            };
            // `@Implements` adds an interface and merges its prefixed methods under other names
            // than the summary gives them. The class file keeps the annotation only by name here
            // (it is not a run-time one), so naming its type at all—on this Mixin or on any
            // super-Mixin in its superclass chain—counts, as does an unreadable super-Mixin.
            if let Some(reason) = implements_or_unread_super_mixin(mixin, lookup) {
                selected = selected.opaque(reason);
            }
            let selected = Arc::new(selected);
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
            late: AtomicBool::new(false),
            arrays_kept: BTreeSet::new(),
            refused: Default::default(),
            property_values: OnceLock::new(),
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
                        field: match member.selectors.as_slice() {
                            [Selector::Exact { name, .. }] => name.clone(),
                            _ => String::new(),
                        },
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

    /// Every selected Mixin's internal name, once.
    pub(crate) fn mixins(&self) -> BTreeSet<&str> {
        self.by_target
            .values()
            .flatten()
            .map(|m| m.summary.mixin.as_str())
            .collect()
    }

    /// Ask `replacement` about each Mixin on each target, and put its answer in that one place.
    pub(crate) fn replace_mixins(
        &mut self,
        mut replacement: impl FnMut(&str, &Arc<SelectedMixin>) -> Option<Arc<SelectedMixin>>,
    ) {
        for (target, mixins) in &mut self.by_target {
            for mixin in mixins {
                if let Some(other) = replacement(target, mixin) {
                    *mixin = other;
                }
            }
        }
    }

    /// The selected Mixins that target `class`. Crate-private so external callers cannot observe
    /// per-member `Effects` pruned by [`Self::to_bytes`]/[`Self::from_bytes`].
    pub(crate) fn on(&self, class: &str) -> &[Arc<SelectedMixin>] {
        self.by_target.get(class).map_or(&[], Vec::as_slice)
    }

    /// Whether `mixin` (internal name) is selected on `target` (internal name) and marked opaque
    /// (unreadable class/super-Mixin, `@Implements`, or a config plugin that may edit `target`).
    /// Cache-invariant across [`Self::to_bytes`]/[`Self::from_bytes`].
    pub fn is_opaque(&self, target: &str, mixin: &str) -> bool {
        self.on(target)
            .iter()
            .any(|m| m.summary.mixin == mixin && m.summary.opaque.is_some())
    }

    /// Whether `mixin` (internal name) was judged on `target` (internal name) in this settled
    /// selection and remained non-opaque (no unreadable class, `@Implements`, or config plugin
    /// bytecode edit). Fails closed (`false`) if `mixin` is not in this selection for `target`
    /// or is opaque. Cache-invariant across [`Self::to_bytes`]/[`Self::from_bytes`].
    pub fn plugin_edits_harmless(&self, target: &str, mixin: &str) -> bool {
        self.on(target).iter().any(|m| m.summary.mixin == mixin) && !self.is_opaque(target, mixin)
    }

    /// Whether any selected Mixin on `target` (internal name) is opaque. Cache-invariant across
    /// [`Self::to_bytes`]/[`Self::from_bytes`].
    pub fn has_opaque_mixin(&self, target: &str) -> bool {
        self.on(target).iter().any(|m| m.summary.opaque.is_some())
    }

    pub fn rows(&self) -> impl Iterator<Item = &SelectedRow> {
        self.rows.iter()
    }

    /// Feed every captured table and gate policy constant that affects a settled [`Selection`]
    /// into a caller's cache-key hash, so any table recapture or gate schema bump invalidates
    /// cached selections automatically.
    pub fn feed_cache_schema(mut sink: impl FnMut(&[u8])) {
        sink(b"game-mixin-selection-v4");
        sink(CAPTURED_GAME_VERSION.as_bytes());
        sink(FACTS.as_bytes());
        sink(BUILDER_CALLS.as_bytes());
        sink(CLINIT_METHODS.as_bytes());
        sink(RESOLVABLE_STATICS.as_bytes());
        for &(class, instantiates, methods) in PINNED_REACH {
            sink(class.as_bytes());
            sink(&[u8::from(instantiates)]);
            for &(name, desc) in methods {
                sink(name.as_bytes());
                sink(desc.as_bytes());
            }
        }
        for &(class, methods) in crate::runtime::hotspot_api::blocks::clinit_reach_table() {
            sink(class.as_bytes());
            for &(name, desc) in methods {
                sink(name.as_bytes());
                sink(desc.as_bytes());
            }
        }
        for class in SELF_CONSTRUCTING {
            sink(class.as_bytes());
        }
        for class in crate::runtime::hotspot_api::blocks::property_value_classes() {
            sink(class.as_bytes());
        }
        for method in crate::runtime::hotspot_api::blocks::property_value_methods() {
            sink(method.as_bytes());
        }
        for &(owner, name, desc) in crate::runtime::hotspot_api::blocks::pure_ctor_calls() {
            sink(owner.as_bytes());
            sink(name.as_bytes());
            sink(desc.as_bytes());
        }
        crate::runtime::mixin_handlers::feed_cache_schema(&mut sink);
        crate::runtime::array_alias::feed_cache_schema(&mut sink);
        crate::runtime::plugin_edits::feed_cache_schema(&mut sink);
    }

    /// Encode this settled selection into a compact, deterministic binary form for persistent
    /// warm-launch caching ([`Self::from_bytes`]).
    ///
    /// Note: [`Self::from_bytes`] returns a settled, gate-only projection whose per-member
    /// `Effects` are pruned to gate-observable witnesses; every [`StdHost`] gate query,
    /// `pack_targets`, [`Self::rows`], [`Self::mixin_count`], [`Self::is_opaque`],
    /// [`Self::plugin_edits_harmless`], and [`Self::has_opaque_mixin`] answers identically, but
    /// [`Self::array_accessors`]/[`Self::prove_arrays`]/[`Self::judge_plugins`] must run before
    /// encoding, never on a decoded projection.
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    /// Decode a settled, gate-only selection projection written by [`Self::to_bytes`], or `None`
    /// on any format mismatch, truncation or malformed record.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        codec::decode(bytes)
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
    /// mcwfences and mcwfurnitures, all of which return with the map left unfilled. What this
    /// adds over the runtime's selection is the weaver-only Mixins (linked and plugin-added
    /// ones, P3 review P1-3).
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

/// Check `mixin` and every super-Mixin up its `super_name` chain for `@Implements` (whose
/// prefixed interface methods the summary does not follow) or an unreadable non-game/non-JDK
/// superclass (e.g., a missing super-Mixin jar).
fn implements_or_unread_super_mixin<'a>(
    mixin: &str,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
) -> Option<String> {
    let mut current = mixin;
    let mut seen = BTreeSet::new();
    for _ in 0..32 {
        if !seen.insert(current.to_owned()) {
            return Some(format!("super-Mixin cycle at {current}"));
        }
        let Some(file) = lookup(current) else {
            if current == mixin {
                return None;
            }
            if current == "java/lang/Object"
                || current.starts_with("net/minecraft/")
                || current.starts_with("com/mojang/")
                || current.starts_with("java/")
                || current.starts_with("javax/")
                || current.starts_with("jdk/")
                || current.starts_with("sun/")
            {
                return None;
            }
            return Some(format!("super-Mixin {current} is not readable"));
        };
        if file
            .pool
            .iter()
            .any(|entry| matches!(entry, Cp::Utf8(text) if text.as_str() == IMPLEMENTS))
        {
            return Some(if current == mixin {
                "@Implements is not followed".into()
            } else {
                format!("super-Mixin {current} uses @Implements")
            });
        }
        let super_name = file.super_name.as_str();
        if super_name.is_empty() || super_name == "java/lang/Object" {
            return None;
        }
        current = super_name;
    }
    Some(format!("super-Mixin hierarchy of {mixin} is too deep"))
}

/// A member's effects are bounded: every path followed, no reflection, no mod object made.
fn bounded(member: &MemberSummary) -> bool {
    let e = &member.effects;
    e.complete() && !e.reflective() && e.instances.is_empty()
}

/// A non-cancellable `@Inject` that touches no target-method local: it cannot change a value
/// on the stack or in a local, nor skip the rest of the method.
fn plain_inject(member: &MemberSummary, kind: &str) -> bool {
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

/// The own methods (name, descriptor) `<clinit>` runs, itself first, for the captured statics'
/// owners w1220-p3 pinned no reach for (tag classes, worldgen key holders, `MapColor`,
/// `SoundType`): closed over the own `invoke*` sites and `LambdaMetafactory` handles (javap `-v
/// -p` of the 26.3 server, JDK 25: `hj-scratch/w1220-p1b/capture/clinit_methods.py`, which also
/// lists what they call in other classes: the key factories, codec builders and DFU, none of
/// which calls back into these classes). `Noises.<clinit>` runs only `createKey`, so a handler
/// on `Noises.instantiate` (tectonic) leaves its keys as declared.
const CLINIT_METHODS: &str = crate::runtime::vendored_clinit_methods_26_3_tsv::VENDORED_DATA;

/// The [`CLINIT_METHODS`] classes whose own code constructs them: javap `-c -p` of every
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
/// classes property sources name, else [`PINNED_REACH`], else the class's [`CLINIT_METHODS`] and
/// construction when its code constructs it ([`SELF_CONSTRUCTING`]), else nothing known.
fn clinit_reach(class: &str) -> Option<ClinitReach> {
    if let Some(reach) = crate::runtime::hotspot_api::blocks::game_clinit_reach(class) {
        return Some(reach);
    }
    if let Some((_, instantiates, methods)) = PINNED_REACH.iter().find(|(name, ..)| *name == class)
    {
        return Some(ClinitReach::pinned(methods, *instantiates));
    }
    let rows: Vec<(&str, &str)> = CLINIT_METHODS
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

/// Whether `member` stores no field but the Mixin's own added ones, and calls no method of the
/// target or of a superclass that builds `fact`'s value.
fn keeps_receiver(s: &MixinSummary, member: &MemberSummary, fact: &FieldFact) -> bool {
    let own_class = |owner: &Owner| match owner {
        Owner::Target => true,
        Owner::Class(owner) => {
            s.targets.iter().any(|t| t == owner)
                || fact.super_producers.iter().any(|(class, _)| class == owner)
        }
    };
    let e = &member.effects;
    !e.calls.iter().any(|c| own_class(&c.owner))
        && e.writes.iter().all(|f| {
            f.owner == Owner::Target
                && s.added_fields
                    .iter()
                    .any(|(n, d)| *n == f.name && *d == f.descriptor)
        })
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
        if elsewhere {
            // In a producer the object is still being built (`BlockPos.<init>`): the handler must
            // not store one of its fields, named or through an accessor or a method of its class.
            return bounded(member) && keeps_receiver(&m.summary, member, fact);
        }
        return !member.effects.reflective() && (at_end(member) || bounded(member));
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

    /// [`Self::game_method_exact`] for a method of a `Properties` builder and every method of the
    /// builder it runs in turn ([`BUILDER_CALLS`]): a handler on `explosionResistance` changes
    /// what `strength` leaves behind, one on the constructor what `of` does, and on
    /// `Item$Properties` one on `<clinit>` or its static lambdas changes the builder's defaults.
    pub fn game_builder_exact(&self, r: &MethodRef) -> bool {
        let method_and_callees = |name: &str, descriptor: &str| {
            self.game_method_exact(&r.owner, name, descriptor)
                && builder_calls(&r.owner, name, descriptor)
                    .iter()
                    .all(|(callee, desc)| self.game_method_exact(&r.owner, callee, desc))
        };
        method_and_callees(&r.name, &r.descriptor)
            && (r.owner != "net/minecraft/world/item/Item$Properties"
                || method_and_callees(CLINIT, "()V"))
    }

    /// Whether no selected game Mixin on a class `BlockStateProperties.<clinit>` builds its values
    /// from (the property enums, `Direction$Plane`, ...) may change them: P3's rule for the state
    /// graphs (`mixed_sources`), here for a direct read of a property static. Worked out once per
    /// selection. `Absent`: true; `Pending`: false.
    pub(crate) fn game_property_values_exact(&self) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => *selection.property_values.get_or_init(|| {
                crate::runtime::hotspot_api::blocks::property_value_classes()
                    .iter()
                    .flat_map(|class| selection.on(class))
                    .all(|m| crate::runtime::hotspot_api::blocks::keeps_property_values(&m.summary))
            }),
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
        let rows = mixins
            .iter()
            .map(|(mixin, target)| SelectedRow {
                mod_id: "demo".into(),
                mixin: (*mixin).into(),
                targets: vec![(*target).into()],
            })
            .collect();
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
            rows,
            &BTreeMap::new(),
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

    /// The runtime's own selection (P3's `selected_game_mixins`) gates as the weaver's does.
    /// A Mixin of `@Shadow` and `@Unique` members keeps a class's statics, and so does a duck
    /// Mixin (a new method and a fieldless leaf interface: P3's `keeps_declared_statics`
    /// against `Biomes`' pinned reach); a plain method with the signature of one `<clinit>`
    /// runs (`register`, merged as an implicit overwrite) does not.
    #[test]
    fn the_runtime_selection_gates_like_the_weavers() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let biomes = "net/minecraft/world/level/biome/Biomes";
        let key = "Lnet/minecraft/resources/ResourceKey;";
        let lookup = |name: &str| classes.get(name);
        let runtime_host = |mixin: &str| {
            let runtime = BTreeMap::from([(mixin.to_owned(), BTreeSet::from([biomes.to_owned()]))]);
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
                Vec::new(),
                &runtime,
                &lookup,
            ))));
            host
        };
        let mut cancel = runtime_host("demo/PlainsCancel");
        assert_eq!(get(&mut cancel, biomes, "PLAINS", key).1, 1);
        let mut unique = runtime_host("demo/BiomesUnique");
        assert_eq!(get(&mut unique, biomes, "PLAINS", key).1, 0);
        let mut duck = runtime_host("demo/BiomesDuck");
        assert_eq!(get(&mut duck, biomes, "PLAINS", key).1, 0);
        let mut register = runtime_host("demo/BiomesRegister");
        assert_eq!(get(&mut register, biomes, "PLAINS", key).1, 1);
        // The same from the weaver's list.
        let mut weaver = host(&classes, &[("demo/BiomesUnique", biomes)]);
        assert_eq!(get(&mut weaver, biomes, "PLAINS", key).1, 0);
        let mut weaver = host(&classes, &[("demo/BiomesDuck", biomes)]);
        assert_eq!(get(&mut weaver, biomes, "PLAINS", key).1, 0);
        let mut weaver = host(&classes, &[("demo/BiomesRegister", biomes)]);
        assert_eq!(get(&mut weaver, biomes, "PLAINS", key).1, 1);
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
        let Some(classes) = classes(&[mixin(
            "DirCancel",
            "net.minecraft.core.Direction",
            "public class DirCancel { private int offsetX; @Inject(method = \"<init>\", at = @At(\"RETURN\"), cancellable = true) private void reinit(CallbackInfo ci) { this.offsetX = 1; } }",
        )]) else {
            return;
        };
        let desc = format!("L{DIRECTION};");
        let properties = "net/minecraft/world/level/block/state/properties/BlockStateProperties";
        let boolean = "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
        let mut kept = host(&classes, &[("demo/DirSteps", DIRECTION)]);
        assert!(kept.pack_mixin_configs(DIRECTION).is_empty());
        assert!(kept.game_static_exact(DIRECTION, "NORTH", &desc));
        assert!(kept.game_property_values_exact());
        assert_eq!(get(&mut kept, properties, "WATERLOGGED", boolean).1, 0);
        for mixin in [
            "demo/DirStaticCache",
            "demo/DirCtorCall",
            "demo/DirData",
            "demo/DirIdMap",
            "demo/DirName",
            "demo/DirCancel",
        ] {
            let mixed = host(&classes, &[(mixin, DIRECTION)]);
            assert!(!mixed.pack_mixin_configs(DIRECTION).is_empty(), "{mixin}");
            assert!(
                !mixed.game_static_exact(DIRECTION, "NORTH", &desc),
                "{mixin}"
            );
            if matches!(
                mixin,
                "demo/DirCtorCall" | "demo/DirData" | "demo/DirName" | "demo/DirCancel"
            ) {
                assert!(!mixed.game_property_values_exact(), "{mixin}");
                let mut mixed = mixed;
                assert_eq!(
                    get(&mut mixed, properties, "WATERLOGGED", boolean).1,
                    1,
                    "{mixin}"
                );
            }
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

    /// One Mixin on `target` (dotted) with `body`, under the imports the handlers below need.
    fn mixin(name: &str, target: &str, body: &str) -> (String, String) {
        (
            format!("demo/{name}.java"),
            format!(
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.gen.Accessor;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(targets = \"{target}\")\n\
                 {body}\n"
            ),
        )
    }

    /// `strength(F)` runs `strength(FF)`, which runs `destroyTime` and `explosionResistance`; the
    /// item builder's `food` runs `component`; `of` runs the constructor and `ofFullCopy`
    /// `ofLegacyCopy`. A handler on the inner method counts the outer one, and nothing else.
    #[test]
    fn a_handler_on_a_nested_builder_method_counts_the_method_that_runs_it() {
        let block = "net.minecraft.world.level.block.state.BlockBehaviour$Properties";
        let item = "net/minecraft/world/item/Item$Properties";
        let hook = |name: &str, target: &str, method: &str, at: &str| {
            mixin(
                name,
                target,
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"{at}\"), cancellable = {}) private void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}",
                    method != "<init>"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("Blast", block, "explosionResistance", "HEAD"),
            hook("Made", block, "<init>", "TAIL"),
            hook(
                "Component",
                "net.minecraft.world.item.Item$Properties",
                "component",
                "HEAD",
            ),
        ]) else {
            return;
        };
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let own = |arguments: &str| format!("({arguments})L{PROPS};");
        let blast = host(&classes, &[("demo/Blast", PROPS)]);
        for (name, arguments, exact) in [
            ("explosionResistance", "F", false),
            ("strength", "F", false),
            ("strength", "FF", false),
            ("instabreak", "", false),
            ("destroyTime", "F", true),
            ("noCollision", "", true),
        ] {
            assert_eq!(
                blast.game_builder_exact(&call(PROPS, name, &own(arguments))),
                exact,
                "{name}({arguments})"
            );
        }
        assert!(blast.game_builder_exact(&call(PROPS, "of", &own(""))));

        let component = host(&classes, &[("demo/Component", item)]);
        let food = format!("(Lnet/minecraft/world/food/FoodProperties;)L{item};");
        assert!(!component.game_builder_exact(&call(item, "food", &food)));
        assert!(StdHost::new().game_builder_exact(&call(item, "food", &food)));
    }

    /// Block `Properties` factories (`of`, `ofLegacyCopy`, `ofFullCopy`) run `<init>`, and
    /// `ofFullCopy` also runs `ofLegacyCopy`: a handler on `<init>` or `ofLegacyCopy` counts the
    /// factory and leaves the builder untracked so later setters count too.
    #[test]
    fn a_handler_on_block_properties_factories_or_ctor_counts_them() {
        let block = "net.minecraft.world.level.block.state.BlockBehaviour$Properties";
        let hook = |name: &str, method: &str, at: &str| {
            mixin(
                name,
                block,
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"{at}\"), cancellable = {}) private void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}",
                    method != "<init>"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("Made", "<init>", "TAIL"),
            hook("LegacyCopy", "ofLegacyCopy", "HEAD"),
        ]) else {
            return;
        };
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let own = |arguments: &str| format!("({arguments})L{PROPS};");
        let copy = own("Lnet/minecraft/world/level/block/state/BlockBehaviour;");

        // A handler on `ofLegacyCopy` counts `ofLegacyCopy` and `ofFullCopy`, not `of`.
        let legacy = host(&classes, &[("demo/LegacyCopy", PROPS)]);
        assert!(legacy.game_builder_exact(&call(PROPS, "of", &own(""))));
        assert!(!legacy.game_builder_exact(&call(PROPS, "ofLegacyCopy", &copy)));
        assert!(!legacy.game_builder_exact(&call(PROPS, "ofFullCopy", &copy)));

        // The factories: the call is counted once and the builder has no row, so a later setter
        // on it counts too.
        let made = [("demo/Made", PROPS)];
        for (name, descriptor, argument) in [
            ("of", own(""), None),
            (
                "ofLegacyCopy",
                copy.clone(),
                Some(Value::Ref(Some("block".into()))),
            ),
            ("ofFullCopy", copy, Some(Value::Ref(Some("block".into())))),
        ] {
            let factory = call(PROPS, name, &descriptor);
            let arguments: Vec<Value> = argument.into_iter().collect();
            let mut deltas = Vec::new();
            for host in [&mut StdHost::new(), &mut host(&classes, &made)] {
                let before = host.unknown_host_call_count();
                let answer = host.invoke(&factory, &arguments).unwrap();
                deltas.push(host.unknown_host_call_count() - before);
                let Value::Ref(Some(marker)) = &answer else {
                    panic!("{name}: {answer:?}");
                };
                let tracked = host.block_property_builders.contains_key(marker);
                assert_eq!(tracked, deltas.len() == 1, "{name}");
                if !tracked {
                    let before = host.unknown_host_call_count();
                    host.invoke_instance(
                        &call(PROPS, "strength", &own("F")),
                        &answer,
                        &[Value::Float(1.0)],
                    )
                    .unwrap();
                    assert!(host.unknown_host_call_count() > before, "{name}");
                }
            }
            assert_eq!(deltas[1], deltas[0] + 1, "{name}");
        }
    }

    /// `Noises.<clinit>` runs `createKey` alone (javap): tectonic's handler on `instantiate`
    /// leaves the keys as declared, one on `createKey` does not.
    #[test]
    fn a_handler_on_a_method_clinit_never_runs_keeps_the_keys() {
        let noises = "net/minecraft/world/level/levelgen/Noises";
        let body = |name: &str, method: &str| {
            mixin(
                name,
                "net.minecraft.world.level.levelgen.Noises",
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private static void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            body("Instantiate", "instantiate"),
            body("CreateKey", "createKey"),
        ]) else {
            return;
        };
        let key = "Lnet/minecraft/resources/ResourceKey;";
        for (name, counted) in [("demo/Instantiate", 0), ("demo/CreateKey", 1)] {
            let mut host = host(&classes, &[(name, noises)]);
            assert_eq!(
                get(&mut host, noises, "CLAY_BANDS_OFFSET", key).1,
                counted,
                "{name}"
            );
        }
    }

    /// `MapColor.ICE` and `WATER` were answered before the captured colours, but ask the same
    /// gate.
    #[test]
    fn ice_and_water_count_under_a_mixin_on_map_color() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let map_color = "net/minecraft/world/level/material/MapColor";
        for field in ["ICE", "WATER"] {
            for (mut host, counted) in [
                (StdHost::new(), 0),
                (host(&classes, &[("demo/MutableColor", map_color)]), 1),
            ] {
                assert_eq!(
                    get(&mut host, map_color, field, &format!("L{map_color};")).1,
                    counted,
                    "{field}"
                );
            }
        }
    }

    /// `BlockStateProperties.<clinit>` names each enum property's values with
    /// `getSerializedName`: a Mixin that overwrites it on one of those enums counts a direct read
    /// of the property statics and of the aliases copied from them, one that adds a method does
    /// not.
    #[test]
    fn a_mixin_on_a_property_enum_counts_the_property_statics() {
        let half = "net/minecraft/world/level/block/state/properties/DoubleBlockHalf";
        let dotted = half.replace('/', ".");
        let Some(classes) = classes(&[
            mixin(
                "Renamed",
                &dotted,
                "public class Renamed { @Overwrite public String getSerializedName() { return \"x\"; } }",
            ),
            mixin(
                "Added",
                &dotted,
                "public class Added { public int demo$ordinal() { return 1; } }",
            ),
        ]) else {
            return;
        };
        let properties = "net/minecraft/world/level/block/state/properties/BlockStateProperties";
        let boolean = "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
        for (name, kept) in [("demo/Added", true), ("demo/Renamed", false)] {
            let mut host = host(&classes, &[(name, half)]);
            assert_eq!(host.game_property_values_exact(), kept, "{name}");
            for owner in [properties, "net/minecraft/world/level/block/WallBlock"] {
                assert_eq!(
                    get(&mut host, owner, "WATERLOGGED", boolean).1,
                    usize::from(!kept),
                    "{name} {owner}"
                );
            }
        }
    }

    /// A plain `@Inject` in `BlockPos.<init>` that sets a coordinate through an accessor of
    /// `Vec3i` changes `BlockPos.ZERO`; one that only reads does not.
    #[test]
    fn a_constructor_handler_that_writes_through_an_accessor_counts_zero() {
        let Some(classes) = classes(&[
            mixin(
                "VecAccess",
                "net.minecraft.core.Vec3i",
                "public interface VecAccess { @Accessor(\"x\") void demo$x(int x); }",
            ),
            mixin(
                "PosWrite",
                "net.minecraft.core.BlockPos",
                "public class PosWrite { @Inject(method = \"<init>(III)V\", at = @At(\"RETURN\")) private void init(int x, int y, int z, CallbackInfo ci) { ((VecAccess) (Object) this).demo$x(7); } }",
            ),
            mixin(
                "PosRead",
                "net.minecraft.core.BlockPos",
                "public class PosRead { @Unique private int seen; @Inject(method = \"<init>(III)V\", at = @At(\"RETURN\")) private void init(int x, int y, int z, CallbackInfo ci) { this.seen = x; } }",
            ),
        ]) else {
            return;
        };
        for (name, kept) in [("demo/PosRead", true), ("demo/PosWrite", false)] {
            let host = host(&classes, &[(name, BLOCK_POS)]);
            assert_eq!(
                host.game_static_exact(BLOCK_POS, "ZERO", "Lnet/minecraft/core/BlockPos;"),
                kept,
                "{name}"
            );
        }
    }

    /// `@Implements` merges prefixed methods under names the summary does not give: the Mixin may
    /// do anything, whether `@Implements` sits on the Mixin itself or on a super-Mixin (review
    /// P2-3). An unreadable non-game/non-JDK super-Mixin also fails closed.
    #[test]
    fn an_implements_mixin_is_not_followed() {
        let Some(classes) = classes(&[
            (
                "org/spongepowered/asm/mixin/Implements.java".to_owned(),
                "package org.spongepowered.asm.mixin; public @interface Implements { String[] value(); }"
                    .to_owned(),
            ),
            mixin(
                "Soft",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "@Implements(\"x\") public class Soft { @Unique public int demo$size() { return 1; } }",
            ),
            (
                "demo/SuperSoft.java".to_owned(),
                "package demo; import org.spongepowered.asm.mixin.*; @Implements(\"x\") public abstract class SuperSoft { @Unique public int demo$size() { return 1; } }".to_owned(),
            ),
            mixin(
                "SubSoft",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubSoft extends SuperSoft {}",
            ),
            (
                "demo/UnreadSuper.java".to_owned(),
                "package demo; public abstract class UnreadSuper {}".to_owned(),
            ),
            mixin(
                "SubUnread",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubUnread extends UnreadSuper {}",
            ),
        ]) else {
            return;
        };
        assert!(!host(&classes, &[("demo/Soft", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubSoft", PROPS)]).game_class_exact(PROPS));
        assert!(host(&classes, &[("demo/BlockId", PROPS)]).game_class_exact(PROPS));
        // Drop `demo/UnreadSuper` from lookup: extending an unread super-Mixin fails closed.
        let mut without_super = classes.clone();
        without_super.remove("demo/UnreadSuper");
        assert!(!host(&without_super, &[("demo/SubUnread", PROPS)]).game_class_exact(PROPS));
    }

    /// Review P2-2: `Item$Properties.<clinit>` and its static lambdas (`lambda$static$0/1`) are
    /// gated by `game_builder_exact` on every `Item$Properties` builder call.
    #[test]
    fn item_properties_clinit_and_static_lambdas_gate_builder_calls() {
        let item = "net/minecraft/world/item/Item$Properties";
        let item_dotted = "net.minecraft.world.item.Item$Properties";
        let Some(classes) = classes(&[
            mixin(
                "ItemClinit",
                item_dotted,
                "public class ItemClinit { @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true) private static void hook(CallbackInfo ci) {} }",
            ),
            mixin(
                "ItemLambda",
                item_dotted,
                "public class ItemLambda { @Inject(method = \"lambda$static$0\", at = @At(\"HEAD\"), cancellable = true) private static void hook(CallbackInfo ci) {} }",
            ),
        ]) else {
            return;
        };
        let call = |name: &str, descriptor: &str| MethodRef {
            owner: item.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let stacks = call("stacksTo", &format!("(I)L{item};"));
        let init = call("<init>", "()V");
        assert!(StdHost::new().game_builder_exact(&stacks));
        for name in ["demo/ItemClinit", "demo/ItemLambda"] {
            let mixed = host(&classes, &[(name, item)]);
            assert!(!mixed.game_builder_exact(&stacks), "{name} stacksTo");
            assert!(!mixed.game_builder_exact(&init), "{name} <init>");
        }
    }

    /// Review P1-5: when `game_builder_exact` fails on an `Item$Properties` setter (e.g.,
    /// `spawnEgg` under a `component` hook), `property_builder_call` must clear
    /// `item_required_features` for that builder so stale `FEATURE_VANILLA_SET` is never
    /// retained or copied to an `Item`.
    #[test]
    fn a_hooked_item_builder_setter_clears_required_features() {
        let item_props = "net/minecraft/world/item/Item$Properties";
        let item_class = "net/minecraft/world/item/Item";
        let Some(classes) = classes(&[mixin(
            "ComponentHook",
            "net.minecraft.world.item.Item$Properties",
            "public class ComponentHook { @Inject(method = \"component\", at = @At(\"HEAD\"), cancellable = true) private void hook(CallbackInfo ci) {} }",
        )]) else {
            return;
        };
        let mut h = host(&classes, &[("demo/ComponentHook", item_props)]);
        let builder = Value::Host(HostRef::new(
            crate::runtime::HostKind::JarObject,
            "item-properties#p1-5",
        ));
        let call = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        // `<init>` is unhooked and records `Some(FEATURE_VANILLA_SET)`.
        h.property_builder_call(&call(item_props, "<init>", "()V"), &builder, &[])
            .unwrap();
        assert_eq!(
            h.item_required_features_mask(&builder),
            Some(crate::runtime::host_creative_tab::FEATURE_VANILLA_SET)
        );
        // `spawnEgg` runs `component` (transitively in `builder_calls_26_3.tsv`), so
        // `game_builder_exact` fails: it must count and clear `item_required_features` to `None`.
        let spawn_egg = call(
            item_props,
            "spawnEgg",
            &format!("(Lnet/minecraft/world/entity/EntityType;)L{item_props};"),
        );
        let before = h.unknown_host_call_count();
        let out = h
            .property_builder_call(&spawn_egg, &builder, &[Value::Ref(Some("entity".into()))])
            .unwrap();
        assert_eq!(out, Some(builder.clone()));
        assert_eq!(h.unknown_host_call_count(), before + 1);
        assert_eq!(h.item_required_features_mask(&builder), None);
        assert_eq!(
            h.item_required_features.get("item-properties#p1-5"),
            Some(&None)
        );
        // `new Item(props)` must also count and leave the item without stale `FEATURE_VANILLA_SET`.
        let item_obj = Value::Host(HostRef::new(crate::runtime::HostKind::JarObject, "item#p1-5"));
        let before_item = h.unknown_host_call_count();
        h.property_builder_call(
            &call(item_class, "<init>", &format!("(L{item_props};)V")),
            &item_obj,
            std::slice::from_ref(&builder),
        )
        .unwrap();
        assert_eq!(h.unknown_host_call_count(), before_item + 1);
        assert_eq!(h.item_required_features_mask(&item_obj), None);
    }

    /// Review P1-4 (javac bytecode): `$values` enum extension and impure `<init>` injections on
    /// `Direction` count `BlockStateProperties`, while Lithium's `DirectionMixin` shape
    /// (`@Inject(method = "<init>", at = @At("RETURN"))` calling `Vec3i.getX/Y/Z` and writing
    /// only added fields) keeps `BlockStateProperties` exact.
    #[test]
    fn enum_extension_and_impure_direction_ctor_injects_count_properties() {
        let Some(classes) = classes(&[
            (
                "net/minecraft/core/Vec3i.java".to_owned(),
                "package net.minecraft.core; public class Vec3i { public int getX() { return 0; } public int getY() { return 0; } public int getZ() { return 0; } public Vec3i setX(int x) { return this; } }".to_owned(),
            ),
            (
                "net/minecraft/core/Direction$Plane.java".to_owned(),
                "package net.minecraft.core; public class Direction$Plane { public static Direction$Plane HORIZONTAL; }".to_owned(),
            ),
            mixin(
                "LithiumDir",
                "net.minecraft.core.Direction",
                "public class LithiumDir { private int offsetX, offsetY, offsetZ; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void reinit(net.minecraft.core.Vec3i v, CallbackInfo ci) { this.offsetX = v.getX(); this.offsetY = v.getY(); this.offsetZ = v.getZ(); } }",
            ),
            mixin(
                "DirValuesExt",
                "net.minecraft.core.Direction",
                "public class DirValuesExt { @Inject(method = \"$values\", at = @At(\"RETURN\")) private static void extend(CallbackInfo ci) {} }",
            ),
            mixin(
                "DirMutateVec",
                "net.minecraft.core.Direction",
                "public class DirMutateVec { private int offsetX; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void reinit(net.minecraft.core.Vec3i v, CallbackInfo ci) { v.setX(1); this.offsetX = 1; } }",
            ),
            mixin(
                "DirHead",
                "net.minecraft.core.Direction",
                "public class DirHead { private int offsetX; @Inject(method = \"<init>\", at = @At(\"HEAD\")) private void reinit(CallbackInfo ci) { this.offsetX = 1; } }",
            ),
            mixin(
                "DirStaticRead",
                "net.minecraft.core.Direction",
                "public class DirStaticRead { private int offsetX; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void reinit(CallbackInfo ci) { Object p = net.minecraft.core.Direction$Plane.HORIZONTAL; this.offsetX = p == null ? 0 : 1; } }",
            ),
            mixin(
                "DirArrayStore",
                "net.minecraft.core.Direction",
                "public class DirArrayStore { @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void reinit(Object[] arr, CallbackInfo ci) { arr[0] = null; } }",
            ),
        ]) else {
            return;
        };
        assert!(
            host(&classes, &[("demo/LithiumDir", DIRECTION)]).game_property_values_exact(),
            "Lithium DirectionMixin shape must stay exact"
        );
        for bad in [
            "demo/DirValuesExt",
            "demo/DirMutateVec",
            "demo/DirHead",
            "demo/DirStaticRead",
            "demo/DirArrayStore",
        ] {
            assert!(
                !host(&classes, &[(bad, DIRECTION)]).game_property_values_exact(),
                "{bad} must count BlockStateProperties"
            );
        }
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

    /// A settled selection (expressions, `@Unique`, pinned `statics_kept`, `@Implements` opaque,
    /// multi-target shared Mixins, proved array accessors, and plugin-opaque targets) round-trips
    /// losslessly through [`Selection::to_bytes`]/[`Selection::from_bytes`] with identical gate
    /// decisions and pack-map targets.
    #[test]
    fn selection_round_trips_losslessly_through_bytes() {
        let Some(classes) = classes(&[
            listener("TAIL"),
            (
                "org/spongepowered/asm/mixin/Implements.java".to_owned(),
                "package org.spongepowered.asm.mixin; public @interface Implements { String[] value(); }"
                    .to_owned(),
            ),
            mixin(
                "Soft",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "@Implements(\"x\") public class Soft { @Unique public int demo$size() { return 1; } }",
            ),
            mixin(
                "Shared",
                "net.minecraft.world.level.block.WallBlock",
                "public class Shared { @Unique private static final java.util.Map<Object, Object> C = new java.util.HashMap<>(); }",
            ),
        ]) else {
            return;
        };
        let lookup = |name: &str| classes.get(name);
        let wall = "net/minecraft/world/level/block/WallBlock";
        let rows = vec![
            SelectedRow {
                mod_id: "debugify".into(),
                mixin: "demo/CopperSound".into(),
                targets: vec![BLOCKS.into()],
            },
            SelectedRow {
                mod_id: "fabric".into(),
                mixin: "demo/ListenerTAIL".into(),
                targets: vec![BLOCKS.into()],
            },
            SelectedRow {
                mod_id: "soft".into(),
                mixin: "demo/Soft".into(),
                targets: vec![PROPS.into()],
            },
            SelectedRow {
                mod_id: "shared".into(),
                mixin: "demo/Shared".into(),
                targets: vec![wall.into(), BLOCK_POS.into()],
            },
            SelectedRow {
                mod_id: "dir".into(),
                mixin: "demo/DirSteps".into(),
                targets: vec![DIRECTION.into()],
            },
        ];
        let mut original = Selection::build(rows.clone(), &BTreeMap::new(), &lookup);
        original.arrays_kept.insert(ArrayAccessor {
            mixin: "demo/KeysAccess".into(),
            name: "keys".into(),
            descriptor: "()[Lnet/minecraft/world/level/block/state/properties/Property;".into(),
            field: "propertyKeys".into(),
        });
        // Simulate one target of a shared Mixin turning opaque under a config plugin while its
        // other target stays exact.
        original.replace_mixins(|target, m| {
            (target == BLOCK_POS && m.summary.mixin == "demo/Shared")
                .then(|| Arc::new(m.opaque("plugin edited BlockPos".into())))
        });

        let encoded = original.to_bytes();
        let decoded = Selection::from_bytes(&encoded).expect("valid selection bytes");
        // Deterministic encoding: re-encoding the decoded selection yields identical bytes.
        assert_eq!(decoded.to_bytes(), encoded);
        assert_eq!(decoded.mixin_count(), original.mixin_count());
        assert_eq!(
            decoded.rows().cloned().collect::<Vec<_>>(),
            original.rows().cloned().collect::<Vec<_>>()
        );
        assert_eq!(decoded.pack_targets(), original.pack_targets());
        assert_eq!(decoded.arrays_kept, original.arrays_kept);
        // Review P2-1: explicit cache-invariant opacity queries match cold vs decoded.
        for (target, mixin_name, want_opaque, want_harmless) in [
            (BLOCK_POS, "demo/Shared", true, false),
            (wall, "demo/Shared", false, true),
            (PROPS, "demo/Soft", true, false),
            (DIRECTION, "demo/DirSteps", false, true),
            (DIRECTION, "demo/Missing", false, false),
        ] {
            assert_eq!(original.is_opaque(target, mixin_name), want_opaque);
            assert_eq!(decoded.is_opaque(target, mixin_name), want_opaque);
            assert_eq!(
                original.plugin_edits_harmless(target, mixin_name),
                want_harmless
            );
            assert_eq!(
                decoded.plugin_edits_harmless(target, mixin_name),
                want_harmless
            );
        }
        assert!(decoded.has_opaque_mixin(BLOCK_POS));
        assert!(decoded.has_opaque_mixin(PROPS));
        assert!(!decoded.has_opaque_mixin(DIRECTION));

        let mut host_a = StdHost::new();
        host_a.install_game_mixins(GameMixins::Selected(Arc::new(original)));
        let mut host_b = StdHost::new();
        host_b.install_game_mixins(GameMixins::Selected(Arc::new(decoded)));

        for (owner, field, desc) in [
            (BLOCKS, "WOOL", COLOR_DESC),
            (BLOCKS, "STONE", "Lnet/minecraft/world/level/block/Block;"),
            (BLOCK_POS, "ZERO", "Lnet/minecraft/core/BlockPos;"),
            (DIRECTION, "NORTH", "Lnet/minecraft/core/Direction;"),
            (
                wall,
                "UP",
                "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;",
            ),
        ] {
            assert_eq!(
                host_a.game_static_exact(owner, field, desc),
                host_b.game_static_exact(owner, field, desc),
                "{owner}.{field}"
            );
        }
        for class in [BLOCKS, BLOCK_POS, PROPS, DIRECTION, wall] {
            assert_eq!(
                host_a.game_class_exact(class),
                host_b.game_class_exact(class),
                "{class}"
            );
            assert_eq!(
                host_a.game_class_statics_exact(class),
                host_b.game_class_statics_exact(class),
                "{class}"
            );
            assert_eq!(
                host_a.pack_mixin_configs(class),
                host_b.pack_mixin_configs(class),
                "{class}"
            );
        }
        let strength = MethodRef {
            owner: PROPS.into(),
            name: "strength".into(),
            descriptor: format!("(F)L{PROPS};"),
        };
        assert_eq!(
            host_a.game_builder_exact(&strength),
            host_b.game_builder_exact(&strength)
        );
        assert_eq!(
            host_a.game_property_values_exact(),
            host_b.game_property_values_exact()
        );
        assert!(host_b.game_array_kept(
            "demo/KeysAccess",
            "keys",
            "()[Lnet/minecraft/world/level/block/state/properties/Property;",
        ));
        assert!(!host_b.note_game_mixin_rows(&rows));
    }

    #[test]
    fn selection_from_bytes_rejects_corrupt_or_truncated_inputs() {
        let empty = Selection::build(Vec::new(), &BTreeMap::new(), &|_| None);
        let valid = empty.to_bytes();
        assert!(Selection::from_bytes(&valid).is_some());
        // Bad magic, truncated prefixes, and trailing garbage all return None cleanly.
        let mut bad_magic = valid.clone();
        bad_magic[0] ^= 0xff;
        assert!(Selection::from_bytes(&bad_magic).is_none());
        for len in 0..valid.len() {
            assert!(Selection::from_bytes(&valid[..len]).is_none(), "len={len}");
        }
        let mut trailing = valid.clone();
        trailing.push(0);
        assert!(Selection::from_bytes(&trailing).is_none());
        // Huge claimed string count must never panic or OOM.
        let mut huge = b"DCGM0002".to_vec();
        huge.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(Selection::from_bytes(&huge).is_none());
    }
}

/// Compact string-interned binary codec for [`Selection`].
///
/// Prunes per-member [`Effects`] down to the exact gate-observable witnesses (and precomputes
/// `property_values`), keeping every gate query on [`StdHost`] 100% identical while shrinking the
/// 198-mod pack cache from ~10–20 MiB to a few hundred KiB.
mod codec {
    use super::{SUGAR, SelectedMixin, SelectedRow, Selection, Target, facts};
    use crate::runtime::array_alias::ArrayAccessor;
    use crate::runtime::mixin_handlers::{
        CallKey, Effects, FieldKey, MemberSummary, MixinSummary, Owner, Point, Role, Selector,
    };
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, OnceLock};

    const MAGIC: &[u8; 8] = b"DCGM0002";

    struct Encoder {
        intern: HashMap<String, u32>,
        strings: Vec<String>,
        body: Vec<u8>,
    }

    impl Encoder {
        fn new() -> Self {
            Self {
                intern: HashMap::new(),
                strings: Vec::new(),
                body: Vec::new(),
            }
        }

        fn str_id(&mut self, s: &str) -> u32 {
            if let Some(&id) = self.intern.get(s) {
                return id;
            }
            let id = u32::try_from(self.strings.len()).expect("string table overflow");
            self.strings.push(s.to_owned());
            self.intern.insert(s.to_owned(), id);
            id
        }

        fn u8(&mut self, v: u8) {
            self.body.push(v);
        }

        fn bool(&mut self, v: bool) {
            self.u8(u8::from(v));
        }

        fn u16(&mut self, v: u16) {
            self.body.extend_from_slice(&v.to_be_bytes());
        }

        fn u32(&mut self, v: u32) {
            self.body.extend_from_slice(&v.to_be_bytes());
        }

        fn len(&mut self, n: usize) {
            self.u32(u32::try_from(n).expect("collection length overflow"));
        }

        fn string(&mut self, s: &str) {
            let id = self.str_id(s);
            self.u32(id);
        }

        fn opt_string(&mut self, s: Option<&str>) {
            match s {
                Some(s) => {
                    self.u8(1);
                    self.string(s);
                }
                None => self.u8(0),
            }
        }

        fn owner(&mut self, owner: &Owner) {
            match owner {
                Owner::Target => self.u8(0),
                Owner::Class(c) => {
                    self.u8(1);
                    self.string(c);
                }
            }
        }

        fn field_key(&mut self, f: &FieldKey) {
            self.owner(&f.owner);
            self.string(&f.name);
            self.string(&f.descriptor);
        }

        fn call_key(&mut self, c: &CallKey) {
            self.u8(c.opcode);
            self.owner(&c.owner);
            self.string(&c.name);
            self.string(&c.descriptor);
        }

        fn role(&mut self, role: &Role) {
            match role {
                Role::Injector(kind) => {
                    self.u8(0);
                    self.string(kind);
                }
                Role::Overwrite => self.u8(1),
                Role::Merged => self.u8(2),
                Role::Accessor => self.u8(3),
                Role::Invoker => self.u8(4),
                Role::Shadow => self.u8(5),
                Role::Initializer => self.u8(6),
                Role::StaticInitializer => self.u8(7),
            }
        }

        fn selector(&mut self, sel: &Selector) {
            match sel {
                Selector::Exact { name, descriptor } => {
                    self.u8(0);
                    self.string(name);
                    self.opt_string(descriptor.as_deref());
                }
                Selector::Unresolved(raw) => {
                    self.u8(1);
                    self.string(raw);
                }
            }
        }

        fn point(&mut self, p: &Point) {
            match p {
                Point::Head => self.u8(0),
                Point::Return => self.u8(1),
                Point::Tail => self.u8(2),
                Point::Invoke(t) => {
                    self.u8(3);
                    self.opt_string(t.as_deref());
                }
                Point::Field(t) => {
                    self.u8(4);
                    self.opt_string(t.as_deref());
                }
                Point::Other(s) => {
                    self.u8(5);
                    self.string(s);
                }
            }
        }

        fn effects(
            &mut self,
            s: &MixinSummary,
            role: &Role,
            e: &Effects,
            associated_targets: &BTreeSet<&str>,
            needs_fact_writes: bool,
            super_producers: &BTreeSet<&str>,
        ) {
            let mut writes: Vec<&FieldKey> = Vec::new();
            if needs_fact_writes {
                writes.extend(e.writes.iter());
            } else {
                match role {
                    Role::Initializer => {
                        if let Some(bad) = e.writes.iter().find(|f| {
                            !(f.owner == Owner::Target
                                && s.added_fields
                                    .iter()
                                    .any(|(n, d)| *n == f.name && *d == f.descriptor))
                        }) {
                            writes.push(bad);
                        }
                    }
                    Role::Injector(_) => {
                        let mut seen_target = false;
                        let mut seen_classes: BTreeSet<&str> = BTreeSet::new();
                        for f in &e.writes {
                            match &f.owner {
                                Owner::Target if !seen_target => {
                                    seen_target = true;
                                    writes.push(f);
                                }
                                Owner::Class(o)
                                    if associated_targets.contains(o.as_str())
                                        && seen_classes.insert(o.as_str()) =>
                                {
                                    writes.push(f);
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            self.len(writes.len());
            for f in writes {
                self.field_key(f);
            }
            // `property_values` is precomputed in the header, so no gate reads `effects.reads`.
            self.len(0);

            let mut calls: Vec<&CallKey> = Vec::new();
            if matches!(role, Role::Injector(_)) {
                let mut seen_sugar = false;
                let mut seen_target = false;
                let mut seen_classes: BTreeSet<&str> = BTreeSet::new();
                for c in &e.calls {
                    match &c.owner {
                        Owner::Target if !seen_target => {
                            seen_target = true;
                            calls.push(c);
                        }
                        Owner::Class(o) => {
                            let is_sugar = o.starts_with(SUGAR);
                            let is_target = associated_targets.contains(o.as_str())
                                || super_producers.contains(o.as_str());
                            if is_sugar && !seen_sugar {
                                seen_sugar = true;
                                calls.push(c);
                            } else if is_target && seen_classes.insert(o.as_str()) {
                                calls.push(c);
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.len(calls.len());
            for c in calls {
                self.call_key(c);
            }

            self.u8(u8::from(e.array_stores) | (u8::from(e.cut) << 1));
            // `initializes` and `harmless_reflection` are never read by any gate after build.
            self.len(0);
            for witness in [
                e.instances.iter().next(),
                e.reflection.iter().next(),
                None,
                e.opaque.iter().next(),
            ] {
                match witness {
                    Some(text) => {
                        self.len(1);
                        self.string(text);
                    }
                    None => self.len(0),
                }
            }
        }

        fn selected_mixin(&mut self, m: &SelectedMixin, associated_targets: &BTreeSet<&str>) {
            self.string(&m.mod_id);
            let s = &*m.summary;
            self.string(&s.mixin);
            if s.opaque.is_some() {
                // Every gate short-circuits immediately when `summary.opaque.is_some()`.
                self.len(0); // targets
                self.len(0); // interfaces
                self.len(0); // added_fields
                self.len(0); // mutable
                self.opt_string(s.opaque.as_deref());
                self.len(0); // members
                self.len(0); // expressions
                self.len(0); // unique
                self.len(m.statics_kept.len());
                for (target, kept) in &m.statics_kept {
                    self.string(target);
                    self.bool(*kept);
                }
                return;
            }
            let mut all_targets = associated_targets.clone();
            all_targets.extend(s.targets.iter().map(String::as_str));
            let fact_table = facts();
            let mut needs_fact_writes = false;
            let mut super_producers: BTreeSet<&str> = BTreeSet::new();
            for &t in &all_targets {
                if let Some(fields) = fact_table.get(t) {
                    needs_fact_writes = true;
                    for field_fact in fields.values() {
                        for (class, _) in &field_fact.super_producers {
                            super_producers.insert(class.as_str());
                        }
                    }
                }
            }

            if needs_fact_writes {
                self.len(s.targets.len());
                for t in &s.targets {
                    self.string(t);
                }
            } else {
                self.len(0);
            }
            self.len(s.interfaces.len());
            for iface in &s.interfaces {
                self.string(iface);
            }
            if needs_fact_writes {
                self.len(s.added_fields.len());
                for (n, d) in &s.added_fields {
                    self.string(n);
                    self.string(d);
                }
            } else {
                self.len(0);
            }
            self.len(s.mutable.len());
            for (n, d) in &s.mutable {
                self.string(n);
                self.string(d);
            }
            self.opt_string(None);
            let kept_members: Vec<&MemberSummary> = s
                .members
                .iter()
                .filter(|member| member.role != Role::Shadow)
                .collect();
            self.len(kept_members.len());
            for member in kept_members {
                self.string(&member.name);
                self.string(&member.descriptor);
                self.u16(member.access);
                self.role(&member.role);
                if needs_fact_writes
                    || !matches!(
                        member.role,
                        Role::Accessor
                            | Role::Invoker
                            | Role::Initializer
                            | Role::StaticInitializer
                    )
                {
                    self.len(member.selectors.len());
                    for sel in &member.selectors {
                        self.selector(sel);
                    }
                } else {
                    self.len(0);
                }
                if needs_fact_writes {
                    self.len(member.points.len());
                    for p in &member.points {
                        self.point(p);
                    }
                } else {
                    self.len(0);
                }
                self.bool(member.cancellable);
                self.effects(
                    s,
                    &member.role,
                    &member.effects,
                    &all_targets,
                    needs_fact_writes,
                    &super_producers,
                );
            }
            if needs_fact_writes {
                self.len(m.expressions.len());
                for ((name, desc), targets) in &m.expressions {
                    self.string(name);
                    self.string(desc);
                    match targets {
                        None => self.u8(0),
                        Some(targets) => {
                            self.u8(1);
                            self.len(targets.len());
                            for t in targets {
                                self.opt_string(t.owner.as_deref());
                                self.string(&t.name);
                                self.opt_string(t.descriptor.as_deref());
                                self.bool(t.field);
                            }
                        }
                    }
                }
            } else {
                self.len(0);
            }
            self.len(m.unique.len());
            for (n, d) in &m.unique {
                self.string(n);
                self.string(d);
            }
            self.len(m.statics_kept.len());
            for (target, kept) in &m.statics_kept {
                self.string(target);
                self.bool(*kept);
            }
        }

        fn finish(self) -> Vec<u8> {
            let strings_bytes: usize = self.strings.iter().map(|s| 4 + s.len()).sum();
            let mut out = Vec::with_capacity(MAGIC.len() + 4 + strings_bytes + self.body.len());
            out.extend_from_slice(MAGIC);
            out.extend_from_slice(
                &u32::try_from(self.strings.len())
                    .expect("string table overflow")
                    .to_be_bytes(),
            );
            for s in &self.strings {
                out.extend_from_slice(
                    &u32::try_from(s.len())
                        .expect("string length overflow")
                        .to_be_bytes(),
                );
                out.extend_from_slice(s.as_bytes());
            }
            out.extend_from_slice(&self.body);
            out
        }
    }

    pub(super) fn encode(selection: &Selection) -> Vec<u8> {
        let mut enc = Encoder::new();
        let property_values = *selection.property_values.get_or_init(|| {
            crate::runtime::hotspot_api::blocks::property_value_classes()
                .iter()
                .flat_map(|class| selection.on(class))
                .all(|m| crate::runtime::hotspot_api::blocks::keeps_property_values(&m.summary))
        });
        enc.bool(property_values);

        // Deduplicate shared `Arc<SelectedMixin>` entries in deterministic visit order, tracking
        // every target in `by_target` that references each entry.
        let mut ptr_to_id: HashMap<*const SelectedMixin, u32> = HashMap::new();
        let mut unique_mixins: Vec<&Arc<SelectedMixin>> = Vec::new();
        let mut mixin_targets: Vec<BTreeSet<&str>> = Vec::new();
        let mut targets: Vec<(&str, Vec<u32>)> = Vec::with_capacity(selection.by_target.len());
        for (target, mixins) in &selection.by_target {
            let mut ids = Vec::with_capacity(mixins.len());
            for m in mixins {
                let ptr = Arc::as_ptr(m);
                let id = *ptr_to_id.entry(ptr).or_insert_with(|| {
                    let id = u32::try_from(unique_mixins.len()).expect("mixin table overflow");
                    unique_mixins.push(m);
                    mixin_targets.push(BTreeSet::new());
                    id
                });
                mixin_targets[id as usize].insert(target.as_str());
                ids.push(id);
            }
            targets.push((target.as_str(), ids));
        }

        enc.len(unique_mixins.len());
        for (m, assoc) in unique_mixins.into_iter().zip(&mixin_targets) {
            enc.selected_mixin(m, assoc);
        }
        enc.len(targets.len());
        for (target, ids) in targets {
            enc.string(target);
            enc.len(ids.len());
            for id in ids {
                enc.u32(id);
            }
        }
        enc.len(selection.rows.len());
        for row in &selection.rows {
            enc.string(&row.mod_id);
            enc.string(&row.mixin);
            enc.len(row.targets.len());
            for t in &row.targets {
                enc.string(t);
            }
        }
        enc.len(selection.arrays_kept.len());
        for accessor in &selection.arrays_kept {
            enc.string(&accessor.mixin);
            enc.string(&accessor.name);
            enc.string(&accessor.descriptor);
            enc.string(&accessor.field);
        }
        enc.finish()
    }

    struct Decoder<'a> {
        bytes: &'a [u8],
        pos: usize,
        strings: Vec<String>,
    }

    impl<'a> Decoder<'a> {
        fn new(bytes: &'a [u8]) -> Option<Self> {
            if bytes.get(..MAGIC.len())? != MAGIC {
                return None;
            }
            let mut dec = Self {
                bytes,
                pos: MAGIC.len(),
                strings: Vec::new(),
            };
            let count = dec.len()?;
            // Each string needs at least its 4-byte length prefix.
            dec.strings.reserve(count.min(dec.remaining() / 4));
            for _ in 0..count {
                let len = dec.len()?;
                let raw = dec.take(len)?;
                let text = std::str::from_utf8(raw).ok()?.to_owned();
                dec.strings.push(text);
            }
            Some(dec)
        }

        fn remaining(&self) -> usize {
            self.bytes.len().saturating_sub(self.pos)
        }

        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let end = self.pos.checked_add(n)?;
            let slice = self.bytes.get(self.pos..end)?;
            self.pos = end;
            Some(slice)
        }

        fn u8(&mut self) -> Option<u8> {
            Some(self.take(1)?[0])
        }

        fn bool(&mut self) -> Option<bool> {
            match self.u8()? {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            }
        }

        fn u16(&mut self) -> Option<u16> {
            Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
        }

        fn u32(&mut self) -> Option<u32> {
            Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
        }

        fn len(&mut self) -> Option<usize> {
            usize::try_from(self.u32()?).ok()
        }

        fn string(&mut self) -> Option<String> {
            let id = self.len()?;
            self.strings.get(id).cloned()
        }

        fn opt_string(&mut self) -> Option<Option<String>> {
            match self.u8()? {
                0 => Some(None),
                1 => Some(Some(self.string()?)),
                _ => None,
            }
        }

        fn string_set(&mut self) -> Option<BTreeSet<String>> {
            let count = self.len()?;
            if count > self.remaining() / 4 {
                return None;
            }
            let mut out = BTreeSet::new();
            for _ in 0..count {
                out.insert(self.string()?);
            }
            Some(out)
        }

        fn owner(&mut self) -> Option<Owner> {
            match self.u8()? {
                0 => Some(Owner::Target),
                1 => Some(Owner::Class(self.string()?)),
                _ => None,
            }
        }

        fn field_key(&mut self) -> Option<FieldKey> {
            Some(FieldKey {
                owner: self.owner()?,
                name: self.string()?,
                descriptor: self.string()?,
            })
        }

        fn call_key(&mut self) -> Option<CallKey> {
            Some(CallKey {
                opcode: self.u8()?,
                owner: self.owner()?,
                name: self.string()?,
                descriptor: self.string()?,
            })
        }

        fn role(&mut self) -> Option<Role> {
            match self.u8()? {
                0 => Some(Role::Injector(self.string()?)),
                1 => Some(Role::Overwrite),
                2 => Some(Role::Merged),
                3 => Some(Role::Accessor),
                4 => Some(Role::Invoker),
                5 => Some(Role::Shadow),
                6 => Some(Role::Initializer),
                7 => Some(Role::StaticInitializer),
                _ => None,
            }
        }

        fn selector(&mut self) -> Option<Selector> {
            match self.u8()? {
                0 => Some(Selector::Exact {
                    name: self.string()?,
                    descriptor: self.opt_string()?,
                }),
                1 => Some(Selector::Unresolved(self.string()?)),
                _ => None,
            }
        }

        fn point(&mut self) -> Option<Point> {
            match self.u8()? {
                0 => Some(Point::Head),
                1 => Some(Point::Return),
                2 => Some(Point::Tail),
                3 => Some(Point::Invoke(self.opt_string()?)),
                4 => Some(Point::Field(self.opt_string()?)),
                5 => Some(Point::Other(self.string()?)),
                _ => None,
            }
        }

        fn effects(&mut self) -> Option<Effects> {
            let writes_len = self.len()?;
            if writes_len > self.remaining() / 9 {
                return None;
            }
            let mut writes = BTreeSet::new();
            for _ in 0..writes_len {
                writes.insert(self.field_key()?);
            }
            let reads_len = self.len()?;
            if reads_len > self.remaining() / 9 {
                return None;
            }
            let mut reads = BTreeSet::new();
            for _ in 0..reads_len {
                reads.insert(self.field_key()?);
            }
            let calls_len = self.len()?;
            if calls_len > self.remaining() / 10 {
                return None;
            }
            let mut calls = BTreeSet::new();
            for _ in 0..calls_len {
                calls.insert(self.call_key()?);
            }
            let flags = self.u8()?;
            if flags & !0b11 != 0 {
                return None;
            }
            Some(Effects {
                writes,
                reads,
                calls,
                array_stores: flags & 0b01 != 0,
                cut: flags & 0b10 != 0,
                initializes: self.string_set()?,
                instances: self.string_set()?,
                reflection: self.string_set()?,
                harmless_reflection: self.string_set()?,
                opaque: self.string_set()?,
            })
        }

        fn selected_mixin(&mut self) -> Option<SelectedMixin> {
            let mod_id = self.string()?;
            let mixin = self.string()?;
            let targets_len = self.len()?;
            if targets_len > self.remaining() / 4 {
                return None;
            }
            let mut targets = Vec::with_capacity(targets_len);
            for _ in 0..targets_len {
                targets.push(self.string()?);
            }
            let ifaces_len = self.len()?;
            if ifaces_len > self.remaining() / 4 {
                return None;
            }
            let mut interfaces = Vec::with_capacity(ifaces_len);
            for _ in 0..ifaces_len {
                interfaces.push(self.string()?);
            }
            let added_len = self.len()?;
            if added_len > self.remaining() / 8 {
                return None;
            }
            let mut added_fields = Vec::with_capacity(added_len);
            for _ in 0..added_len {
                added_fields.push((self.string()?, self.string()?));
            }
            let mutable_len = self.len()?;
            if mutable_len > self.remaining() / 8 {
                return None;
            }
            let mut mutable = Vec::with_capacity(mutable_len);
            for _ in 0..mutable_len {
                mutable.push((self.string()?, self.string()?));
            }
            let opaque = self.opt_string()?;
            let members_len = self.len()?;
            if members_len > self.remaining() / 16 {
                return None;
            }
            let mut members = Vec::with_capacity(members_len);
            for _ in 0..members_len {
                let name = self.string()?;
                let descriptor = self.string()?;
                let access = self.u16()?;
                let role = self.role()?;
                let sel_len = self.len()?;
                if sel_len > self.remaining() / 5 {
                    return None;
                }
                let mut selectors = Vec::with_capacity(sel_len);
                for _ in 0..sel_len {
                    selectors.push(self.selector()?);
                }
                let pts_len = self.len()?;
                if pts_len > self.remaining() {
                    return None;
                }
                let mut points = Vec::with_capacity(pts_len);
                for _ in 0..pts_len {
                    points.push(self.point()?);
                }
                let cancellable = self.bool()?;
                let effects = self.effects()?;
                members.push(MemberSummary {
                    name,
                    descriptor,
                    access,
                    role,
                    selectors,
                    points,
                    cancellable,
                    effects,
                });
            }
            let expr_len = self.len()?;
            if expr_len > self.remaining() / 9 {
                return None;
            }
            let mut expressions = BTreeMap::new();
            for _ in 0..expr_len {
                let key = (self.string()?, self.string()?);
                let val = match self.u8()? {
                    0 => None,
                    1 => {
                        let t_len = self.len()?;
                        if t_len > self.remaining() / 7 {
                            return None;
                        }
                        let mut ts = Vec::with_capacity(t_len);
                        for _ in 0..t_len {
                            ts.push(Target {
                                owner: self.opt_string()?,
                                name: self.string()?,
                                descriptor: self.opt_string()?,
                                field: self.bool()?,
                            });
                        }
                        Some(ts)
                    }
                    _ => return None,
                };
                expressions.insert(key, val);
            }
            let unique_len = self.len()?;
            if unique_len > self.remaining() / 8 {
                return None;
            }
            let mut unique = BTreeSet::new();
            for _ in 0..unique_len {
                unique.insert((self.string()?, self.string()?));
            }
            let statics_len = self.len()?;
            if statics_len > self.remaining() / 5 {
                return None;
            }
            let mut statics_kept = BTreeMap::new();
            for _ in 0..statics_len {
                statics_kept.insert(self.string()?, self.bool()?);
            }
            Some(SelectedMixin {
                mod_id,
                summary: Arc::new(MixinSummary {
                    mixin,
                    targets,
                    interfaces,
                    added_fields,
                    mutable,
                    members,
                    opaque,
                }),
                expressions,
                unique,
                statics_kept,
            })
        }
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Selection> {
        let mut dec = Decoder::new(bytes)?;
        let property_values_flag = dec.bool()?;
        let mixins_len = dec.len()?;
        if mixins_len > dec.remaining() / 16 {
            return None;
        }
        let mut unique_mixins = Vec::with_capacity(mixins_len);
        for _ in 0..mixins_len {
            unique_mixins.push(Arc::new(dec.selected_mixin()?));
        }
        let targets_len = dec.len()?;
        if targets_len > dec.remaining() / 8 {
            return None;
        }
        let mut by_target = BTreeMap::new();
        for _ in 0..targets_len {
            let target = dec.string()?;
            let count = dec.len()?;
            if count > dec.remaining() / 4 {
                return None;
            }
            let mut list = Vec::with_capacity(count);
            for _ in 0..count {
                let id = dec.len()?;
                list.push(Arc::clone(unique_mixins.get(id)?));
            }
            by_target.insert(target, list);
        }
        let rows_len = dec.len()?;
        if rows_len > dec.remaining() / 12 {
            return None;
        }
        let mut rows = BTreeSet::new();
        for _ in 0..rows_len {
            let mod_id = dec.string()?;
            let mixin = dec.string()?;
            let t_len = dec.len()?;
            if t_len > dec.remaining() / 4 {
                return None;
            }
            let mut targets = Vec::with_capacity(t_len);
            for _ in 0..t_len {
                targets.push(dec.string()?);
            }
            rows.insert(SelectedRow {
                mod_id,
                mixin,
                targets,
            });
        }
        let arrays_len = dec.len()?;
        if arrays_len > dec.remaining() / 16 {
            return None;
        }
        let mut arrays_kept = BTreeSet::new();
        for _ in 0..arrays_len {
            arrays_kept.insert(ArrayAccessor {
                mixin: dec.string()?,
                name: dec.string()?,
                descriptor: dec.string()?,
                field: dec.string()?,
            });
        }
        if dec.pos != dec.bytes.len() {
            return None;
        }
        let property_values = OnceLock::new();
        let _ = property_values.set(property_values_flag);
        Some(Selection {
            by_target,
            rows,
            late: AtomicBool::new(false),
            arrays_kept,
            refused: Default::default(),
            property_values,
        })
    }
}
