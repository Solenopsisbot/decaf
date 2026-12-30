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
//! local of `<clinit>`: that is harmless only because no class with facts stores a local there
//! (javap of 26.3: no `*store` in the `<clinit>` of `Blocks`, `BlockPos` or `Item`). A class whose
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
use crate::runtime::schema_flag::{SCHEMA_FLAG, SCHEMA_FLAG_OWNER};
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

/// The same rows for the minerals of `vanilla_copy_sources.rs`, read with `javap -c -p -v` of the
/// 26.3 client. Only [`StdHost::game_block_properties_exact`] asks them: a field listed in
/// [`FACTS`] gets the per-field rule in [`StdHost::game_static_exact`] instead of the class-level
/// one, and these say nothing new of the static field itself.
const COPY_FACTS: &str = crate::runtime::vendored_clinit_copy_sources_26_3_tsv::VENDORED_DATA;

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
const MINECRAFT_CLASS: &str = crate::runtime::client_surface::MINECRAFT_CLASS;
/// 26.3's `private static Minecraft instance`: `<init>` stores it once, `getInstance` reads it.
const CLIENT_INSTANCE: &str = "instance";
const CLIENT_INSTANCE_DESCRIPTOR: &str = "Lnet/minecraft/client/Minecraft;";
/// Where 26.3's `Minecraft.<init>` gets its `gameDirectory`: `main` parses `--gameDir` into a
/// `GameConfig.location`, and bci 149-156 copy that record's field of the same name.
const CLIENT_MAIN: &str = "net/minecraft/client/main/Main";
const GAME_CONFIG: &str = "net/minecraft/client/main/GameConfig";
const FOLDER_DATA: &str = "net/minecraft/client/main/GameConfig$FolderData";
const CALLBACK: &str = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
const ARGUMENTS_CALLBACK: &str =
    "([Ljava/lang/String;Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
/// The package of the block state graph classes ([`Selection::array_accessors`]).
const STATE_CLASSES: &str = "net/minecraft/world/level/block/state/";
/// w1220-p1b: the enum whose constants `game_enum_constants` lists from javap of 26.3.
pub(crate) const DIRECTION_PLANE: &str = "net/minecraft/core/Direction$Plane";
/// The enum a mod's own `Holder$Reference` subclass names in its `super(..)` call.
pub(crate) const HOLDER_REFERENCE_TYPE: &str = "net/minecraft/core/Holder$Reference$Type";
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
    // May have unseen Mixins, even when by_target contains no entry.
    incomplete: BTreeSet<String>,
    pub(crate) by_target: BTreeMap<String, Vec<Arc<SelectedMixin>>>,
    rows: BTreeSet<SelectedRow>,
    /// Weaver rows the selection has not: see [`Self::unlisted`].
    unlisted: Vec<SelectedRow>,
    /// The weaver's list changed after this selection was read (a late config): counted once.
    late: AtomicBool,
    /// Accessor getters whose array nothing in the pack stores into ([`Self::prove_arrays`]).
    arrays_kept: BTreeSet<ArrayAccessor>,
    /// Nothing in the pack names `Bootstrap.bootStrap` ([`Self::prove_bootstrap`]).
    bootstrap_once: bool,
    /// Nothing in the pack but Carpet itself can store `CommandSourceStack.silent` by name
    /// ([`PackScan::source_silent_unstored`]). Unproved until a scan of the pack says so.
    pub(crate) source_silent_unstored: bool,
    /// Nothing in the pack can replace the client's default `Language` by name
    /// ([`PackScan::language_uninjected`]). Unproved until a scan of the pack says so.
    pub(crate) language_uninjected: bool,
    /// Nothing in the pack can write the brush's dispenser behavior by name
    /// ([`PackScan::brush_unwritten`]). Unproved until a scan of the pack says so.
    pub(crate) brush_unwritten: bool,
    /// Nothing in the pack can store the potion's crafting remainder by name
    /// ([`PackScan::potion_remainder_unwritten`]). Unproved until a scan of the pack says so.
    pub(crate) potion_remainder_unwritten: bool,
    /// Both original category ordering classes in the selected Fabric module match.
    pub(crate) category_sort_verified: bool,
    /// The selected Mixins of `client_surface::KEY_MIXINS` whose original files match.
    pub(crate) reviewed_key_mixins: BTreeSet<String>,
    /// Which graph Mixins and config plugins change no answer ([`Self::judge_graph`]).
    pub(crate) graph: crate::runtime::graph_mixins::GraphVerdicts,
    /// Effective Mixin bytes and interface facts, revalidated by the loader on a hit.
    pub(crate) launch_classes: Option<crate::runtime::hotspot_api::blocks::selected::LaunchClasses>,
    /// Whether its Mixins leave a server player's UUID alone, once asked (`facade_uuid.rs`).
    pub(crate) player_uuid_kept: std::sync::OnceLock<bool>,
    /// Methods [`StdHost::game_method_exact`] refused, each logged once with its Mixin.
    refused: std::sync::Mutex<BTreeSet<String>>,
}

/// One selected Mixin: its handler summary and the annotation facts the summary does not keep.
#[derive(Clone, Debug)]
pub struct SelectedMixin {
    pub mod_id: String,
    pub summary: Arc<MixinSummary>,
    /// Per member with a MixinExtras expression: every member its definitions name, or `None`
    /// when an expression may match anything else (literals, operators, `new`, captures).
    expressions: BTreeMap<(String, String), Option<Vec<ExpressionTarget>>>,
    /// `@Unique` members: they never replace a target method.
    unique: BTreeSet<(String, String)>,
    /// Per target with a pinned [`ClinitReach`] ([`clinit_reach`]): P3's
    /// [`MixinSummary::keeps_declared_statics`] against it, or [`keeps_with_own_fields`]. True
    /// for the one pair [`climate_point_kept`] knows.
    statics_kept: BTreeMap<String, bool>,
    /// Property enum initializer bytecode, checked before dropping the class lookup.
    pub(crate) property_code_kept: bool,
    /// Two empty Mixin classes whose only code delegates to Object. This permits
    /// the block rules to inspect them, never a general class or method proof.
    pub(crate) empty_mixin_chain: bool,
    /// Its config plugin only adds a constant to `Pose` (`plugin_edits.rs`, "One edit that was
    /// read"). The Mixin is opaque all the same.
    pub(crate) appends_pose: bool,
    /// Only for a placement's Level.getBlockState. The audited plugin and both
    /// levels of each inherited Mixin must match, see plugin_edits.rs.
    pub(crate) placement_read_kept: bool,
    /// Only for the three `StructurePlaceSettings` calls of `hotspot_api/place_settings.rs`: this
    /// is C2ME's Mixin on it, and it, its plugin and what the plugin runs are the files that were
    /// read (plugin_edits.rs).
    pub(crate) place_settings_kept: bool,
    /// The super-Mixin this one is opaque for, when that is the only reason
    /// ([`readable_super_mixin`]): its own members are all in the summary. Only
    /// [`StdHost::game_method_untouched`] and [`StdHost::game_field_untouched`] read it. A plugin
    /// veto clears it.
    pub(crate) super_mixin: Option<String>,
    /// The `Minecraft` fields this Mixin's own code names ([`client_fields_named`]). Empty for
    /// a Mixin that does not target `Minecraft`.
    client_fields: Option<BTreeSet<String>>,
    /// This Mixin's methods that cannot hold the client `main`'s argument ([`argument_unread`]).
    /// Empty for a Mixin that does not target it.
    main_argument_unread: BTreeSet<(String, String)>,
    /// The digest identifies a post-entrypoint injector, the FancyMenu queue wrapper
    /// or the Xaero tick observer.
    late_client_injector: bool,
    /// It is the pinned `Biome` codec wrapper ([`LAZY_BIOME_CODEC_FILES`]). Only
    /// [`StdHost::game_biome_codec_kept`] reads it.
    lazy_biome_codec: bool,
    /// It is the pinned lock around `StructurePoolElement.CODEC` ([`LOCKED_POOL_CODEC_FILES`]).
    /// Only [`StdHost::game_pool_element_codec_kept`] reads it.
    locked_pool_codec: bool,
    /// Whether its field and static initializers do nothing the game could see.
    pub(crate) initializers: crate::runtime::inert_initializers::Initializers,
    /// Writes of CODEC in the handler refer only to fields declared by unrelated
    /// mod classes. Does not discharge a truncated walk or any other check.
    separate_biome_codecs: bool,
}

impl SelectedMixin {
    /// Drop what was proved about the targets' statics.
    pub(crate) fn forget_statics(&mut self) {
        self.statics_kept.clear();
    }
}

#[cfg(test)]
impl Selection {
    /// Build a minimal `Selection` holding a single synthetic `MixinSummary` for unit tests.
    pub(crate) fn with_summary(summary: MixinSummary) -> Self {
        let targets = summary.targets.clone();
        let entry = Arc::new(SelectedMixin {
            mod_id: "demo".into(),
            summary: Arc::new(summary),
            expressions: BTreeMap::new(),
            unique: BTreeSet::new(),
            statics_kept: BTreeMap::new(),
            property_code_kept: false,
            empty_mixin_chain: false,
            appends_pose: false,
            placement_read_kept: false,
            place_settings_kept: false,
            super_mixin: None,
            client_fields: None,
            main_argument_unread: BTreeSet::new(),
            late_client_injector: false,
            lazy_biome_codec: false,
            locked_pool_codec: false,
            initializers: crate::runtime::inert_initializers::Initializers::default(),
            separate_biome_codecs: false,
        });
        let mut selection = Self::default();
        for target in targets {
            selection
                .by_target
                .entry(target)
                .or_default()
                .push(Arc::clone(&entry));
        }
        selection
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

/// A member a MixinExtras expression's definitions name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExpressionTarget {
    target: Target,
    /// Every expression of the member uses its identifier, which names nothing else: no match
    /// is without it.
    required: bool,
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
    FACT_TABLE.get_or_init(|| parse_facts(FACTS))
}

fn parse_facts(table: &'static str) -> FactTable {
    let mut out = FactTable::new();
    for line in table.lines() {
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
}

/// The facts of a `Blocks` constant whose builder a copy reads ([`COPY_FACTS`]).
fn copied_block_fact(owner: &str, field: &str) -> Option<&'static FieldFact> {
    static COPY_TABLE: OnceLock<FactTable> = OnceLock::new();
    fact(owner, field).or_else(|| {
        COPY_TABLE
            .get_or_init(|| parse_facts(COPY_FACTS))
            .get(owner)?
            .get(field)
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
fn expression_targets(tags: &[Annotation]) -> Option<Vec<ExpressionTarget>> {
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
    let uses = |id: &str| {
        texts
            .iter()
            .all(|text| text.split(|c: char| !word(c)).any(|w| w == id))
    };
    Some(
        ids.into_iter()
            .flat_map(|(id, targets)| {
                let required = targets.len() == 1 && uses(&id);
                targets
                    .into_iter()
                    .map(move |target| ExpressionTarget { target, required })
            })
            .collect(),
    )
}

/// The annotation facts of `file` the summary drops: expressions and `@Unique` members.
fn member_facts(
    file: &ClassFile,
) -> (
    BTreeMap<(String, String), Option<Vec<ExpressionTarget>>>,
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
                    if climate_point_kept(mixin, target, lookup) {
                        return Some((target.to_owned(), true));
                    }
                    let reach = clinit_reach(target)?;
                    Some((
                        target.to_owned(),
                        crate::runtime::hotspot_api::blocks::declared_statics_kept(
                            target, &summary, lookup, &reach,
                        ) || keeps_with_own_fields(
                            &summary,
                            statics_unshadowed(target, added_statics.as_deref()),
                            &reach,
                        ),
                    ))
                })
                .collect();
            let separate_biome_codecs =
                targets.contains(BIOME_CLASS) && biome_writes_are_separate(&summary, lookup);
            let mut selected = SelectedMixin {
                separate_biome_codecs,
                mod_id: mod_id.to_owned(),
                empty_mixin_chain: false,
                appends_pose: false,
                placement_read_kept: false,
                place_settings_kept: false,
                super_mixin: None,
                property_code_kept: crate::runtime::hotspot_api::blocks::property_code_kept(
                    &targets,
                    &summary,
                    lookup(mixin),
                ),
                summary,
                expressions,
                unique,
                statics_kept,
                client_fields: if targets.contains(MINECRAFT_CLASS) {
                    client_fields_named(mixin, lookup)
                } else {
                    Some(BTreeSet::new())
                },
                late_client_injector: targets.contains(MINECRAFT_CLASS)
                    && lookup(mixin).is_some_and(|f| late_client_injector(mixin, f)),
                lazy_biome_codec: targets.contains(BIOME_CLASS) && lazy_biome_codec(mixin, lookup),
                locked_pool_codec: targets.contains(POOL_ELEMENT_CLASS)
                    && locked_pool_codec(mixin, lookup),
                initializers: lookup(mixin)
                    .map(|file| crate::runtime::inert_initializers::Initializers::of(file, lookup))
                    .unwrap_or_default(),
                main_argument_unread: lookup(mixin)
                    .filter(|_| targets.contains(CLIENT_MAIN))
                    .map(argument_unread)
                    .unwrap_or_default(),
            };
            // `@Implements` adds an interface and merges its prefixed methods under other names
            // than the summary gives them. The class file keeps the annotation only by name here
            // (it is not a run-time one), so naming its type at all—on this Mixin or on any
            // super-Mixin in its superclass chain—counts, as does an unreadable super-Mixin.
            if let Some(reason) = implements_or_unread_super_mixin(mixin, lookup) {
                let readable = selected.summary.opaque.is_none();
                let empty = readable && empty_mixin_chain(mixin, lookup);
                selected = selected.opaque(reason);
                selected.empty_mixin_chain = empty;
                selected.super_mixin = readable
                    .then(|| readable_super_mixin(mixin, lookup))
                    .flatten();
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
            incomplete: Default::default(),
            by_target,
            rows: rows.into_iter().collect(),
            unlisted,
            late: AtomicBool::new(false),
            arrays_kept: BTreeSet::new(),
            bootstrap_once: false,
            source_silent_unstored: false,
            language_uninjected: false,
            brush_unwritten: false,
            potion_remainder_unwritten: false,
            category_sort_verified: crate::runtime::client_surface::category_sort_verified(selected, lookup),
            reviewed_key_mixins: crate::runtime::client_surface::reviewed_key_mixins(selected, lookup),
            launch_classes: None,
            graph: Default::default(),
            player_uuid_kept: Default::default(),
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
        self.source_silent_unstored = scan.source_silent_unstored().is_ok();
        self.language_uninjected = scan.language_uninjected().is_ok();
        self.brush_unwritten = scan.brush_unwritten().is_ok();
        self.potion_remainder_unwritten = scan.potion_remainder_unwritten().is_ok();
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

    /// Record whether the side's own `Main` makes the first `Bootstrap.bootStrap` call. Unproved
    /// until a scan of the pack says so.
    pub fn prove_bootstrap(&mut self, scan: &PackScan) -> Result<(), String> {
        let proof = scan.bootstrap_once();
        self.bootstrap_once = proof.is_ok();
        // The same scan answers these four, and a launch may ask for either proof alone.
        self.source_silent_unstored = scan.source_silent_unstored().is_ok();
        self.language_uninjected = scan.language_uninjected().is_ok();
        self.brush_unwritten = scan.brush_unwritten().is_ok();
        self.potion_remainder_unwritten = scan.potion_remainder_unwritten().is_ok();
        proof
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

    /// A target can itself be an interface, even if no Mixin adds it.
    /// Include partial handovers with no surviving pair.
    pub(crate) fn type_targets(&self) -> impl Iterator<Item = &String> {
        self.by_target.keys().chain(&self.incomplete)
    }

    /// Record coverage before judging the launch. Global uncertainty never installs a selection.
    pub fn mark_incomplete(&mut self, targets: &BTreeSet<String>) {
        self.incomplete.extend(targets.iter().cloned());
    }

    /// Whether the selected rows cover all possible Mixins for this target.
    pub fn complete(&self, target: &str) -> bool {
        !self.incomplete.contains(target)
    }

    /// Whether no Mixin the launch applied to one of `classes` can be missing here.
    pub(crate) fn covers(&self, classes: &[&str]) -> bool {
        self.unlisted.is_empty()
            && !self.late.load(Ordering::Relaxed)
            && classes.iter().all(|class| self.complete(class))
    }

    /// The selected Mixins that target `class`.
    pub fn on(&self, class: &str) -> &[Arc<SelectedMixin>] {
        self.by_target.get(class).map_or(&[], Vec::as_slice)
    }

    /// Why `m` or a super-Mixin it extends stops an answer, for
    /// [`StdHost::game_member_untouched`]. A super-Mixin must be selected, and every selected copy
    /// of it (a plugin may edit one target's) must pass. `depth` bounds the chain.
    fn chain_blocker(
        &self,
        m: &SelectedMixin,
        touches: &dyn Fn(&SelectedMixin) -> Option<String>,
        depth: usize,
    ) -> Option<String> {
        let s = &*m.summary;
        if let Some(why) = touches(m) {
            return Some(format!("{}: {why}", s.mixin));
        }
        let why = s.opaque.as_ref()?;
        let (Some(parent), Some(depth)) = (&m.super_mixin, depth.checked_sub(1)) else {
            return Some(format!("{}: {why}", s.mixin));
        };
        let mut copies = self
            .by_target
            .values()
            .flatten()
            .filter(|copy| copy.summary.mixin == *parent)
            .peekable();
        if copies.peek().is_none() {
            return Some(format!("{}: {parent} is not selected", s.mixin));
        }
        copies.find_map(|copy| self.chain_blocker(copy, touches, depth))
    }

    /// Whether no Mixin of the launch can be missing from the selection, on any target.
    pub(crate) fn whole(&self) -> bool {
        self.incomplete.is_empty() && self.unlisted.is_empty() && !self.late.load(Ordering::Relaxed)
    }

    /// Why `m` stops an answer that every selected Mixin must leave alone: `touches`, or a class
    /// nothing was read of ([`Self::chain_blocker`]).
    pub(crate) fn mixin_blocker(
        &self,
        m: &SelectedMixin,
        touches: &dyn Fn(&SelectedMixin) -> Option<String>,
    ) -> Option<String> {
        if m.empty_mixin_chain {
            touches(m)
        } else {
            self.chain_blocker(m, touches, 8)
        }
    }

    /// The weaver's rows, or their targets, that the selection lacks: a config a plugin added
    /// while Mixin selected, for one, which no jar declares. The selection then misses a Mixin
    /// real Fabric applies, so nothing may be answered from it.
    pub fn unlisted(&self) -> &[SelectedRow] {
        &self.unlisted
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
        self.complete(target)
            && self.on(target).iter().any(|m| m.summary.mixin == mixin)
            && !self.is_opaque(target, mixin)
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
        sink(b"game-mixin-selection-v35");
        crate::runtime::inert_initializers::feed_cache_schema(&mut sink);
        crate::runtime::item_constructors::feed_cache_schema(&mut sink);
        for (name, handler, digest) in AFTER_CLIENT_ENTRYPOINTS {
            sink(name.as_bytes());
            sink(handler.as_bytes());
            sink(&digest);
        }
        sink(CLIENT_TASK_HOLD.0.as_bytes());
        sink(&CLIENT_TASK_HOLD.1);
        sink(CLIENT_TICK_OBSERVER.0.as_bytes());
        sink(CLIENT_TICK_OBSERVER.1.as_bytes());
        sink(&CLIENT_TICK_OBSERVER.2);
        for (name, digest) in LAZY_BIOME_CODEC_FILES
            .into_iter()
            .chain(LOCKED_POOL_CODEC_FILES)
        {
            sink(name.as_bytes());
            sink(&digest);
        }
        sink(CLIMATE_POINT_CLASS.as_bytes());
        sink(CLIMATE_PARAMETER_MIXIN.0.as_bytes());
        sink(&CLIMATE_PARAMETER_MIXIN.1);
        for (name, digest) in crate::runtime::client_surface::CATEGORY_SORT_FILES {
            sink(name.as_bytes());
            sink(&digest);
        }
        for (target, mixin, digest) in crate::runtime::client_surface::KEY_MIXINS {
            sink(target.as_bytes());
            sink(mixin.as_bytes());
            sink(digest.as_bytes());
        }
        // Earlier graph verdicts did not check effective targets on pinned helpers.
        sink(b"graph-helper-coverage-v1");
        // Earlier selections did not keep the digest of the interface WorldWeaver adds to PoiType.
        sink(b"poi-extension-v1");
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
        crate::runtime::hotspot_api::blocks::feed_cache_schema(&mut sink);
        sink(crate::runtime::graph_mixins::TABLE.as_bytes());
        for class in SELF_CONSTRUCTING {
            sink(class.as_bytes());
        }
        crate::runtime::mixin_handlers::feed_cache_schema(&mut sink);
        crate::runtime::array_alias::feed_cache_schema(&mut sink);
        crate::runtime::source_silent::feed_cache_schema(&mut sink);
        crate::runtime::default_language::feed_cache_schema(&mut sink);
        crate::runtime::dispenser_brush::feed_cache_schema(&mut sink);
        crate::runtime::potion_remainder::feed_cache_schema(&mut sink);
        crate::runtime::plugin_edits::feed_cache_schema(&mut sink);
    }

    /// Encode this settled selection into a compact, deterministic binary form for persistent
    /// warm-launch caching ([`Self::from_bytes`]).
    ///
    /// Keep complete member effects. Host-dependent gates still inspect them after loading.
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    /// Decode a settled selection written by [`Self::to_bytes`], or `None`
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
    /// mcwfences and mcwfurnitures, all of which return with the map left unfilled.
    fn pack_targets(&self) -> BTreeMap<String, Vec<(String, bool)>> {
        let mut out: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
        for target in &self.incomplete {
            out.insert(
                target.clone(),
                vec![("incomplete Mixin selection".into(), true)],
            );
        }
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

/// A summary with no recorded writes can still throw. Require just super() and return.
pub(crate) fn empty_super_constructor(file: &ClassFile, method: &crate::runtime::Method) -> bool {
    let Some([0x2a, 0xb7, hi, lo, 0xb1]) = method.code.as_deref() else {
        return false;
    };
    file.meta.reparsable
        && method.name == "<init>"
        && method.descriptor == "()V"
        && !method.is_static()
        && method.annotations.is_empty()
        && file
            .exception_handlers("<init>", "()V")
            .is_ok_and(|handlers| handlers.is_empty())
        && file
            .method_ref(u16::from_be_bytes([*hi, *lo]))
            .is_ok_and(|call| {
                call.owner == file.super_name && call.name == "<init>" && call.descriptor == "()V"
            })
}

/// The Block Mixin in Friends & Foes extends a Mixin on BlockBehaviour.
/// Neither has anything to weave. Prove that independently of the generic
/// inheritance guard: even a constructor with no summarized effects can throw.
fn empty_mixin_chain<'a>(mixin: &str, lookup: &dyn Fn(&str) -> Option<&'a ClassFile>) -> bool {
    fn empty(file: &ClassFile) -> bool {
        let [method] = file.methods.as_slice() else {
            return false;
        };
        empty_super_constructor(file, method)
            && file.fields.is_empty()
            && file.interfaces().is_empty()
            && file
                .annotations
                .iter()
                .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Mixin;")
            && !file
                .pool
                .iter()
                .any(|entry| matches!(entry, Cp::Utf8(t) if t.as_str() == IMPLEMENTS))
    }
    lookup(mixin).is_some_and(|file| {
        file.name == mixin
            && empty(file)
            && lookup(&file.super_name).is_some_and(|parent| {
                parent.name == file.super_name
                    && parent.super_name == "java/lang/Object"
                    && empty(parent)
            })
    })
}

/// The [`client_field`]s that `mixin` or a class nested in it names, as a field or as a string a
/// reflective lookup could use. `None` when one of those classes is not readable.
///
/// `Minecraft.instance` and the fields the null getters read are private or final: the JVM lets
/// no class but these store them, so a closure a summary cut short adds nothing about them.
fn client_fields_named<'a>(
    mixin: &str,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
) -> Option<BTreeSet<String>> {
    let inner = format!("{mixin}$");
    let mut pending = vec![mixin.to_owned()];
    let mut seen = BTreeSet::new();
    let mut named = BTreeSet::new();
    while let Some(class) = pending.pop() {
        if !seen.insert(class.clone()) {
            continue;
        }
        let file = lookup(&class)?;
        let utf8 = |index: u16| match file.pool.get(index as usize) {
            Some(Cp::Utf8(text)) => Some(text.as_str()),
            _ => None,
        };
        for entry in file.pool.iter() {
            match entry {
                Cp::FieldRef { nt, .. } => {
                    let Some(Cp::NameType { name, descriptor }) = file.pool.get(*nt as usize)
                    else {
                        return None;
                    };
                    let (name, descriptor) = (utf8(*name)?, utf8(*descriptor)?);
                    if client_field(name, Some(descriptor)) {
                        named.insert(name.to_owned());
                    }
                }
                Cp::String(text) => {
                    let text = utf8(*text)?;
                    if client_field(text, None) {
                        named.insert(text.to_owned());
                    }
                }
                Cp::Class(class) => {
                    if let Some(class) = utf8(*class)
                        && class.starts_with(&inner)
                    {
                        pending.push(class.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    Some(named)
}

/// A `Minecraft` field whose value an answer in the client's entrypoints rests on.
fn client_field(name: &str, descriptor: Option<&str>) -> bool {
    let is = |n: &str, d: &str| n == name && descriptor.is_none_or(|want| want == d);
    let (directory, file) = crate::runtime::client_surface::GAME_DIRECTORY;
    is(CLIENT_INSTANCE, CLIENT_INSTANCE_DESCRIPTOR)
        || is(directory, file)
        || is(GAME_THREAD.0, GAME_THREAD.1)
        || crate::runtime::client_surface::NULL_AT_ENTRYPOINTS
            .iter()
            .any(|(n, d)| is(n, d))
        || crate::runtime::client_surface::NULL_GETTERS
            .iter()
            .any(|(_, _, n, d)| is(n, d))
}

/// An injector can spell out the owner and descriptor. Only a literal target on
/// Minecraft with a complete descriptor rules out edits to a different method.
/// The constructor wildcard forms select constructors alone.
fn selects_client_method(member: &MemberSummary, name: &str) -> bool {
    member.selectors.iter().any(|sel| {
        if let Selector::Unresolved(raw) = sel {
            if raw.starts_with("<init>") || raw.starts_with("<clinit>") {
                return false;
            }
            if matches!(member.role, Role::Injector(_))
                && let Some(target) = Target::parse(raw, false)
                && target.owner.as_deref() == Some(MINECRAFT_CLASS)
                && target
                    .descriptor
                    .as_deref()
                    .is_some_and(crate::runtime::valid_method_descriptor)
            {
                return target.name == name;
            }
        }
        sel.may_select(name)
    })
}

/// Whether `m` leaves the body of `Minecraft`'s method `name` as the game declares it.
fn client_method_unedited(m: &SelectedMixin, name: &str) -> bool {
    m.summary.opaque.is_none()
        && m.summary.members.iter().all(|member| match &member.role {
            Role::Merged | Role::Overwrite => {
                member.name != name && !selects_client_method(member, name)
            }
            Role::Injector(_) => !selects_client_method(member, name),
            _ => true,
        })
}

/// Fabric Loader 0.20.1's EntrypointPatch moves before the unique Thread.currentThread
/// invocation in Minecraft.<init> (bci 555) and inserts Hooks.startClient there. Mixin
/// then inserts the registry freeze immediately before the original invocation, after
/// that hook. Datagen targets RenderSystem.getBackendDescription even later (663).
/// These two 0.168.0+26.3 handlers cannot rename the thread before the hook. Their
/// calls are still opaque to the general effects analysis.
const AFTER_CLIENT_ENTRYPOINTS: [(&str, &str, [u8; 32]); 2] = [
    (
        "net/fabricmc/fabric/mixin/datagen/client/MinecraftMixin",
        "main",
        [
            0x35, 0x4a, 0x07, 0xb2, 0x2d, 0xbb, 0x12, 0x19, 0xba, 0x4e, 0x99, 0x24, 0x97, 0x7e,
            0xe5, 0x45, 0x7c, 0xc0, 0x52, 0x72, 0x1b, 0x05, 0x98, 0xc9, 0xc5, 0xa2, 0x14, 0x7c,
            0x61, 0x2f, 0x2b, 0xc3,
        ],
    ),
    (
        "net/fabricmc/fabric/mixin/registry/sync/client/MinecraftMixin",
        "afterModInit",
        [
            0xd0, 0xa6, 0x75, 0xe5, 0x83, 0xd0, 0x06, 0xf1, 0xa3, 0x5c, 0x86, 0xaf, 0x3f, 0x8a,
            0x08, 0x92, 0xfb, 0xda, 0xe9, 0x5d, 0x79, 0x6f, 0x38, 0xf7, 0x8e, 0x94, 0x7c, 0xb9,
            0x3c, 0xae, 0x46, 0x39,
        ],
    ),
];

fn late_client_injector(name: &str, file: &ClassFile) -> bool {
    AFTER_CLIENT_ENTRYPOINTS
        .iter()
        .map(|(mixin, _, hash)| (*mixin, *hash))
        .chain([
            CLIENT_TASK_HOLD,
            (CLIENT_TICK_OBSERVER.0, CLIENT_TICK_OBSERVER.2),
        ])
        .any(|(mixin, hash)| {
            mixin == name
                && file.name.as_str() == name
                && crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw) == hash
        })
}

/// FancyMenu 3.11.1's `MixinMinecraft`. Its `@WrapWithCondition` on `runTick`'s `runAllTasks()`
/// skips the call only while `LoadingOverlayResizeTaskGate` is closed, which starts open, closes
/// on a window resize or fullscreen switch and has a timeout (javap). It can hold a task for
/// some frames and never drops one.
const CLIENT_TASK_HOLD: (&str, [u8; 32]) = (
    "de/keksuccino/fancymenu/mixin/mixins/common/client/MixinMinecraft",
    [
        0x24, 0x42, 0x7e, 0x24, 0x67, 0x9c, 0xf1, 0xb5, 0x0b, 0x9c, 0x07, 0x8d, 0x3d, 0x52, 0x25,
        0xd7, 0x74, 0x84, 0xad, 0x67, 0x1d, 0x14, 0xe9, 0x49, 0x7f, 0x03, 0xad, 0x69, 0xed, 0x47,
        0xb0, 0x0f,
    ],
);

/// Xaero's World Map 1.47.3 `MixinMinecraftClient`. Its `@ModifyVariable` at `runTick`'s head
/// notifies the map and returns the argument it was given (javap). That argument guards
/// `runAllTasks()`, so another `@ModifyVariable` there may skip the drain and is not accepted.
const CLIENT_TICK_OBSERVER: (&str, &str, [u8; 32]) = (
    "xaero/map/mixin/MixinMinecraftClient",
    "onRunTick",
    [
        0x24, 0x4d, 0xbb, 0xbd, 0xf3, 0xd5, 0x05, 0xf7, 0x73, 0xf4, 0x77, 0xe2, 0x70, 0x72, 0x35,
        0x76, 0xa0, 0x5b, 0xb8, 0xf8, 0x51, 0x31, 0x0f, 0xb0, 0xf1, 0x4e, 0x60, 0xc2, 0x14, 0x7d,
        0x72, 0xce,
    ],
);

/// `Minecraft.gameThread`. While it is `null`, no thread is `isSameThread()`.
const GAME_THREAD: (&str, &str) = ("gameThread", "Ljava/lang/Thread;");

/// The two superclasses of `Minecraft` that hold its task queue.
const CLIENT_TASK_LOOPS: [&str; 2] = [
    "net/minecraft/util/thread/ReentrantBlockableEventLoop",
    "net/minecraft/util/thread/BlockableEventLoop",
];

/// The methods between `submit(Runnable)` and the end of the task's run (26.3, javap).
const CLIENT_TASK_METHODS: [&str; 16] = [
    "submit",
    "submitAsync",
    "execute",
    "schedule",
    "wrapRunnable",
    "scheduleExecutables",
    "isSameThread",
    "getRunningThread",
    "runningTask",
    "runAllTasks",
    "pollTask",
    "doRunTask",
    "shouldRun",
    "shouldRunAllTasks",
    "dropAllTasks",
    "throwDelayedException",
];

/// Whether `m` leaves `runTick` calling `runAllTasks()`: a plain `@Inject` only adds code, and
/// another injector must name the one call or field it changes.
fn client_drain_kept(m: &SelectedMixin) -> bool {
    (m.late_client_injector && m.summary.mixin == CLIENT_TASK_HOLD.0)
        || (m.summary.opaque.is_none()
            && m.summary.members.iter().all(|member| match &member.role {
                Role::Merged | Role::Overwrite => {
                    member.name != "runTick" && !selects_client_method(member, "runTick")
                }
                Role::Injector(_) if !selects_client_method(member, "runTick") => true,
                Role::Injector(kind) if kind == "Inject" => !member.cancellable,
                Role::Injector(kind)
                    if kind == "ModifyVariable"
                        && m.late_client_injector
                        && m.summary.mixin == CLIENT_TICK_OBSERVER.0
                        && member.name == CLIENT_TICK_OBSERVER.1 =>
                {
                    true
                }
                Role::Injector(_) => {
                    !member.points.is_empty()
                        && member.points.iter().all(|point| match point {
                            Point::Invoke(Some(target)) => Target::parse(target, false)
                                .is_some_and(|t| t.name != "runAllTasks"),
                            Point::Field(target) => target.is_some(),
                            _ => false,
                        })
                }
                _ => true,
            }))
}

/// Lithostitched 2.0.8's `BiomeMixin` replaces each `RecordCodecBuilder.create` result in
/// `Biome.<clinit>` with `CodecExtender.extend(old, ..)`: a `Codec.lazyInitialized` over the old
/// codec, whose supplier `<clinit>` never runs (javap). `CODEC` and `LIST_CODEC` are then still
/// what `RegistryCodecs.holder` and `holderSet` make of it, a non-null `RegistryFileCodec` and
/// `HolderSetCodec` on DFU's own registration defaults, but their data is no longer vanilla's. Both classes are known by their SHA-256.
const LAZY_BIOME_CODEC_FILES: [(&str, [u8; 32]); 2] = [
    (
        LAZY_BIOME_CODEC_MIXIN,
        [
            0x22, 0x5d, 0x84, 0x6a, 0xc1, 0x5f, 0x0b, 0xc6, 0x4e, 0xd1, 0x04, 0xd1, 0xc9, 0x7f,
            0xe1, 0xde, 0x4c, 0x8a, 0xd4, 0x23, 0x79, 0x54, 0x39, 0xab, 0x43, 0x7f, 0xfc, 0xec,
            0xa8, 0xad, 0x30, 0xdb,
        ],
    ),
    (
        BIOME_CODEC_EXTENDER,
        [
            0xd2, 0xb0, 0x9e, 0xc1, 0x40, 0x7f, 0x8e, 0xf6, 0x45, 0x94, 0x21, 0x37, 0xa0, 0x03,
            0xbe, 0x7f, 0xe3, 0x08, 0x87, 0xff, 0xfc, 0xfa, 0xd1, 0x39, 0xd7, 0xa9, 0xc9, 0x78,
            0x73, 0xa4, 0x86, 0x7e,
        ],
    ),
];
const LAZY_BIOME_CODEC_MIXIN: &str = "dev/worldgen/lithostitched/mixin/common/timeline/BiomeMixin";
const BIOME_CODEC_EXTENDER: &str = "dev/worldgen/lithostitched/impl/util/CodecExtender";
// The temperature handlers in Tectonic and Serene Seasons reach the class
// initializers of their own settings and season enums. Those write fields with
// the same name and type as Biome.CODEC. A symbolic owner alone is insufficient
// (it could inherit a field). Require the actual static declaration.
fn biome_writes_are_separate<'a>(
    summary: &crate::runtime::mixin_handlers::MixinSummary,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    let mut found = false;
    for member in &summary.members {
        for write in &member.effects.writes {
            if write.name != "CODEC" || write.descriptor != "Lcom/mojang/serialization/Codec;" {
                continue;
            }
            found = true;
            let crate::runtime::mixin_handlers::Owner::Class(owner) = &write.owner else {
                return false;
            };
            if owner == BIOME_CLASS || owner.starts_with("net/minecraft/") {
                return false;
            }
            let Some(file) = lookup(owner) else {
                return false;
            };
            if file.name.as_str()!=owner || !matches!(file.super_name.as_str(),"java/lang/Object"|"java/lang/Enum"|"java/lang/Record")
                || file.pool.iter().any(|c| matches!(c,Cp::Utf8(name) if name.as_str()=="Lorg/spongepowered/asm/mixin/Mixin;"))
                || !file.fields.iter().any(|f|f.access & 0x0008 != 0 && f.name.as_str()==write.name && f.descriptor.as_str()==write.descriptor)
            {return false;}
        }
    }
    found
}

const BIOME_CLASS: &str = "net/minecraft/world/level/biome/Biome";

/// C2ME 0.4.2-alpha.0.126's `MixinStructurePoolElement` has one handler, a plain `@Inject` at the
/// `RETURN` of `StructurePoolElement.<clinit>`: `CODEC = new SynchronizedCodec(CODEC)` (javap).
/// That class extends `Object`. Its constructor makes a `ReentrantLock` and stores the old codec.
/// Of `Codec` it declares `decode` and `encode` alone, so it has DFU's own `fieldOf`,
/// `optionalFieldOf` and `listOf`, like the `MapCodecCodec` that vanilla's `dispatch` stores. Its
/// name is `Object`'s and its data goes through the lock. Both classes are known by their SHA-256.
pub(crate) const LOCKED_POOL_CODEC_FILES: [(&str, [u8; 32]); 2] = [
    (
        LOCKED_POOL_CODEC_MIXIN,
        [
            0x91, 0x5b, 0x34, 0x3f, 0x72, 0x6b, 0x07, 0x9a, 0x44, 0x9e, 0x07, 0xe8, 0x73, 0x2d,
            0x46, 0xb0, 0x28, 0xa7, 0x1e, 0x34, 0xcc, 0x9d, 0x2f, 0xca, 0x97, 0x98, 0x72, 0x9f,
            0xa9, 0xd4, 0x83, 0x20,
        ],
    ),
    (
        POOL_CODEC_LOCK,
        [
            0xbd, 0x6f, 0x93, 0xd8, 0xc2, 0x42, 0x3f, 0xab, 0x9d, 0x4d, 0x0d, 0x78, 0x95, 0xbc,
            0x94, 0x2f, 0x5e, 0x42, 0x3b, 0x72, 0x71, 0x95, 0xa7, 0x4f, 0xcc, 0x22, 0xe9, 0x24,
            0x87, 0x65, 0x6c, 0xfb,
        ],
    ),
];
pub(crate) const INGREDIENT_CLASS: &str = "net/minecraft/world/item/crafting/Ingredient";

const LOCKED_POOL_CODEC_MIXIN: &str =
    "com/ishland/c2me/fixes/chunkio/threading_issues/mixin/MixinStructurePoolElement";
const POOL_CODEC_LOCK: &str =
    "com/ishland/c2me/fixes/chunkio/threading_issues/common/SynchronizedCodec";
pub(crate) const POOL_ELEMENT_CLASS: &str =
    "net/minecraft/world/level/levelgen/structure/pools/StructurePoolElement";

/// Whether `lookup` answers each of `files` with the pinned bytes.
fn files_pinned<'a>(
    files: &[(&str, [u8; 32])],
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    files.iter().all(|(name, digest)| {
        lookup(name).is_some_and(|file| {
            file.name == *name && crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw) == *digest
        })
    })
}

/// Whether `mixin` is the pinned [`LOCKED_POOL_CODEC_FILES`] pair.
fn locked_pool_codec<'a>(mixin: &str, lookup: &dyn Fn(&str) -> Option<&'a ClassFile>) -> bool {
    mixin == LOCKED_POOL_CODEC_MIXIN && files_pinned(&LOCKED_POOL_CODEC_FILES, lookup)
}

/// Whether `mixin` is the pinned [`LAZY_BIOME_CODEC_FILES`] pair.
fn lazy_biome_codec<'a>(mixin: &str, lookup: &dyn Fn(&str) -> Option<&'a ClassFile>) -> bool {
    mixin == LAZY_BIOME_CODEC_MIXIN && files_pinned(&LAZY_BIOME_CODEC_FILES, lookup)
}

/// ModernFix 5.27.21's Mixin on `Climate.Parameter` and `Climate.ParameterPoint`, by its SHA-256.
/// Its one handler is a `@Redirect` of `new Climate$Parameter` in every method (`method = "*"`).
const CLIMATE_PARAMETER_MIXIN: (&str, [u8; 32]) = (
    "org/embeddedt/modernfix/common/mixin/perf/deduplicate_climate_parameters/ParameterMixin",
    [
        0xaa, 0xa0, 0xe1, 0xb0, 0x8d, 0xe9, 0x8d, 0x66, 0x08, 0x12, 0x79, 0x44, 0xdd, 0xbd, 0x85,
        0xb0, 0x4b, 0x4c, 0x96, 0x03, 0xff, 0x60, 0x01, 0x60, 0x46, 0xef, 0xdd, 0x82, 0xf6, 0xcf,
        0x54, 0x11,
    ],
);
const CLIMATE_POINT_CLASS: &str = "net/minecraft/world/level/biome/Climate$ParameterPoint";

/// Whether `mixin` is the pinned [`CLIMATE_PARAMETER_MIXIN`] on `Climate.ParameterPoint`, which
/// keeps that class's one static, `CODEC`. In 26.3 (javap) `<clinit>` runs `lambda$static$0` of
/// the class and nothing else of it. Neither has a `new Climate$Parameter`, whose only site there
/// is `parameterSpace`, so the handler is woven into neither. A summary keeps no target of a
/// `NEW` point and reads `*` as any method, so no rule on summaries can tell.
fn climate_point_kept<'a>(
    mixin: &str,
    target: &str,
    lookup: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> bool {
    let (name, digest) = CLIMATE_PARAMETER_MIXIN;
    target == CLIMATE_POINT_CLASS
        && mixin == name
        && lookup(name).is_some_and(|file| {
            file.name == name && crate::runtime::hotspot_api::blocks::sha256::sha256(&file.raw) == digest
        })
}

/// Whether `m` leaves 26.3's `Minecraft.getInstance()` reading the constructor's own store:
/// the method is not replaced or injected into, and nothing stores or redirects the field.
fn client_instance_kept(m: &SelectedMixin) -> bool {
    let s = &*m.summary;
    client_method_unedited(m, "getInstance")
        && m.client_fields
            .as_ref()
            .is_some_and(|named| !named.contains(CLIENT_INSTANCE))
        && s.members.iter().all(|member| {
            let kept = match &member.role {
                Role::Accessor => {
                    !member.descriptor.ends_with(")V")
                        || !selects_client_method(member, CLIENT_INSTANCE)
                }
                // The only store is in the constructor. An `@Inject` cannot replace it; a
                // redirect or wrapper there can, unless each point is known to be elsewhere.
                Role::Injector(kind) => {
                    kind == "Inject"
                        || !member.selectors.iter().any(|sel| sel.may_select("<init>"))
                        || member.points.iter().all(|point| match point {
                            Point::Head | Point::Return | Point::Tail | Point::Invoke(_) => true,
                            Point::Field(target) => target
                                .as_deref()
                                .and_then(|t| Target::parse(t, true))
                                .is_some_and(|t| t.name != CLIENT_INSTANCE),
                            Point::Other(kind) if kind == EXPRESSION_POINT => m
                                .expressions
                                .get(&(member.name.clone(), member.descriptor.clone()))
                                .and_then(|targets| targets.as_ref())
                                .is_some_and(|targets| {
                                    targets.iter().all(|t| t.target.name != CLIENT_INSTANCE)
                                }),
                            Point::Other(kind) => matches!(
                                kind.as_str(),
                                "NEW" | "CONSTANT" | "INVOKE" | "INVOKE_ASSIGN" | "slice"
                            ),
                        })
                }
                _ => true,
            };
            kept && !member
                .effects
                .writes
                .iter()
                .any(|f| f.name == CLIENT_INSTANCE && f.descriptor == CLIENT_INSTANCE_DESCRIPTOR)
        })
}

/// Whether `member` uses MixinExtras' sugar, whose references can replace a local.
fn sugared(member: &MemberSummary) -> bool {
    member
        .effects
        .calls
        .iter()
        .any(|c| matches!(&c.owner, Owner::Class(o) if o.starts_with(SUGAR)))
}

/// Whether `m` leaves `Minecraft.gameDirectory` as the constructor stores it from its
/// `GameConfig`: nothing names or sets the field, and no constructor handler can end the
/// constructor early, replace the `GameConfig` or change one of the three field instructions.
fn client_directory_kept(m: &SelectedMixin) -> bool {
    let (directory, file) = crate::runtime::client_surface::GAME_DIRECTORY;
    let elsewhere = |name: &str| name != directory && name != "location";
    m.summary.opaque.is_none()
        && m.client_fields
            .as_ref()
            .is_some_and(|named| !named.contains(directory))
        && m.summary.members.iter().all(|member| {
            let kept = match &member.role {
                Role::Accessor => {
                    !member.descriptor.ends_with(")V")
                        || !member.selectors.iter().any(|sel| sel.may_select(directory))
                }
                Role::Injector(kind) => {
                    !member.selectors.iter().any(|sel| sel.may_select("<init>"))
                        || plain_inject(member, kind)
                        || (!matches!(kind.as_str(), "Inject" | "ModifyVariable")
                            && !sugared(member)
                            && !member.points.is_empty()
                            && member.points.iter().all(|point| match point {
                                Point::Invoke(_) => true,
                                Point::Field(target) => target
                                    .as_deref()
                                    .and_then(|t| Target::parse(t, true))
                                    .is_some_and(|t| elsewhere(&t.name)),
                                Point::Other(kind) if kind == EXPRESSION_POINT => m
                                    .expressions
                                    .get(&(member.name.clone(), member.descriptor.clone()))
                                    .and_then(|targets| targets.as_ref())
                                    .is_some_and(|targets| {
                                        targets.iter().all(|t| elsewhere(&t.target.name))
                                    }),
                                Point::Other(kind) => matches!(
                                    kind.as_str(),
                                    "NEW" | "CONSTANT" | "INVOKE" | "INVOKE_ASSIGN"
                                ),
                                _ => false,
                            }))
                }
                _ => true,
            };
            kept && !member
                .effects
                .writes
                .iter()
                .any(|f| f.name == directory && f.descriptor == file)
        })
}

/// The static methods of `file` that, as handlers in a `main(String[])`, never hold its
/// argument: Mixin passes only the callback, or the array in slot 0, which no instruction
/// loads. Any other signature may capture it as a local.
fn argument_unread(file: &ClassFile) -> BTreeSet<(String, String)> {
    let loads_slot_0 = |code: &[u8]| {
        let mut pc = 0;
        while pc < code.len() {
            let Some(len) = crate::runtime::reference_identity::instruction_length(code, pc) else {
                return true;
            };
            match code.get(pc..pc + len) {
                // aload_0, aload 0, wide aload 0
                None | Some([0x2a] | [0x19, 0] | [0xc4, 0x19, 0, 0]) => return true,
                Some(_) => pc += len,
            }
        }
        false
    };
    file.methods
        .iter()
        .filter(|m| m.is_static())
        .filter(|m| match m.descriptor.as_str() {
            CALLBACK => true,
            ARGUMENTS_CALLBACK => m.code.as_deref().is_some_and(|code| !loads_slot_0(code)),
            _ => false,
        })
        .map(|m| (m.name.to_string(), m.descriptor.to_string()))
        .collect()
}

/// Whether `m` leaves the client's `main` parsing the arguments Loader gave it: at most plain
/// injections, whose fully read handlers never load the array. What else they or the code they
/// call store into arrays of their own is no matter: only `main` holds this one.
fn client_main_kept(m: &SelectedMixin) -> bool {
    m.summary.opaque.is_none()
        && m.summary.members.iter().all(|member| match &member.role {
            Role::Shadow | Role::Accessor | Role::Invoker | Role::Initializer => true,
            Role::Merged => m
                .unique
                .contains(&(member.name.clone(), member.descriptor.clone())),
            Role::Injector(kind) => {
                plain_inject(member, kind)
                    && member.effects.complete()
                    && m.main_argument_unread
                        .contains(&(member.name.clone(), member.descriptor.clone()))
            }
            _ => false,
        })
}

/// The super-Mixin `mixin` directly extends, when nothing else keeps `mixin`'s summary from
/// naming all it does: no `@Implements` on it and no interface of its own. The super-Mixin is a
/// row of its own, on its own targets, and is judged there.
fn readable_super_mixin<'a>(
    mixin: &str,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
) -> Option<String> {
    let has = |file: &ClassFile, needle: &str| {
        file.pool
            .iter()
            .any(|entry| matches!(entry, Cp::Utf8(text) if text.as_str() == needle))
    };
    let file = lookup(mixin)?;
    if has(file, IMPLEMENTS) || !file.interfaces().is_empty() {
        return None;
    }
    let parent = file.super_name.as_str();
    has(lookup(parent)?, "Lorg/spongepowered/asm/mixin/Mixin;").then(|| parent.to_owned())
}

/// Summaries don't merge inherited Mixin members or follow `@Implements` prefixes.
/// Only a constructor-only, non-Mixin mod superclass can be skipped.
fn implements_or_unread_super_mixin<'a>(
    mixin: &str,
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
) -> Option<String> {
    const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
    let has = |file: &ClassFile, needle: &str| {
        file.pool
            .iter()
            .any(|entry| matches!(entry, Cp::Utf8(text) if text.as_str() == needle))
    };
    let mut current = mixin;
    let mut seen = BTreeSet::new();
    let mut interfaces = Vec::new();
    loop {
        if !seen.insert(current) {
            return Some(format!("super-Mixin cycle at {current}"));
        }
        if seen.len() > 32 {
            return Some(format!("super-Mixin hierarchy of {mixin} is too deep"));
        }
        let platform = [
            "net/minecraft/",
            "com/mojang/",
            "java/",
            "javax/",
            "jdk/",
            "sun/",
        ]
        .iter()
        .any(|prefix| current.starts_with(prefix));
        let Some(file) = lookup(current) else {
            if current == mixin || platform {
                break;
            }
            return Some(format!("super-Mixin {current} is not readable"));
        };
        if has(file, IMPLEMENTS) {
            return Some(format!("{current} uses @Implements"));
        }
        if current != mixin
            && !platform
            && (has(file, MIXIN)
                || !file.fields.is_empty()
                || !file.interfaces().is_empty()
                || file.methods.iter().any(|m| m.name != "<init>"))
        {
            return Some(format!(
                "superclass {current} is a Mixin or declares inherited members"
            ));
        }
        interfaces.extend(file.interfaces());
        current = file.super_name.as_str();
        if current.is_empty() || current == "java/lang/Object" {
            break;
        }
    }
    let mut visited = BTreeSet::new();
    while let Some(iface) = interfaces.pop() {
        if !visited.insert(iface) {
            continue;
        }
        if let Some(file) = lookup(iface) {
            if has(file, IMPLEMENTS) {
                return Some(format!("superinterface {iface} uses @Implements"));
            }
            interfaces.extend(file.interfaces());
        }
    }
    None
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

/// An injector that replaces a call, one of its arguments or its result, at whole literal
/// targets that do not name `kept`. Every other instruction of the target method still runs.
pub(crate) fn replaces_other_calls(member: &MemberSummary, kind: &str, kept: Option<&str>) -> bool {
    matches!(
        kind,
        "Redirect" | "WrapOperation" | "ModifyArg" | "ModifyArgs" | "ModifyExpressionValue"
    ) && !member.points.is_empty()
        && member.points.iter().all(|point| {
            matches!(point, Point::Invoke(Some(target)) if target.starts_with('L')
                && target.contains('(')
                && !target.contains('*')
                && kept.is_none_or(|kept| !target.contains(kept)))
        })
        && !member
            .effects
            .calls
            .iter()
            .any(|c| matches!(&c.owner, Owner::Class(o) if o.starts_with(SUGAR)))
}

/// Whether every return of `name(descriptor)` still follows the instructions before it, and
/// returns what they left on the stack. `leaves` admits an early return, for a caller that only
/// asks what a later instruction of the method proves. Handler bodies may do anything else.
fn method_runs(
    m: &SelectedMixin,
    name: &str,
    descriptor: &str,
    kept: Option<&str>,
    leaves: bool,
) -> bool {
    m.summary.opaque.is_none()
        && m.summary
            .members
            .iter()
            .filter(|member| {
                member.selectors.iter().any(|selector| match selector {
                    Selector::Unresolved(_) => true,
                    Selector::Exact {
                        name: n,
                        descriptor: d,
                    } => n == name && d.as_deref().is_none_or(|d| d == descriptor),
                })
            })
            .all(|member| match &member.role {
                Role::Shadow | Role::Accessor | Role::Invoker => true,
                Role::Injector(kind) => {
                    (leaves && kind == "Inject")
                        || plain_inject(member, kind)
                        || replaces_other_calls(member, kind, kept)
                }
                _ => false,
            })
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

/// Whether `m` leaves 26.3's `Language.getInstance()` answering the result of `loadDefault`: it
/// only reads, or runs a plain `@Inject` once that result is made. A store of `instance` in a
/// Mixin's own code is the pack scan's to find ([`PackScan::language_uninjected`]).
fn default_language_kept(m: &SelectedMixin) -> bool {
    let s = &*m.summary;
    let field = |name: &str| matches!(name, "instance" | "DEFAULT_INSTANCE");
    s.opaque.is_none()
        && s.mutable.is_empty()
        && !s.added_fields.iter().any(|(name, _)| field(name))
        && s.members.iter().all(|member| {
            let kept = match &member.role {
                Role::Shadow => true,
                Role::Accessor => member.descriptor.starts_with("()") && member.descriptor != "()V",
                Role::Initializer => initializer_safe(s, member),
                Role::Injector(kind) => {
                    plain_inject(member, kind)
                        && !member.selectors.is_empty()
                        && member.selectors.iter().all(|selector| {
                            matches!(selector, Selector::Exact { name, descriptor }
                            if name == "loadDefault"
                                && descriptor.as_deref().is_none_or(|d| {
                                    d.strip_prefix("()")
                                        == Some(crate::runtime::default_language::LANGUAGE_DESCRIPTOR)
                                }))
                        })
                        && !member.points.is_empty()
                        && member
                            .points
                            .iter()
                            .all(|point| matches!(point, Point::Return | Point::Tail))
                }
                _ => false,
            };
            kept && !member.effects.writes.iter().any(|f| {
                field(&f.name) && f.descriptor == crate::runtime::default_language::LANGUAGE_DESCRIPTOR
            })
        })
}

/// Class-level: the Mixin only shadows, reads fields, adds `@Unique` members or initializes
/// its own added fields.
fn class_safe(m: &SelectedMixin) -> bool {
    class_safe_beside(m, None)
}

/// [`class_safe`], but for injectors that name only the method `beside`. What such a handler
/// does is not asked: it runs only when that method does.
fn class_safe_beside(m: &SelectedMixin, beside: Option<&str>) -> bool {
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
            Role::Injector(_) => {
                !member.selectors.is_empty()
                    && member.selectors.iter().all(|selector| {
                        matches!(selector, Selector::Exact { name, .. } if beside == Some(name.as_str()))
                    })
            }
            _ => false,
        })
}

/// The target of [`beacon_accessor`].
const BEACON_CLASS: &str = "net/minecraft/world/level/block/entity/BeaconBlockEntity";
const MOB_EFFECTS_CLASS: &str = "net/minecraft/world/effect/MobEffects";

/// Parse a single JVM field type token at the start of `s`, returning `(token, rest)`.
fn take_descriptor_type(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while bytes.get(i) == Some(&b'[') {
        i += 1;
    }
    match bytes.get(i).copied()? {
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => Some((&s[..=i], &s[i + 1..])),
        b'L' => {
            let semi = s[i + 1..].find(';')?;
            let end = i + 1 + semi + 1;
            if semi == 0 {
                return None;
            }
            Some((&s[..end], &s[end..]))
        }
        _ => None,
    }
}

/// Parse the parameter types of a JVM method descriptor `(P1P2...)R`, splitting strictly at `)`.
/// Returns `None` for any malformed descriptor (never falls back to substring matching).
pub(crate) fn descriptor_params(descriptor: &str) -> Option<Vec<&str>> {
    let rest = descriptor.strip_prefix('(')?;
    let (mut params_str, ret) = rest.split_once(')')?;
    if ret.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    while !params_str.is_empty() {
        let (ty, next) = take_descriptor_type(params_str)?;
        out.push(ty);
        params_str = next;
    }
    // Validate return type too so malformed descriptors always return `None`.
    if ret != "V" {
        let (_, tail) = take_descriptor_type(ret)?;
        if !tail.is_empty() {
            return None;
        }
    }
    Some(out)
}

/// Parse the return type of a JVM method descriptor `(P1P2...)R`, returning `None` if malformed.
pub(crate) fn descriptor_return(descriptor: &str) -> Option<&str> {
    let _ = descriptor_params(descriptor)?;
    descriptor.split_once(')').map(|(_, ret)| ret)
}

/// Whether `descriptor` is a valid JVM method descriptor whose return type is `V`.
pub(crate) fn descriptor_returns_void(descriptor: &str) -> bool {
    descriptor_return(descriptor) == Some("V")
}

/// Whether `descriptor` is a valid JVM method descriptor with a parameter of exact type `wanted`.
fn descriptor_has_param(descriptor: &str, wanted: &str) -> bool {
    descriptor_params(descriptor).is_some_and(|params| params.contains(&wanted))
}

/// Whether `m` targets only `BeaconBlockEntity` and holds only static `@Accessor`s of
/// `BEACON_EFFECTS` / `VALID_EFFECTS` with exact field descriptors and `@Mutable` on setters (no
/// added fields, no interfaces, no initializers, no injectors or overwrites). Anything unrecognised
/// returns `false`.
fn beacon_accessor(m: &SelectedMixin) -> bool {
    const BEACON_EFFECTS_DESC: &str = "Ljava/util/List;";
    const VALID_EFFECTS_DESC: &str = "Ljava/util/Set;";
    let field_desc = |name: &str| match name {
        "BEACON_EFFECTS" => Some(BEACON_EFFECTS_DESC),
        "VALID_EFFECTS" => Some(VALID_EFFECTS_DESC),
        _ => None,
    };
    let s = &*m.summary;
    s.opaque.is_none()
        && !s.targets.is_empty()
        && s.targets.iter().all(|target| target == BEACON_CLASS)
        && s.interfaces.is_empty()
        && s.added_fields.is_empty()
        && m.initializers
            .instance
            .as_ref()
            .is_some_and(BTreeSet::is_empty)
        && m.initializers
            .class
            .as_ref()
            .is_some_and(BTreeSet::is_empty)
        && s.mutable.iter().all(|(name, desc)| {
            field_desc(name).is_some_and(|want| desc.is_empty() || desc == want)
        })
        && !s.members.is_empty()
        && s.members.iter().all(|member| {
            if member.role != Role::Accessor || member.access & 0x0008 == 0 {
                return false;
            }
            let [Selector::Exact { name, .. }] = member.selectors.as_slice() else {
                return false;
            };
            let Some(want_desc) = field_desc(name) else {
                return false;
            };
            let Some(params) = descriptor_params(&member.descriptor) else {
                return false;
            };
            let Some(ret) = descriptor_return(&member.descriptor) else {
                return false;
            };
            match (params.as_slice(), ret) {
                ([], r) if r == want_desc => true,
                ([p], "V") if *p == want_desc => s
                    .mutable
                    .iter()
                    .any(|(n, d)| n == name && (d.is_empty() || d == want_desc)),
                _ => false,
            }
        })
}

/// Whether `m` leaves every `Holder` that `MobEffects.<clinit>` stores the one the registry
/// answered. Debugify's two Mixins there give the bad omen effect another category. Such a handler
/// only replaces a `MobEffectCategory`, which `MobEffect.<init>` stores without looking at it
/// (javap of 26.3), so no store of a holder changes. It must do nothing besides.
fn keeps_effect_holders(m: &SelectedMixin) -> bool {
    let s = &*m.summary;
    s.opaque.is_none()
        && s.mutable.is_empty()
        && s.interfaces.is_empty()
        && s.added_fields.is_empty()
        && s.members.iter().all(|member| match &member.role {
            Role::Shadow => true,
            Role::Initializer => initializer_safe(s, member),
            Role::Injector(kind) => {
                let e = &member.effects;
                matches!(kind.as_str(), "ModifyArg" | "ModifyExpressionValue")
                    && member
                        .descriptor
                        .ends_with(")Lnet/minecraft/world/effect/MobEffectCategory;")
                    && e.complete()
                    && !e.reflective()
                    && !e.cut
                    && !e.array_stores
                    && e.writes.is_empty()
                    && e.calls.is_empty()
                    && e.instances.is_empty()
                    && e.initializes.is_empty()
            }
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

/// Whether a Mixin on `SharedConstants` whose code is pinned by content also leaves
/// [`SCHEMA_FLAG`] as the class's own `<clinit>` stores it: nothing it runs stores a field of
/// that name, it neither adds one nor hands out an accessor, and no handler of it can end
/// `<clinit>` early or replace code in it. The summary's walk may stop short, so this is only
/// asked of a Mixin [`StdHost::version_mixin_proven`] knows to the last class.
fn leaves_schema_flag(s: &MixinSummary) -> bool {
    s.opaque.is_none()
        && !s.added_fields.iter().any(|(name, _)| name == SCHEMA_FLAG)
        && s.members.iter().all(|member| {
            let stores = member.effects.writes.iter().any(|f| f.name == SCHEMA_FLAG);
            !stores
                && match &member.role {
                    Role::Shadow | Role::StaticInitializer => true,
                    Role::Accessor | Role::Invoker => false,
                    Role::Injector(kind) => plain_inject(member, kind),
                    Role::Overwrite | Role::Merged | Role::Initializer => {
                        !member.selectors.iter().any(|s| s.may_select(CLINIT))
                    }
                }
        })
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
/// * `BeehiveBlock`, whose `HONEY_LEVEL` is another alias. `<clinit>` makes its codec with
///   `simpleCodec`, copies two properties and stores a number. It runs no own method either; the
///   codec's constructor handle is only stored.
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
    ("net/minecraft/world/level/block/BeehiveBlock", false, &[]),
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

/// How much of a MixinExtras expression has to be off a dataflow for the expression to miss it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpressionRule {
    /// Every member it names.
    Each,
    /// Any member no match is without. The point is the root call ([`expression_targets`] admits
    /// no capture), and what it matches in the call's arguments was computed for that call. The
    /// facts hold every call and read on the dataflow, so a call on it whose argument names a
    /// member they lack cannot match.
    Whole,
}

/// Whether a value-altering handler's point in `<clinit>` provably misses `field`'s dataflow.
fn point_misses(
    m: &SelectedMixin,
    member: &MemberSummary,
    point: &Point,
    field: &str,
    fact: &FieldFact,
    rule: ExpressionRule,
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
            Some(Some(targets)) if targets.iter().all(|t| misses(&t.target))
                || (rule == ExpressionRule::Whole
                    && targets.iter().any(|t| t.required && misses(&t.target)))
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
    rule: ExpressionRule,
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
            .all(|p| point_misses(m, member, p, field, fact, rule))
}

fn static_safe(
    m: &SelectedMixin,
    owner: &str,
    field: &str,
    descriptor: &str,
    fact: Option<&FieldFact>,
    rule: ExpressionRule,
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
        let separate = owner == BIOME_CLASS
            && field == "CODEC"
            && descriptor == "Lcom/mojang/serialization/Codec;"
            && m.separate_biome_codecs
            && !member.effects.cut;
        if !separate && member.effects.may_write(field, descriptor) {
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
            Role::Injector(kind) => injector_static_safe(m, member, kind, field, fact, rule),
        }
    })
}

const BLOCKS_CLASS: &str = "net/minecraft/world/level/block/Blocks";

/// What decides the class of the block a `Blocks` constant holds
/// (`vanilla_blocks::OTHER_CLASSES`' javap reading): the own methods between `<clinit>` and the
/// constructor, but for the lambdas ([`keeps_block_class`]), and every call that passes the
/// factory, the id or the block on. The `Properties` calls are left out: a factory makes the same
/// class from any `Properties`.
fn block_class_fact() -> &'static FieldFact {
    const ID: &str = "Lnet/minecraft/references/BlockItemId;";
    const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
    const FACTORY: &str = "Ljava/util/function/Function;";
    const PROPERTIES: &str = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;";
    const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
    static FACT: OnceLock<FieldFact> = OnceLock::new();
    FACT.get_or_init(|| {
        let own = [
            "register",
            "registerLegacyStair",
            "registerSlab",
            "registerStair",
            "registerWall",
        ];
        let mut calls: Vec<_> = [
            "java/util/function/Function.apply:(Ljava/lang/Object;)Ljava/lang/Object;",
            "net/minecraft/core/Registry.register:(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
            "net/minecraft/references/BlockItemId.block:()Lnet/minecraft/resources/ResourceKey;",
        ]
        .into_iter()
        .filter_map(fact_key)
        .collect();
        for (name, args) in [
            ("register", format!("{ID}{FACTORY}{PROPERTIES}")),
            ("register", format!("{KEY}{FACTORY}{PROPERTIES}")),
            ("register", format!("{ID}{PROPERTIES}")),
            ("register", format!("{KEY}{PROPERTIES}")),
            ("registerLegacyStair", format!("{ID}{BLOCK}")),
            ("registerStair", format!("{ID}{BLOCK}")),
            ("registerSlab", format!("{ID}{BLOCK}")),
            ("registerSlab", format!("{ID}{BLOCK}F")),
            ("registerSlab", format!("{ID}{BLOCK}FF")),
            ("registerWall", format!("{ID}{BLOCK}")),
        ] {
            calls.push((
                BLOCKS_CLASS.to_owned(),
                name.to_owned(),
                format!("({args}){BLOCK}"),
            ));
        }
        FieldFact {
            producers: std::iter::once(CLINIT)
                .chain(own)
                .map(str::to_owned)
                .collect(),
            super_producers: Vec::new(),
            calls,
            reads: fact_key(
                "net/minecraft/core/registries/BuiltInRegistries.BLOCK:Lnet/minecraft/core/DefaultedRegistry;",
            )
            .into_iter()
            .collect(),
        }
    })
}

/// The `Blocks` methods 26.3 has lambdas of (javap: all 436 are `lambda$<method>$<n>` of one of
/// these; javac writes `static` for `<clinit>`).
const BLOCKS_LAMBDA_METHODS: [&str; 7] = [
    "litBlockEmission",
    "logProperties",
    "netherStemProperties",
    "registerLegacyStair",
    "registerStair",
    "static",
    "waterloggedMapColor",
];

/// Whether `name` may be one of `Blocks`' own lambdas, whatever its number.
fn names_blocks_lambda(name: &str) -> bool {
    name.strip_prefix("lambda$")
        .and_then(|rest| rest.rsplit_once('$'))
        .is_some_and(|(method, _)| BLOCKS_LAMBDA_METHODS.contains(&method))
}

/// Whether `m`, on `Blocks`, leaves the block `Blocks.<field>` holds of the class vanilla made it.
/// A handler on a registration in `<clinit>` must name another block's id: each registration reads
/// one, its own. An id constant that has not its field's name (`WHEAT_CROP`) names no one block.
/// A merged method replaces a factory only under a name `Blocks` has: the lambda in Fabric
/// registry sync's `BlocksMixin.initShapeCache` is a new method there.
fn keeps_block_class(m: &SelectedMixin, field: &str) -> bool {
    let another = |t: &Target| t.name != field && crate::runtime::vanilla_blocks::is_field(&t.name);
    let id_class = |owner: &str| {
        matches!(
            owner,
            "net/minecraft/references/BlockItemIds" | "net/minecraft/references/BlockIds"
        )
    };
    let point_off = |member: &MemberSummary, point: &Point| match point {
        Point::Field(Some(raw)) => Target::parse(raw, true).is_some_and(|t| {
            t.owner.as_deref().is_some_and(|owner| !id_class(owner)) || another(&t)
        }),
        Point::Other(value) if value == EXPRESSION_POINT => matches!(
            m.expressions.get(&(member.name.clone(), member.descriptor.clone())),
            Some(Some(targets)) if targets.iter().any(|t| {
                t.required
                    && t.target.field
                    && t.target.owner.as_deref().is_some_and(id_class)
                    && another(&t.target)
            })
        ),
        // `static_safe` judges the others.
        _ => true,
    };
    // A lambda may be this block's factory.
    let lambda = |name: &str| name.starts_with("lambda$");
    static_safe(
        m,
        BLOCKS_CLASS,
        field,
        "Lnet/minecraft/world/level/block/Block;",
        Some(block_class_fact()),
        ExpressionRule::Whole,
    ) && m.summary.members.iter().all(|member| match &member.role {
        Role::Injector(_) => {
            !member.selectors.iter().any(|selector| match selector {
                Selector::Exact { name, .. } => lambda(name),
                Selector::Unresolved(_) => true,
            }) && member.points.iter().all(|point| point_off(member, point))
        }
        Role::Overwrite => !lambda(&member.name),
        Role::Merged => {
            !names_blocks_lambda(&member.name)
                || m.unique
                    .contains(&(member.name.clone(), member.descriptor.clone()))
        }
        _ => true,
    })
}

/// Whether `m` provably leaves `owner.name(descriptor)` as vanilla runs it (`None`: every
/// method of that name).
fn method_safe(m: &SelectedMixin, owner: &str, name: &str, descriptor: Option<&str>) -> bool {
    method_blocker(m, owner, name, descriptor).is_none()
}

/// Whether `member` leaves `owner.name(descriptor)` as vanilla runs it ([`method_blocker`]).
fn member_leaves(
    s: &MixinSummary,
    member: &MemberSummary,
    owner: &str,
    name: &str,
    descriptor: Option<&str>,
) -> bool {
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
    match &member.role {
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
    }
}

/// Whether the member's closure names a way to a block's stored `BlockBehaviour$Properties`: a
/// field of that type, or a call that returns one other than a builder's own. For a member that
/// may be handed one (`handed`), also whether it calls or writes any builder.
fn reaches_block_properties(s: &MixinSummary, member: &MemberSummary, handed: bool) -> bool {
    let e = &member.effects;
    let builder = |owner: &Owner| match owner {
        Owner::Target => s
            .targets
            .iter()
            .any(|target| target == crate::runtime::BLOCK_PROPERTIES_CLASS),
        Owner::Class(owner) => owner == crate::runtime::BLOCK_PROPERTIES_CLASS,
    };
    let returned = |descriptor: &str| {
        descriptor
            .rsplit_once(')')
            .is_some_and(|(_, result)| result == crate::runtime::BLOCK_PROPERTIES_DESC)
    };
    e.cut
        || e.reads
            .iter()
            .any(|f| f.descriptor == crate::runtime::BLOCK_PROPERTIES_DESC)
        || e.writes
            .iter()
            .any(|f| f.descriptor == crate::runtime::BLOCK_PROPERTIES_DESC || (handed && builder(&f.owner)))
        || e.calls.iter().any(|c| {
            if builder(&c.owner) {
                handed
            } else {
                returned(&c.descriptor)
            }
        })
}

/// Whether `m`, on `Block` or `BlockBehaviour`, leaves the builder a vanilla block was
/// constructed with as `Blocks.<clinit>` handed it over: nothing it adds names a builder, and its
/// constructor code passes the [`method_blocker`] rule.
///
/// Unlike that rule this one does not ask for a bounded static initializer (lithium's and
/// c2me's make a cache object). It runs in the class's own initialization, before any block
/// exists, so all that could reach a block's builder is code the walk did not follow: residual
/// R1, as at `<clinit>`'s `TAIL`.
///
/// A Mixin that is opaque only for its super-Mixin passes when both are proved empty
/// ([`SelectedMixin::empty_mixin_chain`], cleared by a plugin veto): Friends & Foes' `Block` one.
fn leaves_block_properties(m: &SelectedMixin, class: &str) -> bool {
    let s = &*m.summary;
    (s.opaque.is_none() || m.empty_mixin_chain)
        && s.members.iter().all(|member| match &member.role {
            Role::Shadow | Role::Accessor | Role::Invoker => true,
            Role::StaticInitializer => {
                !member.effects.reflective() && !reaches_block_properties(s, member, false)
            }
            _ => {
                // The constructors and `properties()` are the only methods of the two classes
                // that take or return a builder.
                let handed = member.descriptor.contains(crate::runtime::BLOCK_PROPERTIES_DESC)
                    || member
                        .selectors
                        .iter()
                        .any(|sel| sel.may_select("<init>") || sel.may_select("properties"));
                !reaches_block_properties(s, member, handed)
                    && member_leaves(s, member, class, "<init>", None)
            }
        })
}

/// The fields that tie a block to its item: `Block.item`, `BlockItem.block` and
/// `StandingAndWallBlockItem.wallBlock`.
fn is_block_item_link(name: &str, descriptor: &str) -> bool {
    matches!(
        (name, descriptor),
        ("item", "Lnet/minecraft/world/item/Item;")
            | (
                "block" | "wallBlock",
                "Lnet/minecraft/world/level/block/Block;"
            )
    )
}

/// Whether `member` stores one of [`is_block_item_link`], by name or through a setter.
fn sets_block_item_link(s: &MixinSummary, member: &MemberSummary) -> bool {
    let link_class = |owner: &str| {
        owner == crate::runtime::BLOCK_CLASS || crate::runtime::vanilla_block_item::is_vanilla_block_item_class(owner)
    };
    if member.role == Role::Accessor {
        return member.descriptor.ends_with(")V")
            && s.targets.iter().any(|t| link_class(t))
            && member.selectors.iter().any(|selector| {
                ["item", "block", "wallBlock"]
                    .iter()
                    .any(|name| selector.may_select(name))
            });
    }
    member.effects.writes.iter().any(|f| {
        is_block_item_link(&f.name, &f.descriptor)
            && match &f.owner {
                Owner::Target => s.targets.iter().any(|t| link_class(t)),
                Owner::Class(owner) => link_class(owner),
            }
    })
}

/// Whether `member` reaches `Item.BY_BLOCK` or runs one of the game's writers of it.
fn may_write_rows(s: &MixinSummary, member: &MemberSummary) -> bool {
    let e = &member.effects;
    let writes_owner = |owner: &str, name: &str| {
        matches!(name, "registerBlocks")
            || owner == "net/minecraft/world/item/Items"
                && matches!(name, "registerBlock" | "registerItem")
            || name == "<init>" && crate::runtime::vanilla_block_item::is_vanilla_block_item_class(owner)
    };
    e.reads
        .iter()
        .chain(&e.writes)
        .any(|f| f.name == "BY_BLOCK")
        || e.calls.iter().any(|c| match &c.owner {
            Owner::Target => {
                s.targets.is_empty() || s.targets.iter().any(|target| writes_owner(target, &c.name))
            }
            Owner::Class(owner) => writes_owner(owner, &c.name),
        })
}

/// Whether `member` is a handler that is given a `ServerLevel`: no level exists before the last
/// entrypoint has returned, so it has not run while one does.
fn needs_server_level(member: &MemberSummary) -> bool {
    matches!(member.role, Role::Injector(_))
        && descriptor_has_param(
            &member.descriptor,
            "Lnet/minecraft/server/level/ServerLevel;",
        )
}

/// Whether `member` is a handler that is given the builder of the client's built-in block models.
/// Its constructor is private, and only `createBlockModels(BlockColors)` calls it (javap of 26.3).
/// `Minecraft.<init>` makes the block colors, and the model manager that uses them, long after
/// Fabric's hook has run the entrypoints. So the handler has not run while one does, unless a mod
/// calls `createBlockModels` itself ([`BLOCK_MODELS`]).
fn needs_block_models(member: &MemberSummary) -> bool {
    matches!(member.role, Role::Injector(_))
        && descriptor_has_param(
            &member.descriptor,
            "Lnet/minecraft/client/renderer/block/BuiltInBlockModels$Builder;",
        )
}

/// The call that makes the builder of [`needs_block_models`].
const BLOCK_MODELS: (&str, &str, &str) = (
    "net/minecraft/client/renderer/block/BuiltInBlockModels",
    "createBlockModels",
    "(Lnet/minecraft/client/color/block/BlockColors;)Ljava/util/Map;",
);

/// Whether `member` is an injector given a `Level`: none exists before the last entrypoint has
/// returned, so the member has not run while an entrypoint does.
fn needs_level(member: &MemberSummary) -> bool {
    matches!(member.role, Role::Injector(_))
        && (descriptor_has_param(
            &member.descriptor,
            "Lnet/minecraft/server/level/ServerLevel;",
        ) || descriptor_has_param(&member.descriptor, "Lnet/minecraft/world/level/Level;"))
}

/// Whether the walk did not bound what the member does: it was cut, reaches something it does not
/// name, or calls code it could not follow.
fn unfollowed(e: &mixin_handlers::Effects) -> bool {
    e.cut || e.reflective() || !e.opaque.is_empty()
}

/// Why `m` may give a block's stored builder another map color, or `None`: every member that can
/// run before a level exists was followed to the end, none both gets at such a builder (it reads
/// the field or is handed one) and sets a color, and none stores a builder.
/// `allow_level_exemption` is `true` only while provably before play and before any `Level`/
/// `ServerLevel`-taking call has been counted.
/// Code that only colors builders of its own (Snow! Real Magic!'s blocks) is no reason.
/// An unreadable class is the caller's question ([`Selection::mixin_blocker`]).
fn recolors_builders(m: &SelectedMixin, allow_level_exemption: bool) -> Option<String> {
    const SETTERS: [&str; 4] = ["mapColor", "of", "ofFullCopy", "ofLegacyCopy"];
    let s = &*m.summary;
    let block_target = s
        .targets
        .iter()
        .any(|target| target.starts_with("net/minecraft/world/level/block/"));
    let builder = |owner: &Owner| match owner {
        Owner::Target => s
            .targets
            .iter()
            .any(|target| target == crate::runtime::BLOCK_PROPERTIES_CLASS),
        Owner::Class(owner) => owner == crate::runtime::BLOCK_PROPERTIES_CLASS,
    };
    // A static method of a mod's own that was followed shows what it does in the same sets
    // (Farmer's Delight's `ModBlocks.feastProperties()`), so its result is no way to a block's.
    let followed = |e: &mixin_handlers::Effects, c: &CallKey| {
        const INVOKESTATIC: u8 = 184;
        matches!(&c.owner, Owner::Class(owner)
            if c.opcode == INVOKESTATIC
                && !owner.starts_with("net/minecraft/")
                && !e.opaque.iter().any(|why| why.contains(owner.as_str())))
    };
    let got = |e: &mixin_handlers::Effects| {
        e.reads
            .iter()
            .any(|f| f.descriptor == crate::runtime::BLOCK_PROPERTIES_DESC)
            || e.calls.iter().any(|c| {
                c.descriptor
                    .rsplit_once(')')
                    .is_some_and(|(_, result)| result == crate::runtime::BLOCK_PROPERTIES_DESC)
                    && !builder(&c.owner)
                    && !followed(e, c)
            })
    };
    s.members.iter().find_map(|member| {
        let e = &member.effects;
        let names = |names: &[&str]| {
            member
                .selectors
                .iter()
                .any(|s| names.iter().any(|name| s.may_select(name)))
        };
        let recolors = match member.role {
            Role::Shadow | Role::Invoker => false,
            Role::Accessor => {
                block_target
                    && member.descriptor.ends_with(")V")
                    && names(&["mapColor", "properties"])
            }
            _ if allow_level_exemption && needs_level(member) => false,
            _ => {
                // Only a block class's constructor and `properties()` are given a block's.
                let handed = member.descriptor.contains(crate::runtime::BLOCK_PROPERTIES_DESC)
                    || block_target && names(&["<init>", "properties"]);
                let colors = e
                    .calls
                    .iter()
                    .any(|c| builder(&c.owner) && SETTERS.contains(&c.name.as_str()))
                    || e.writes.iter().any(|f| builder(&f.owner));
                unfollowed(e)
                    || e.writes
                        .iter()
                        .any(|f| f.descriptor == crate::runtime::BLOCK_PROPERTIES_DESC)
                    || colors && (handed || got(e))
            }
        };
        recolors.then(|| format!("{:?} {}", member.role, member.name))
    })
}

/// Whether `member` may have code in, or in place of, `owner.name(descriptor)`
/// ([`StdHost::game_method_unselected`]).
pub(crate) fn may_run_in(
    member: &MemberSummary,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> bool {
    let named = |n: &str, d: Option<&str>| n == name && d.is_none_or(|d| d == descriptor);
    match member.role {
        Role::Shadow
        | Role::Accessor
        | Role::Invoker
        | Role::Initializer
        | Role::StaticInitializer => false,
        Role::Merged | Role::Overwrite | Role::Injector(_) => {
            member.selectors.iter().any(|selector| match selector {
                Selector::Exact {
                    name: n,
                    descriptor: d,
                } => named(n, d.as_deref()),
                Selector::Unresolved(raw) => {
                    !selects_elsewhere(raw, owner, name) && !returns_elsewhere(raw, descriptor)
                }
            })
        }
    }
}

/// Whether a selector the summary left unresolved provably names only other methods than
/// `owner.name`. Three forms are read, each only when it is plain:
///
/// - `<init>*`: the `*` is `MemberInfo.parse`'s quantifier (every match), and the name before it
///   must still equal the method's (`MemberInfo.matches`, sponge-mixin 0.17.5);
/// - `Lowner;method(descriptor)`, Mixin's qualified form, with a plain method name;
/// - `/^name$/` or `/^(name|name)$/`, a whole-name pattern of plain names.
///
/// Anything else (a wildcard, another pattern, a second `owner=` or `desc=` part) may name it.
fn selects_elsewhere(raw: &str, owner: &str, name: &str) -> bool {
    let plain = |n: &str| {
        matches!(n, "<init>" | "<clinit>")
            || !n.is_empty()
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
    };
    if raw == "<init>*" {
        return name != "<init>";
    }
    if let Some(rest) = raw.strip_prefix('L') {
        return rest
            .strip_prefix(owner)
            .and_then(|rest| rest.strip_prefix(';'))
            .and_then(|rest| rest.split_once('('))
            .is_some_and(|(method, _)| plain(method) && method != name);
    }
    let Some(pattern) = raw
        .strip_prefix("/^")
        .and_then(|rest| rest.strip_suffix("$/"))
    else {
        return false;
    };
    // `$` in a pattern is an anchor, never a name's own character.
    let names = pattern
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(pattern);
    names
        .split('|')
        .all(|n| plain(n) && !n.contains('$') && n != name)
        && (names.len() != pattern.len() || !names.contains('|'))
}

/// Whether an unresolved selector of the form `/<name pattern>/ desc=/<name>;$/` provably misses
/// every method of this `descriptor`, by its return type.
///
/// `MemberMatcher.matches` (sponge-mixin 0.17.5, javap) runs the owner, name and description
/// patterns in that order and keeps the *last* one's result, not their conjunction. So with a
/// description pattern the method name decides nothing: a name the first pattern misses may
/// still be selected. The description must be one plain class name to the end, which
/// `Matcher.find` then finds only as the descriptor's own tail.
fn returns_elsewhere(raw: &str, descriptor: &str) -> bool {
    let Some((name, tail)) = raw
        .strip_prefix('/')
        .and_then(|rest| rest.split_once("/ desc=/"))
    else {
        return false;
    };
    let Some(class) = tail.strip_suffix(";$/") else {
        return false;
    };
    // A name pattern the matcher could read differently (an escape, a second part) proves nothing.
    let plain = |text: &str| {
        !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    plain(name.strip_prefix('^').unwrap_or(name))
        && plain(class)
        && !descriptor
            .strip_suffix(';')
            .is_some_and(|d| d.ends_with(class))
}

/// The classes whose constructors run for `new Block(properties)`, `BlockBehaviour` last.
const PLAIN_BLOCK_CLASSES: [&str; 2] = [
    "net/minecraft/world/level/block/Block",
    "net/minecraft/world/level/block/state/BlockBehaviour",
];

/// What makes a plain block and reads the settings its declaration carries
/// ([`StdHost::plain_block_settings_kept`]).
const PLAIN_BLOCK_METHODS: [&str; 6] = [
    "<init>",
    "createBlockStateDefinition",
    "properties",
    "defaultDestroyTime",
    "getExplosionResistance",
    "getFriction",
];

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
        let safe = member_leaves(s, member, owner, name, descriptor);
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

    // M1 can republish without changing the weaver's filtered game rows, for
    // example when a previously certain pair becomes uncertain.
    pub(crate) fn invalidate_game_selection(&mut self) {
        if matches!(self.game_mixins(), GameMixins::Selected(_)) {
            self.note_late_selection();
            self.install_game_mixins(GameMixins::Pending);
        }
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
        self.note_late_selection();
        true
    }

    /// Count, once, that the launch's selection is no longer the one its answers were given by.
    pub(crate) fn note_late_selection(&mut self) {
        if let GameMixins::Selected(selection) = &*self.game_mixins
            && !selection.late.swap(true, Ordering::Relaxed)
        {
            let _ = self.unknown_host_call(&MethodRef {
                owner: "decaf/GameMixins".into(),
                name: "<late selection>".into(),
                descriptor: "()V".into(),
            });
        }
    }

    /// Full owner coverage for entity models. Even an empty target list is
    /// unusable while selection is pending, incomplete or has changed. A
    /// companion may run its initializer and helpers, so a method proof alone
    /// cannot substitute for an untouched owner.
    pub fn entity_mixins(&self, owner: &str) -> Option<&[Arc<SelectedMixin>]> {
        match self.game_mixins() {
            GameMixins::Absent if self.launch_mixin_decisions().is_none() => Some(&[]),
            GameMixins::Selected(selection)
                if !selection.late.load(Ordering::Relaxed)
                    && selection.unlisted().is_empty()
                    && selection.complete(owner) =>
            {
                // A complete upper bound can still include early weaves and counted
                // plugins. Require the runtime's exact, certain membership as well.
                let launch = self.launch_mixin_decisions()?;
                let runtime = launch.mixins_targeting(owner);
                let selected = selection.on(owner);
                (launch.complete(owner)
                    && runtime.len() == selected.len()
                    && runtime.iter().all(|(name, certain)| {
                        *certain && selected.iter().any(|edit| edit.summary.mixin == *name)
                    }))
                .then_some(selected)
            }
            _ => None,
        }
    }

    pub fn entity_owner_hooked(&self, owner: &str) -> bool {
        self.entity_mixins(owner)
            .is_none_or(|edits| !edits.is_empty())
    }

    /// Every Mixin that may have been applied to `owner`, certain or not, or `None` when some may
    /// be unseen. A rule that holds for each of them holds for those that were.
    pub(crate) fn possible_mixins(&self, owner: &str) -> Option<&[Arc<SelectedMixin>]> {
        match self.game_mixins() {
            GameMixins::Absent if self.launch_mixin_decisions().is_none() => Some(&[]),
            GameMixins::Selected(selection)
                if !selection.late.load(Ordering::Relaxed)
                    && selection.unlisted().is_empty()
                    && selection.complete(owner) =>
            {
                let launch = self.launch_mixin_decisions()?;
                let selected = selection.on(owner);
                (launch.complete(owner)
                    && launch
                        .mixins_targeting(owner)
                        .iter()
                        .all(|(name, _)| selected.iter().any(|edit| edit.summary.mixin == *name)))
                .then_some(selected)
            }
            _ => None,
        }
    }

    /// Whether 26.3's `Minecraft.getInstance()` answers the one client here: the launch has
    /// reached the entrypoints its constructor runs ([`Self::begin_client_entrypoints`]), and
    /// no Mixin that may apply changes the method or the field it reads.
    pub fn client_instance_exact(&self) -> bool {
        self.client_environment()
            && self.client.phase != crate::runtime::client_surface::ClientPhase::Unstated
            && self
                .possible_mixins(MINECRAFT_CLASS)
                .is_some_and(|mixins| mixins.iter().all(|m| client_instance_kept(m)))
    }

    /// Whether `Minecraft.submit(Runnable)` in an entrypoint queues its task for the
    /// `runAllTasks()` of the client's first `runTick`: no Mixin that may apply edits a method on
    /// that way, skips that call or stores `gameThread` early.
    pub(crate) fn client_submit_exact(&self) -> bool {
        let unedited = |class: &str| {
            self.possible_mixins(class).is_some_and(|mixins| {
                mixins.iter().all(|m| {
                    CLIENT_TASK_METHODS
                        .iter()
                        .all(|name| client_method_unedited(m, name))
                })
            })
        };
        self.client_instance_exact()
            && self.client_field_unstored(GAME_THREAD.0, GAME_THREAD.1)
            && unedited(MINECRAFT_CLASS)
            && CLIENT_TASK_LOOPS.iter().all(|class| unedited(class))
            && self
                .possible_mixins(MINECRAFT_CLASS)
                .is_some_and(|mixins| mixins.iter().all(|m| client_drain_kept(m)))
    }

    /// Whether `OptionInstance`'s constructor only stores its arguments, `noTooltip()` and
    /// `BOOLEAN_VALUES` are vanilla's, and the option's `value` changes only in vanilla's own
    /// methods: no Mixin that may apply has code in any of those, stores `value` or adds a setter
    /// for it. An accessor of another field does not matter.
    pub(crate) fn option_model_exact(&self) -> bool {
        use crate::runtime::client_surface::{
            BOOLEAN_VALUES, NO_TOOLTIP, OPTION_CODEC_INIT, OPTION_ENUM, OPTION_INIT,
            OPTION_INSTANCE,
        };
        const VALUE: (&str, &str) = ("value", "Ljava/lang/Object;");
        self.possible_mixins(OPTION_INSTANCE).is_some_and(|mixins| {
            mixins.iter().all(|m| {
                method_blocker(m, OPTION_INSTANCE, "<init>", None).is_none()
                    && !m
                        .summary
                        .members
                        .iter()
                        .any(|member| member.effects.may_write(VALUE.0, VALUE.1))
            })
        }) && self.game_method_unselected(OPTION_INSTANCE, "<init>", OPTION_INIT)
            && self.game_method_unselected(OPTION_INSTANCE, "<init>", OPTION_CODEC_INIT)
            && self.game_method_unselected(OPTION_INSTANCE, NO_TOOLTIP.0, NO_TOOLTIP.1)
            && self.game_final_field_kept(OPTION_INSTANCE, VALUE.0, VALUE.1)
            && self.game_static_final_kept(OPTION_INSTANCE, BOOLEAN_VALUES.0, BOOLEAN_VALUES.1)
            && self
                .possible_mixins(OPTION_ENUM)
                .is_some_and(<[_]>::is_empty)
    }

    /// 26.3's Main.main sets the name immediately before creating Minecraft.
    /// A redirect there, or an unbounded handler that can run before Hooks.startClient,
    /// must not leak a guessed name. This does not describe later callbacks.
    pub fn client_entrypoint_thread_exact(&self) -> bool {
        if self.client.phase != crate::runtime::client_surface::ClientPhase::Entrypoints
            || !self.client_instance_exact()
        {
            return false;
        }
        let cannot_rename = |member: &MemberSummary| {
            let e = &member.effects;
            e.complete()
                && !e.cut
                && !e.reflective()
                && !e.calls.iter().any(|call| {
                    call.name == "setName" && call.descriptor == "(Ljava/lang/String;)V"
                })
        };
        self.possible_mixins(CLIENT_MAIN).is_some_and(|edits| {
            edits
                .iter()
                .all(|m| client_main_kept(m) && m.summary.members.iter().all(cannot_rename))
        }) && self.possible_mixins(MINECRAFT_CLASS).is_some_and(|edits| {
            edits.iter().all(|m| {
                m.summary.opaque.is_none()
                    && m.summary.members.iter().all(|member| {
                        match &member.role {
                            Role::Initializer | Role::StaticInitializer => cannot_rename(member),
                            Role::Injector(_)
                                if member.selectors.iter().any(|s| {
                                    s.may_select("<init>") || s.may_select("<clinit>")
                                }) =>
                            {
                                // A constructor RETURN or TAIL comes after Fabric's call.
                                (!member.selectors.iter().any(|s| s.may_select("<clinit>"))
                                    && !member.points.is_empty()
                                    && member
                                        .points
                                        .iter()
                                        .all(|p| matches!(p, Point::Return | Point::Tail)))
                                    || (m.late_client_injector
                                        && AFTER_CLIENT_ENTRYPOINTS.iter().any(
                                            |(name, method, _)| {
                                                m.summary.mixin == *name && member.name == *method
                                            },
                                        ))
                                    || cannot_rename(member)
                            }
                            Role::Overwrite | Role::Merged => {
                                !matches!(member.name.as_str(), "<init>" | "<clinit>")
                            }
                            _ => true,
                        }
                    })
            })
        })
    }

    /// Whether 26.3's `Minecraft.gameDirectory` is the folder Loader started the game in: the
    /// client is constructed ([`Self::client_instance_exact`]) and no Mixin that may apply
    /// changes the field, or the argument and records its value comes through.
    pub(crate) fn client_directory_exact(&self) -> bool {
        let all = |class: &str, kept: fn(&SelectedMixin) -> bool| {
            self.possible_mixins(class)
                .is_some_and(|mixins| mixins.iter().all(|m| kept(m)))
        };
        self.client_instance_exact()
            && all(MINECRAFT_CLASS, client_directory_kept)
            && all(CLIENT_MAIN, client_main_kept)
            && all(GAME_CONFIG, |_| false)
            && all(FOLDER_DATA, |_| false)
    }

    /// Whether 26.3's `Language.getInstance()` answers what `loadDefault` read: the client is
    /// running its entrypoints, before it makes the `LanguageManager` that injects another, and
    /// neither a Mixin nor a class of the pack replaces it ([`crate::runtime::default_language`]).
    pub(crate) fn default_language_exact(&self) -> bool {
        use crate::runtime::default_language::{INJECT_DESCRIPTOR, LANGUAGE, READERS};
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let inject = MethodRef {
            owner: LANGUAGE.into(),
            name: "inject".into(),
            descriptor: INJECT_DESCRIPTOR.into(),
        };
        let all = |class: &str, kept: fn(&SelectedMixin) -> bool| {
            self.possible_mixins(class)
                .is_some_and(|mixins| mixins.iter().all(|m| kept(m)))
        };
        // `isSameThread()` compares with `getRunningThread()`, which answers `gameThread`.
        let threads: fn(&SelectedMixin) -> bool = |m| {
            client_method_unedited(m, "isSameThread")
                && client_method_unedited(m, "getRunningThread")
        };
        self.client.phase == crate::runtime::client_surface::ClientPhase::Entrypoints
            && selection.language_uninjected
            && crate::runtime::Host::counted_unknown_method_calls(self, &inject) == 0
            && self.client_instance_exact()
            && self.client_field_unstored(GAME_THREAD.0, GAME_THREAD.1)
            && all(MINECRAFT_CLASS, threads)
            && CLIENT_TASK_LOOPS.iter().all(|class| all(class, threads))
            && all(LANGUAGE, default_language_kept)
            && READERS.iter().all(|class| all(class, |_| false))
    }

    /// Whether a dedicated server's `Language` holds what the mods' language files say: Fabric's
    /// reviewed Mixin puts them in, the classes it finds them with are the reviewed ones, no other
    /// Mixin that may apply changes the result, and nothing replaces it
    /// ([`crate::runtime::server_language`]).
    pub(crate) fn mod_language_exact(&self) -> bool {
        use crate::runtime::default_language::{INJECT_DESCRIPTOR, LANGUAGE, READERS};
        use crate::runtime::server_language::{FABRIC_MIXIN, FILES, GSON, NAMESPACES};
        let (Some(language), GameMixins::Selected(selection), Some(launch)) = (
            self.client.mod_language.as_ref(),
            self.game_mixins(),
            self.launch_mixin_decisions(),
        ) else {
            return false;
        };
        let inject = MethodRef {
            owner: LANGUAGE.into(),
            name: "inject".into(),
            descriptor: INJECT_DESCRIPTOR.into(),
        };
        // The selection holds game targets only: a mod class's Mixins are the launch's rows.
        let mod_class_kept = |class: &str| {
            launch.complete(class)
                && launch.mixins_targeting(class).iter().all(|(name, _)| {
                    class == NAMESPACES && language.is_pure_namespace_invoker(name)
                })
        };
        self.is_dedicated_server()
            && self.real_fabric_selection
            && selection.language_uninjected
            && crate::runtime::Host::counted_unknown_method_calls(self, &inject) == 0
            && launch
                .mixins_targeting(LANGUAGE)
                .iter()
                .any(|(name, certain)| *certain && name == FABRIC_MIXIN)
            && self.possible_mixins(LANGUAGE).is_some_and(|mixins| {
                mixins.iter().all(|m| {
                    (m.summary.mixin == FABRIC_MIXIN && m.summary.opaque.is_none())
                        || default_language_kept(m)
                })
            })
            && READERS
                .iter()
                .chain(&["net/minecraft/server/packs/PackType"])
                .all(|class| self.possible_mixins(class).is_some_and(<[_]>::is_empty))
            && mod_class_kept(FILES)
            && mod_class_kept(NAMESPACES)
            && GSON.iter().all(|class| mod_class_kept(class))
    }

    /// Whether `Component.getString()` of a translation without arguments is its template: no
    /// Mixin that may apply changes the classes that print it.
    pub(crate) fn translation_contents_kept(&self) -> bool {
        use crate::runtime::server_language::CONTENTS;
        if self.client.mod_language.is_none() || self.launch_mixin_decisions().is_none() {
            return false;
        }
        [
            "net/minecraft/network/chat/Component",
            "net/minecraft/network/chat/MutableComponent",
            "net/minecraft/network/chat/FormattedText",
            "net/minecraft/network/chat/ComponentContents",
            CONTENTS,
        ]
        .iter()
        .all(|class| self.possible_mixins(class).is_some_and(<[_]>::is_empty))
    }

    /// Whether no Mixin that may apply edits `Minecraft`'s method `name`.
    pub(crate) fn client_method_kept(&self, name: &str) -> bool {
        self.possible_mixins(MINECRAFT_CLASS)
            .is_some_and(|mixins| mixins.iter().all(|m| client_method_unedited(m, name)))
    }

    /// Whether no Mixin that may apply can have stored `Minecraft`'s field `name`, one of
    /// [`client_field`]'s, before the entrypoints. A closure that was cut short may hide a
    /// store in the Mixin's own code to a field it names, and in any code to one of the public,
    /// non-final fields of a joined world.
    pub(crate) fn client_field_unstored(&self, name: &str, descriptor: &str) -> bool {
        let world = crate::runtime::client_surface::WORLD_FIELDS.contains(&name);
        self.possible_mixins(MINECRAFT_CLASS).is_some_and(|mixins| {
            mixins.iter().all(|m| {
                let names = m.client_fields.as_ref().is_none_or(|n| n.contains(name));
                m.summary.opaque.is_none()
                    && m.summary.members.iter().all(|member| {
                        let e = &member.effects;
                        !e.writes
                            .iter()
                            .any(|f| f.name == name && f.descriptor == descriptor)
                            && !(e.cut && (world || names || member.of_unknown_injector()))
                            && !(member.role == Role::Accessor
                                && member.descriptor.ends_with(")V")
                                && member.selectors.iter().any(|sel| sel.may_select(name)))
                    })
            })
        })
    }

    /// Whether `EntityType$Builder.build` still allocates its result, `Registry.register` still
    /// returns its argument, and an `EntityType` still has `Object`'s equality.
    pub(crate) fn entity_products_distinct(&self) -> bool {
        const TYPE: &str = "net/minecraft/world/entity/EntityType";
        const REGISTRY: &str = "net/minecraft/core/Registry";
        self.possible_mixins(TYPE).is_some_and(|edits| {
            edits.iter().all(|m| {
                m.summary.opaque.is_none()
                    && m.summary.members.iter().all(|member| {
                        !matches!(member.role, Role::Merged | Role::Overwrite)
                            || !matches!(member.name.as_str(), "equals" | "hashCode")
                    })
            })
        }) && self
            .possible_mixins("net/minecraft/world/entity/EntityType$Builder")
            .is_some_and(|edits| {
                edits.iter().all(|m| {
                    method_runs(
                        m,
                        "build",
                        "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/world/entity/EntityType;",
                        Some("<init>"),
                        false,
                    )
                })
            })
            && self.possible_mixins(REGISTRY).is_some_and(|edits| {
                edits.iter().all(|m| {
                    method_runs(
                        m,
                        "register",
                        "(Lnet/minecraft/core/Registry;Lnet/minecraft/resources/ResourceKey;Ljava/lang/Object;)Ljava/lang/Object;",
                        None,
                        false,
                    )
                })
            })
    }

    /// Whether reaching the side's entrypoints proves that `Bootstrap.bootStrap` ran its body
    /// to the end once: nothing calls it before `Main`, no edit skips its body, and no edit of
    /// `Main` replaces the call.
    ///
    /// The server's `Main.main` calls it before Loader's hook. On the client that hook is in
    /// `Minecraft.<init>`, whose only call in the 26.3 client is `client.main.Main.main` bci 1548.
    /// No path of `main` gets there unless the call at bci 762 returned: what that call throws
    /// goes to the handler at bci 1448, which returns. So the client has the proof from its first
    /// `main` or `client` entrypoint on ([`Self::begin_client_entrypoints`]), and not before.
    pub(crate) fn bootstrap_completed(&self) -> bool {
        const BOOTSTRAP: &str = "net/minecraft/server/Bootstrap";
        const FLAG: &str = "isBootstrapped";
        let main = match crate::runtime::Host::mixin_side(self) {
            crate::runtime::MixinSide::Server => "net/minecraft/server/Main",
            crate::runtime::MixinSide::Client
                if self.client.phase != crate::runtime::client_surface::ClientPhase::Unstated =>
            {
                CLIENT_MAIN
            }
            crate::runtime::MixinSide::Client => return false,
        };
        let GameMixins::Selected(selection) = self.game_mixins() else {
            return false;
        };
        let start = MethodRef {
            owner: BOOTSTRAP.into(),
            name: "bootStrap".into(),
            descriptor: "()V".into(),
        };
        selection.bootstrap_once
            && crate::runtime::Host::counted_unknown_method_calls(self, &start) == 0
            && self.possible_mixins(BOOTSTRAP).is_some_and(|edits| {
                edits.iter().all(|m| {
                    method_runs(m, &start.name, &start.descriptor, None, false)
                        && m.summary.members.iter().all(|member| {
                            !member.effects.may_write(FLAG, "Z")
                                && !(member.role == Role::Accessor
                                    && member.descriptor.ends_with(")V")
                                    && member.selectors.iter().any(|s| s.may_select(FLAG)))
                        })
                })
            })
            && self.possible_mixins(main).is_some_and(|edits| {
                edits.iter().all(|m| {
                    method_runs(m, "main", "([Ljava/lang/String;)V", Some("bootStrap"), true)
                })
            })
    }

    /// Whether every Mixin that may apply leaves the steps by which 26.3 puts the brush in
    /// `DispenserBlock.DISPENSER_REGISTRY` ([`crate::runtime::dispenser_brush`]): the call from `Bootstrap`,
    /// `DispenseItemBehavior.bootStrap`, the read of `Items.BRUSH`, `registerBehavior` with its
    /// `asItem` and `put`, and the map `DispenserBlock.<clinit>` stores. What else a handler does to
    /// the map is the pack scan's question. Whether `Bootstrap` ran is
    /// [`Self::bootstrap_completed`]'s.
    pub(crate) fn dispenser_registrations_kept(&self) -> bool {
        const DISPENSER: &str = "net/minecraft/world/level/block/DispenserBlock";
        const MAP: &str = "DISPENSER_REGISTRY";
        const REGISTER: &str = "(Lnet/minecraft/world/level/ItemLike;Lnet/minecraft/core/dispenser/DispenseItemBehavior;)V";
        let every = |owner: &str, keeps: &dyn Fn(&SelectedMixin) -> bool| {
            self.possible_mixins(owner)
                .is_some_and(|edits| edits.iter().all(|m| keeps(m)))
        };
        let as_item = |m: &SelectedMixin| {
            method_runs(
                m,
                "asItem",
                "()Lnet/minecraft/world/item/Item;",
                None,
                false,
            ) && !m.summary.members.iter().any(|member| {
                matches!(member.role, Role::Merged | Role::Overwrite) && member.name == "asItem"
            })
        };
        every("net/minecraft/core/dispenser/DispenseItemBehavior", &|_| {
            false
        }) && every("net/minecraft/world/item/Items", &|_| false)
            && every("net/minecraft/world/item/Item", &as_item)
            && every("net/minecraft/world/item/BrushItem", &as_item)
            && every("net/minecraft/server/Bootstrap", &|m| {
                method_runs(m, "bootStrap", "()V", Some("DispenseItemBehavior"), false)
            })
            && every(DISPENSER, &|m| {
                let register =
                    |call| method_runs(m, "registerBehavior", REGISTER, Some(call), false);
                register("put")
                    && register("asItem")
                    && method_runs(m, CLINIT, "()V", None, false)
                    && !m.summary.mutable.iter().any(|(name, _)| name == MAP)
                    && !m.summary.members.iter().any(|member| {
                        member.role == Role::StaticInitializer
                            || matches!(member.role, Role::Merged | Role::Overwrite)
                                && member.name == "registerBehavior"
                            || member.role == Role::Accessor
                                && member.selectors.iter().any(|s| s.may_select(MAP))
                    })
            })
    }

    /// Whether no selected game Mixin may change the value of `static final owner.field`
    /// (module docs). `Absent`: true; `Pending`: false.
    pub fn game_static_exact(&self, owner: &str, field: &str, descriptor: &str) -> bool {
        self.static_exact(owner, field, descriptor, ExpressionRule::Each)
    }

    /// Whether `BeaconBlockEntity.<clinit>` still stores vanilla's `BEACON_EFFECTS` and
    /// `VALID_EFFECTS`, built from vanilla's `MobEffects` holders, and at most one routed static
    /// `@Accessor` Mixin on `BeaconBlockEntity` may read or store them. `routed` asks the caller
    /// per Mixin internal name whether that Mixin's proxies are routed. Any second Mixin on
    /// `BeaconBlockEntity` fails closed. `Absent`: true; `Pending`: false.
    pub fn game_beacon_effects_kept(&self, routed: &mut dyn FnMut(&str) -> bool) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let known =
            |class: &str| selection.complete(class) && !self.linked_classes.contains_key(class);
        let on_beacon = selection.on(BEACON_CLASS);
        selection.unlisted.is_empty()
            && !selection.late.load(Ordering::Relaxed)
            && known(BEACON_CLASS)
            && known(MOB_EFFECTS_CLASS)
            && on_beacon.len() <= 1
            && on_beacon
                .iter()
                .all(|m| beacon_accessor(m) && routed(&m.summary.mixin))
            && selection
                .on(MOB_EFFECTS_CLASS)
                .iter()
                .all(|m| keeps_effect_holders(m))
    }

    /// Whether `Biome.CODEC` or `Biome.LIST_CODEC` is still the non-null `RegistryFileCodec` or
    /// `HolderSetCodec` that `RegistryCodecs` makes, so DFU's registration defaults may capture
    /// it. Weaker than [`Self::game_static_exact`], and no evidence for its name or data: one
    /// pinned Mixin wraps the codec inside it ([`LAZY_BIOME_CODEC_FILES`]). `Biome`'s
    /// constructor is not among the pinned producers: only decoding runs it. False for any other
    /// field. `Absent`: true; `Pending`: false.
    pub fn game_biome_codec_kept(&self, field: &str) -> bool {
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        if !matches!(field, "CODEC" | "LIST_CODEC") {
            return false;
        }
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let Some(fact) = fact(BIOME_CLASS, field) else {
            return false;
        };
        selection.complete(BIOME_CLASS)
            && selection.on(BIOME_CLASS).iter().all(|m| {
                // A plugin that may edit `Biome` under this Mixin made it opaque, and a Mixin on
                // the helper would change what its pinned bytes do.
                let pinned = m.lazy_biome_codec
                    && m.summary.opaque.is_none()
                    && selection.complete(BIOME_CODEC_EXTENDER)
                    && selection.on(BIOME_CODEC_EXTENDER).is_empty();
                pinned
                    || static_safe(
                        m,
                        BIOME_CLASS,
                        field,
                        CODEC,
                        Some(fact),
                        ExpressionRule::Each,
                    )
            })
    }

    /// Whether `StructurePoolElement.CODEC` is a non-null codec on DFU's own `fieldOf`,
    /// `optionalFieldOf` and `listOf`, so those may capture it. Weaker than
    /// [`Self::game_static_exact`], and no evidence for its name or data: one pinned Mixin may
    /// have put its lock around it ([`LOCKED_POOL_CODEC_FILES`]). The three methods are the same
    /// with that Mixin and without it, so an uncertain row passes too. Any other Mixin gets the
    /// class-level rule. A target whose Mixins may be unseen is refused. `Absent`: true;
    /// `Pending`: false.
    pub fn game_pool_element_codec_kept(&self) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        selection.complete(POOL_ELEMENT_CLASS)
            && selection.on(POOL_ELEMENT_CLASS).iter().all(|m| {
                // A plugin that may edit the class under this Mixin made it opaque, and a Mixin
                // on the lock could give it the methods its pinned bytes lack.
                let pinned = m.locked_pool_codec
                    && m.summary.opaque.is_none()
                    && selection.complete(POOL_CODEC_LOCK)
                    && selection.on(POOL_CODEC_LOCK).is_empty();
                pinned
                    || static_safe(
                        m,
                        POOL_ELEMENT_CLASS,
                        "CODEC",
                        "Lcom/mojang/serialization/Codec;",
                        None,
                        ExpressionRule::Each,
                    )
            })
    }

    /// Whether `Ingredient.CODEC` writes and reads an ingredient made of items as the game's own
    /// codec does. Any Mixin that mutates `Ingredient.CODEC` (including Fabric API's
    /// `IngredientMixin`) closes this gate so reads, encoding, and decoding stay counted. The
    /// holder set's own codec, `Item.CODEC` and what builds them must be untouched. `Absent`: true;
    /// `Pending`: false.
    pub fn game_ingredient_codec_kept(&self) -> bool {
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        const HOLDER_SET_CODEC: &str = "net/minecraft/core/registries/codec/HolderSetCodec";
        const REGISTRY: &str = "net/minecraft/core/Registry";
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        selection.complete(INGREDIENT_CLASS)
            && selection.on(INGREDIENT_CLASS).iter().all(|m| {
                static_safe(
                    m,
                    INGREDIENT_CLASS,
                    "CODEC",
                    CODEC,
                    None,
                    ExpressionRule::Each,
                )
            })
            && selection.complete(HOLDER_SET_CODEC)
            && selection.on(HOLDER_SET_CODEC).is_empty()
            // `Item.CODEC`, which `Item.<clinit>` stores once, and what it is made of: the item
            // registry's `holderByNameCodec`, and the lambda that refuses air.
            && self.game_static_final_kept(crate::runtime::ITEM_CLASS, "CODEC", CODEC)
            && [
                (
                    crate::runtime::ITEM_CLASS,
                    "lambda$static$0",
                    "(Lnet/minecraft/core/Holder;)Lcom/mojang/serialization/DataResult;",
                ),
                (REGISTRY, "holderByNameCodec", "()Lcom/mojang/serialization/Codec;"),
                (
                    REGISTRY,
                    "referenceHolderWithLifecycle",
                    "()Lcom/mojang/serialization/Codec;",
                ),
            ]
            .into_iter()
            .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
            && self.game_method_exact(
                "net/minecraft/util/ExtraCodecs",
                "compactListCodec",
                "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            )
            && self.game_method_exact(
                "net/minecraft/util/ExtraCodecs",
                "nonEmptyHolderSet",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            )
    }

    /// [`Self::game_static_exact`] for a single `Blocks` constant with pinned facts (false without
    /// them). A `<clinit>` handler on the registration call every block shares passes when its
    /// expression requires another block's id, which that constant's facts do not read
    /// ([`ExpressionRule::Whole`]): sodium's `register(BIG_DRIPLEAF, ?, ?)`.
    pub(crate) fn game_block_static_exact(&self, field: &str) -> bool {
        const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        fact(BLOCKS, field).is_some()
            && self.static_exact(BLOCKS, field, BLOCK, ExpressionRule::Whole)
    }

    fn static_exact(
        &self,
        owner: &str,
        field: &str,
        descriptor: &str,
        rule: ExpressionRule,
    ) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let fact = fact(owner, field);
        selection.complete(owner)
            && selection
                .on(owner)
                .iter()
                .all(|m| static_safe(m, owner, field, descriptor, fact, rule))
            && fact.is_none_or(|fact| {
                fact.super_producers.iter().all(|(class, method)| {
                    // A `@Mutable` shadow on a producing superclass also lets the Mixin's
                    // merged code change the stored object's final fields later.
                    selection.complete(class)
                        && selection.on(class).iter().all(|m| {
                            m.summary.mutable.is_empty() && method_safe(m, class, method, None)
                        })
                })
            })
    }

    /// Whether the vanilla block `id` still has the class `Blocks.<clinit>` gives it
    /// (`vanilla_blocks::block_class`): it is a `Blocks` constant, no jar replaces `Blocks`, and
    /// every selected game Mixin there keeps it ([`keeps_block_class`]). `Absent`: true;
    /// `Pending`: false. Interfaces a Mixin adds to the class are the caller's question.
    pub fn game_block_class_exact(&self, id: &str) -> bool {
        let Some(field) = crate::runtime::vanilla_blocks::id_field(id) else {
            return false;
        };
        !self.linked_classes.contains_key(BLOCKS_CLASS)
            && match &*self.game_mixins {
                GameMixins::Absent => true,
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => {
                    selection.complete(BLOCKS_CLASS)
                        && selection
                            .on(BLOCKS_CLASS)
                            .iter()
                            .all(|m| keeps_block_class(m, field))
                }
            }
    }

    /// Whether the block `Blocks.<field>` holds still has the builder `Blocks.<clinit>` made for
    /// it (`vanilla_copy_sources.rs`): the static-field proof for a field with pinned facts, and
    /// no selected game Mixin on `Blocks`, `Block` or `BlockBehaviour` that names a block's stored
    /// builder. What the builder methods do is [`Self::game_builder_exact`]'s question. `Absent`:
    /// true; `Pending`: false.
    pub(crate) fn game_block_properties_exact(&self, field: &str) -> bool {
        const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
        const BLOCK: &str = "Lnet/minecraft/world/level/block/Block;";
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let Some(fact) = copied_block_fact(BLOCKS, field) else {
            return false;
        };
        selection.complete(BLOCKS)
            && selection.on(BLOCKS).iter().all(|m| {
                static_safe(m, BLOCKS, field, BLOCK, Some(fact), ExpressionRule::Whole)
                    // A handler off the dataflow may change the builder it was handed.
                    && !m.summary.members.iter().any(|member| {
                        reaches_block_properties(&m.summary, member, false)
                    })
            })
            && self.block_builder_kept(selection)
    }

    /// The part of [`Self::game_block_properties_exact`] that holds for any block, a mod's
    /// included: it keeps the builder its constructor was handed.
    fn block_builder_kept(&self, selection: &Selection) -> bool {
        PLAIN_BLOCK_CLASSES.iter().all(|class| {
            selection.complete(class)
                && selection
                    .on(class)
                    .iter()
                    .all(|m| leaves_block_properties(m, class))
        }) && self.game_final_field_kept(
            PLAIN_BLOCK_CLASSES[1],
            "properties",
            crate::runtime::BLOCK_PROPERTIES_DESC,
        )
    }

    /// [`Self::game_block_properties_exact`]'s question for a block a mod builds with
    /// `new Block(properties)`: no jar replaces its two classes, and it keeps the builder it was
    /// handed. `Absent`: true; `Pending`: false.
    pub(crate) fn plain_block_builder_kept(&self) -> bool {
        PLAIN_BLOCK_CLASSES
            .iter()
            .all(|class| !self.linked_classes.contains_key(class))
            && match &*self.game_mixins {
                GameMixins::Absent => true,
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => self.block_builder_kept(selection),
            }
    }

    /// [`Self::game_block_properties_exact`]'s question for a block a mod builds with the vanilla
    /// `Block` subclass `class`: it keeps the builder it was handed, and no selected Mixin on
    /// `class` runs in its constructor `<init>(descriptor)` or names a builder. `Absent`: true;
    /// `Pending`: false.
    pub(crate) fn block_subclass_keeps_builder(&self, class: &str, descriptor: &str) -> bool {
        !self.linked_classes.contains_key(class)
            && match &*self.game_mixins {
                GameMixins::Absent => true,
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => {
                    self.block_builder_kept(selection)
                        && selection.complete(class)
                        && selection
                            .on(class)
                            .iter()
                            .all(|m| leaves_block_properties(m, class))
                        && self.game_method_exact(class, "<init>", descriptor)
                }
            }
    }

    /// Whether `new Block(properties)`, of exactly that class, copies its builder's settings and
    /// adds no state property, whatever else the selection does to the state graph.
    ///
    /// 26.3 (javap): `BlockBehaviour.<init>` only copies the builder's settings into final
    /// fields (offsets 6..110), and `Block.createBlockStateDefinition` is a lone `return`. So,
    /// beyond [`Self::block_builder_kept`], no selected Mixin may:
    ///
    /// * inject into, replace or merge one of [`PLAIN_BLOCK_METHODS`], in any form;
    /// * make a copied field a declaration carries storable again;
    /// * touch `StateDefinition$Builder`, where a property could be added, or `StateDefinition`,
    ///   unless [`Self::graph_mixin_proven`] knows the Mixin.
    ///
    /// Only a launch's own selection is evidence: false for `Absent` and `Pending`. A plugin that
    /// may edit `Block` or `BlockBehaviour` made its Mixin opaque there (`plugin_edits.rs`).
    /// This says nothing of a state: `BlockStateBase` takes copies of its own.
    pub(crate) fn plain_block_settings_kept(&self) -> bool {
        const BUILDER: &str = "net/minecraft/world/level/block/state/StateDefinition$Builder";
        const DEFINITION: &str = "net/minecraft/world/level/block/state/StateDefinition";
        let GameMixins::Selected(selection) = &*self.game_mixins else {
            return false;
        };
        self.block_builder_kept(selection)
            && [
                ("explosionResistance", "F"),
                ("friction", "F"),
                ("hasCollision", "Z"),
            ]
            .iter()
            .all(|(name, desc)| self.game_final_field_kept(PLAIN_BLOCK_CLASSES[1], name, desc))
            && PLAIN_BLOCK_CLASSES.iter().all(|class| {
                selection
                    .on(class)
                    .iter()
                    .flat_map(|m| &m.summary.members)
                    .filter(|member| {
                        matches!(
                            member.role,
                            Role::Injector(_) | Role::Overwrite | Role::Merged
                        )
                    })
                    .all(|member| {
                        !member.selectors.iter().any(|selector| {
                            PLAIN_BLOCK_METHODS
                                .iter()
                                .any(|name| selector.may_select(name))
                        })
                    })
            })
            && selection.complete(BUILDER)
            && selection.on(BUILDER).is_empty()
            && selection.complete(DEFINITION)
            && selection
                .on(DEFINITION)
                .iter()
                .all(|m| self.graph_mixin_proven(DEFINITION, &m.summary.mixin))
    }

    /// [`Self::game_static_exact`] for a class with no pinned dataflow facts: whether every
    /// selected game Mixin on `class` passes [`statics_kept`]. `Absent`: true;
    /// `Pending`: false.
    pub fn game_class_statics_exact(&self, class: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                selection.complete(class)
                    && self.block_statics_kept(class)
                    && selection.on(class).iter().all(|m| statics_kept(m, class))
            }
        }
    }

    /// Whether every selected game Mixin on `SharedConstants` leaves `CHECK_DATA_FIXER_SCHEMA`
    /// on, as its `<clinit>` stores it: [`Self::game_class_statics_exact`], or, for a Mixin that
    /// changes another static, the pinned proof of `graph_mixins.rs` ("Version Mixins") and
    /// `leaves_schema_flag`. The second way also needs the launch's exact and unchanged
    /// selection. This says nothing of any other field of the class, nor of what the rest of the
    /// pack stores ([`crate::runtime::SchemaScan`]).
    pub fn schema_flag_kept(&self) -> bool {
        self.game_class_statics_exact(SCHEMA_FLAG_OWNER)
            || (self.block_statics_kept(SCHEMA_FLAG_OWNER)
                && self.entity_mixins(SCHEMA_FLAG_OWNER).is_some_and(|mixins| {
                    mixins.iter().all(|m| {
                        statics_kept(m, SCHEMA_FLAG_OWNER)
                            || (self.version_mixin_proven(&m.summary.mixin)
                                && leaves_schema_flag(&m.summary))
                    })
                }))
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
        self.game_method_exact_beside(owner, name, descriptor, &|_| false)
    }

    /// [`Self::game_method_exact`] of every Mixin but those `proven` names, which the caller has
    /// proved to keep the answer it gives.
    pub(crate) fn game_method_exact_beside(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
        proven: &dyn Fn(&str) -> bool,
    ) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                if !selection.complete(owner) {
                    return false;
                }
                let blocker = selection.on(owner).iter().find_map(|m| {
                    if proven(&m.summary.mixin) {
                        return None;
                    }
                    if owner == crate::runtime::BLOCK_PROPERTIES_CLASS
                        && !self.mixin_plugin_edits_harmless(&m.summary.mixin)
                    {
                        return Some((
                            &m.summary.mixin,
                            "unproved block builder plugin".to_owned(),
                        ));
                    }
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

    /// Whether no selected game Mixin on `owner` may let `owner`'s final instance field `name` be
    /// stored after construction. The JVM lets only the declaring class's own `<init>` store it
    /// (JVMS `putfield`), so a merged handler can only after a `@Mutable` shadow or accessor took
    /// `final` off. What a Mixin does in the constructors is [`Self::game_method_exact`]'s
    /// question. `Absent`: true; `Pending`: false.
    pub fn game_final_field_kept(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                selection.complete(owner)
                    && selection.on(owner).iter().all(|m| {
                        let s = &*m.summary;
                        let sets = |member: &MemberSummary| {
                            matches!(member.role, Role::Accessor)
                                && member.descriptor.ends_with(")V")
                                && member.selectors.iter().any(|sel| sel.may_select(name))
                        };
                        s.opaque.is_none()
                            && !s
                                .mutable
                                .iter()
                                .any(|(n, d)| n == name && (d.is_empty() || d == descriptor))
                            && !s.members.iter().any(sets)
                    })
            }
        }
    }

    /// Whether `owner`'s `static final` field `name` still holds what `owner.<clinit>` stores: the
    /// JVM lets only that initializer store it, so no selected game Mixin may have code in it that
    /// writes the field or runs beside vanilla's, nor take `final` off
    /// ([`Self::game_final_field_kept`]). Narrower than [`Self::game_static_exact`]: it says which
    /// object the field holds, and nothing about that object's contents. `Absent`: true;
    /// `Pending`: false.
    pub fn game_static_final_kept(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        self.game_final_field_kept(owner, name, descriptor)
            && match &*self.game_mixins {
                GameMixins::Absent => true,
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => selection.on(owner).iter().all(|m| {
                    m.summary.opaque.is_none()
                        && m.summary.members.iter().all(|member| {
                            if member.effects.cut
                                || !member.effects.complete()
                                || member.effects.reflective()
                            {
                                return false;
                            }
                            match &member.role {
                                Role::StaticInitializer => {
                                    !member.effects.may_write(name, descriptor)
                                }
                                Role::Shadow | Role::Invoker | Role::Initializer => true,
                                Role::Accessor => {
                                    !(descriptor_returns_void(&member.descriptor)
                                        && member.selectors.iter().any(|sel| sel.may_select(name)))
                                }
                                Role::Injector(_) | Role::Overwrite | Role::Merged => {
                                    !may_run_in(member, owner, "<clinit>", "()V")
                                }
                            }
                        })
                }),
            }
    }

    /// Whether `field`, a `static final` its class's `<clinit>` only copies from another class,
    /// still holds that object under the Mixins on the class: [`Self::game_static_final_kept`],
    /// so only the class's initializer could store it, and none of the Mixins has fields or a
    /// static initializer of its own. How far another handler's code goes does not matter: it
    /// cannot store the field. This needs the settled selection, which names every Mixin, and no
    /// config plugin that edits the class.
    pub(crate) fn game_copied_static_kept(&self, field: &MethodRef) -> bool {
        let GameMixins::Selected(selection) = &*self.game_mixins else {
            return false;
        };
        self.block_statics_kept(&field.owner)
            && self.game_static_final_kept(&field.owner, &field.name, &field.descriptor)
            && selection.on(&field.owner).iter().all(|m| {
                m.summary.added_fields.is_empty()
                    && !m
                        .summary
                        .members
                        .iter()
                        .any(|member| matches!(member.role, Role::StaticInitializer))
            })
    }

    /// Whether no selected game Mixin on `owner` has code in, or in place of,
    /// `owner.name(descriptor)`. Narrower than [`Self::game_method_exact`]: a Mixin's constructor
    /// and field initializers do not matter, so the caller must ask
    /// [`Self::game_final_field_kept`] for each field the method reads. A selector the summary
    /// left unresolved is read here ([`selects_elsewhere`]). `Absent`: true; `Pending`: false.
    pub(crate) fn game_method_unselected(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let blocker = if selection.complete(owner) {
            selection.on(owner).iter().find_map(|m| {
                let s = &*m.summary;
                let why = s.opaque.clone().or_else(|| {
                    s.members
                        .iter()
                        .find(|member| may_run_in(member, owner, name, descriptor))
                        .map(|member| format!("{:?} {}", member.role, member.name))
                })?;
                Some(format!("{}: {why}", s.mixin))
            })
        } else {
            Some("an incomplete selection".to_owned())
        };
        let Some(why) = blocker else {
            return true;
        };
        // Once per method, as in `game_method_exact`.
        let key = format!("{owner}.{name}{descriptor}");
        if let Ok(mut refused) = selection.refused.lock()
            && refused.insert(key.clone())
        {
            eprintln!("decaf: game mixin gate: {key} counted under {why}");
        }
        false
    }

    /// Whether no selected game Mixin has code in what `WeightedList.codec(Codec)` runs in the
    /// game before it returns (javap of 26.3), so its result is DFU's own `Codec.xmap` wrapper.
    /// All of it is static: a handler on a constructor (Lithium's on `WeightedList.<init>`) runs
    /// only when data is converted, which stays refused. `Absent`: true; `Pending`: false.
    pub fn weighted_list_codec_exact(&self) -> bool {
        const LIST: &str = "net/minecraft/util/random/WeightedList";
        const ENTRY: &str = "net/minecraft/util/random/Weighted";
        const OF_CODEC: &str = "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
        [
            (LIST, "codec", OF_CODEC),
            (LIST, "entryToListCodec", OF_CODEC),
            (ENTRY, "codec", OF_CODEC),
            (
                ENTRY,
                "codec",
                "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;",
            ),
            (
                ENTRY,
                "lambda$codec$0",
                "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
        ]
        .into_iter()
        .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
    }

    /// Whether `Heightmap.Types.CODEC` still holds a codec whose `optionalFieldOf(String, Object)`
    /// is DFU's own default, which only captures the codec and the value. In 26.3 (javap)
    /// `<clinit>` 142..150 stores the `EnumCodec` that `StringRepresentable.fromEnum` makes, and
    /// neither that class nor its superclass overrides the default. This says nothing about the
    /// codec's names or data, so it is weaker than [`Self::game_static_exact`]: a Mixin that only
    /// adds state to the constants (C2ME's `HeightMapTypeMixin`, on `<init>`) keeps it.
    /// `Absent`: true; `Pending`: false.
    pub fn heightmap_codec_kept(&self) -> bool {
        const TYPES: &str = "net/minecraft/world/level/levelgen/Heightmap$Types";
        const NAMES: &str = "net/minecraft/util/StringRepresentable";
        self.game_static_final_kept(TYPES, "CODEC", "Lcom/mojang/serialization/Codec;")
            && [
                (
                    "fromEnum",
                    "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;",
                ),
                (
                    "fromEnumWithMapping",
                    "(Ljava/util/function/Supplier;Ljava/util/function/Function;)Lnet/minecraft/util/StringRepresentable$EnumCodec;",
                ),
            ]
            .into_iter()
            .all(|(name, descriptor)| self.game_method_unselected(NAMES, name, descriptor))
            // A merged method or an added interface could replace the default.
            && [
                "net/minecraft/util/StringRepresentable$EnumCodec",
                "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
                "com/mojang/serialization/Codec",
            ]
            .into_iter()
            .all(|class| self.game_class_untargeted(class))
    }

    /// [`Self::weighted_list_codec_exact`] for `WeightedList.nonEmptyCodec(MapCodec)`: the static
    /// methods it runs in 26.3, whose last step is `Codec.validate` on the same wrapper.
    pub fn weighted_nonempty_codec_exact(&self) -> bool {
        const LIST: &str = "net/minecraft/util/random/WeightedList";
        const ENTRY: &str = "net/minecraft/util/random/Weighted";
        const OF_CODEC: &str = "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
        const OF_MAP: &str =
            "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;";
        [
            (LIST, "nonEmptyCodec", OF_MAP),
            (LIST, "entryToNonEmptyListCodec", OF_CODEC),
            (LIST, "entryToListCodec", OF_CODEC),
            (ENTRY, "codec", OF_MAP),
            (
                ENTRY,
                "lambda$codec$0",
                "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
        ]
        .into_iter()
        .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
    }

    /// [`Self::weighted_list_codec_exact`] for `Climate.ParameterList.codec(MapCodec)`: the static
    /// methods it runs in 26.3 before its last step, `Codec.xmap`, and the one field they read,
    /// `Climate.ParameterPoint.CODEC`. Mixins on the list's constructor, tree or lookups
    /// (Lithostitched, C2ME, TerraBlender) run only on data, which stays refused. ModernFix's on
    /// the point is known by its bytes ([`climate_point_kept`]).
    pub fn climate_list_codec_exact(&self) -> bool {
        const LIST: &str = "net/minecraft/world/level/biome/Climate$ParameterList";
        [
            (
                LIST,
                "codec",
                "(Lcom/mojang/serialization/MapCodec;)Lcom/mojang/serialization/Codec;",
            ),
            (
                LIST,
                "lambda$codec$0",
                "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
            (
                "net/minecraft/util/ExtraCodecs",
                "nonEmptyList",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
        ]
        .into_iter()
        .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
            && self.game_static_exact(CLIMATE_POINT_CLASS, "CODEC", "Lcom/mojang/serialization/Codec;")
    }

    /// Whether no selected game Mixin has code in `ExtraCodecs.compactListCodec(Codec)`, in the
    /// overload it calls or in the three lambdas their result keeps (javap of 26.3). The rest of
    /// what it runs is DFU's and the JDK's. `Absent`: true; `Pending`: false.
    pub fn compact_list_codec_exact(&self) -> bool {
        const EITHER: &str = "Lcom/mojang/datafixers/util/Either;";
        const LIST: &str = "Ljava/util/List;";
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        [
            ("compactListCodec", format!("({CODEC}){CODEC}")),
            ("compactListCodec", format!("({CODEC}{CODEC}){CODEC}")),
            ("lambda$compactListCodec$0", format!("({EITHER}){LIST}")),
            ("lambda$compactListCodec$1", format!("({LIST}){LIST}")),
            ("lambda$compactListCodec$2", format!("({LIST}){EITHER}")),
        ]
        .iter()
        .all(|(name, descriptor)| {
            self.game_method_unselected("net/minecraft/util/ExtraCodecs", name, descriptor)
        })
    }

    /// Whether no selected game Mixin has code in `ConditionalEffect.codec(Codec)` or in the lambda
    /// that lists its two fields (javap of 26.3). The rest is DFU's `RecordCodecBuilder.create`.
    /// `Absent`: true; `Pending`: false.
    pub fn conditional_effect_codec_exact(&self) -> bool {
        const EFFECT: &str = "net/minecraft/world/item/enchantment/ConditionalEffect";
        [
            (
                "codec",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            (
                "lambda$codec$0",
                "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
        ]
        .into_iter()
        .all(|(name, descriptor)| self.game_method_unselected(EFFECT, name, descriptor))
    }

    /// [`Self::conditional_effect_codec_exact`] for `SingleItemRecipe.simpleMapCodec(Factory)`,
    /// which ends in `RecordCodecBuilder.mapCodec`.
    pub fn simple_recipe_codec_exact(&self) -> bool {
        const RECIPE: &str = "net/minecraft/world/item/crafting/SingleItemRecipe";
        [
            (
                "simpleMapCodec",
                "(Lnet/minecraft/world/item/crafting/SingleItemRecipe$Factory;)Lcom/mojang/serialization/MapCodec;",
            ),
            (
                "lambda$simpleMapCodec$0",
                "(Lnet/minecraft/world/item/crafting/SingleItemRecipe$Factory;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
        ]
        .into_iter()
        .all(|(name, descriptor)| self.game_method_unselected(RECIPE, name, descriptor))
    }

    /// Whether this is `new RecipeSerializer(codec, streamCodec)` on an object the JVM allocated: a
    /// record constructor that stores its two arguments and reads neither (javap of 26.3), so it
    /// counts with a counted codec as it does with a real one. A selected Mixin with code in it may
    /// read them: then a counted argument is refused as before.
    pub fn stores_recipe_codecs(&self, r: &MethodRef, receiver: Option<&Value>) -> bool {
        r.owner == crate::runtime::recipe_serializer::OWNER
            && r.name == "<init>"
            && r.descriptor == crate::runtime::recipe_serializer::INIT_DESC
            && receiver.and_then(crate::runtime::jar_object::object_class) == Some(r.owner.as_str())
            && self.game_method_unselected(&r.owner, &r.name, &r.descriptor)
    }

    /// Whether no selected game Mixin has code in `ExtraCodecs.nonEmptyHolderSet(Codec)` or in the
    /// two lambdas its result keeps (javap of 26.3). The rest is `Codec.validate`. `Absent`: true;
    /// `Pending`: false.
    pub fn nonempty_holder_set_codec_exact(&self) -> bool {
        [
            (
                "nonEmptyHolderSet",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            (
                "lambda$nonEmptyHolderSet$0",
                "(Lnet/minecraft/core/HolderSet;)Lcom/mojang/serialization/DataResult;",
            ),
            ("lambda$nonEmptyHolderSet$1", "()Ljava/lang/String;"),
        ]
        .into_iter()
        .all(|(name, descriptor)| {
            self.game_method_unselected("net/minecraft/util/ExtraCodecs", name, descriptor)
        })
    }

    /// Whether no selected game Mixin has code in what `InclusiveRange.codec(Codec)` runs in 26.3
    /// (javap) before it returns, so DFU's name for its result is the one those methods build.
    /// `lambda$intervalCodec$3` declares the record form. The other lambdas run only when data is
    /// converted, which stays refused. `Absent`: true; `Pending`: false.
    pub fn inclusive_range_codec_exact(&self) -> bool {
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        [
            (
                "net/minecraft/util/InclusiveRange",
                "codec",
                "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
            ),
            (
                EXTRA,
                "intervalCodec",
                "(Lcom/mojang/serialization/Codec;Ljava/lang/String;Ljava/lang/String;Ljava/util/function/BiFunction;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
            ),
            (
                EXTRA,
                "lambda$intervalCodec$3",
                "(Lcom/mojang/serialization/Codec;Ljava/lang/String;Ljava/lang/String;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            ),
        ]
        .into_iter()
        .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
    }

    /// Whether `BuiltInRegistries.acquireBootstrapRegistrationLookup(registry)` now returns a new
    /// `MappedRegistry$1` over `registry`, as in 26.3 (javap): the registry is one of vanilla's
    /// built-in ones, `validateWrite` passes because the freeze is still ahead
    /// ([`Self::set_root_registry_open`]; a host nobody told does not know), and no selected Mixin
    /// has code in the methods it runs. `DefaultedMappedRegistry` inherits both of them; it is
    /// asked too because a Mixin could add an override there.
    pub fn registration_lookup_exact(&self, registry: &Value) -> bool {
        const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
        const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
        const LOOKUP: &str = "net/minecraft/core/MappedRegistry$1";
        const CREATE: &str = "()Lnet/minecraft/core/HolderGetter;";
        self.root_registry_open == Some(true)
            && crate::runtime::host_registry::registry_id(registry)
                .is_some_and(crate::runtime::vanilla_registries::is_built_in)
            && [
                (
                    "net/minecraft/core/registries/BuiltInRegistries",
                    "acquireBootstrapRegistrationLookup",
                    "(Lnet/minecraft/core/Registry;)Lnet/minecraft/core/HolderGetter;",
                ),
                (REGISTRY, "createRegistrationLookup", CREATE),
                (REGISTRY, "validateWrite", "()V"),
                (DEFAULTED, "createRegistrationLookup", CREATE),
                (DEFAULTED, "validateWrite", "()V"),
                (LOOKUP, "<init>", "(Lnet/minecraft/core/MappedRegistry;)V"),
            ]
            .into_iter()
            .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
            && self.game_final_field_kept(LOOKUP, "this$0", "Lnet/minecraft/core/MappedRegistry;")
    }

    /// Whether `getOrThrow(TagKey)` of that lookup returns a `HolderSet.Named` and never throws, as
    /// in 26.3 (javap): `frozenTags.computeIfAbsent(tag, this::createTag)`, before or after the
    /// freeze. It says nothing about whether the set is bound, or what it holds.
    pub fn registration_tag_set_exact(&self) -> bool {
        const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
        const OF_TAG: &str = "(Lnet/minecraft/tags/TagKey;)Lnet/minecraft/core/HolderSet$Named;";
        [
            ("net/minecraft/core/MappedRegistry$1", "getOrThrow"),
            (REGISTRY, "getOrCreateTagForRegistration"),
            (REGISTRY, "createTag"),
        ]
        .into_iter()
        .all(|(owner, name)| self.game_method_unselected(owner, name, OF_TAG))
            && self.game_final_field_kept(REGISTRY, "frozenTags", "Ljava/util/Map;")
    }

    /// Whether `owner.MAP_CODEC` is still the record codec 26.3's `<clinit>` stores, with the keys
    /// its factory `lambda$static$0` names (javap). For `Variant`, `Variant$SimpleModelState` and
    /// `CuboidItemModelWrapper$Unbaked`, whose initializers all have this shape. `Variant`'s
    /// factory lists the state's `MAP_CODEC`, so that one must be kept too. The codecs of the
    /// fields and the record's constructor and getters are not asked about: they run only on data,
    /// which stays refused, and so does an instance method such as `Unbaked.bake` (Fusion's Mixin)
    /// or `Variant.bake` (Snow Real Magic's). `Absent`: true; `Pending`: false.
    pub fn model_map_codec_exact(&self, owner: &str) -> bool {
        const VARIANT: &str = "net/minecraft/client/renderer/block/dispatch/Variant";
        const STATE: &str = "net/minecraft/client/renderer/block/dispatch/Variant$SimpleModelState";
        (owner != VARIANT || self.model_map_codec_exact(STATE))
            && self.game_static_final_kept(owner, "MAP_CODEC", "Lcom/mojang/serialization/MapCodec;")
            && self.game_method_unselected(
                owner,
                "lambda$static$0",
                "(Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
            )
    }

    /// Whether the selection says what this launch's Mixins do. The HotSpot embedder's bootstrap
    /// pass runs with none installed yet (`Absent`) but with the hooks enforced, which its own
    /// launch settles later: `Absent` proves nothing there.
    fn game_mixins_told(&self) -> bool {
        !(self.game_mixin_hooks_enforced && matches!(&*self.game_mixins, GameMixins::Absent))
    }

    /// Whether `SelectItemModelProperties.ID_MAPPER` is the `LateBoundIdMapper` its `<clinit>`
    /// stores, and that class works as in 26.3 (javap). A handler in `bootstrap()`, Serene
    /// Seasons' way to register its own type, changes neither. `Pending`: false.
    pub(crate) fn select_property_mapper_exact(&self) -> bool {
        self.id_mapper_field_exact(
            "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperties",
        )
    }

    /// [`Self::select_property_mapper_exact`] for `ConditionalItemModelProperties.ID_MAPPER`,
    /// whose `<clinit>` stores its mapper the same way (javap). Collective's Mixin on the class
    /// is one `@Accessor` that reads the field, so it changes nothing whether or not its plugin
    /// lets it apply.
    pub(crate) fn conditional_property_mapper_exact(&self) -> bool {
        self.id_mapper_field_exact(
            "net/minecraft/client/renderer/item/properties/conditional/ConditionalItemModelProperties",
        )
    }

    /// [`Self::select_property_mapper_exact`] for `ItemTintSources.ID_MAPPER`, whose `<clinit>`
    /// stores its mapper the same way (javap).
    pub(crate) fn item_tint_mapper_exact(&self) -> bool {
        self.id_mapper_field_exact("net/minecraft/client/color/item/ItemTintSources")
    }

    /// Whether `ItemTintSources.CODEC` is still the dispatch codec 26.3's `<clinit>` stores
    /// (javap): `ID_MAPPER.codec(Identifier.CODEC).dispatch(..)`, where `LateBoundIdMapper.codec`
    /// calls `ExtraCodecs.idResolverCodec`. The callbacks run only on data, which stays refused.
    /// `Absent`: true; `Pending`: false.
    pub fn item_tint_codec_exact(&self) -> bool {
        const CODEC: &str = "Lcom/mojang/serialization/Codec;";
        // DFU can ask for an Identifier even when the type lookup is
        // refused. The field and every selected change to the identifier
        // class must therefore be covered by the reviewed registry helpers.
        let id = crate::runtime::host_ids::IDENTIFIER;
        let reviewed = match self.game_mixins() {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => selection.on(id).iter().all(|m| {
                crate::runtime::registry_paths::known(
                    crate::runtime::helper_mixins::BUILD_PINS,
                    self,
                    id,
                    &m.summary.mixin,
                )
            }),
        };
        reviewed && self.game_static_final_kept(id, "CODEC", CODEC) &&
        self.game_static_final_kept(
            "net/minecraft/client/color/item/ItemTintSources",
            "CODEC",
            CODEC,
        ) && self.game_method_unselected(
            "net/minecraft/util/ExtraCodecs$LateBoundIdMapper",
            "codec",
            "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
        ) && self.game_method_unselected(
            "net/minecraft/util/ExtraCodecs",
            "idResolverCodec",
            "(Lcom/mojang/serialization/Codec;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
        )
    }

    /// Whether `ExtraCodecs.ARGB_COLOR_CODEC` is still what 26.3's `<clinit>` stores (javap):
    /// `Codec.withAlternative(Codec.INT, VECTOR4F, ..)`, all of it built in that initializer.
    /// `Absent`: true; `Pending`: false.
    pub fn argb_color_codec_exact(&self) -> bool {
        self.game_static_final_kept(
            "net/minecraft/util/ExtraCodecs",
            "ARGB_COLOR_CODEC",
            "Lcom/mojang/serialization/Codec;",
        )
    }

    /// The question they all ask, of the `static final ID_MAPPER` of `owner`.
    fn id_mapper_field_exact(&self, owner: &str) -> bool {
        const MAPPER: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
        self.game_mixins_told()
            && self.game_static_final_kept(
                owner,
                "ID_MAPPER",
                "Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;",
            )
            && self.game_class_exact(MAPPER)
            && self.game_method_unselected(
                MAPPER,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/util/ExtraCodecs$LateBoundIdMapper;",
            )
    }

    /// Whether no selected game Mixin has code in what `SelectItemModelProperty.Type.create`
    /// runs in the game before it returns (javap of 26.3), or changes the record it makes. What
    /// runs only on data (`validateCases`, the list lambdas) is not asked about. `Pending`: false.
    pub(crate) fn select_property_type_exact(&self) -> bool {
        const TYPE: &str =
            "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type";
        const CASE: &str = "net/minecraft/client/renderer/item/SelectItemModel$SwitchCase";
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        const OF_CODEC: &str = "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
        self.game_mixins_told()
            && [
                TYPE,
                CASE,
                // `xmap` reads an enum codec's text.
                "net/minecraft/util/StringRepresentable$EnumCodec",
                "net/minecraft/util/StringRepresentable$StringRepresentableCodec",
            ]
            .into_iter()
            .all(|class| self.game_class_exact(class))
            && [
                (
                    TYPE,
                    "create",
                    "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/Codec;)Lnet/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type;",
                ),
                (
                    TYPE,
                    "lambda$create$0",
                    "(Lcom/mojang/serialization/MapCodec;Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
                ),
                (
                    TYPE,
                    "createCasesFieldCodec",
                    "(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/MapCodec;",
                ),
                (TYPE, "equals", "(Ljava/lang/Object;)Z"),
                (CASE, "codec", OF_CODEC),
                (
                    CASE,
                    "lambda$codec$0",
                    "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/codecs/RecordCodecBuilder$Instance;)Lcom/mojang/datafixers/kinds/App;",
                ),
                (EXTRA, "compactListCodec", OF_CODEC),
                (
                    EXTRA,
                    "compactListCodec",
                    "(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                ),
                (EXTRA, "nonEmptyList", OF_CODEC),
            ]
            .into_iter()
            .all(|(owner, name, descriptor)| self.game_method_unselected(owner, name, descriptor))
            && self.game_static_final_kept(
                "net/minecraft/client/renderer/item/ItemModels",
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            )
    }

    /// 26.3 ByteBufCodecs.fromCodec*: no other initializer or constructor may
    /// transform the saved codec. The NbtAccounter supplier is only *stored*;
    /// calling it would require a separate proof at decode time.
    pub(crate) fn stream_dfu_factories_exact(&self) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => [
                "net/minecraft/network/codec/ByteBufCodecs",
                "net/minecraft/network/codec/ByteBufCodecs$18",
                "net/minecraft/network/codec/ByteBufCodecs$19",
                "net/minecraft/network/codec/ByteBufCodecs$20",
                "net/minecraft/nbt/NbtOps",
            ]
            .into_iter()
            .all(|class| selection.complete(class) && selection.on(class).is_empty()),
        }
    }

    /// TagKey.streamCodec maps Identifier.STREAM_CODEC with two captured functions.
    /// Wire operations on the resulting codec still count.
    pub fn tag_key_stream_factory_exact(&self) -> bool {
        const TAG: &str = "net/minecraft/tags/TagKey";
        self.game_method_exact(TAG, "streamCodec", "(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;")
            && self.game_method_exact(TAG, "lambda$streamCodec$0", "(Lnet/minecraft/resources/ResourceKey;Lnet/minecraft/resources/Identifier;)Lnet/minecraft/tags/TagKey;")
            && self.identifier_stream_codec_exact()
            && self.game_class_exact("net/minecraft/network/codec/StreamCodec")
            && self.game_class_exact("net/minecraft/network/codec/StreamCodec$4")
    }

    /// Whether `Identifier.STREAM_CODEC` is still the codec 26.3's `<clinit>` 42..60 stores
    /// (javap): `ByteBufCodecs.STRING_UTF8.map(Identifier::parse, Identifier::toString)`, which
    /// calls no method of `Identifier` and constructs no `Identifier` during `<clinit>`.
    ///
    /// Proved generally from bytecode without mod-name allowlists: `ByteBufCodecs.STRING_UTF8`
    /// must be untouched, `Identifier.STREAM_CODEC` must remain `final` and unwritten, and every
    /// Mixin on `Identifier` must leave `<clinit>` untouched and add only inert static
    /// initializers that do not write `STREAM_CODEC`. Reading or writing with the codec stays
    /// counted. `Absent`: true; `Pending`: false.
    fn identifier_stream_codec_exact(&self) -> bool {
        const FIELD: &str = "STREAM_CODEC";
        const DESCRIPTOR: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        const BYTE_BUF_CODECS: &str = "net/minecraft/network/codec/ByteBufCodecs";
        let id = crate::runtime::host_ids::IDENTIFIER;
        if !self.game_static_exact(BYTE_BUF_CODECS, "STRING_UTF8", DESCRIPTOR) {
            return false;
        }
        let leaves_stream_codec = |m: &SelectedMixin| {
            let s = &*m.summary;
            s.opaque.is_none()
                && !s
                    .mutable
                    .iter()
                    .any(|(n, d)| n == FIELD && (d.is_empty() || d == DESCRIPTOR))
                && m.initializers
                    .class
                    .as_ref()
                    .is_some_and(|stores| !stores.iter().any(|(n, _)| n == FIELD))
                && s.members.iter().all(|member| {
                    if member.effects.cut
                        || !member.effects.complete()
                        || member.effects.reflective()
                        || member.effects.may_write(FIELD, DESCRIPTOR)
                    {
                        return false;
                    }
                    match &member.role {
                        Role::Shadow
                        | Role::Invoker
                        | Role::Initializer
                        | Role::StaticInitializer => true,
                        Role::Accessor => {
                            !(descriptor_returns_void(&member.descriptor)
                                && member.selectors.iter().any(|sel| sel.may_select(FIELD)))
                        }
                        Role::Injector(_) | Role::Overwrite | Role::Merged => {
                            !may_run_in(member, id, CLINIT, "()V")
                        }
                    }
                })
        };
        self.game_static_exact(id, FIELD, DESCRIPTOR)
            || self.game_static_final_kept(id, FIELD, DESCRIPTOR)
                && self.possible_mixins(id).is_some_and(|mixins| {
                    mixins.iter().all(|m| {
                        static_safe(m, id, FIELD, DESCRIPTOR, None, ExpressionRule::Each)
                            || leaves_stream_codec(m)
                    })
                })
    }

    /// Whether `EntityTypeTest.forClass(Class)` and the `EntityTypeTest$1` it makes run as in 26.3
    /// (javap). No selected Mixin may name either class: `$1` inherits what one adds to the
    /// interface. `Absent`: true; `Pending`: false.
    pub fn entity_type_tests_exact(&self) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => [
                "net/minecraft/world/level/entity/EntityTypeTest",
                "net/minecraft/world/level/entity/EntityTypeTest$1",
            ]
            .into_iter()
            .all(|class| selection.complete(class) && selection.on(class).is_empty()),
        }
    }

    /// Whether `StatePropertiesPredicate$Builder.properties()`, its `build()` and the record they
    /// make run as in 26.3 (javap). No selected Mixin may name either class: one that only adds a
    /// method could still write the builder's private `matchers`, which nothing here would see.
    /// `Absent`: true; `Pending`: false.
    pub fn state_predicates_exact(&self) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => [
                "net/minecraft/advancements/predicates/StatePropertiesPredicate",
                "net/minecraft/advancements/predicates/StatePropertiesPredicate$Builder",
            ]
            .into_iter()
            .all(|class| selection.complete(class) && selection.on(class).is_empty()),
        }
    }

    /// [`Self::game_method_unselected`] that also reads a Mixin opaque only for extending another
    /// Mixin ([`SelectedMixin::super_mixin`]): its own members, and those of every selected
    /// super-Mixin up the chain, must leave the method alone. `known` names a Mixin the caller has
    /// proved to keep the answer it gives. Refuses while the selection lacks a Mixin the launch
    /// applied. `Absent`: true; `Pending`: false.
    pub(crate) fn game_method_untouched(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.game_member_untouched(owner, &format!("{name}{descriptor}"), &|m| {
            if known(&m.summary.mixin) {
                return None;
            }
            m.summary
                .members
                .iter()
                .find(|member| may_run_in(member, owner, name, descriptor))
                .map(|member| format!("{:?} {}", member.role, member.name))
        })
    }

    /// Whether every method the vanilla item class `owner` inherits still answers as it does in
    /// 26.3, by the same rule as [`Self::game_method_untouched`]. A Mixin overrides one by merging
    /// a method of its name (an accessor's own name included), or by an interface with a default
    /// the superclasses do not implement (`FeatureElement.isEnabled`). No method of `Item`, of
    /// what it extends or of the interfaces Fabric API gives it has a `$` in its name, lambdas
    /// aside, so a merged name with one overrides nothing, unless a Mixin on `Item` adds it there.
    pub(crate) fn game_item_overrides_nothing(&self, owner: &str) -> bool {
        let on_item = |name: &str| match &*self.game_mixins {
            GameMixins::Selected(selection) => selection
                .on(crate::runtime::ITEM_CLASS)
                .iter()
                .any(|m| m.summary.members.iter().any(|member| member.name == name)),
            _ => false,
        };
        self.game_member_untouched(owner, "<inherited methods>", &|m| {
            if let Some(added) = m.summary.interfaces.first() {
                return Some(format!("it adds {added}"));
            }
            m.summary
                .members
                .iter()
                .find(|member| {
                    let merged = match member.role {
                        Role::Merged | Role::Overwrite | Role::Accessor | Role::Invoker => true,
                        Role::Injector(_)
                        | Role::Shadow
                        | Role::Initializer
                        | Role::StaticInitializer => false,
                    };
                    let lambda = member.name.starts_with("lambda$");
                    merged && !lambda && (!member.name.contains('$') || on_item(&member.name))
                })
                .map(|member| format!("{:?} {}", member.role, member.name))
        })
    }

    /// [`Self::game_final_field_kept`] by the same rule as [`Self::game_method_untouched`]: no
    /// Mixin on `owner` takes `final` off the field or has a setter for it.
    pub(crate) fn game_field_untouched(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        self.game_field_untouched_beside(owner, name, descriptor, &|_| false)
    }

    /// [`Self::game_field_untouched`] of every Mixin but those `known` names, which the caller has
    /// proved to store nothing it would read.
    pub(crate) fn game_field_untouched_beside(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.game_member_untouched(owner, &format!("{name}:{descriptor}"), &|m| {
            let s = &*m.summary;
            if known(&s.mixin) {
                return None;
            }
            let opened = s
                .mutable
                .iter()
                .any(|(n, d)| n == name && (d.is_empty() || d == descriptor));
            let set = s.members.iter().any(|member| {
                matches!(member.role, Role::Accessor)
                    && member.descriptor.ends_with(")V")
                    && member.selectors.iter().any(|sel| sel.may_select(name))
            });
            (opened || set).then(|| "it can be stored".to_owned())
        })
    }

    /// Whether no Mixin on `owner` may store its field `name` at all, from any member it adds or
    /// changes or through a setter it adds. For a field that is not final. By the same rule as
    /// [`Self::game_method_untouched`].
    pub(crate) fn game_field_never_stored(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> bool {
        self.game_field_untouched(owner, name, descriptor)
            && self.game_member_untouched(owner, &format!("store of {name}:{descriptor}"), &|m| {
                m.summary
                    .members
                    .iter()
                    .any(|member| member.effects.may_write(name, descriptor))
                    .then(|| "a member may store it".to_owned())
            })
    }

    /// Whether no Mixin's field initializer may store `owner`'s instance field `name`, by the same
    /// rule as [`Self::game_method_untouched`]. Initializers are merged into `owner`'s own
    /// constructors, where the JVM allows a final field to be stored again, so neither
    /// [`Self::game_field_untouched`] nor a question about `<init>`'s injectors sees one.
    pub(crate) fn game_initializers_leave(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> bool {
        self.game_member_untouched(owner, &format!("<init> of {name}:{descriptor}"), &|m| {
            m.summary
                .members
                .iter()
                .any(|member| {
                    member.role == Role::Initializer && member.effects.may_write(name, descriptor)
                })
                .then(|| "an initializer may store it".to_owned())
        })
    }

    /// Whether no Mixin at all targets `owner`, whatever it does there, and the selection is whole.
    pub(crate) fn game_class_untargeted(&self, owner: &str) -> bool {
        self.game_member_untouched(owner, "<any member>", &|_| {
            Some("it targets the class".into())
        })
    }

    /// Whether `touches` finds nothing in any Mixin on `owner` or in the super-Mixins it extends.
    pub(crate) fn game_member_untouched(
        &self,
        owner: &str,
        member: &str,
        touches: &dyn Fn(&SelectedMixin) -> Option<String>,
    ) -> bool {
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let blocker = if !selection.complete(owner)
            || !selection.unlisted.is_empty()
            || selection.late.load(Ordering::Relaxed)
        {
            Some("an incomplete selection".to_owned())
        } else {
            selection
                .on(owner)
                .iter()
                .find_map(|m| selection.chain_blocker(m, touches, 8))
        };
        let Some(why) = blocker else {
            return true;
        };
        // Once per member, as in `game_method_exact`.
        let key = format!("{owner}.{member}");
        if let Ok(mut refused) = selection.refused.lock()
            && refused.insert(key.clone())
        {
            eprintln!("decaf: game mixin gate: {key} counted under {why}");
        }
        false
    }

    /// Whether every selected Mixin leaves `Block.asItem()` of a vanilla block what 26.3 makes it
    /// (javap): `Item.byBlock(this)`, a look-up in `Item.BY_BLOCK`, kept in the block's private
    /// field `item`. The rows are the ones `Items.<clinit>` puts with `BlockItem.registerBlocks`.
    /// So no Mixin may have code in one of these methods or in `Items`, store the field, or name
    /// the map, and none may give a block class its own `asItem`. A handler that is given a
    /// Whether the launch is still provably before play (no firing active or previously started,
    /// no known levels) and no counted call has invoked a method taking `Level` or `ServerLevel`
    /// (which could pass `null` during startup).
    fn before_play_and_no_level_calls(&self) -> bool {
        !self.play_started
            && self.game_event.is_none()
            && self.levels.is_empty()
            && !self.unknown_host_calls.iter().any(|(key, _)| {
                key.contains("Lnet/minecraft/world/level/Level;")
                    || key.contains("Lnet/minecraft/server/level/ServerLevel;")
            })
    }

    /// Whether every selected Mixin leaves vanilla's rows of `Item.BY_BLOCK` and every vanilla
    /// block's `asItem()` as 26.3's `Items.<clinit>` filled them (`vanilla_block_item.rs`).
    ///
    /// A handler given a `ServerLevel` is exempted only while [`Self::before_play_and_no_level_calls`]
    /// holds; one given the client's block model builder only until a mod asks for those models.
    /// What a mod's own code puts in the map is not asked here (`vanilla_block_item.rs`).
    /// `Absent`: true; `Pending`: false.
    pub(crate) fn vanilla_block_items_kept(&self) -> bool {
        const ITEM: &str = crate::runtime::ITEM_CLASS;
        const REGISTER: &str = "(Ljava/util/Map;Lnet/minecraft/world/item/Item;)V";
        const GET_BLOCK: &str = "()Lnet/minecraft/world/level/block/Block;";
        const AS_ITEM: &str = "()Lnet/minecraft/world/item/Item;";
        const BLOCK_CLASSES: &str = "net/minecraft/world/level/block/";
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return true,
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        let none = |_: &str| false;
        let allow_level = self.before_play_and_no_level_calls();
        let (owner, name, descriptor) = BLOCK_MODELS;
        let models_asked = crate::runtime::Host::counted_unknown_method_calls(
            self,
            &MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
        ) != 0;
        let names_map = |m: &SelectedMixin| {
            m.summary
                .members
                .iter()
                .find_map(|member| {
                    let why = if member.role == Role::Accessor
                        && member.selectors.iter().any(|s| s.may_select("BY_BLOCK"))
                        && m.summary.targets.iter().any(|target| target == ITEM)
                    {
                        "reads the map"
                    } else if sets_block_item_link(&m.summary, member) {
                        "may set a block-item link"
                    } else if (allow_level && needs_server_level(member))
                        || needs_block_models(member) && !models_asked
                        || matches!(member.role, Role::Shadow | Role::Accessor | Role::Invoker)
                    {
                        return None;
                    } else if unfollowed(&member.effects) {
                        "was not followed to the end"
                    } else if may_write_rows(&m.summary, member) {
                        "may write the map"
                    } else {
                        return None;
                    };
                    Some(format!("{} {why}", member.name))
                })
                .or_else(|| {
                    m.summary
                        .mutable
                        .iter()
                        .any(|(name, descriptor)| is_block_item_link(name, descriptor))
                        .then(|| "it makes a block-item link mutable".to_owned())
                        .filter(|_| {
                            m.summary.targets.iter().any(|t| {
                                t == ITEM
                                    || t == crate::runtime::BLOCK_CLASS
                                    || crate::runtime::vanilla_block_item::is_vanilla_block_item_class(t)
                            })
                        })
                })
        };
        self.game_method_untouched(
            ITEM,
            "byBlock",
            "(Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/world/item/Item;",
            &none,
        ) && crate::runtime::vanilla_block_item::BLOCK_ITEM_INITS
            .iter()
            .all(|&(class, init_desc)| {
                self.game_method_untouched(class, "<init>", init_desc, &none)
                    && self.game_method_untouched(class, "registerBlocks", REGISTER, &none)
                    && self.game_method_untouched(class, "getBlock", GET_BLOCK, &none)
            })
            && self.game_static_final_kept(ITEM, "BY_BLOCK", "Ljava/util/Map;")
            && self.game_member_untouched("net/minecraft/world/item/Items", "<clinit>()V", &|_| {
                Some("a Mixin on it".to_owned())
            })
            && self.game_member_untouched(crate::runtime::BLOCK_CLASS, "item", &|m| {
                m.summary
                    .members
                    .iter()
                    .find(|member| {
                        member
                            .effects
                            .may_write("item", "Lnet/minecraft/world/item/Item;")
                            || member.role == Role::Accessor
                                && member.descriptor.ends_with(")V")
                                && member.selectors.iter().any(|s| s.may_select("item"))
                    })
                    .map(|member| format!("{} may store it", member.name))
            })
            && selection
                .by_target
                .keys()
                .filter(|target| target.starts_with(BLOCK_CLASSES))
                .all(|target| self.game_method_untouched(target, "asItem", AS_ITEM, &none))
            && selection.whole()
            && selection.by_target.values().flatten().all(|m| {
                match selection.mixin_blocker(m, &names_map) {
                    Some(why) => {
                        let map = format!("{ITEM}.BY_BLOCK");
                        self.note_refused(selection, &map, &m.summary.mixin, &why);
                        false
                    }
                    None => true,
                }
            })
    }

    /// Whether every selected Mixin leaves `defaultMapColor()` of the vanilla block `id` the color
    /// its builder was given in `Blocks.<clinit>` (`vanilla_map_colors.rs`).
    ///
    /// The color is set by the `mapColor` methods of the block's builder or copied from another
    /// block's (`ofFullCopy`, `X.defaultMapColor()`), so no handler in `Blocks` may choose one for
    /// any block, and every other one there must leave this block's registration alone
    /// ([`keeps_block_class`]). No Mixin on a block class may name a color of a builder, store a
    /// builder or give the class its own answer, none may change the builder's own methods, and
    /// the constants are vanilla's. `Absent`: true; `Pending`: false.
    pub(crate) fn vanilla_map_color_kept(&self, id: &str) -> bool {
        use crate::runtime::vanilla_map_colors::{DEFAULT_MAP_COLOR, MAP_COLOR};
        const BLOCK_CLASSES: &str = "net/minecraft/world/level/block/";
        const DYE_COLOR: &str = "net/minecraft/world/item/DyeColor";
        const HELPERS: [&str; 3] = [
            "waterloggedMapColor",
            "logProperties",
            "netherStemProperties",
        ];
        let selection = match &*self.game_mixins {
            GameMixins::Absent => return !self.linked_classes.contains_key(BLOCKS_CLASS),
            GameMixins::Pending => return false,
            GameMixins::Selected(selection) => selection,
        };
        // The blocks of a color collection have no constant of their own. No handler may then
        // name anything but another constant.
        let field = crate::runtime::vanilla_blocks::id_field(id).unwrap_or_default();
        let none = |_: &str| false;
        let allow_level = self.before_play_and_no_level_calls();
        let builder = |params: &str| format!("({params}){}", crate::runtime::BLOCK_PROPERTIES_DESC);
        !self.linked_classes.contains_key(BLOCKS_CLASS)
            && selection.complete(BLOCKS_CLASS)
            && selection.on(BLOCKS_CLASS).iter().all(|m| {
                keeps_block_class(m, field)
                    && m.summary.members.iter().all(|member| {
                        !reaches_block_properties(&m.summary, member, false)
                            && !member
                                .selectors
                                .iter()
                                .any(|s| HELPERS.iter().any(|name| s.may_select(name)))
                    })
            })
            && selection
                .by_target
                .keys()
                .filter(|target| target.starts_with(BLOCK_CLASSES))
                .all(|target| {
                    selection.complete(target)
                        && self.game_method_untouched(
                            target,
                            DEFAULT_MAP_COLOR.0,
                            DEFAULT_MAP_COLOR.1,
                            &none,
                        )
                })
            && selection.whole()
            && selection.by_target.values().flatten().all(|m| {
                let why = selection.mixin_blocker(m, &|m| recolors_builders(m, allow_level));
                if let Some(why) = &why {
                    let what = "defaultMapColor of a vanilla block";
                    self.note_refused(selection, what, &m.summary.mixin, why);
                }
                why.is_none()
            })
            && [
                ("mapColor", builder("Lnet/minecraft/world/item/DyeColor;")),
                ("mapColor", builder(&format!("L{MAP_COLOR};"))),
                ("mapColor", builder("Ljava/util/function/Function;")),
                (
                    "lambda$mapColor$0",
                    format!(
                        "(Lnet/minecraft/world/item/DyeColor;Lnet/minecraft/world/level/block/state/BlockState;)L{MAP_COLOR};"
                    ),
                ),
                (
                    "lambda$mapColor$1",
                    format!(
                        "(L{MAP_COLOR};Lnet/minecraft/world/level/block/state/BlockState;)L{MAP_COLOR};"
                    ),
                ),
                (
                    "lambda$new$0",
                    format!("(Lnet/minecraft/world/level/block/state/BlockState;)L{MAP_COLOR};"),
                ),
                (
                    "ofFullCopy",
                    builder(crate::runtime::block_map_color::BEHAVIOUR_DESC),
                ),
                (
                    "ofLegacyCopy",
                    builder(crate::runtime::block_map_color::BEHAVIOUR_DESC),
                ),
            ]
            .iter()
            .all(|(name, descriptor)| {
                self.game_method_untouched(crate::runtime::BLOCK_PROPERTIES_CLASS, name, descriptor, &none)
            })
            && self.game_member_untouched(
                crate::runtime::BLOCK_PROPERTIES_CLASS,
                "lambda$mapColor$*",
                &|m| {
                    m.summary
                        .members
                        .iter()
                        .find(|member| {
                            !matches!(member.role, Role::Shadow | Role::Accessor | Role::Invoker)
                                && member.selectors.iter().any(|s| match s {
                                    Selector::Exact { name, .. } => {
                                        name.starts_with("lambda$mapColor$")
                                            || name == "lambda$new$0"
                                    }
                                    Selector::Unresolved(_) => true,
                                })
                        })
                        .map(|member| format!("{:?} {}", member.role, member.name))
                },
            )
            && self.game_method_untouched(
                DYE_COLOR,
                "<init>",
                "(Ljava/lang/String;IILjava/lang/String;ILnet/minecraft/world/level/material/MapColor;Lnet/minecraft/world/level/material/MapColor;II)V",
                &none,
            )
            && self.game_method_untouched(
                DYE_COLOR,
                "getMapColor",
                &format!("()L{MAP_COLOR};"),
                &none,
            )
            && self.game_method_untouched(DYE_COLOR, CLINIT, "()V", &none)
            && self.game_field_untouched(DYE_COLOR, "mapColor", &format!("L{MAP_COLOR};"))
            && self.game_initializers_leave(DYE_COLOR, "mapColor", &format!("L{MAP_COLOR};"))
            && self.game_field_untouched(
                crate::runtime::block_map_color::BEHAVIOUR,
                "properties",
                crate::runtime::BLOCK_PROPERTIES_DESC,
            )
            && self.game_field_untouched(
                crate::runtime::BLOCK_PROPERTIES_CLASS,
                "mapColor",
                "Ljava/util/function/Function;",
            )
            && self.map_colors_kept()
    }

    /// Whether each `MapColor` constant is vanilla's: no selected Mixin on the class may change a
    /// static. `Absent`: true; `Pending`: false.
    pub(crate) fn map_colors_kept(&self) -> bool {
        use crate::runtime::vanilla_map_colors::MAP_COLOR;
        self.pack_mixin_configs(MAP_COLOR).is_empty()
            && match &*self.game_mixins {
                GameMixins::Absent => true,
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => selection.complete(MAP_COLOR),
            }
    }

    /// The summary of the selected Mixin `mixin` (internal name).
    pub(crate) fn selected_mixin_summary(&self, mixin: &str) -> Option<Arc<MixinSummary>> {
        match &*self.game_mixins {
            GameMixins::Selected(selection) => selection
                .by_target
                .values()
                .flatten()
                .find(|m| m.summary.mixin == mixin)
                .map(|m| m.summary.clone()),
            _ => None,
        }
    }

    /// Say once per launch why `what` is counted under `mixin`.
    fn note_refused(&self, selection: &Selection, what: &str, mixin: &str, why: &str) {
        let first = selection
            .refused
            .lock()
            .is_ok_and(|mut refused| refused.insert(format!("{what} {mixin}")));
        if first {
            eprintln!("decaf: game mixin gate: {what} counted under {mixin}: {why}");
        }
    }

    /// Whether the launch gives real Mixin exactly the class file `digest` (SHA-256) for `mixin`.
    pub(crate) fn launch_mixin_is(&self, mixin: &str, digest: &[u8; 32]) -> bool {
        match &*self.game_mixins {
            GameMixins::Selected(selection) => selection
                .launch_classes
                .as_ref()
                .and_then(|classes| classes.mixins.get(mixin))
                .is_some_and(|(found, _)| found == digest),
            _ => false,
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

    /// Additional sources of the fixed stream codecs, beyond the declaring
    /// class, stream interface and concrete implementation. ItemEnchantments
    /// creates a map over Enchantment.STREAM_CODEC and ByteBufCodecs.VAR_INT.
    /// TypedDataComponent constructs its anonymous codec without inputs.
    pub fn static_stream_inputs_exact(&self, owner: &str) -> bool {
        match owner {
            "net/minecraft/core/component/TypedDataComponent" => true,
            // Only the class of the result is used. The captured registry key and functions
            // are opaque until a wire operation, which we never answer for this handle.
            "net/minecraft/world/item/crafting/display/SlotDisplay" => {
                self.game_class_exact("net/minecraft/network/codec/ByteBufCodecs")
                    && self.game_class_exact("net/minecraft/network/codec/ByteBufCodecs$32")
            }
            "net/minecraft/world/item/enchantment/ItemEnchantments" => {
                self.game_class_exact("net/minecraft/network/codec/ByteBufCodecs")
                    && self.game_static_exact(
                        "net/minecraft/world/item/enchantment/Enchantment",
                        "STREAM_CODEC",
                        "Lnet/minecraft/network/codec/StreamCodec;",
                    )
            }
            _ => false,
        }
    }

    /// Class-level: whether every selected game Mixin on `class` only shadows, reads fields,
    /// adds `@Unique` members or initializes its own fields ([`class_safe`]). For answers about
    /// a value class's instances (record components, accessors, captured enum or record
    /// fields). `Absent`: true; `Pending`: false.
    pub fn game_class_exact(&self, class: &str) -> bool {
        self.game_class_exact_except(class, &|_| false)
    }

    /// [`Self::game_class_exact`] of every Mixin but those `proven` names, which the caller has
    /// proved to keep what it asks of the class.
    pub(crate) fn game_class_exact_except(
        &self,
        class: &str,
        proven: &dyn Fn(&str) -> bool,
    ) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                selection.complete(class)
                    && selection
                        .on(class)
                        .iter()
                        .all(|m| proven(&m.summary.mixin) || class_safe(m))
            }
        }
    }

    /// [`Self::game_class_exact`], but for injectors on the method `beside` alone, whose effect
    /// the caller counts.
    pub(crate) fn game_class_exact_beside(&self, class: &str, beside: &str) -> bool {
        match &*self.game_mixins {
            GameMixins::Absent => true,
            GameMixins::Pending => false,
            GameMixins::Selected(selection) => {
                selection.complete(class)
                    && selection
                        .on(class)
                        .iter()
                        .all(|m| class_safe_beside(m, Some(beside)))
            }
        }
    }

    /// The enums w1220-p1 and p1b captured (`PushReaction`, `OffsetType`, `Direction$Plane`) and
    /// `Holder$Reference$Type`: their constants and `values()` stand while no selected game Mixin on the enum does more than
    /// [`class_safe`] allows. Every other modelled game enum answers as before.
    pub(crate) fn enum_constants_exact(&self, owner: &str) -> bool {
        !matches!(
            owner,
            crate::runtime::bootstrap_constants::PUSH_REACTION
                | crate::runtime::bootstrap_constants::OFFSET_TYPE
                | DIRECTION_PLANE
                | HOLDER_REFERENCE_TYPE
        ) || self.game_class_exact(owner)
    }

    /// Direction.stream in 26.3 passes its private VALUES array to Stream.of.
    /// The initializer stores values() at 353 and never changes the array. The
    /// six elements are the same enum objects in declaration order.
    ///
    /// The reviewed handlers change yaw and pitch, cache offsets, use VALUES
    /// for two indexed reads, or compute the nearest direction. None changes
    /// stream, writes the array or returns the array. Even an additional
    /// accessor would need review because it could expose a mutable alias.
    pub fn direction_stream_faces(&self) -> Option<&'static [&'static str]> {
        const FACES: &[&str] = &["DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"];
        const REVIEWED: &[(&str, [u8; 32])] = &[
            (
                "carpet/mixins/DirectionMixin",
                [
                    0xfa, 0xe3, 0xa3, 0x9f, 0xe1, 0xe5, 0xa9, 0x94, 0xaa, 0x05, 0xcb, 0xa7, 0x3e,
                    0x7c, 0x51, 0x9a, 0x4c, 0x15, 0x3e, 0x08, 0xa0, 0x45, 0x77, 0x16, 0x54, 0x69,
                    0x89, 0xda, 0xb1, 0x55, 0x05, 0x43,
                ],
            ),
            (
                "net/caffeinemc/mods/lithium/mixin/math/fast_blockpos/DirectionMixin",
                [
                    0xb4, 0xc6, 0x69, 0xbb, 0x80, 0x1c, 0xd7, 0xf8, 0x29, 0x47, 0x3a, 0x3b, 0x79,
                    0xbe, 0x61, 0x4d, 0xb4, 0x5a, 0x1b, 0xd0, 0xa5, 0x62, 0x50, 0x5f, 0x5d, 0xdd,
                    0x7c, 0x02, 0x69, 0xb4, 0xfb, 0x82,
                ],
            ),
            (
                "net/caffeinemc/mods/lithium/mixin/math/fast_util/DirectionMixin",
                [
                    0x23, 0x48, 0x44, 0x54, 0x12, 0x04, 0x9d, 0x9a, 0xf8, 0xcd, 0x7a, 0x02, 0xe6,
                    0x3e, 0xb5, 0x90, 0x3b, 0xa0, 0x9b, 0xff, 0xdb, 0x70, 0x11, 0xf2, 0x09, 0x49,
                    0x8b, 0xb8, 0x03, 0x7b, 0xad, 0x46,
                ],
            ),
            (
                "net/caffeinemc/mods/sodium/mixin/features/render/immediate/DirectionMixin",
                [
                    0x5b, 0x59, 0xa3, 0xc5, 0x54, 0x58, 0xa6, 0x60, 0x51, 0xd9, 0xa3, 0x3d, 0x6b,
                    0x53, 0xda, 0x91, 0x07, 0xf5, 0x98, 0x37, 0xe5, 0xbc, 0xb2, 0x99, 0x1b, 0x85,
                    0x98, 0x7c, 0x81, 0xe8, 0x91, 0x04,
                ],
            ),
        ];
        let edits = self.possible_mixins(DIRECTION)?;
        if self.linked_classes.contains_key(DIRECTION)
            || !edits.iter().all(|edit| {
                let name = edit.summary.mixin.as_str();
                REVIEWED
                    .iter()
                    .any(|(id, digest)| *id == name && self.launch_mixin_is(name, digest))
                    && self.mixin_plugin_edits_harmless(name)
            })
        {
            return None;
        }
        let descriptor = format!("L{DIRECTION};");
        FACES
            .iter()
            .all(|face| self.game_static_exact(DIRECTION, face, &descriptor))
            .then_some(FACES)
    }

    /// The `Direction` constants `Direction$Plane.<plane>.iterator()` walks, in order, or `None`
    /// when this launch may change them. The caller proves the receiver is that constant.
    ///
    /// javap `-c -p` of 26.3: the method is `Iterators.forArray(this.faces)`. `<clinit>` (0..54,
    /// 57..93) passes the constructor these arrays, `Direction` first (12..34, 69..76), and the
    /// constructor's `putfield` is the only store of the `private final` field. No method hands
    /// the array out. `Direction.<clinit>` never reads the plane, and stores its six constants
    /// before it runs anything else, so no element is `null` whichever class starts first.
    ///
    /// Any Mixin on the plane closes this, even one [`class_safe`] allows: an accessor alone
    /// could hand out the array for a mod to write. Each constant must also be the one 26.3
    /// declares ([`Self::game_static_exact`]).
    pub fn direction_plane_faces(&self, plane: &str) -> Option<&'static [&'static str]> {
        let faces: &'static [&'static str] = match plane {
            "HORIZONTAL" => &["NORTH", "EAST", "SOUTH", "WEST"],
            "VERTICAL" => &["UP", "DOWN"],
            _ => return None,
        };
        let descriptor = format!("L{DIRECTION};");
        (!self.entity_owner_hooked(DIRECTION_PLANE)
            && faces
                .iter()
                .all(|face| self.game_static_exact(DIRECTION, face, &descriptor)))
        .then_some(faces)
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
            "demo/HolderTypeHook.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.core.Holder$Reference$Type\")\n\
             public class HolderTypeHook {\n\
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
            "demo/IntProvidersCancel.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
             @Mixin(targets = \"net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders\")\n\
             public class IntProvidersCancel {\n\
               @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true)\n\
               private static void stop(CallbackInfo ci) {}\n\
             }\n",
        ),
        (
            "demo/IntProvidersDuck.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             @Mixin(targets = \"net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders\")\n\
             public class IntProvidersDuck implements Duck {\n\
               public Object decafDuck() { return null; }\n\
             }\n",
        ),
        (
            "demo/IntProvidersCreateKey.java",
            "package demo;\n\
             import org.spongepowered.asm.mixin.Mixin;\n\
             import net.minecraft.resources.ResourceKey;\n\
             @Mixin(targets = \"net.minecraft.world.level.storage.loot.providers.number.ints.ContextIntProviders\")\n\
             public class IntProvidersCreateKey {\n\
               private static ResourceKey createKey(String name) { return null; }\n\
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

    /// A slab takes the slab template only while no Mixin changes how `SlabBlock` acts or what a
    /// block keeps of its builder. A handler on another method of `Block` does neither.
    #[test]
    fn a_slab_template_follows_the_mixins_on_the_slab_class() {
        const BLOCK: &str = "net/minecraft/world/level/block/Block";
        const SLAB: &str = "net/minecraft/world/level/block/SlabBlock";
        const TYPE: &str = "net/minecraft/world/level/block/state/properties/SlabType";
        const WATER: &str = "net/minecraft/world/level/block/SimpleWaterloggedBlock";
        let handler = |name: &str, target: &str, method: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\")) private void edit(CallbackInfo ci) {{ }} }}"
                ),
            )
        };
        let cases = [
            ("SlabPlaced", SLAB, "getStateForPlacement", false),
            ("SlabMerged", SLAB, "canBeReplaced", false),
            ("SlabMade", SLAB, "<init>", false),
            ("SlabNamed", TYPE, "getSerializedName", false),
            ("SlabFilled", WATER, "placeLiquid", false),
            ("Slippery", BLOCK, "getFriction", false),
            ("Dropped", BLOCK, "playerDestroy", true),
        ];
        let mut sources: Vec<_> = cases
            .iter()
            .map(|(name, target, method, _)| handler(name, target, method))
            .collect();
        sources.push(mixin(
            "SlabOwn",
            &SLAB.replace('/', "."),
            "public class SlabOwn { @Unique private boolean own() { return true; } }",
        ));
        let Some(classes) = classes(&sources) else {
            return;
        };
        assert!(host(&classes, &[]).slab_class_exact());
        assert!(host(&classes, &[("demo/SlabOwn", SLAB)]).slab_class_exact());
        for (name, target, _, exact) in cases {
            let name = format!("demo/{name}");
            let host = host(&classes, &[(name.as_str(), target)]);
            assert_eq!(host.slab_class_exact(), exact, "{name}");
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.slab_class_exact());
    }

    /// A stair takes the stair template only while no Mixin changes how `StairBlock` acts or what
    /// a block keeps of its builder. Axiom's client handler on `mirror` is counted instead.
    #[test]
    fn a_stair_template_follows_the_mixins_on_the_stair_class() {
        const BLOCK: &str = "net/minecraft/world/level/block/Block";
        const STAIR: &str = "net/minecraft/world/level/block/StairBlock";
        const HALF: &str = "net/minecraft/world/level/block/state/properties/Half";
        const SHAPE: &str = "net/minecraft/world/level/block/state/properties/StairsShape";
        const WATER: &str = "net/minecraft/world/level/block/SimpleWaterloggedBlock";
        let handler = |name: &str, target: &str, methods: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = {methods}, at = @At(\"HEAD\")) private void edit(CallbackInfo ci) {{ }} }}"
                ),
            )
        };
        let cases = [
            ("StairPlaced", STAIR, "\"getStateForPlacement\"", false),
            ("StairCorner", STAIR, "\"updateShape\"", false),
            ("StairBlast", STAIR, "\"getExplosionResistance\"", false),
            ("StairMade", STAIR, "\"<init>\"", false),
            ("StairAny", STAIR, "\"mirror*\"", false),
            ("StairBoth", STAIR, "{\"mirror\", \"rotate\"}", false),
            ("StairMirror", STAIR, "\"mirror\"", true),
            ("HalfNamed", HALF, "\"getSerializedName\"", false),
            ("ShapeNamed", SHAPE, "\"getSerializedName\"", false),
            ("StairFilled", WATER, "\"placeLiquid\"", false),
            ("BaseBlast", BLOCK, "\"getExplosionResistance\"", false),
            ("StairDropped", BLOCK, "\"playerDestroy\"", true),
        ];
        let mut sources: Vec<_> = cases
            .iter()
            .map(|(name, target, methods, _)| handler(name, target, methods))
            .collect();
        sources.push(mixin(
            "StairOwn",
            &STAIR.replace('/', "."),
            "public class StairOwn { @Unique private boolean own() { return true; } }",
        ));
        let Some(classes) = classes(&sources) else {
            return;
        };
        let stair = Value::Host(crate::runtime::HostRef::new(
            crate::runtime::HostKind::JarObject,
            format!("{STAIR}#07"),
        ));
        assert!(host(&classes, &[]).stair_class_exact());
        let own = host(&classes, &[("demo/StairOwn", STAIR)]);
        assert!(own.stair_class_exact() && !own.stair_mirror_hooked(&stair));
        for (name, target, _, exact) in cases {
            let mixin = format!("demo/{name}");
            let host = host(&classes, &[(mixin.as_str(), target)]);
            assert_eq!(host.stair_class_exact(), exact, "{name}");
            if exact {
                assert_eq!(
                    host.stair_mirror_hooked(&stair),
                    name == "StairMirror",
                    "{name}"
                );
            }
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.stair_class_exact());
    }

    /// A wall takes the wall template only while no Mixin changes how `WallBlock` acts or what a
    /// block keeps of its builder. One that changes what another class answers `connectsTo` is
    /// counted on the declared wall.
    #[test]
    fn a_wall_template_follows_the_mixins_on_the_wall_class() {
        use crate::runtime::HostKind;
        use crate::runtime::hotspot_api::blocks::walls::{CONNECTIONS, TAG};
        const BLOCK: &str = "net/minecraft/world/level/block/Block";
        const WALL: &str = "net/minecraft/world/level/block/WallBlock";
        const GATE: &str = "net/minecraft/world/level/block/FenceGateBlock";
        const SIDE: &str = "net/minecraft/world/level/block/state/properties/WallSide";
        const WATER: &str = "net/minecraft/world/level/block/SimpleWaterloggedBlock";
        let handler = |name: &str, target: &str, method: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private void edit(CallbackInfo ci) {{ }} }}"
                ),
            )
        };
        // Whether the class is exact, and whether its connections are.
        let cases = [
            ("WallPlaced", WALL, "getStateForPlacement", false, true),
            ("WallJoined", WALL, "connectsTo", false, true),
            ("WallUpdated", WALL, "updateShape", false, true),
            ("WallShaped", WALL, "makeShapes", false, true),
            ("WallMade", WALL, "<init>", false, true),
            ("WallNamed", SIDE, "getSerializedName", false, true),
            ("WallFilled", WATER, "placeLiquid", false, true),
            ("WallSlippery", BLOCK, "getFriction", false, true),
            ("WallDropped", BLOCK, "playerDestroy", true, true),
            ("WallExcept", BLOCK, "isExceptionForConnection", true, false),
            ("WallGate", GATE, "connectsToDirection", true, false),
        ];
        let mut sources: Vec<_> = cases
            .iter()
            .map(|(name, target, method, ..)| handler(name, target, method))
            .collect();
        sources.push(mixin(
            "WallOwn",
            &WALL.replace('/', "."),
            "public class WallOwn { @Unique private boolean own() { return true; } }",
        ));
        let Some(classes) = classes(&sources) else {
            return;
        };
        let none = |_: &str| false;
        assert!(host(&classes, &[]).wall_class_exact(&none));
        assert!(host(&classes, &[("demo/WallOwn", WALL)]).wall_class_exact(&none));
        let wall = Value::Host(HostRef::new(HostKind::JarObject, format!("{WALL}#07")));
        for (name, target, _, exact, connections) in cases {
            let name = format!("demo/{name}");
            let host = host(&classes, &[(name.as_str(), target)]);
            assert_eq!(host.wall_class_exact(&none), exact, "{name}");
            let mut omissions = vec![TAG];
            omissions.extend((!connections).then_some(CONNECTIONS));
            assert_eq!(host.declared_wall_omissions(&wall), omissions, "{name}");
        }
        // A proof excuses the Mixin it names on the wall class, and no other.
        let shaped = |mixin: &str| mixin == "demo/WallShaped";
        for (mixins, exact) in [
            (&[("demo/WallShaped", WALL)][..], true),
            (
                &[("demo/WallShaped", WALL), ("demo/WallJoined", WALL)][..],
                false,
            ),
        ] {
            assert_eq!(host(&classes, mixins).wall_class_exact(&shaped), exact);
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.wall_class_exact(&|_| true));
    }

    /// ModernFix's wall shape cache leaves a wall its builder and its constructor, so the proof of
    /// its bytes (`walls.rs`) is all that `wall_class_exact` still needs.
    #[test]
    #[ignore = "requires the 26.3 ModernFix jar"]
    fn the_real_wall_shape_cache_needs_only_its_proof() {
        use std::io::Read as _;
        const WALL: &str = "net/minecraft/world/level/block/WallBlock";
        const CACHE: &str =
            "org/embeddedt/modernfix/common/mixin/perf/deduplicate_wall_shapes/WallBlockMixin";
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("modernfix-5.27.21-build.1.jar")).unwrap();
        let mut bytes = Vec::new();
        zip::ZipArchive::new(jar)
            .unwrap()
            .by_name(&format!("{CACHE}.class"))
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let classes = BTreeMap::from([(CACHE.to_owned(), ClassFile::parse(&bytes).unwrap())]);
        let host = host(&classes, &[(CACHE, WALL)]);
        assert!(host.pack_mixin_configs(WALL).is_empty());
        assert!(host.wall_class_exact(&|mixin| mixin == CACHE));
        assert!(!host.wall_class_exact(&|_| false));
    }

    /// The unresolved selectors a real pack has on `Player` and `PlayerList` (CreativeCore,
    /// EnhancedVisuals and e4mc), and on `Entity` (Cardinal Components), are read; anything less
    /// plain may still name the method.
    #[test]
    fn a_plain_unresolved_selector_names_only_its_own_method() {
        const LIST: &str = "net/minecraft/server/players/PlayerList";
        const DESC: &str = "(Lnet/minecraft/server/players/NameAndId;)Z";
        let runs = |role: Role, selector: Selector| {
            let member = MemberSummary {
                name: "handler".into(),
                descriptor: "()V".into(),
                access: 0,
                role,
                selectors: vec![selector],
                points: vec![],
                cancellable: false,
                effects: Default::default(),
            };
            may_run_in(&member, LIST, "isOp", DESC)
        };
        let raw = |raw: &str| {
            let selector = Selector::Unresolved(raw.into());
            runs(Role::Injector("Inject".into()), selector)
        };
        for elsewhere in [
            "Lnet/minecraft/server/players/PlayerList;placeNewPlayer(Lnet/minecraft/network/Connection;)V",
            "/^(canPlayerLogin|method_14586|checkCanJoin|m_6418_)$/",
            "/^<init>$/",
            "<init>*",
            // fabric-permission-api-v1's `CommandSourceStackMixin`: the last pattern decides.
            "/^with/ desc=/CommandSourceStack;$/",
            "/isOp/ desc=/CommandSourceStack;$/",
        ] {
            assert!(!raw(elsewhere), "{elsewhere}");
        }
        for maybe in [
            // Mixin keeps the last pattern's result, so another name does not save the method.
            "/^with/ desc=/Z$/",
            "desc=/CommandSourceStack;$/ /isOp/",
            "/^with/ desc=/CommandSourceStack;/",
            "/^with/ desc=/Command.*;$/",
            "/^with/ desc=/NameAndId;)Z$/",
            "/^with/ owner=/CommandSourceStack;$/",
            "*",
            "is*",
            "<init>*()V",
            "<clinit>*",
            "/^(canPlayerLogin|isOp)$/",
            "/^isOp$/",
            "/isOp/",
            "/^canPlayerLogin/",
            "/^canPlayerLogin|isOp$/",
            "/^(can.*)$/",
            "/^canPlayerLogin$/ desc=/Z$/",
            "Lnet/minecraft/server/players/PlayerList;isOp(Lnet/minecraft/server/players/NameAndId;)Z",
            "Lnet/minecraft/server/players/PlayerList;*",
            "La/B;canPlayerLogin()V",
            "@Desc target",
        ] {
            assert!(raw(maybe), "{maybe}");
        }
        let exact = |name: &str, descriptor: Option<&str>| Selector::Exact {
            name: name.into(),
            descriptor: descriptor.map(Into::into),
        };
        for role in [
            Role::Injector("Inject".into()),
            Role::Overwrite,
            Role::Merged,
        ] {
            assert!(runs(role.clone(), exact("isOp", None)));
            assert!(runs(role.clone(), exact("isOp", Some(DESC))));
            assert!(!runs(role.clone(), exact("isOp", Some("()Z"))));
            assert!(!runs(role, exact("op", None)));
        }
        assert!(!runs(Role::Shadow, exact("isOp", None)));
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
        let mut selection = Selection::build(&selected, Vec::new(), &lookup);
        selection.judge_graph(
            &crate::runtime::GraphPins::default(),
            &crate::runtime::GraphEvidence {
                configs: &[crate::runtime::MixinConfig::read(
                    "demo.mixins.json",
                    br#"{"package":"demo"}"#,
                )],
                refmaps: &BTreeMap::new(),
                bytes: &|_| None,
                certain: &|_, _| true,
                names: None,
            },
        );
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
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

    /// `Item.BY_BLOCK` keeps its map under code elsewhere in `Item` and a static initializer of
    /// the Mixin's own fields (AdventureZ), and under nothing that may store the field.
    #[test]
    fn a_static_final_field_is_kept_unless_its_store_may_change() {
        use crate::runtime::mixin_handlers::Effects;
        const ITEM: &str = "net/minecraft/world/item/Item";
        const MAP: &str = "Ljava/util/Map;";
        let kept = |role: Role, method: &str, writes: Option<&str>, mutable: bool, cut: bool| {
            let effects = Effects {
                writes: writes
                    .map(|name| FieldKey {
                        owner: Owner::Target,
                        name: name.to_owned(),
                        descriptor: MAP.to_owned(),
                    })
                    .into_iter()
                    .collect(),
                cut,
                ..Effects::default()
            };
            let summary = MixinSummary {
                mixin: "demo/M".into(),
                targets: vec![ITEM.to_owned()],
                interfaces: Vec::new(),
                added_fields: Vec::new(),
                mutable: mutable
                    .then(|| ("BY_BLOCK".to_owned(), MAP.to_owned()))
                    .into_iter()
                    .collect(),
                members: vec![MemberSummary {
                    name: "handler".into(),
                    descriptor: "()V".into(),
                    access: 0,
                    role,
                    selectors: vec![Selector::Exact {
                        name: method.to_owned(),
                        descriptor: None,
                    }],
                    points: vec![Point::Return],
                    cancellable: false,
                    effects,
                }],
                opaque: None,
            };
            let mixin = SelectedMixin {
                mod_id: "demo".into(),
                summary: Arc::new(summary),
                expressions: BTreeMap::new(),
                unique: BTreeSet::new(),
                statics_kept: BTreeMap::new(),
                property_code_kept: false,
                empty_mixin_chain: false,
                appends_pose: false,
                placement_read_kept: false,
                place_settings_kept: false,
                super_mixin: None,
                client_fields: None,
                main_argument_unread: BTreeSet::new(),
                late_client_injector: false,
                lazy_biome_codec: false,
                locked_pool_codec: false,
                initializers: Default::default(),
                separate_biome_codecs: false,
            };
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection {
                by_target: [(ITEM.to_owned(), vec![Arc::new(mixin)])].into(),
                ..Selection::default()
            })));
            host.game_static_final_kept(ITEM, "BY_BLOCK", MAP)
        };
        let inject = || Role::Injector("Inject".to_owned());
        let init = || Role::StaticInitializer;
        assert!(kept(inject(), "<init>", None, false, false));
        // A cut walk outside `<clinit>` cannot exclude a reflective/Unsafe store to the field.
        assert!(!kept(inject(), "appendHoverText", None, false, true));
        assert!(kept(init(), "<clinit>", Some("OWN"), false, false));
        assert!(!kept(init(), "<clinit>", Some("BY_BLOCK"), false, false));
        assert!(!kept(init(), "<clinit>", None, false, true));
        assert!(!kept(inject(), "<clinit>", None, false, false));
        assert!(!kept(inject(), "appendHoverText", None, true, false));
    }

    /// A field that is not final is given up for a store in any member the Mixin has, whatever
    /// method it runs in.
    #[test]
    fn a_plain_field_is_never_stored_unless_a_member_may_store_it() {
        use crate::runtime::mixin_handlers::Effects;
        const DROPS: &str = "Lnet/minecraft/resources/DependantName;";
        let kept = |role: Role, descriptor: &str, writes: Option<&str>, cut: bool| {
            let effects = Effects {
                writes: writes
                    .map(|name| FieldKey {
                        owner: Owner::Target,
                        name: name.to_owned(),
                        descriptor: DROPS.to_owned(),
                    })
                    .into_iter()
                    .collect(),
                cut,
                ..Effects::default()
            };
            let summary = MixinSummary {
                mixin: "demo/M".into(),
                targets: vec![PROPS.to_owned()],
                interfaces: Vec::new(),
                added_fields: Vec::new(),
                mutable: Vec::new(),
                members: vec![MemberSummary {
                    name: "member".into(),
                    descriptor: descriptor.into(),
                    access: 0,
                    role,
                    selectors: vec![Selector::Exact {
                        name: "drops".into(),
                        descriptor: None,
                    }],
                    points: vec![Point::Return],
                    cancellable: false,
                    effects,
                }],
                opaque: None,
            };
            let mixin = SelectedMixin {
                mod_id: "demo".into(),
                summary: Arc::new(summary),
                expressions: BTreeMap::new(),
                unique: BTreeSet::new(),
                statics_kept: BTreeMap::new(),
                property_code_kept: false,
                empty_mixin_chain: false,
                appends_pose: false,
                placement_read_kept: false,
                place_settings_kept: false,
                super_mixin: None,
                client_fields: None,
                main_argument_unread: BTreeSet::new(),
                late_client_injector: false,
                lazy_biome_codec: false,
                locked_pool_codec: false,
                initializers: Default::default(),
                separate_biome_codecs: false,
            };
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection {
                by_target: [(PROPS.to_owned(), vec![Arc::new(mixin)])].into(),
                ..Selection::default()
            })));
            host.game_field_never_stored(PROPS, "drops", DROPS)
        };
        let getter = format!("(){DROPS}");
        let setter = format!("({DROPS})V");
        assert!(kept(Role::Accessor, &getter, None, false));
        assert!(kept(Role::Merged, "()V", Some("own"), false));
        assert!(!kept(Role::Accessor, &setter, None, false));
        assert!(!kept(Role::Merged, "()V", Some("drops"), false));
        assert!(!kept(Role::Merged, "()V", None, true));
        let inject = Role::Injector("Inject".to_owned());
        assert!(!kept(inject, "()V", Some("drops"), false));
    }

    /// Which readable edits leave `EntityTypes` fields distinct and prove the bootstrap ran. The
    /// accepted rows are the shapes the pinned 198 pack selects. On the real 26.3 classes a
    /// replaced `Registry.register` result, a merged `equals` and a skipped bootstrap body each
    /// make `Set.of(TADPOLE, FROG)` or the field read throw. The other refused shapes remove a
    /// step of the proof. A shared `build` result alone made the bootstrap itself fail. Each side
    /// gives the same answer, with its own `Main`, once its entrypoints run.
    #[test]
    fn entity_constants_follow_the_value_and_the_bootstrap_not_the_mod() {
        use crate::runtime::mixin_handlers::Effects;
        const TYPE: &str = "net/minecraft/world/entity/EntityType";
        const BUILDER: &str = "net/minecraft/world/entity/EntityType$Builder";
        const REGISTRY: &str = "net/minecraft/core/Registry";
        const BOOTSTRAP: &str = "net/minecraft/server/Bootstrap";
        const MAIN: &str = "net/minecraft/server/Main";
        let invoke = |target: &str| Point::Invoke(Some(target.to_owned()));
        let injector = |kind: &str| Role::Injector(kind.to_owned());
        let ready_on = |client: bool,
                        target: &str,
                        role: Role,
                        method: &str,
                        point: Point,
                        cancellable: bool,
                        effects: Effects| {
            let accessor = role == Role::Accessor;
            let named = matches!(role, Role::Merged | Role::Overwrite);
            let summary = MixinSummary {
                mixin: "demo/M".into(),
                targets: vec![target.to_owned()],
                interfaces: Vec::new(),
                added_fields: Vec::new(),
                mutable: Vec::new(),
                members: vec![MemberSummary {
                    name: if named { method } else { "handler" }.to_owned(),
                    descriptor: if accessor { "(Z)V" } else { "()V" }.to_owned(),
                    access: 0,
                    role,
                    selectors: vec![Selector::Exact {
                        name: method.to_owned(),
                        descriptor: None,
                    }],
                    points: vec![point],
                    cancellable,
                    effects,
                }],
                opaque: None,
            };
            let mixin = SelectedMixin {
                mod_id: "demo".into(),
                summary: Arc::new(summary),
                expressions: BTreeMap::new(),
                unique: BTreeSet::new(),
                statics_kept: BTreeMap::new(),
                property_code_kept: false,
                empty_mixin_chain: false,
                appends_pose: false,
                placement_read_kept: false,
                place_settings_kept: false,
                super_mixin: None,
                client_fields: None,
                main_argument_unread: BTreeSet::new(),
                late_client_injector: false,
                lazy_biome_codec: false,
                locked_pool_codec: false,
                initializers: Default::default(),
                separate_biome_codecs: false,
            };
            let selection = Selection {
                by_target: [(target.to_owned(), vec![Arc::new(mixin)])].into(),
                bootstrap_once: true,
                ..Selection::default()
            };
            let side = if client { "CLIENT" } else { "SERVER" };
            let mut host = StdHost::new().with_environment_type(side);
            // Not certain on purpose: the rule holds whether or not the Mixin was applied.
            let row = format!("demo/M\t0\t{target}");
            host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[row]).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            if client {
                // Before the client's first entrypoint its bootstrap may not have run.
                assert!(!host.entity_constants_ready(), "{target}");
                host.begin_client_entrypoints();
            }
            host.entity_constants_ready()
        };
        let ready = |target: &str,
                     role: Role,
                     method: &str,
                     point: Point,
                     cancellable: bool,
                     effects: Effects| {
            let [server, client] = [false, true].map(|client| {
                let target = if client && target == MAIN {
                    CLIENT_MAIN
                } else {
                    target
                };
                let (role, point, effects) = (role.clone(), point.clone(), effects.clone());
                ready_on(client, target, role, method, point, cancellable, effects)
            });
            assert_eq!(server, client, "{target} {role:?} {method}");
            server
        };
        let fetch = "Lnet/minecraft/util/Util;fetchChoiceType(Lcom/mojang/datafixers/DSL$TypeReference;Ljava/lang/String;)Lcom/mojang/datafixers/types/Type;";
        let freeze = "Lnet/minecraft/core/registries/BuiltInRegistries;bootStrap()V";
        let access = "Lnet/minecraft/world/level/storage/LevelStorageSource;validateAndCreateAccess(Ljava/lang/String;)Lnet/minecraft/world/level/storage/LevelStorageSource$LevelStorageAccess;";
        let flag = || Point::Field(Some(format!("L{BOOTSTRAP};isBootstrapped:Z")));
        for (target, kind, method, point, cancellable) in [
            (BUILDER, "Inject", "build", Point::Return, false),
            (BUILDER, "WrapOperation", "build", invoke(fetch), false),
            (TYPE, "Inject", "onlyOpCanSetNbt", Point::Head, true),
            (BOOTSTRAP, "Inject", "bootStrap", Point::Head, false),
            (BOOTSTRAP, "Inject", "bootStrap", flag(), false),
            (BOOTSTRAP, "Redirect", "bootStrap", invoke(freeze), false),
            (MAIN, "Inject", "main", Point::Other("NEW".into()), true),
            (MAIN, "ModifyExpressionValue", "main", invoke(access), false),
        ] {
            assert!(
                ready(
                    target,
                    injector(kind),
                    method,
                    point,
                    cancellable,
                    Effects::default()
                ),
                "{target} {kind} {method}"
            );
        }
        let start = format!("L{BOOTSTRAP};bootStrap()V");
        let player = Point::Field(Some(
            "Lnet/minecraft/world/entity/EntityTypes;PLAYER:Lnet/minecraft/world/entity/EntityType;"
                .into(),
        ));
        for (target, role, method, point, cancellable) in [
            // The field's object is no longer known to be this call's allocation.
            (BUILDER, injector("Inject"), "build", Point::Return, true),
            (
                BUILDER,
                injector("ModifyReturnValue"),
                "build",
                Point::Return,
                false,
            ),
            (BUILDER, injector("WrapMethod"), "build", Point::Head, false),
            (
                BUILDER,
                injector("Redirect"),
                "build",
                Point::Invoke(None),
                false,
            ),
            (BUILDER, Role::Overwrite, "build", Point::Head, false),
            // The registry holds two entries, and both fields hold the first product.
            (
                REGISTRY,
                injector("ModifyReturnValue"),
                "register",
                Point::Return,
                false,
            ),
            // Two references that are equal: Set.of(TADPOLE, FROG) throws.
            (TYPE, Role::Merged, "equals", Point::Head, false),
            (TYPE, Role::Merged, "hashCode", Point::Head, false),
            // The body, or its read of EntityTypes, is skipped.
            (
                BOOTSTRAP,
                injector("Inject"),
                "bootStrap",
                Point::Head,
                true,
            ),
            (BOOTSTRAP, injector("Redirect"), "bootStrap", player, false),
            (BOOTSTRAP, Role::Overwrite, "bootStrap", Point::Head, false),
            (
                BOOTSTRAP,
                Role::Accessor,
                "isBootstrapped",
                Point::Head,
                false,
            ),
            (
                MAIN,
                injector("WrapOperation"),
                "main",
                invoke(&start),
                false,
            ),
            (MAIN, injector("WrapMethod"), "main", Point::Head, false),
        ] {
            let name = format!("{target} {role:?} {method}");
            assert!(
                !ready(target, role, method, point, cancellable, Effects::default()),
                "{name}"
            );
        }
        let writes = Effects {
            writes: [FieldKey {
                owner: Owner::Target,
                name: "isBootstrapped".into(),
                descriptor: "Z".into(),
            }]
            .into(),
            ..Effects::default()
        };
        let head = injector("Inject");
        assert!(!ready(
            BOOTSTRAP,
            head,
            "bootStrap",
            Point::Head,
            false,
            writes
        ));

        // Each side reads its own `Main`. The other one never runs.
        for (client, target, holds) in [
            (true, CLIENT_MAIN, false),
            (true, MAIN, true),
            (false, MAIN, false),
            (false, CLIENT_MAIN, true),
        ] {
            let (redirect, call) = (injector("Redirect"), invoke(&start));
            let none = Effects::default();
            assert_eq!(
                ready_on(client, target, redirect, "main", call, false, none),
                holds,
                "client {client}: {target}"
            );
        }
    }

    /// The first rows are the shapes of the pack's own four Mixins on `DispenserBlock` and three
    /// on `Bootstrap`. Each of the others can lose a step of the brush's registration.
    #[test]
    fn dispenser_registrations_survive_only_edits_that_keep_every_step() {
        const DISPENSER: &str = "net/minecraft/world/level/block/DispenserBlock";
        const BOOTSTRAP: &str = "net/minecraft/server/Bootstrap";
        const ITEM: &str = "net/minecraft/world/item/Item";
        let kept = |target: &str, role: Role, method: &str, point: Point, cancellable: bool| {
            let named = matches!(role, Role::Merged | Role::Overwrite);
            let summary = MixinSummary {
                mixin: "demo/M".into(),
                targets: vec![target.to_owned()],
                interfaces: Vec::new(),
                added_fields: Vec::new(),
                mutable: Vec::new(),
                members: vec![MemberSummary {
                    name: if named { method } else { "handler" }.to_owned(),
                    descriptor: "()V".to_owned(),
                    access: 0,
                    role,
                    selectors: vec![Selector::Exact {
                        name: method.to_owned(),
                        descriptor: None,
                    }],
                    points: vec![point],
                    cancellable,
                    effects: crate::runtime::mixin_handlers::Effects::default(),
                }],
                opaque: None,
            };
            let mixin = SelectedMixin {
                mod_id: "demo".into(),
                summary: Arc::new(summary),
                expressions: BTreeMap::new(),
                unique: BTreeSet::new(),
                statics_kept: BTreeMap::new(),
                property_code_kept: false,
                empty_mixin_chain: false,
                appends_pose: false,
                placement_read_kept: false,
                place_settings_kept: false,
                super_mixin: None,
                client_fields: None,
                main_argument_unread: BTreeSet::new(),
                late_client_injector: false,
                lazy_biome_codec: false,
                locked_pool_codec: false,
                initializers: Default::default(),
                separate_biome_codecs: false,
            };
            let selection = Selection {
                by_target: [(target.to_owned(), vec![Arc::new(mixin)])].into(),
                ..Selection::default()
            };
            let mut host = StdHost::new();
            let row = format!("demo/M\t0\t{target}");
            host.set_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[row]).unwrap());
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            host.dispenser_registrations_kept()
        };
        let injector = |kind: &str| Role::Injector(kind.to_owned());
        let invoke = |target: &str| Point::Invoke(Some(target.to_owned()));
        let signal =
            "Lnet/minecraft/world/level/Level;hasNeighborSignal(Lnet/minecraft/core/BlockPos;)Z";
        let method = "Lnet/minecraft/world/level/block/DispenserBlock;getDispenseMethod(Lnet/minecraft/world/level/Level;Lnet/minecraft/world/item/ItemStack;)Lnet/minecraft/core/dispenser/DispenseItemBehavior;";
        let freeze = "Lnet/minecraft/core/registries/BuiltInRegistries;bootStrap()V";
        for (target, kind, name, point, cancellable) in [
            (DISPENSER, "Inject", "getDispenseMethod", Point::Head, true),
            (
                DISPENSER,
                "Redirect",
                "neighborChanged",
                invoke(signal),
                false,
            ),
            (DISPENSER, "Inject", "dispenseFrom", invoke(method), true),
            (
                DISPENSER,
                "ModifyVariable",
                "dispenseFrom",
                invoke(method),
                false,
            ),
            (BOOTSTRAP, "Inject", "bootStrap", Point::Head, false),
            (BOOTSTRAP, "Inject", "bootStrap", Point::Tail, false),
            (BOOTSTRAP, "Redirect", "bootStrap", invoke(freeze), false),
            (ITEM, "Inject", "use", Point::Head, true),
        ] {
            assert!(
                kept(target, injector(kind), name, point, cancellable),
                "{target} {kind} {name}"
            );
        }
        let put = "Ljava/util/Map;put(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        let as_item = "Lnet/minecraft/world/level/ItemLike;asItem()Lnet/minecraft/world/item/Item;";
        let start = "Lnet/minecraft/core/dispenser/DispenseItemBehavior;bootStrap()V";
        for (target, role, name, point, cancellable) in [
            (
                DISPENSER,
                injector("Inject"),
                "registerBehavior",
                Point::Head,
                true,
            ),
            (
                DISPENSER,
                injector("Redirect"),
                "registerBehavior",
                invoke(put),
                false,
            ),
            (
                DISPENSER,
                injector("Redirect"),
                "registerBehavior",
                invoke(as_item),
                false,
            ),
            (
                DISPENSER,
                Role::Overwrite,
                "registerBehavior",
                Point::Head,
                false,
            ),
            (
                DISPENSER,
                Role::StaticInitializer,
                CLINIT,
                Point::Head,
                false,
            ),
            (
                DISPENSER,
                Role::Accessor,
                "DISPENSER_REGISTRY",
                Point::Head,
                false,
            ),
            (
                BOOTSTRAP,
                injector("Redirect"),
                "bootStrap",
                invoke(start),
                false,
            ),
            (
                BOOTSTRAP,
                injector("Inject"),
                "bootStrap",
                Point::Head,
                true,
            ),
            (ITEM, Role::Overwrite, "asItem", Point::Head, false),
            (
                ITEM,
                injector("ModifyReturnValue"),
                "asItem",
                Point::Return,
                false,
            ),
        ] {
            let row = format!("{target} {role:?} {name}");
            assert!(!kept(target, role, name, point, cancellable), "{row}");
        }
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

    /// Each plain vanilla door is `register(BlockItemIds.X_DOOR, lambda, of()...)`, its lambda
    /// `new DoorBlock(BlockSetType.X, p)`, and a wooden one's map color its planks' (javap).
    #[test]
    fn door_field_facts_follow_the_clinit_dataflow() {
        for wood in [
            "OAK", "SPRUCE", "BIRCH", "JUNGLE", "ACACIA", "CHERRY", "DARK_OAK", "PALE_OAK",
            "MANGROVE", "POPLAR", "BAMBOO", "CRIMSON", "WARPED", "IRON",
        ] {
            let fact = fact(BLOCKS, &format!("{wood}_DOOR")).unwrap_or_else(|| panic!("{wood}"));
            // `<clinit>`, `register` and the door's own lambda.
            assert_eq!(fact.producers.len(), 3, "{wood}");
            let reads = |owner: &str, name: &str| {
                fact.reads
                    .iter()
                    .any(|(o, n, _)| o.ends_with(owner) && n == name)
            };
            assert!(reads("/BlockSetType", wood));
            assert!(reads("/BlockItemIds", &format!("{wood}_DOOR")));
            assert_eq!(
                reads("/Blocks", &format!("{wood}_PLANKS")),
                wood != "IRON",
                "{wood}"
            );
            assert!(!reads("/BlockItemIds", "RAW_COPPER_BLOCK"));
            assert!(
                fact.calls
                    .iter()
                    .any(|(owner, name, _)| owner.ends_with("/DoorBlock") && name == "<init>")
            );
        }
    }

    /// Each mineral a copy may read is one `register` call that reads its own id (javap), and has
    /// no fact of its own for the static field.
    #[test]
    fn mineral_copy_facts_follow_the_clinit_dataflow() {
        for (field, class) in [
            ("STONE", "Block"),
            ("GRANITE", "Block"),
            ("DIORITE", "Block"),
            ("ANDESITE", "Block"),
            ("SANDSTONE", "Block"),
            ("NETHERRACK", "NetherrackBlock"),
            ("BASALT", "RotatedPillarBlock"),
            ("NETHER_BRICKS", "Block"),
            ("END_STONE", "Block"),
            ("QUARTZ_BLOCK", "Block"),
            ("PRISMARINE", "Block"),
            ("DARK_PRISMARINE", "Block"),
            ("RED_SANDSTONE", "Block"),
            ("PURPUR_BLOCK", "Block"),
            ("BLACKSTONE", "Block"),
            ("TUFF", "Block"),
            ("CALCITE", "Block"),
            ("DEEPSLATE", "RotatedPillarBlock"),
        ] {
            assert!(fact(BLOCKS, field).is_none(), "{field}");
            let fact = copied_block_fact(BLOCKS, field).unwrap_or_else(|| panic!("{field}"));
            assert_eq!(fact.producers.len(), 2, "{field}");
            let ids: Vec<&str> = fact
                .reads
                .iter()
                .filter(|(owner, ..)| owner == "net/minecraft/references/BlockItemIds")
                .map(|(_, name, _)| &**name)
                .collect();
            assert_eq!(ids, [field]);
            let class = format!("net/minecraft/world/level/block/{class}");
            assert!(
                fact.calls
                    .iter()
                    .any(|(owner, name, _)| *owner == class && name == "<init>"),
                "{field}"
            );
        }
        assert!(copied_block_fact(BLOCKS, "COBBLESTONE").is_none());
    }

    /// `Minecraft.getInstance()` stands under the shapes the pinned 198 pack selects (a
    /// constructor wildcard, a redirect in the constructor, an unrelated setter) and under
    /// nothing that may change the method, the field or what the selection knows.
    #[test]
    fn the_client_instance_follows_what_its_mixins_name() {
        const REDIRECT: (&str, &str) = (
            "org/spongepowered/asm/mixin/injection/Redirect.java",
            "package org.spongepowered.asm.mixin.injection; public @interface Redirect { String[] method() default {}; At at(); }",
        );
        let own = |path: &str, body: &str| (path.to_owned(), body.to_owned());
        let mixin = |name: &str, body: &str| {
            own(
                &format!("demo/{name}.java"),
                &format!(
                    "package demo;\n\
                     import net.minecraft.client.Minecraft;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.Accessor;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(targets = \"net.minecraft.client.Minecraft\")\n\
                     public abstract class {name} {{ {body} }}\n"
                ),
            )
        };
        let redirect = |name: &str, point: &str| {
            mixin(
                name,
                &format!(
                    "@Redirect(method = \"<init>\", at = @At({point})) \
                     private Object swap(Object o) {{ return o; }}"
                ),
            )
        };
        let qualified = |id: &str, target: &str| {
            mixin(
                id,
                &format!(
                    "@Inject(method = \"{target}\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{}}"
                ),
            )
        };
        let kept = [
            qualified(
                "Disconnect",
                "Lnet/minecraft/client/Minecraft;disconnect(Lnet/minecraft/client/gui/screens/Screen;ZZ)V",
            ),
            mixin(
                "LoadFinished",
                "@Redirect(method = \"Lnet/minecraft/client/Minecraft;onGameLoadFinished(Lnet/minecraft/client/GameLoadCookie;)V\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Runnable;run()V\")) private void run(Runnable task) {}",
            ),
            qualified(
                "WindowOnly",
                "Lnet/minecraft/client/Minecraft;getWindow()Lcom/mojang/blaze3d/platform/Window;",
            ),
            mixin(
                "CtorWildcard",
                "@Inject(method = \"<init>*\", at = @At(\"RETURN\")) private void end(CallbackInfo ci) {}",
            ),
            redirect("CtorCall", "value = \"INVOKE\", target = \"La/B;c()La/B;\""),
            redirect(
                "CtorField",
                "value = \"FIELD\", target = \"Lnet/minecraft/client/Minecraft;user:La/B;\"",
            ),
            mixin(
                "OtherSetter",
                "@Accessor(\"user\") abstract void setUser(Object o);",
            ),
            mixin(
                "OwnField",
                "private int instance;  int next() { return ++instance; }",
            ),
        ];
        let changed = [
            qualified(
                "QualifiedGetter",
                "Lnet/minecraft/client/Minecraft;getInstance()Lnet/minecraft/client/Minecraft;",
            ),
            qualified("OtherOwner", "Lother/Owner;disconnect()V"),
            qualified("Partial", "Lnet/minecraft/client/Minecraft;disconnect("),
            qualified("Pattern", "Lnet/minecraft/client/Minecraft;get*()V"),
            mixin(
                "Mixed",
                "@Inject(method = {\"Lnet/minecraft/client/Minecraft;disconnect()V\", \"getInstance\"}, at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {}",
            ),
            mixin(
                "Method",
                "@Inject(method = \"getInstance\", at = @At(\"HEAD\")) private static void head(CallbackInfo ci) {}",
            ),
            mixin(
                "AnyMethod",
                "@Inject(method = \"get*\", at = @At(\"HEAD\")) private static void head(CallbackInfo ci) {}",
            ),
            mixin(
                "Replaced",
                "public static Minecraft getInstance() { return null; }",
            ),
            mixin(
                "Store",
                "@Shadow private static Minecraft instance; \
                 @Inject(method = \"tick\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) { instance = null; }",
            ),
            mixin(
                "NestedStore",
                "@Shadow static Minecraft instance; \
                 static class Inner { static void drop() { instance = null; } } \
                 @Inject(method = \"tick\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) { Inner.drop(); }",
            ),
            mixin(
                "Setter",
                "@Accessor(\"instance\") static void set(Minecraft m) { throw new AssertionError(); }",
            ),
            mixin(
                "Reflect",
                "@Inject(method = \"tick\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) throws Exception \
                 { Minecraft.class.getDeclaredField(\"instance\"); }",
            ),
            redirect(
                "CtorStore",
                "value = \"FIELD\", target = \"Lnet/minecraft/client/Minecraft;instance:Lnet/minecraft/client/Minecraft;\"",
            ),
            redirect("CtorAnyField", "\"FIELD\""),
        ];
        let mut extra = vec![
            own(REDIRECT.0, REDIRECT.1),
            own(
                "net/minecraft/client/Minecraft.java",
                "package net.minecraft.client; public class Minecraft {}",
            ),
        ];
        extra.extend(kept.iter().chain(&changed).cloned());
        let Some(classes) = classes(&extra) else {
            return;
        };
        let decided = |name: &str, readable: bool, installed: bool| {
            let mixin = format!("demo/{name}");
            let lookup = |class: &str| {
                classes
                    .get(class)
                    .filter(|_| readable || !class.starts_with("demo/"))
            };
            let selected = [(mixin.clone(), [MINECRAFT_CLASS.to_owned()].into())].into();
            let mut host = StdHost::new();
            host.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t0\t{MINECRAFT_CLASS}")])
                    .unwrap(),
            );
            host.install_game_mixins(if installed {
                GameMixins::Selected(Arc::new(Selection::build(&selected, Vec::new(), &lookup)))
            } else {
                GameMixins::Pending
            });
            assert!(
                !host.client_instance_exact(),
                "{name} before the entrypoints"
            );
            host.begin_client_entrypoints();
            host.client_instance_exact()
        };
        // The same rules for a getter and its field.
        let getter = |name: &str| {
            let mixin = format!("demo/{name}");
            let selected = [(mixin.clone(), [MINECRAFT_CLASS.to_owned()].into())].into();
            let mut host = StdHost::new();
            host.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t0\t{MINECRAFT_CLASS}")])
                    .unwrap(),
            );
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
                &selected,
                Vec::new(),
                &|class| classes.get(class),
            ))));
            host.client_method_kept("getWindow")
                && host.client_field_unstored("window", "Lcom/mojang/blaze3d/platform/Window;")
        };
        assert!(getter("CtorWildcard") && getter("Method") && getter("Store"));
        // `get*` may select `getWindow`.
        assert!(getter("Disconnect") && getter("LoadFinished"));
        assert!(!getter("WindowOnly"));
        assert!(!getter("AnyMethod"));
        let name = |path: &str| path["demo/".len()..path.len() - ".java".len()].to_owned();
        for (path, _) in &kept {
            assert!(decided(&name(path), true, true), "{path}");
        }
        for (path, _) in &changed {
            assert!(!decided(&name(path), true, true), "{path}");
        }
        // An unread Mixin, and a selection not read yet, may do anything.
        assert!(!decided("OwnField", false, true));
        assert!(!decided("OwnField", true, false));
    }

    /// An annotation nothing here knows may make an injector of a method, and adds nothing else.
    /// Each member below makes its gate refuse without one, by a role that is not an injector's,
    /// and must do so with one. A helper that only the annotation can make an injector of is
    /// refused with it alone.
    #[test]
    fn an_unknown_annotation_leaves_a_members_own_role_to_every_gate() {
        const HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
        const TYPE: &str = "net/minecraft/world/entity/EntityType";
        const ITEM: &str = "net/minecraft/world/item/Item";
        const EGG: &str = "net/minecraft/world/item/SpawnEggItem";
        const WINDOW: &str = "Lcom/mojang/blaze3d/platform/Window;";
        const TEXT: &str = "Ljava/lang/String;";
        type Gate = fn(&StdHost) -> bool;
        let final_kept: Gate = |host| host.game_final_field_kept(ITEM, "descriptionId", TEXT);
        let untouched: Gate = |host| host.game_field_untouched(ITEM, "descriptionId", TEXT);
        let static_kept: Gate = |host| host.game_static_final_kept(ITEM, "CODEC", "Lx/Codec;");
        let to_string: Gate =
            |host| host.game_method_untouched(ITEM, "toString", "()Ljava/lang/String;", &|_| false);
        let inherited: Gate = |host| host.game_item_overrides_nothing(EGG);
        let left: Gate = |host| host.game_initializers_leave(ITEM, "descriptionId", TEXT);
        let products: Gate = StdHost::entity_products_distinct;
        let window: Gate = |host| host.client_field_unstored("window", WINDOW);
        let arrays: Gate = |host| match host.game_mixins() {
            GameMixins::Selected(selection) => selection.array_accessors().is_empty(),
            _ => panic!("no selection"),
        };
        let set = "@Accessor(\"descriptionId\") abstract void demo$set(String id);";
        let open = "@Mutable @Accessor(\"descriptionId\") abstract void demo$set(String id);";
        // Whether the member is refused without the annotation, and with it.
        let cases: [(&str, Gate, &str, bool, bool); 18] = [
            (ITEM, final_kept, set, true, true),
            (ITEM, final_kept, open, true, true),
            (ITEM, untouched, set, true, true),
            (ITEM, untouched, open, true, true),
            (
                ITEM,
                static_kept,
                "@Mutable @Accessor(\"CODEC\") static void demo$set(Object codec) {}",
                true,
                true,
            ),
            (
                ITEM,
                to_string,
                "@Overwrite public String toString() { return null; }",
                true,
                true,
            ),
            (
                EGG,
                inherited,
                "@Overwrite public String toString() { return null; }",
                true,
                true,
            ),
            (
                EGG,
                inherited,
                "@Accessor(\"requiredFeatures\") abstract Object requiredFeatures();",
                true,
                true,
            ),
            (
                TYPE,
                products,
                "@Overwrite public boolean equals(Object other) { return true; }",
                true,
                true,
            ),
            (
                TYPE,
                products,
                "public int hashCode() { return 1; }",
                true,
                true,
            ),
            (
                MINECRAFT_CLASS,
                window,
                "@Accessor(\"window\") abstract void demo$set(com.mojang.blaze3d.platform.Window window);",
                true,
                true,
            ),
            (
                HOLDER,
                arrays,
                "@Accessor(\"propertyKeys\") abstract net.minecraft.world.level.block.state.properties.Property[] demo$keys();",
                true,
                true,
            ),
            (
                ITEM,
                to_string,
                "private void demo$helper() {}",
                false,
                true,
            ),
            (
                ITEM,
                static_kept,
                "private void demo$helper() {}",
                false,
                true,
            ),
            (
                MINECRAFT_CLASS,
                window,
                "private void demo$helper() {}",
                false,
                true,
            ),
            // No injector takes `final` off, stores before the constructor's own code or gives the
            // class a method.
            (
                ITEM,
                final_kept,
                "private void demo$helper() {}",
                false,
                false,
            ),
            (ITEM, left, "private void demo$helper() {}", false, false),
            (
                EGG,
                inherited,
                "private void demo$helper() {}",
                false,
                false,
            ),
        ];
        let mut sources = vec![
            (
                "other/Tag.java".to_owned(),
                "package other; import java.lang.annotation.*; \
                 @Retention(RetentionPolicy.RUNTIME) public @interface Tag {}"
                    .to_owned(),
            ),
            (
                "com/mojang/blaze3d/platform/Window.java".to_owned(),
                "package com.mojang.blaze3d.platform; public class Window {}".to_owned(),
            ),
            (
                "net/minecraft/world/level/block/state/properties/Property.java".to_owned(),
                "package net.minecraft.world.level.block.state.properties; public class Property {}"
                    .to_owned(),
            ),
        ];
        for (at, (target, _, member, _, _)) in cases.iter().enumerate() {
            for (kind, tag) in [("Plain", ""), ("Tagged", "@other.Tag ")] {
                sources.push(mixin(
                    &format!("{kind}{at}"),
                    &target.replace('/', "."),
                    &format!("public abstract class {kind}{at} {{ {tag}{member} }}"),
                ));
            }
        }
        let Some(classes) = classes(&sources) else {
            return;
        };
        let mut wrong = Vec::new();
        for (at, (target, gate, member, plain, tagged)) in cases.into_iter().enumerate() {
            for (kind, refused) in [("Plain", plain), ("Tagged", tagged)] {
                let name = format!("demo/{kind}{at}");
                let mut host = host(&classes, &[(&name, target)]);
                host.set_launch_mixin_decisions(
                    crate::runtime::LaunchMixinDecisions::parse(&[format!("{name}\t0\t{target}")]).unwrap(),
                );
                host.begin_client_entrypoints();
                if gate(&host) == refused {
                    wrong.push(format!("{at} {kind} {target}: {member}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// An option's constructor and value stand under the accessors real packs select (C2ME's
    /// setters of `values` and `codec`, Sodium's and YACL's getters) and under nothing that may
    /// change them.
    #[test]
    fn the_option_model_follows_what_its_mixins_name() {
        use crate::runtime::client_surface::{OPTION_ENUM, OPTION_INSTANCE};
        let mixin = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.Accessor;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(targets = \"net.minecraft.client.OptionInstance\")\n\
                     public abstract class {name} {{ {body} }}\n"
                ),
            )
        };
        let inject = |name: &str, method: &str| {
            mixin(
                name,
                &format!(
                    "@Inject(method = \"{method}\", at = @At(\"HEAD\")) \
                     private void hook(CallbackInfo ci) {{}}"
                ),
            )
        };
        let kept = [
            mixin(
                "OtherSetters",
                "@Mutable @Accessor(\"values\") abstract void setValues(Object o); \
                 @Mutable @Accessor(\"codec\") abstract void setCodec(Object o);",
            ),
            mixin("Getter", "@Accessor(\"value\") abstract Object raw();"),
            inject("Elsewhere", "createButton"),
        ];
        let changed = [
            mixin(
                "ValueSetter",
                "@Accessor(\"value\") abstract void setRaw(Object o);",
            ),
            mixin(
                "ValueStore",
                "@Shadow private Object value; \
                 @Inject(method = \"createButton\", at = @At(\"HEAD\")) \
                 private void hook(CallbackInfo ci) { value = null; }",
            ),
            mixin(
                "ValuesConstant",
                "@Mutable @Accessor(\"BOOLEAN_VALUES\") \
                 static void set(Object o) { throw new AssertionError(); }",
            ),
            inject("Constructor", "<init>"),
            inject("Tooltip", "noTooltip"),
            inject("Initializer", "<clinit>"),
        ];
        let extra: Vec<_> = kept.iter().chain(&changed).cloned().collect();
        let Some(classes) = classes(&extra) else {
            return;
        };
        let host = |name: &str, target: &str, readable: bool| {
            let mixin = format!("demo/{name}");
            let lookup = |class: &str| {
                classes
                    .get(class)
                    .filter(|_| readable || !class.starts_with("demo/"))
            };
            let selected = [(mixin.clone(), [target.to_owned()].into())].into();
            let mut host = StdHost::new();
            host.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t0\t{target}")]).unwrap(),
            );
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
                &selected,
                Vec::new(),
                &lookup,
            ))));
            host
        };
        let name = |path: &str| path["demo/".len()..path.len() - ".java".len()].to_owned();
        for (path, _) in &kept {
            let host = host(&name(path), OPTION_INSTANCE, true);
            assert!(host.option_model_exact(), "{path}");
        }
        for (path, _) in &changed {
            let host = host(&name(path), OPTION_INSTANCE, true);
            assert!(!host.option_model_exact(), "{path}");
        }
        // An unread Mixin, any Mixin on the value set's record, a late or pending selection.
        assert!(!host("Getter", OPTION_INSTANCE, false).option_model_exact());
        assert!(!host("Elsewhere", OPTION_ENUM, true).option_model_exact());
        let mut late = host("Getter", OPTION_INSTANCE, true);
        late.note_late_selection();
        assert!(!late.option_model_exact());
        let mut pending = host("Getter", OPTION_INSTANCE, true);
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.option_model_exact());
    }

    /// A submitted task waits for the first `runTick` under Mixins that only add code around the
    /// queue, and under none that may change the queue, its thread or its one drain.
    #[test]
    fn the_client_task_queue_follows_what_its_mixins_name() {
        const REDIRECT: (&str, &str) = (
            "org/spongepowered/asm/mixin/injection/Redirect.java",
            "package org.spongepowered.asm.mixin.injection; \
             import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) \
             public @interface Redirect { String[] method() default {}; At at(); }",
        );
        let on = |target: &str, name: &str, body: &str| {
            let source = format!(
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(targets = \"{}\")\n\
                 public abstract class {name} {{ {body} }}\n",
                target.replace('/', ".")
            );
            (target.to_owned(), (format!("demo/{name}.java"), source))
        };
        let inject = |target: &str, name: &str, method: &str| {
            on(
                target,
                name,
                &format!(
                    "@Inject(method = \"{method}\", at = @At(\"HEAD\")) \
                     private void hook(CallbackInfo ci) {{}}"
                ),
            )
        };
        let redirect = |name: &str, target: &str| {
            on(
                MINECRAFT_CLASS,
                name,
                &format!(
                    "@Redirect(method = \"runTick\", at = @At(value = \"INVOKE\", \
                     target = \"{target}\")) private void swap(Object o) {{}}"
                ),
            )
        };
        let [reentrant, queue] = CLIENT_TASK_LOOPS;
        let kept = [
            inject(MINECRAFT_CLASS, "TaskTick", "runTick"),
            inject(queue, "TaskCrash", "delayCrash"),
            inject(MINECRAFT_CLASS, "TaskGetter", "getUser"),
            redirect("TaskOther", "La/B;c()V"),
            on(
                MINECRAFT_CLASS,
                "TaskThreadRead",
                "@Shadow private Thread gameThread; Thread shown() { return gameThread; }",
            ),
        ];
        let changed = [
            inject(MINECRAFT_CLASS, "TaskSubmit", "submit"),
            inject(queue, "TaskSchedule", "schedule"),
            inject(reentrant, "TaskRun", "doRunTask"),
            on(
                queue,
                "TaskReplaced",
                "protected boolean scheduleExecutables() { return false; }",
            ),
            redirect(
                "TaskDrain",
                "Lnet/minecraft/client/Minecraft;runAllTasks()V",
            ),
            on(
                MINECRAFT_CLASS,
                "TaskThread",
                "@Shadow private Thread gameThread; \
                 void early() { gameThread = Thread.currentThread(); }",
            ),
        ];
        let mut extra = vec![(REDIRECT.0.to_owned(), REDIRECT.1.to_owned())];
        extra.extend(kept.iter().chain(&changed).map(|(_, file)| file.clone()));
        let Some(classes) = classes(&extra) else {
            return;
        };
        let queues = |target: &str, path: &str| {
            let mixin = path.strip_suffix(".java").unwrap().to_owned();
            let selected = [(mixin.clone(), [target.to_owned()].into())].into();
            let mut host = StdHost::new();
            host.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t0\t{target}")]).unwrap(),
            );
            host.install_game_mixins(GameMixins::Selected(Arc::new(Selection::build(
                &selected,
                Vec::new(),
                &|class| classes.get(class),
            ))));
            assert!(!host.client_submit_exact(), "{path} before the entrypoints");
            host.begin_client_entrypoints();
            // Only a Mixin on the getter itself may run code in it.
            assert_eq!(
                host.client_method_kept("getUser"),
                !path.contains("TaskGetter"),
                "{path}"
            );
            host.client_submit_exact()
        };
        for (target, (path, _)) in &kept {
            assert!(queues(target, path), "{path}");
        }
        for (target, (path, _)) in &changed {
            assert!(!queues(target, path), "{path}");
        }
        let mut host = StdHost::new();
        host.begin_client_entrypoints();
        assert!(host.client_submit_exact());
        // A selection not read yet may do anything.
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.client_submit_exact());
    }

    #[test]
    #[ignore = "requires the pinned Xaero World Map jar in DECAF_BLOCK_CACHE_JARS"]
    fn only_the_audited_tick_observer_keeps_the_client_queue() {
        let path = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap())
            .join("xaeroworldmap-fabric-26.3-1.47.3.jar");
        let mut jar = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let name = CLIENT_TICK_OBSERVER.0;
        let mut bytes = Vec::new();
        let mut entry = jar.by_name(&format!("{name}.class")).unwrap();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        let check = |bytes: &[u8], allowed: bool| {
            let file = ClassFile::parse(bytes).unwrap();
            let selected = [(name.to_owned(), [MINECRAFT_CLASS.to_owned()].into())].into();
            let selection = Selection::build(&selected, Vec::new(), &|class| {
                (class == name).then_some(&file)
            });
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            for proof in [selection, cached] {
                let mut host = StdHost::new();
                host.set_launch_mixin_decisions(
                    crate::runtime::LaunchMixinDecisions::parse(&[format!("{name}\t0\t{MINECRAFT_CLASS}")])
                        .unwrap(),
                );
                host.install_game_mixins(GameMixins::Selected(Arc::new(proof)));
                host.begin_client_entrypoints();
                assert_eq!(host.client_submit_exact(), allowed);
            }
        };
        check(&bytes, true);
        // Change only the source filename. The signature and injector still match.
        let source = b"MixinMinecraftClient.java";
        let index = bytes
            .windows(source.len())
            .position(|w| w == source)
            .unwrap();
        bytes[index] = b'N';
        check(&bytes, false);
    }

    /// `Minecraft.gameDirectory` stands under the shapes the pinned 198 pack selects and under
    /// nothing that may change the field, `main`'s argument or the records between them.
    #[test]
    fn the_client_directory_follows_what_its_mixins_name() {
        const POINTS: &str = "org/spongepowered/asm/mixin/injection/";
        const DIRECTORY: &str = "Lnet/minecraft/client/Minecraft;gameDirectory:Ljava/io/File;";
        const LOCATION: &str = "Lnet/minecraft/client/main/GameConfig;location:Lnet/minecraft/client/main/GameConfig$FolderData;";
        let own = |path: &str, body: &str| (path.to_owned(), body.to_owned());
        let on = |target: &str, name: &str, body: &str| {
            let source = format!(
                "package demo;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.gen.Accessor;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(targets = \"{}\")\n\
                 public abstract class {name} {{ {body} }}\n",
                target.replace('/', ".")
            );
            (
                target.to_owned(),
                own(&format!("demo/{name}.java"), &source),
            )
        };
        let client = |name: &str, body: &str| on(MINECRAFT_CLASS, name, body);
        let redirect = |name: &str, point: &str| {
            client(
                name,
                &format!(
                    "@Redirect(method = \"<init>\", at = @At({point})) \
                     private Object swap(Object o) {{ return o; }}"
                ),
            )
        };
        let field = |target: &str| format!("value = \"FIELD\", target = \"{target}\"");
        let start = |name: &str, extra: &str, body: &str| {
            on(
                CLIENT_MAIN,
                name,
                &format!(
                    "@Inject(method = \"main\", at = @At(\"HEAD\"){extra}) \
                     private static void start(String[] args, CallbackInfo ci) {{ {body} }}"
                ),
            )
        };
        let kept = [
            client(
                "DirCtorEnd",
                "@Inject(method = \"<init>\", at = @At(\"RETURN\")) private void end(CallbackInfo ci) {}",
            ),
            redirect(
                "DirCtorCall",
                "value = \"INVOKE\", target = \"La/B;c()La/B;\"",
            ),
            redirect(
                "DirCtorField",
                &field("Lnet/minecraft/client/Minecraft;user:La/B;"),
            ),
            client(
                "DirOtherSetter",
                "@Accessor(\"user\") abstract void setUser(Object o);",
            ),
            start("DirMainHead", "", ""),
            // Not Enough Crashes: the class it creates fills a new array in its initializer.
            start("DirMainPlatform", "", "Launch.platform = new Platform();"),
            on(
                CLIENT_MAIN,
                "DirMainCallback",
                "@Inject(method = \"main\", at = @At(\"HEAD\")) \
                 private static void start(CallbackInfo ci) { Launch.platform = new Platform(); }",
            ),
        ];
        let changed = [
            client(
                "DirNamed",
                "@Shadow private java.io.File gameDirectory; Object read() { return gameDirectory; }",
            ),
            client(
                "DirStore",
                "@Shadow private java.io.File gameDirectory; \
                 @Inject(method = \"tick\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) { gameDirectory = null; }",
            ),
            client(
                "DirSetter",
                "@Accessor(\"gameDirectory\") abstract void set(java.io.File f);",
            ),
            client(
                "DirReflect",
                "@Inject(method = \"tick\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) throws Exception \
                 { Object.class.getDeclaredField(\"gameDirectory\"); }",
            ),
            client(
                "DirCancel",
                "@Inject(method = \"<init>\", at = @At(\"HEAD\"), cancellable = true) private static void end(CallbackInfo ci) {}",
            ),
            client(
                "DirConfig",
                "@ModifyVariable(method = \"<init>\", at = @At(\"HEAD\")) private static Object swap(Object o) { return o; }",
            ),
            redirect("DirPut", &field(DIRECTORY)),
            redirect("DirLocation", &field(LOCATION)),
            redirect("DirAnyField", "\"FIELD\""),
            start("DirMainCancel", ", cancellable = true", ""),
            start("DirMainArgs", "", "args[0] = \"--gameDir=/elsewhere\";"),
            // No array store of its own, in code the summary does not read.
            start(
                "DirMainFill",
                "",
                "java.util.Arrays.fill(args, \"--gameDir=/elsewhere\");",
            ),
            // Later code may store into it.
            start("DirMainShared", "", "Launch.arguments = args;"),
            on(
                CLIENT_MAIN,
                "DirMainLocal",
                "@Inject(method = \"main\", at = @At(\"HEAD\")) \
                 private static void start(String[] args, CallbackInfo ci, String[] local) {}",
            ),
            on(
                CLIENT_MAIN,
                "DirMainReplaced",
                "public static void main(String[] args) {}",
            ),
            on(GAME_CONFIG, "DirGameConfig", ""),
            on(FOLDER_DATA, "DirFolderData", ""),
        ];
        let mut sources = vec![
            own(
                &format!("{POINTS}Redirect.java"),
                "package org.spongepowered.asm.mixin.injection; public @interface Redirect { String[] method() default {}; At at(); }",
            ),
            own(
                &format!("{POINTS}ModifyVariable.java"),
                "package org.spongepowered.asm.mixin.injection; public @interface ModifyVariable { String[] method() default {}; At at(); }",
            ),
            own(
                "demo/Launch.java",
                "package demo; public class Launch { public static Object platform; public static String[] arguments; }",
            ),
            own(
                "demo/Platform.java",
                "package demo; public class Platform { static final java.util.List<String> PAGES = \
                 java.util.Arrays.asList(\"issues\", \"sources\", \"homepage\"); }",
            ),
        ];
        let rename = [
            start(
                "RenameGame",
                "",
                "Thread.currentThread().setName(\"new name\");",
            ),
            client(
                "RenameCtor",
                "@Inject(method = \"<init>\", at = @At(\"HEAD\")) private void rename(CallbackInfo ci) { Thread.currentThread().setName(\"bad\"); }",
            ),
        ];
        sources.extend(rename.iter().map(|(_, file)| file.clone()));
        sources.extend(kept.iter().chain(&changed).map(|(_, file)| file.clone()));
        let Some(classes) = classes(&sources) else {
            return;
        };
        let exact = |(target, (path, _)): &(String, (String, String)),
                     started: bool,
                     check_thread: bool| {
            let mixin = path.trim_end_matches(".java").to_owned();
            let selected = [(mixin.clone(), [target.clone()].into())].into();
            let built = Selection::build(&selected, Vec::new(), &|class| classes.get(class));
            let cached = Selection::from_bytes(&built.to_bytes()).unwrap();
            let [built, cached] = [built, cached].map(|selection| {
                let mut host = StdHost::new();
                host.set_launch_mixin_decisions(
                    crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t0\t{target}")]).unwrap(),
                );
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                if started {
                    host.begin_client_entrypoints();
                }
                if check_thread {
                    let answer = host.client_entrypoint_thread_exact();
                    host.finish_client_entrypoints();
                    assert!(!host.client_entrypoint_thread_exact());
                    answer
                } else {
                    host.client_directory_exact()
                }
            });
            assert_eq!(built, cached, "{mixin}");
            built
        };
        for mixin in &kept {
            assert!(exact(mixin, true, false), "{}", mixin.1.0);
            assert!(
                !exact(mixin, false, false),
                "{} before the entrypoints",
                mixin.1.0
            );
        }
        for mixin in &changed {
            assert!(!exact(mixin, true, false), "{}", mixin.1.0);
        }
        for mixin in &rename {
            assert!(!exact(mixin, true, true), "{}", mixin.1.0);
        }
        assert!(exact(&kept[0], true, true));
        assert!(!exact(&kept[0], false, true));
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

    /// Enchantment Descriptions' `addToTooltip` handler cannot change the codec
    /// `ItemEnchantments.<clinit>` stores, nor can one on the call that builds `CODEC`. A handler
    /// on the store's own call or on a function the codec holds can. The bridge also asks whether
    /// a Mixin reshapes the codec's class or `StreamCodec`, whose `apply` that class inherits.
    #[test]
    fn static_stream_codecs_survive_only_mixins_off_their_dataflow() {
        const ENCHANTMENTS: &str = "net/minecraft/world/item/enchantment/ItemEnchantments";
        const TYPED: &str = "net/minecraft/core/component/TypedDataComponent";
        const STREAM: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        let mixin = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(targets = \"net.minecraft.world.item.enchantment.ItemEnchantments\")\n\
                     public class {name} {{ {body} }}\n"
                ),
            )
        };
        let Some(classes) = classes(&[
            mixin(
                "StreamTooltip",
                "@Inject(method = \"addToTooltip\", at = @At(value = \"INVOKE\", target = \"Ljava/util/function/Consumer;accept(Ljava/lang/Object;)V\"))\n\
                 void tip(CallbackInfo ci) { }",
            ),
            mixin(
                "StreamSibling",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/codecs/UnboundedMapCodec;xmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static java.util.function.Function read(java.util.function.Function old) { return null; }",
            ),
            mixin(
                "StreamGetter",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/network/codec/StreamCodec;composite(Lnet/minecraft/network/codec/StreamCodec;Ljava/util/function/Function;Ljava/util/function/Function;)Lnet/minecraft/network/codec/StreamCodec;\"))\n\
                 private static java.util.function.Function read(java.util.function.Function old) { return null; }",
            ),
            mixin(
                "StreamLambda",
                "@Overwrite private static Object lambda$static$2(Object value) { return null; }",
            ),
            mixin(
                "StreamNew",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"NEW\"))\n\
                 private static Object made(Object old) { return null; }",
            ),
        ]) else {
            return;
        };
        for (name, owner, exact) in [
            ("demo/StreamTooltip", ENCHANTMENTS, true),
            ("demo/StreamSibling", ENCHANTMENTS, true),
            ("demo/StreamGetter", ENCHANTMENTS, false),
            ("demo/StreamLambda", ENCHANTMENTS, false),
            ("demo/StreamNew", ENCHANTMENTS, false),
            ("demo/StreamTooltip", TYPED, true),
            ("demo/StreamNew", TYPED, false),
            (
                "demo/StreamNew",
                "net/minecraft/world/item/enchantment/Enchantment",
                false,
            ),
        ] {
            let host = host(&classes, &[(name, owner)]);
            assert_eq!(
                host.game_static_exact(owner, "STREAM_CODEC", STREAM),
                exact,
                "{name} on {owner}"
            );
        }
        for (name, target, exact) in [
            (
                "demo/StreamTooltip",
                "net/minecraft/world/item/enchantment/Enchantment",
                true,
            ),
            (
                "demo/StreamNew",
                "net/minecraft/world/item/enchantment/Enchantment",
                false,
            ),
            (
                "demo/StreamNew",
                "net/minecraft/network/codec/ByteBufCodecs",
                false,
            ),
        ] {
            let host = host(&classes, &[(name, target)]);
            assert_eq!(host.static_stream_inputs_exact(ENCHANTMENTS), exact);
            assert!(host.static_stream_inputs_exact(TYPED));
            assert!(!host.static_stream_inputs_exact("unknown"));
        }

        let slot = "net/minecraft/world/item/crafting/display/SlotDisplay";
        assert!(host(&classes, &[]).static_stream_inputs_exact(slot));
        for source in [
            "net/minecraft/network/codec/ByteBufCodecs",
            "net/minecraft/network/codec/ByteBufCodecs$32",
        ] {
            let changed = host(&classes, &[("demo/StreamNew", source)]);
            assert!(!changed.static_stream_inputs_exact(slot), "{source}");
        }
        for class in [
            "net/minecraft/network/codec/StreamCodec$6",
            "net/minecraft/core/component/TypedDataComponent$1",
            "net/minecraft/network/codec/StreamCodec$7",
            "net/minecraft/network/codec/StreamCodec",
        ] {
            assert!(host(&classes, &[]).game_class_exact(class));
            let changed = host(&classes, &[("demo/StreamTooltip", class)]);
            assert!(!changed.game_class_exact(class), "{class}");
        }
    }

    /// lithium's and c2me's `CompoundTag` Mixins replace the map its constructor makes and
    /// overwrite `copy`. Neither can change the codec `<clinit>` stores. A handler on the
    /// store's own call, a merged store or a handler on a callback can.
    #[test]
    fn compound_codec_field_survives_only_mixins_off_its_dataflow() {
        const TAG: &str = "net/minecraft/nbt/CompoundTag";
        const DESC: &str = "Lcom/mojang/serialization/Codec;";
        let mixin = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     @Mixin(targets = \"net.minecraft.nbt.CompoundTag\")\n\
                     public class {name} {{ {body} }}\n"
                ),
            )
        };
        let Some(classes) = classes(&[
            mixin(
                "TagAlloc",
                "@Unique private static final java.util.HashMap DUMMY = new java.util.HashMap();\n\
                 @ModifyArg(method = \"<init>()V\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/nbt/CompoundTag;<init>(Ljava/util/Map;)V\"))\n\
                 private static java.util.Map map(java.util.Map old) { return DUMMY; }\n\
                 @Overwrite public Object copy() { return null; }",
            ),
            mixin(
                "TagArg",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/Codec;comapFlatMap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static java.util.function.Function read(java.util.function.Function old) { return null; }",
            ),
            mixin(
                "TagLambda",
                "@Overwrite private static Object lambda$static$0(Object value) { return null; }",
            ),
            mixin(
                "TagMutable",
                "@Shadow @Mutable @Final public static Object CODEC;",
            ),
        ]) else {
            return;
        };
        for (name, exact) in [
            ("demo/TagAlloc", true),
            ("demo/TagArg", false),
            ("demo/TagLambda", false),
        ] {
            let host = host(&classes, &[(name, TAG)]);
            assert_eq!(host.game_static_exact(TAG, "CODEC", DESC), exact, "{name}");
        }
        let mutable = host(&classes, &[("demo/TagMutable", TAG)]);
        assert!(!mutable.game_static_exact(TAG, "CODEC", "Ljava/lang/Object;"));
        // Material's codec name holds the name of Identifier.CODEC. Only a Mixin in
        // Identifier.<clinit> can change that, not one on its constructor or methods.
        const ID: &str = "net/minecraft/resources/Identifier";
        for (name, exact) in [
            ("demo/TagAlloc", true),
            ("demo/TagLambda", true),
            ("demo/TagArg", false),
        ] {
            let host = host(&classes, &[(name, ID)]);
            assert_eq!(
                host.game_method_exact(ID, "<clinit>", "()V"),
                exact,
                "{name}"
            );
        }
        // The declaration owners have no fact table: any injector counts them.
        for (owner, field) in [
            (
                "net/minecraft/client/resources/model/sprite/Material",
                "CODEC",
            ),
            ("net/minecraft/world/phys/Vec2", "CODEC"),
            ("net/minecraft/util/Unit", "CODEC"),
            ("net/minecraft/network/chat/Style$Serializer", "CODEC"),
            ("net/minecraft/util/ExtraCodecs", "POSITIVE_FLOAT"),
            ("net/minecraft/util/ExtraCodecs", "NON_EMPTY_STRING"),
            (
                "net/minecraft/world/level/levelgen/densityfunction/DensityFunction",
                "CODEC",
            ),
            (
                "net/minecraft/world/level/levelgen/synth/NormalNoise",
                "CODEC",
            ),
            ("net/minecraft/world/level/levelgen/VerticalAnchor", "CODEC"),
        ] {
            assert!(host(&classes, &[]).game_static_exact(owner, field, DESC));
            let changed = host(&classes, &[("demo/TagArg", owner)]);
            assert!(!changed.game_static_exact(owner, field, DESC), "{owner}");
        }
        // Both fields the bridge checks before it answers `FluidVariant.PACKET_CODEC`.
        const STREAM: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        for (owner, field) in [
            (
                "net/fabricmc/fabric/api/transfer/v1/fluid/FluidVariant",
                "PACKET_CODEC",
            ),
            (
                "net/fabricmc/fabric/impl/transfer/VariantCodecs",
                "FLUID_PACKET_CODEC",
            ),
        ] {
            assert!(host(&classes, &[]).game_static_exact(owner, field, STREAM));
            let changed = host(&classes, &[("demo/TagArg", owner)]);
            assert!(!changed.game_static_exact(owner, field, STREAM), "{owner}");
        }
        // The recipe fields DFU's final `forGetter` may capture.
        const MAP: &str = "Lcom/mojang/serialization/MapCodec;";
        for owner in [
            "net/minecraft/world/item/crafting/CraftingRecipe$CraftingBookInfo",
            "net/minecraft/world/item/crafting/ShapedRecipePattern",
        ] {
            assert!(host(&classes, &[]).game_static_exact(owner, "MAP_CODEC", MAP));
            let changed = host(&classes, &[("demo/TagArg", owner)]);
            assert!(
                !changed.game_static_exact(owner, "MAP_CODEC", MAP),
                "{owner}"
            );
        }
    }

    /// `ItemStack.<clinit>` stores `optionalEmptyMap(CODEC).xmap(..)` in `OPTIONAL_CODEC`. The
    /// tooltip handlers and merged statics packs put on `ItemStack` leave it as stored. A handler
    /// on the store's own calls, on a function the codec holds, or a second store does not.
    #[test]
    fn optional_stack_codec_survives_only_mixins_off_its_dataflow() {
        const STACK: &str = "net/minecraft/world/item/ItemStack";
        const DESC: &str = "Lcom/mojang/serialization/Codec;";
        let mixin = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(targets = \"net.minecraft.world.item.ItemStack\")\n\
                     public class {name} {{ {body} }}\n"
                ),
            )
        };
        let Some(classes) = classes(&[
            mixin(
                "StackTooltip",
                "@Unique private static final ThreadLocal HELD = new ThreadLocal();\n\
                 @Inject(method = \"addToTooltip\", at = @At(\"HEAD\"), cancellable = true)\n\
                 void tip(CallbackInfo ci) { ci.cancel(); }",
            ),
            mixin(
                "StackStream",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/item/ItemStack;createOptionalStreamCodec(Lnet/minecraft/network/codec/StreamCodec;)Lnet/minecraft/network/codec/StreamCodec;\"))\n\
                 private static Object stream(Object old) { return old; }",
            ),
            mixin(
                "StackMap",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/Codec;xmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static java.util.function.Function read(java.util.function.Function old) { return null; }",
            ),
            mixin(
                "StackOptional",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/util/ExtraCodecs;optionalEmptyMap(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object inner(Object old) { return null; }",
            ),
            mixin(
                "StackLambda",
                "@Overwrite private static Object lambda$static$3(Object value) { return null; }",
            ),
            mixin(
                "StackMutable",
                "@Shadow @Mutable @Final public static Object OPTIONAL_CODEC;",
            ),
        ]) else {
            return;
        };
        for (name, exact) in [
            ("demo/StackTooltip", true),
            ("demo/StackStream", true),
            ("demo/StackMap", false),
            ("demo/StackOptional", false),
            ("demo/StackLambda", false),
        ] {
            let host = host(&classes, &[(name, STACK)]);
            assert_eq!(
                host.game_static_exact(STACK, "OPTIONAL_CODEC", DESC),
                exact,
                "{name}"
            );
        }
        let mutable = host(&classes, &[("demo/StackMutable", STACK)]);
        assert!(!mutable.game_static_exact(STACK, "OPTIONAL_CODEC", "Ljava/lang/Object;"));
    }

    /// Shulker Box Tooltip's cancellable `addToTooltip` handler and Fabric transfer's `items`
    /// accessor cannot change the two codecs `ItemContainerContents.<clinit>` stores. A handler
    /// on a store's own call or on a function a codec holds changes that codec only.
    #[test]
    fn container_codecs_survive_only_mixins_off_their_dataflow() {
        const OWNER: &str = "net/minecraft/world/item/component/ItemContainerContents";
        const DESC: &str = "Lcom/mojang/serialization/Codec;";
        const STREAM: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        let mixin = |kind: &str, name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.gen.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                     @Mixin(targets = \"net.minecraft.world.item.component.ItemContainerContents\")\n\
                     public {kind} {name} {{ {body} }}\n"
                ),
            )
        };
        let Some(classes) = classes(&[
            mixin(
                "class",
                "BoxTooltip",
                "@Inject(method = \"addToTooltip\", at = @At(\"HEAD\"), cancellable = true)\n\
                 void tip(CallbackInfo ci) { ci.cancel(); }",
            ),
            mixin(
                "interface",
                "BoxItems",
                "@Accessor(\"items\") java.util.List demo$items();",
            ),
            mixin(
                "class",
                "BoxCodec",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/Codec;xmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static java.util.function.Function read(java.util.function.Function old) { return null; }",
            ),
            mixin(
                "class",
                "BoxStream",
                "@Overwrite private static java.util.List lambda$static$0(Object value) { return null; }",
            ),
        ]) else {
            return;
        };
        for (name, codec, stream) in [
            ("demo/BoxTooltip", true, true),
            ("demo/BoxItems", true, true),
            ("demo/BoxCodec", false, true),
            ("demo/BoxStream", true, false),
        ] {
            let host = host(&classes, &[(name, OWNER)]);
            assert_eq!(
                host.game_static_exact(OWNER, "CODEC", DESC),
                codec,
                "{name}"
            );
            assert_eq!(
                host.game_static_exact(OWNER, "STREAM_CODEC", STREAM),
                stream,
                "{name}"
            );
        }
    }

    /// `Item`'s two attack modifier ids, as Farmer's Delight's `KnifeItem` and `SkilletItem` read
    /// them. The first group has the shapes of the 198 pack's selected Mixins on `Item`: bclib's
    /// `@Mutable` accessor of another field, constructor hooks (Architectury, Fabric), cancellable
    /// method hooks (Carpet, Farmer's Delight) and an added field. Those run after the stores or
    /// beside them. Each Mixin of the second group could change a stored id, so both reads count.
    #[test]
    fn item_attack_modifier_ids_survive_only_mixins_off_their_dataflow() {
        const ITEM: &str = "net/minecraft/world/item/Item";
        const DESC: &str = "Lnet/minecraft/resources/Identifier;";
        const IDS: [(&str, &str); 2] = [
            ("BASE_ATTACK_DAMAGE_ID", "minecraft:base_attack_damage"),
            ("BASE_ATTACK_SPEED_ID", "minecraft:base_attack_speed"),
        ];
        let item = |name: &str, body: &str| mixin(name, "net.minecraft.world.item.Item", body);
        let Some(classes) = classes(&[
            (
                "net/minecraft/resources/Identifier.java".into(),
                "package net.minecraft.resources; public class Identifier {}".into(),
            ),
            item(
                "ItemRemainder",
                "public interface ItemRemainder { @Mutable @Accessor(\"craftingRemainingItem\") void demo$set(Object item); }",
            ),
            item(
                "ItemInit",
                "public class ItemInit { @Unique private Object variant; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void init(Object properties, CallbackInfo ci) { this.variant = properties; } }",
            ),
            item(
                "ItemHooks",
                "public class ItemHooks { @Inject(method = \"getDestroySpeed\", at = @At(\"HEAD\"), cancellable = true) private void speed(CallbackInfo ci) {} @Inject(method = \"useOn\", at = @At(\"TAIL\"), cancellable = true) private void use(CallbackInfo ci) {} }",
            ),
            item(
                "ItemIdArg",
                "public class ItemIdArg { @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/resources/Identifier;withDefaultNamespace(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;\")) private static String path(String path) { return path; } }",
            ),
            item(
                "ItemCancel",
                "public class ItemCancel { @Inject(method = \"<clinit>\", at = @At(\"HEAD\"), cancellable = true) private static void stop(CallbackInfo ci) {} }",
            ),
            item(
                "ItemMutable",
                "public class ItemMutable { @Shadow @Mutable @Final public static net.minecraft.resources.Identifier BASE_ATTACK_DAMAGE_ID; @Shadow @Mutable @Final public static net.minecraft.resources.Identifier BASE_ATTACK_SPEED_ID; }",
            ),
            item(
                "ItemStore",
                "public class ItemStore { @Shadow public static net.minecraft.resources.Identifier BASE_ATTACK_DAMAGE_ID; @Shadow public static net.minecraft.resources.Identifier BASE_ATTACK_SPEED_ID; static { BASE_ATTACK_DAMAGE_ID = null; BASE_ATTACK_SPEED_ID = null; } }",
            ),
        ]) else {
            return;
        };
        let kept = [
            ("demo/ItemRemainder", ITEM),
            ("demo/ItemInit", ITEM),
            ("demo/ItemHooks", ITEM),
        ];
        let mut pack = host(&classes, &kept);
        let mut plain = StdHost::new();
        for (field, id) in IDS {
            for host in [&mut plain, &mut pack] {
                let (value, counted) = get(host, ITEM, field, DESC);
                assert_eq!(counted, 0, "{field}");
                assert_eq!(value, crate::runtime::host_ids::static_identifier(id), "{field}");
                // One object per field. The same text from a mod is an equal, distinct one.
                let again = get(host, ITEM, field, DESC).0;
                let made = crate::runtime::host_ids::identifier_of_text(id);
                let (Value::Host(value), Value::Host(again), Value::Host(made)) =
                    (&value, &again, &made)
                else {
                    panic!("{field}");
                };
                assert_eq!(value.same_object(again), Some(true), "{field}");
                assert_eq!(value.same_object(made), Some(false), "{field}");
                assert!(host.is_strongly_reachable_handle(value), "{field}");
                // The descriptor is part of the field.
                assert_eq!(get(host, ITEM, field, "Ljava/lang/Object;").1, 1, "{field}");
            }
        }
        for changed in [
            "demo/ItemIdArg",
            "demo/ItemCancel",
            "demo/ItemMutable",
            "demo/ItemStore",
        ] {
            let mut selected = kept.to_vec();
            selected.push((changed, ITEM));
            let mut host = host(&classes, &selected);
            for (field, _) in IDS {
                assert_eq!(get(&mut host, ITEM, field, DESC).1, 1, "{changed} {field}");
            }
        }
        // A selection not read yet, and NeoForge, where the identifier is not pinned.
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        let mut neoforge = StdHost::new().with_neoforge_game_classes(true);
        for (field, _) in IDS {
            assert_eq!(get(&mut pending, ITEM, field, DESC).1, 1, "{field}");
            assert_eq!(get(&mut neoforge, ITEM, field, DESC).1, 1, "{field}");
        }
    }

    const BIOME_CODEC_DESC: &str = "Lcom/mojang/serialization/Codec;";

    /// The other Biome Mixins of the 198 pack overwrite the temperature and colour methods, hook
    /// its constructor or read its instance fields. None reaches the codecs `<clinit>` stores.
    #[test]
    fn biome_codecs_survive_only_mixins_off_their_dataflow() {
        const DOTTED: &str = "net.minecraft.world.level.biome.Biome";
        let biome = |name: &str, body: &str| {
            mixin(name, DOTTED, &format!("public class {name} {{ {body} }}"))
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            (
                "demo/Settings.java".into(),
                "package demo; public class Settings { public static com.mojang.serialization.Codec CODEC; }".into(),
            ),
            biome(
                "OtherOwner",
                "@Overwrite public float getTemperature(Object pos, int seaLevel) { Settings.CODEC = null; return 0f; }",
            ),
            biome(
                "BiomeTemperature",
                "@Overwrite public float getTemperature(Object pos, int seaLevel) { return 0f; }",
            ),
            biome(
                "BiomeInit",
                "@Unique private int cached;\n\
                 @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void init(CallbackInfo ci) { cached = 1; }",
            ),
            biome(
                "BiomeCreate",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/codecs/RecordCodecBuilder;create(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object fields(Object old) { return null; }",
            ),
            biome(
                "BiomeHolder",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/core/registries/codec/RegistryCodecs;holder(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object element(Object old) { return null; }",
            ),
            biome(
                "BiomeSingleMutable",
                "@Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC;",
            ),
            biome(
                "BiomeSet",
                "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/core/registries/codec/RegistryCodecs;holderSet(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object element(Object old) { return null; }",
            ),
            biome(
                "BiomeLambda",
                "@Overwrite private static Object lambda$static$0(Object instance) { return null; }",
            ),
            biome(
                "BiomeMutable",
                "@Shadow @Mutable @Final public static com.mojang.serialization.Codec LIST_CODEC;",
            ),
        ]) else {
            return;
        };
        let mut missing = classes.clone();
        assert!(missing.remove("demo/Settings").is_some());
        let unknown = host(&missing, &[("demo/OtherOwner", BIOME_CLASS)]);
        assert!(!unknown.game_biome_codec_kept("CODEC"));
        assert!(unknown.game_biome_codec_kept("LIST_CODEC"));
        for (name, codec, list) in [
            ("demo/BiomeTemperature", true, true),
            ("demo/OtherOwner", true, true),
            ("demo/BiomeInit", true, true),
            ("demo/BiomeCreate", false, false),
            ("demo/BiomeHolder", false, true),
            ("demo/BiomeSet", true, false),
            ("demo/BiomeLambda", false, false),
            ("demo/BiomeMutable", true, false),
            ("demo/BiomeSingleMutable", false, true),
        ] {
            let host = host(&classes, &[(name, BIOME_CLASS)]);
            for (field, exact) in [("CODEC", codec), ("LIST_CODEC", list)] {
                assert_eq!(host.game_biome_codec_kept(field), exact, "{name} {field}");
                assert_eq!(
                    host.game_static_exact(BIOME_CLASS, field, BIOME_CODEC_DESC),
                    exact,
                    "{name} {field}"
                );
            }
            // The gate speaks of two fields only.
            assert!(!host.game_biome_codec_kept("DIRECT_CODEC"), "{name}");
        }
        // Every selected Mixin has to pass, not one of them.
        let both = host(
            &classes,
            &[
                ("demo/BiomeInit", BIOME_CLASS),
                ("demo/BiomeCreate", BIOME_CLASS),
            ],
        );
        assert!(!both.game_biome_codec_kept("CODEC"));
        assert!(!both.game_biome_codec_kept("LIST_CODEC"));
        // No launch decision yet.
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.game_biome_codec_kept("CODEC"));
        assert!(!pending.game_biome_codec_kept("LIST_CODEC"));
    }

    /// Fabric API's, Lithostitched's and Tectonic's accessors make instance fields of
    /// `DimensionType` mutable. None reaches the codec `<clinit>` stores. A handler on the holder
    /// call, on the record or on its fields does.
    #[test]
    fn dimension_codec_survives_only_mixins_off_its_dataflow() {
        const TYPE: &str = "net/minecraft/world/level/dimension/DimensionType";
        let dimension = |name: &str, body: &str| {
            mixin(
                name,
                "net.minecraft.world.level.dimension.DimensionType",
                body,
            )
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            dimension(
                "DimensionHeight",
                "public interface DimensionHeight { @Mutable @Accessor(\"height\") void demo$set(int height); }",
            ),
            dimension(
                "DimensionSetter",
                "public interface DimensionSetter { @Mutable @Accessor(\"CODEC\") static void demo$set(com.mojang.serialization.Codec codec) { throw new AssertionError(); } }",
            ),
            dimension(
                "DimensionHolder",
                "public class DimensionHolder { @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/core/registries/codec/RegistryCodecs;holder(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object element(Object old) { return null; } }",
            ),
            dimension(
                "DimensionDirect",
                "public class DimensionDirect { @ModifyArg(method = \"createDirectCodec\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/codecs/RecordCodecBuilder;create(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object fields(Object old) { return null; } }",
            ),
            dimension(
                "DimensionLambda",
                "public class DimensionLambda { @Overwrite private static Object lambda$createDirectCodec$0(Object attributes, Object instance) { return null; } }",
            ),
        ]) else {
            return;
        };
        for (name, exact) in [
            ("demo/DimensionHeight", true),
            ("demo/DimensionSetter", false),
            ("demo/DimensionHolder", false),
            ("demo/DimensionDirect", false),
            ("demo/DimensionLambda", false),
        ] {
            let host = host(&classes, &[(name, TYPE)]);
            assert_eq!(
                host.game_static_exact(TYPE, "CODEC", BIOME_CODEC_DESC),
                exact,
                "{name}"
            );
        }
    }

    /// Lithostitched's Mixin sits on the dataflow and passes by its bytes alone, never by its
    /// name, and only for [`StdHost::game_biome_codec_kept`].
    #[test]
    fn the_biome_codec_wrapper_is_known_by_its_bytes_only() {
        let Some(classes) = classes(&[
            (
                format!("{LAZY_BIOME_CODEC_MIXIN}.java"),
                "package dev.worldgen.lithostitched.mixin.common.timeline;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 @Mixin(targets = \"net.minecraft.world.level.biome.Biome\")\n\
                 public class BiomeMixin {\n\
                   @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/codecs/RecordCodecBuilder;create(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                   private static Object addTimelineField(Object old) { return dev.worldgen.lithostitched.impl.util.CodecExtender.extend(old); }\n\
                 }\n"
                    .into(),
            ),
            (
                format!("{BIOME_CODEC_EXTENDER}.java"),
                "package dev.worldgen.lithostitched.impl.util;\n\
                 public class CodecExtender { public static Object extend(Object old) { return old; } }\n"
                    .into(),
            ),
        ]) else {
            return;
        };
        let selected: BTreeMap<String, BTreeSet<String>> = [(
            LAZY_BIOME_CODEC_MIXIN.to_owned(),
            [BIOME_CLASS.to_owned()].into(),
        )]
        .into();
        let build = || Selection::build(&selected, Vec::new(), &|name| classes.get(name));
        // Answers whether the defaults may capture the field, before and after the cache.
        let kept = |selection: Selection| {
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            let [built, cached] = [selection, cached].map(|selection| {
                let mut host = StdHost::new();
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                let [codec, list] = ["CODEC", "LIST_CODEC"].map(|field| {
                    assert!(!host.game_static_exact(BIOME_CLASS, field, BIOME_CODEC_DESC));
                    host.game_biome_codec_kept(field)
                });
                assert_eq!(codec, list);
                list
            });
            assert_eq!(built, cached);
            built
        };
        assert!(!build().on(BIOME_CLASS)[0].lazy_biome_codec);
        assert!(!kept(build()));

        // As if the bytes were the pinned ones.
        let pinned = |why: Option<&str>| {
            let mut selection = build();
            selection.replace_mixins(|_, m| {
                let mut copy = why.map_or_else(|| (**m).clone(), |why| m.opaque(why.into()));
                copy.lazy_biome_codec = true;
                Some(Arc::new(copy))
            });
            selection
        };
        assert!(kept(pinned(None)));
        assert!(!kept(pinned(Some("its plugin may edit Biome"))));
        let mut helper = pinned(None);
        let mixins = helper.by_target[BIOME_CLASS].clone();
        helper
            .by_target
            .insert(BIOME_CODEC_EXTENDER.to_owned(), mixins);
        assert!(!kept(helper));
        for target in [BIOME_CLASS, BIOME_CODEC_EXTENDER] {
            let mut selection = pinned(None);
            selection.mark_incomplete(&[target.to_owned()].into());
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            assert!(!host.game_biome_codec_kept("CODEC"), "{target}");
            assert!(!host.game_biome_codec_kept("LIST_CODEC"), "{target}");
        }
    }

    /// The beacon's tables beside Friends & Foes' accessors, whose calls the caller must see, and
    /// Debugify's handlers in `MobEffects.<clinit>`. Anything else on either class ends the answer.
    #[test]
    fn beacon_effects_survive_the_routed_accessor_and_category_handlers_alone() {
        const CATEGORY: &str = "net/minecraft/world/effect/MobEffectCategory";
        let accessor = |package: &str, name: &str, extra: &str| {
            format!(
                "package {package}; import org.spongepowered.asm.mixin.*; \
                 import org.spongepowered.asm.mixin.gen.*; import java.util.*; \
                 @Mixin(targets = \"net.minecraft.world.level.block.entity.BeaconBlockEntity\") \
                 public interface {name} {{ \
                 @Mutable @Accessor(\"BEACON_EFFECTS\") static void setEffects(List<Object> v) {{ throw new AssertionError(); }} \
                 @Accessor(\"VALID_EFFECTS\") static Set<Object> getValid() {{ throw new AssertionError(); }} \
                 @Mutable @Accessor(\"VALID_EFFECTS\") static void setValid(Set<Object> v) {{ throw new AssertionError(); }} \
                 {extra} }}"
            )
        };
        let effects = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.injection.*; \
                     import org.spongepowered.asm.mixin.injection.callback.*; \
                     import com.llamalad7.mixinextras.injector.ModifyExpressionValue; \
                     import net.minecraft.world.effect.MobEffectCategory; \
                     @Mixin(targets = \"net.minecraft.world.effect.MobEffects\") \
                     public class {name} {{ {body} }}"
                ),
            )
        };
        const AT: &str = "method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/effect/BadOmenMobEffect;<init>(Lnet/minecraft/world/effect/MobEffectCategory;I)V\")";
        let sources = [
            (
                format!("{CATEGORY}.java"),
                "package net.minecraft.world.effect; public enum MobEffectCategory { HARMFUL }"
                    .to_owned(),
            ),
            (
                "com/llamalad7/mixinextras/injector/ModifyExpressionValue.java".to_owned(),
                "package com.llamalad7.mixinextras.injector; \
                 import org.spongepowered.asm.mixin.injection.At; \
                 public @interface ModifyExpressionValue { String[] method(); At[] at(); }"
                    .to_owned(),
            ),
            (
                "demo/BeaconAccessor.java".to_owned(),
                accessor("demo", "BeaconAccessor", ""),
            ),
            (
                "demo/OtherAccessor.java".to_owned(),
                accessor("demo", "OtherAccessor", ""),
            ),
            (
                "demo/BadBeaconMixin.java".to_owned(),
                accessor(
                    "demo",
                    "BadBeaconMixin",
                    "@Accessor(\"levels\") static int getLevels() { return 0; }",
                ),
            ),
            effects(
                "Argument",
                &format!(
                    "@ModifyArg({AT}) private static MobEffectCategory c(MobEffectCategory c) {{ return MobEffectCategory.HARMFUL; }}"
                ),
            ),
            effects(
                "CategoryExpression",
                &format!(
                    "@ModifyExpressionValue({AT}) private static MobEffectCategory c(MobEffectCategory c) {{ return MobEffectCategory.HARMFUL; }}"
                ),
            ),
            effects(
                "HolderArgument",
                &format!("@ModifyArg({AT}) private static Object c(Object c) {{ return null; }}"),
            ),
            effects(
                "Calls",
                &format!(
                    "@ModifyArg({AT}) private static MobEffectCategory c(MobEffectCategory c) {{ Absent.call(); return c; }}"
                ),
            ),
            effects(
                "Opened",
                "@Shadow @Mutable @Final public static Object SPEED;",
            ),
            effects(
                "Tail",
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void c(CallbackInfo ci) {}",
            ),
        ];
        let Some(classes) = classes(&sources) else {
            return;
        };
        let select = |mixins: &[(&str, &str)]| {
            let selected: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(mixin, target)| ((*mixin).to_owned(), [(*target).to_owned()].into()))
                .collect();
            Selection::build(&selected, Vec::new(), &|name| classes.get(name))
        };
        // Answers whether the tables are kept, with the accessor's calls seen and unseen.
        let kept = |selection: Selection| {
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            [true, false].map(|routed| host.game_beacon_effects_kept(&mut |_| routed))
        };
        let own = ("demo/BeaconAccessor", BEACON_CLASS);
        let on = |mixin: &'static str| (mixin, MOB_EFFECTS_CLASS);
        assert_eq!(kept(select(&[])), [true, true]);
        assert_eq!(kept(select(&[own])), [true, false]);
        assert_eq!(
            kept(select(&[
                own,
                on("demo/Argument"),
                on("demo/CategoryExpression")
            ])),
            [true, false]
        );
        // Any single pure static-accessor Mixin on BEACON_EFFECTS / VALID_EFFECTS passes when routed.
        assert_eq!(
            kept(select(&[("demo/OtherAccessor", BEACON_CLASS)])),
            [true, false]
        );
        // A second Mixin on BeaconBlockEntity is always refused, even if both are accessors.
        assert_eq!(
            kept(select(&[own, ("demo/OtherAccessor", BEACON_CLASS)])),
            [false, false]
        );
        // A Mixin touching any other field on BeaconBlockEntity is refused even when routed.
        assert_eq!(
            kept(select(&[own, ("demo/BadBeaconMixin", BEACON_CLASS)])),
            [false, false]
        );
        for mixin in [
            "demo/HolderArgument",
            "demo/Calls",
            "demo/Opened",
            "demo/Tail",
        ] {
            assert_eq!(kept(select(&[on(mixin)])), [false, false], "{mixin}");
        }
        for target in [BEACON_CLASS, MOB_EFFECTS_CLASS] {
            let mut selection = select(&[own]);
            selection.mark_incomplete(&[target.to_owned()].into());
            assert_eq!(kept(selection), [false, false], "{target}");
        }
        let mut edited = select(&[own]);
        edited.replace_mixins(|_, m| Some(Arc::new(m.opaque("its plugin may edit it".into()))));
        assert_eq!(kept(edited), [false, false]);
        let mut host = StdHost::new();
        assert!(host.game_beacon_effects_kept(&mut |_| false));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.game_beacon_effects_kept(&mut |_| true));
    }

    /// `Ingredient.CODEC` beside Fabric API's own Mixin, which stores it anew: kept by that
    /// Mixin's bytes alone, and not with any other Mixin that stores it or one on the codec inside.
    #[test]
    fn ingredient_codec_requires_untouched_codec_and_helpers() {
        const HOLDER_SET_CODEC: &str = "net/minecraft/core/registries/codec/HolderSetCodec";
        let store = "@Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC;\n\
             @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) { CODEC = null; } }";
        let on = |target: &str| {
            format!(
                "import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"{}\") public class",
                target.replace('/', ".")
            )
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            (
                "demo/IngredientStore.java".into(),
                format!(
                    "package demo; {} IngredientStore {{ {store}",
                    on(INGREDIENT_CLASS)
                ),
            ),
            (
                "demo/IngredientRead.java".into(),
                format!(
                    "package demo; {} IngredientRead {{ @Shadow @Final public static com.mojang.serialization.Codec CODEC; }}",
                    on(INGREDIENT_CLASS)
                ),
            ),
            (
                "demo/InsideStore.java".into(),
                format!(
                    "package demo; {} InsideStore {{ @Inject(method = \"encode\", at = @At(\"HEAD\"), cancellable = true) private void hook(CallbackInfo ci) {{}} }}",
                    on(HOLDER_SET_CODEC)
                ),
            ),
            (
                "demo/ItemHover.java".into(),
                format!(
                    "package demo; {} ItemHover {{ @Inject(method = \"appendHoverText\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{}} }}",
                    on(crate::runtime::ITEM_CLASS)
                ),
            ),
            (
                "demo/ItemStore.java".into(),
                format!(
                    "package demo; {} ItemStore {{ {store}",
                    on(crate::runtime::ITEM_CLASS)
                ),
            ),
            (
                "demo/ItemAir.java".into(),
                format!(
                    "package demo; {} ItemAir {{ @Inject(method = \"lambda$static$0\", at = @At(\"HEAD\"), cancellable = true) private static void hook(CallbackInfo ci) {{ ci.cancel(); }} }}",
                    on(crate::runtime::ITEM_CLASS)
                ),
            ),
        ]) else {
            return;
        };
        let kept = |mixins: &[(&str, &str)]| {
            let selected: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|(name, target)| ((*name).to_owned(), [(*target).to_owned()].into()))
                .collect();
            let selection = Selection::build(&selected, Vec::new(), &|name| classes.get(name));
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            let [built, cached] = [selection, cached].map(|selection| {
                let mut host = StdHost::new();
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                host.game_ingredient_codec_kept()
            });
            assert_eq!(built, cached);
            built
        };
        assert!(kept(&[]));
        assert!(kept(&[("demo/IngredientRead", INGREDIENT_CLASS)]));
        // `Item.CODEC` inside: a Mixin elsewhere on `Item` leaves it alone.
        assert!(kept(&[("demo/ItemHover", crate::runtime::ITEM_CLASS)]));
        for beside in [
            ("demo/IngredientStore", INGREDIENT_CLASS),
            ("demo/InsideStore", HOLDER_SET_CODEC),
            ("demo/ItemStore", crate::runtime::ITEM_CLASS),
            ("demo/ItemAir", crate::runtime::ITEM_CLASS),
        ] {
            assert!(!kept(&[beside]), "{beside:?}");
        }
    }

    #[test]
    fn b9_fabric_ingredient_mixin_is_not_treated_as_vanilla_codec() {
        let wrapper = "net/fabricmc/fabric/mixin/recipe/ingredient/IngredientMixin";
        let (package, name) = wrapper.rsplit_once('/').unwrap();
        let store = "@Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC;\n\
             @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void injectCodec(CallbackInfo ci) { CODEC = null; } }";
        let on = |target: &str| {
            format!(
                "import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; \
                 import org.spongepowered.asm.mixin.injection.callback.*; \
                 @Mixin(targets = \"{}\") public class",
                target.replace('/', ".")
            )
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            (
                format!("{wrapper}.java"),
                format!(
                    "package {}; {} {name} {{ {store}",
                    package.replace('/', "."),
                    on(INGREDIENT_CLASS)
                ),
            ),
            (
                "demo/IngredientRead.java".into(),
                format!(
                    "package demo; {} IngredientRead {{ @Shadow @Final public static com.mojang.serialization.Codec CODEC; }}",
                    on(INGREDIENT_CLASS)
                ),
            ),
        ]) else {
            return;
        };
        let select = |name: &str| {
            let rows: BTreeMap<String, BTreeSet<String>> =
                [(name.to_owned(), [INGREDIENT_CLASS.to_owned()].into())].into();
            Selection::build(&rows, Vec::new(), &|c| classes.get(c))
        };
        // Negative twin: read-only @Shadow Mixin on Ingredient keeps vanilla Ingredient.CODEC.
        let mut clean = StdHost::new();
        clean.install_game_mixins(GameMixins::Selected(Arc::new(select(
            "demo/IngredientRead",
        ))));
        assert!(clean.game_ingredient_codec_kept());

        // Offending case: Fabric IngredientMixin replaces Ingredient.CODEC with EitherCodec
        // wrapper and must NOT be admitted as equal to vanilla.
        let mut mixed = StdHost::new();
        mixed.install_game_mixins(GameMixins::Selected(Arc::new(select(wrapper))));
        assert!(!mixed.game_ingredient_codec_kept());
    }

    /// Which Mixins leave `Block.asItem()` of a vanilla block the row `Items.<clinit>` wrote.
    #[test]
    fn vanilla_block_items_survive_mixins_off_the_rows() {
        const BLOCK_ITEM: &str = "net.minecraft.world.item.BlockItem";
        const ITEM: &str = "net.minecraft.world.item.Item";
        const BLOCK: &str = "net.minecraft.world.level.block.Block";
        const LEVEL: &str = "net.minecraft.server.level.ServerLevel";
        const MODELS: &str = "net.minecraft.client.renderer.block.BuiltInBlockModels";
        let map = "@Shadow @Final public static java.util.Map BY_BLOCK;";
        let head = |method: &str| {
            format!(
                "public class NAME {{ @Inject(method = \"{method}\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{}} }}"
            )
        };
        let rows: Vec<(&str, &str, String, bool)> = vec![
            ("RowsHover", ITEM, head("appendHoverText"), true),
            ("RowsPlace", BLOCK_ITEM, head("place"), true),
            ("RowsDrop", BLOCK, head("popResource"), true),
            (
                "RowsLevelRead",
                ITEM,
                format!(
                    "public class NAME {{ {map} @Inject(method = \"use\", at = @At(\"HEAD\")) private void hook({LEVEL} level, CallbackInfo ci) {{ BY_BLOCK.clear(); }} }}"
                ),
                true,
            ),
            (
                "RowsRead",
                ITEM,
                format!(
                    "public class NAME {{ {map} @Inject(method = \"use\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{ BY_BLOCK.clear(); }} }}"
                ),
                false,
            ),
            (
                "RowsModels",
                MODELS,
                format!(
                    "public class NAME {{ @Inject(method = \"addDefaults\", at = @At(\"TAIL\")) private static void hook({MODELS}.Builder builder, CallbackInfo ci) {{ {ITEM}.BY_BLOCK.clear(); }} }}"
                ),
                true,
            ),
            (
                "RowsModelsRead",
                MODELS,
                format!(
                    "public class NAME {{ @Inject(method = \"addDefaults\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) {{ {ITEM}.BY_BLOCK.clear(); }} }}"
                ),
                false,
            ),
            (
                "RowsAccessor",
                ITEM,
                "public interface NAME { @Accessor(\"BY_BLOCK\") static java.util.Map demo$map() { throw new AssertionError(); } }".into(),
                false,
            ),
            ("RowsByBlock", ITEM, head("byBlock").replace("private void", "private static void"), false),
            (
                "RowsUnfollowed",
                ITEM,
                "public class NAME { @Inject(method = \"use\", at = @At(\"HEAD\")) private void hook(demo.Opaque other, CallbackInfo ci) { other.run(); } }".into(),
                false,
            ),
            (
                "RowsReflect",
                ITEM,
                format!(
                    "public class NAME {{ @Inject(method = \"use\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{ try {{ {ITEM}.class.getField(\"BY_BLOCK\"); }} catch (Exception e) {{}} }} }}"
                ),
                false,
            ),
            (
                "RowsBlockSetter",
                BLOCK_ITEM,
                "public interface NAME { @Mutable @Accessor(\"block\") void demo$set(Object block); }".into(),
                false,
            ),
            ("RowsRegister", BLOCK_ITEM, head("registerBlocks"), false),
            ("RowsAsItem", BLOCK, head("asItem"), false),
            (
                "RowsMelon",
                "net.minecraft.world.level.block.MelonBlock",
                format!("public class NAME {{ public {ITEM} asItem() {{ return null; }} }}"),
                false,
            ),
            (
                "RowsField",
                BLOCK,
                format!(
                    "public class NAME {{ @Shadow private {ITEM} item; @Inject(method = \"popResource\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{ item = null; }} }}"
                ),
                false,
            ),
            (
                "RowsItems",
                "net.minecraft.world.item.Items",
                head("<clinit>").replace("private void", "private static void"),
                false,
            ),
        ];
        let mut sources = vec![
            (
                "net/minecraft/server/level/ServerLevel.java".to_owned(),
                "package net.minecraft.server.level; public class ServerLevel {}".to_owned(),
            ),
            (
                "demo/Opaque.java".to_owned(),
                "package demo; public interface Opaque { void run(); }".to_owned(),
            ),
        ];
        sources.push((
            "net/minecraft/world/item/Item.java".to_owned(),
            "package net.minecraft.world.item; public class Item { public static java.util.Map BY_BLOCK; }"
                .to_owned(),
        ));
        sources.push((
            "net/minecraft/client/renderer/block/BuiltInBlockModels.java".to_owned(),
            "package net.minecraft.client.renderer.block; public class BuiltInBlockModels { public static class Builder {} }"
                .to_owned(),
        ));
        sources.extend(
            rows.iter()
                .map(|(name, target, body, _)| mixin(name, target, &body.replace("NAME", name))),
        );
        let Some(classes) = classes(&sources) else {
            return;
        };
        for (name, target, _, kept) in rows {
            let selected = [(format!("demo/{name}"), [target.replace('.', "/")].into())].into();
            let selection = Selection::build(&selected, Vec::new(), &|name| classes.get(name));
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            assert_eq!(host.vanilla_block_items_kept(), kept, "{name}");
            // A mod that builds the client's block models itself runs their handlers.
            let (owner, method, descriptor) = BLOCK_MODELS;
            let models = MethodRef {
                owner: owner.into(),
                name: method.into(),
                descriptor: descriptor.into(),
            };
            crate::runtime::Host::invoke(&mut host, &models, &[Value::Ref(None)]).unwrap();
            assert_eq!(crate::runtime::Host::counted_unknown_method_calls(&host, &models), 1);
            let kept = kept && name != "RowsModels";
            assert_eq!(
                host.vanilla_block_items_kept(),
                kept,
                "{name} after its models"
            );
        }
        let mut host = StdHost::new();
        assert!(host.vanilla_block_items_kept());
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.vanilla_block_items_kept());
    }

    #[test]
    fn b5_vanilla_block_items_refuses_subclass_register_blocks_and_play_server_level_handlers() {
        const DOUBLE_HIGH: &str = "net.minecraft.world.item.DoubleHighBlockItem";
        const ITEM: &str = "net.minecraft.world.item.Item";
        const LEVEL: &str = "net.minecraft.server.level.ServerLevel";
        let Some(classes) = classes(&[
            (
                "net/minecraft/world/item/Item.java".into(),
                "package net.minecraft.world.item; public class Item { public static java.util.Map BY_BLOCK; }".into(),
            ),
            (
                "net/minecraft/server/level/ServerLevel.java".into(),
                "package net.minecraft.server.level; public class ServerLevel {}".into(),
            ),
            mixin(
                "CleanDoubleHigh",
                DOUBLE_HIGH,
                "public class CleanDoubleHigh { @Unique private void demo$noop() {} }",
            ),
            mixin(
                "DropDoubleHighRegister",
                DOUBLE_HIGH,
                "public class DropDoubleHighRegister { public void registerBlocks(java.util.Map map, net.minecraft.world.item.Item item) {} }",
            ),
            mixin(
                "PlayLevelMutator",
                ITEM,
                &format!(
                    "public class PlayLevelMutator {{ @Shadow @Final public static java.util.Map BY_BLOCK; \
                     @Inject(method = \"use\", at = @At(\"HEAD\")) private void hook({LEVEL} level, CallbackInfo ci) {{ BY_BLOCK.clear(); }} }}"
                ),
            ),
        ]) else {
            return;
        };
        // Negative twin: unrelated @Unique method on DoubleHighBlockItem stays exact.
        let clean = host(
            &classes,
            &[(
                "demo/CleanDoubleHigh",
                "net/minecraft/world/item/DoubleHighBlockItem",
            )],
        );
        assert!(clean.vanilla_block_items_kept());
        // Offending 1: merged empty registerBlocks on DoubleHighBlockItem must close the gate.
        let dropped = host(
            &classes,
            &[(
                "demo/DropDoubleHighRegister",
                "net/minecraft/world/item/DoubleHighBlockItem",
            )],
        );
        assert!(!dropped.vanilla_block_items_kept());
        // Offending 2: ServerLevel handler mutating BY_BLOCK must close the gate during play.
        let mut play = host(&classes, &[("demo/PlayLevelMutator", crate::runtime::ITEM_CLASS)]);
        play.set_game_event_firing(Some(crate::runtime::events::EventFiring::new(
            crate::runtime::events::GameEvent::ServerTickEnd,
            crate::runtime::events::EventFacade::default().into(),
            crate::runtime::events::EventContext::default(),
        )));
        assert!(!play.vanilla_block_items_kept());
    }

    #[test]
    fn b4_vanilla_map_color_refuses_dyecolor_lambdas_and_play_level_handlers() {
        const DYE: &str = "net.minecraft.world.item.DyeColor";
        const PROPERTIES: &str = "net.minecraft.world.level.block.state.BlockBehaviour$Properties";
        const BLOCK: &str = "net.minecraft.world.level.block.Block";
        let Some(classes) = classes(&[
            (
                "net/minecraft/world/level/material/MapColor.java".into(),
                "package net.minecraft.world.level.material; public class MapColor {}".into(),
            ),
            (
                "net/minecraft/world/item/DyeColor.java".into(),
                "package net.minecraft.world.item; public class DyeColor { public net.minecraft.world.level.material.MapColor getMapColor() { return null; } }".into(),
            ),
            (
                "net/minecraft/world/level/block/state/BlockBehaviour.java".into(),
                "package net.minecraft.world.level.block.state; public class BlockBehaviour { \
                 public static class Properties { public Properties mapColor(net.minecraft.world.level.material.MapColor c) { return this; } } }".into(),
            ),
            (
                "net/minecraft/world/level/Level.java".into(),
                "package net.minecraft.world.level; public class Level {}".into(),
            ),
            mixin(
                "DyeUnrelated",
                DYE,
                "public class DyeUnrelated { @Inject(method = \"getName\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {} }",
            ),
            mixin(
                "DyeGetMapColor",
                DYE,
                "public class DyeGetMapColor { @Overwrite public net.minecraft.world.level.material.MapColor getMapColor() { return null; } }",
            ),
            mixin(
                "PropsLambdaMapColor",
                PROPERTIES,
                "public class PropsLambdaMapColor { @Overwrite private static net.minecraft.world.level.material.MapColor lambda$mapColor$0(net.minecraft.world.item.DyeColor d, Object s) { return null; } }",
            ),
            mixin(
                "PlayLevelRecolor",
                BLOCK,
                "public class PlayLevelRecolor { @Shadow protected net.minecraft.world.level.block.state.BlockBehaviour.Properties properties; \
                 @Inject(method = \"stepOn\", at = @At(\"HEAD\")) private void h(net.minecraft.world.level.Level level, CallbackInfo ci) { properties.mapColor(null); } }",
            ),
        ]) else {
            return;
        };
        // Negative twin: unrelated method on DyeColor keeps vanilla_map_color_kept exact.
        let clean = host(
            &classes,
            &[("demo/DyeUnrelated", "net/minecraft/world/item/DyeColor")],
        );
        assert!(clean.vanilla_map_color_kept("minecraft:white_wool"));
        // Offending 1: DyeColor.getMapColor() Mixin must close the gate.
        let dye = host(
            &classes,
            &[("demo/DyeGetMapColor", "net/minecraft/world/item/DyeColor")],
        );
        assert!(!dye.vanilla_map_color_kept("minecraft:white_wool"));
        // Offending 2: BlockBehaviour$Properties.lambda$mapColor$0 Mixin must close the gate.
        let lambda = host(
            &classes,
            &[("demo/PropsLambdaMapColor", crate::runtime::BLOCK_PROPERTIES_CLASS)],
        );
        assert!(!lambda.vanilla_map_color_kept("minecraft:white_wool"));
        // Offending 3: Level-taking recolor handler must close the gate once play is active.
        let mut play = host(&classes, &[("demo/PlayLevelRecolor", crate::runtime::BLOCK_CLASS)]);
        play.set_game_event_firing(Some(crate::runtime::events::EventFiring::new(
            crate::runtime::events::GameEvent::ServerTickEnd,
            crate::runtime::events::EventFacade::default().into(),
            crate::runtime::events::EventContext::default(),
        )));
        assert!(!play.vanilla_map_color_kept("minecraft:white_wool"));
    }

    #[test]
    fn bf2_beacon_accessor_rejects_second_mixin_empty_targets_and_bad_accessor() {
        let accessor = |name: &str, body: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo; import java.util.*; import org.spongepowered.asm.mixin.*; \
                     import org.spongepowered.asm.mixin.gen.*; \
                     @Mixin(targets = \"net.minecraft.world.level.block.entity.BeaconBlockEntity\") \
                     public interface {name} {{ {body} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            accessor(
                "FirstBeacon",
                "@Accessor(\"BEACON_EFFECTS\") static List getEffects() { throw new AssertionError(); }",
            ),
            accessor(
                "SecondBeacon",
                "@Mutable @Accessor(\"BEACON_EFFECTS\") static void setEffects(List l) { throw new AssertionError(); }",
            ),
            accessor(
                "WrongDescBeacon",
                "@Accessor(\"BEACON_EFFECTS\") static Object getEffects() { throw new AssertionError(); }",
            ),
            accessor(
                "NoMutableSetterBeacon",
                "@Accessor(\"BEACON_EFFECTS\") static void setEffects(List l) { throw new AssertionError(); }",
            ),
        ]) else {
            return;
        };
        let select = |mixins: &[&str]| {
            let selected: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|m| ((*m).to_owned(), [BEACON_CLASS.to_owned()].into()))
                .collect();
            Selection::build(&selected, Vec::new(), &|name| classes.get(name))
        };
        // Negative twin: single valid static accessor passes only when that specific Mixin is routed.
        let mut single = StdHost::new();
        single.install_game_mixins(GameMixins::Selected(Arc::new(select(&[
            "demo/FirstBeacon",
        ]))));
        assert!(single.game_beacon_effects_kept(&mut |m| m == "demo/FirstBeacon"));
        assert!(!single.game_beacon_effects_kept(&mut |m| m == "demo/SecondBeacon"));
        assert!(!single.game_beacon_effects_kept(&mut |_| false));

        // Offending 1 (reviewer's smallest input): two static accessors on BeaconBlockEntity
        // must NEVER both be admitted; any second Mixin closes the gate.
        let mut two = StdHost::new();
        two.install_game_mixins(GameMixins::Selected(Arc::new(select(&[
            "demo/FirstBeacon",
            "demo/SecondBeacon",
        ]))));
        assert!(
            !two.game_beacon_effects_kept(&mut |_| true),
            "BF2: second Mixin on BeaconBlockEntity must not be admitted"
        );

        // Offending 2 (second of same kind): wrong descriptor and non-@Mutable setter must fail.
        for bad in ["demo/WrongDescBeacon", "demo/NoMutableSetterBeacon"] {
            let mut h = StdHost::new();
            h.install_game_mixins(GameMixins::Selected(Arc::new(select(&[bad]))));
            assert!(
                !h.game_beacon_effects_kept(&mut |_| true),
                "BF2: {bad} must not pass beacon_accessor"
            );
        }

        // Offending 3: empty s.targets must fail (not vacuously true).
        let mut empty_targets = select(&["demo/FirstBeacon"]);
        empty_targets.replace_mixins(|_, m| {
            let mut copy = (**m).clone();
            let mut summary = (*copy.summary).clone();
            summary.targets.clear();
            copy.summary = Arc::new(summary);
            Some(Arc::new(copy))
        });
        let mut h_empty = StdHost::new();
        h_empty.install_game_mixins(GameMixins::Selected(Arc::new(empty_targets)));
        assert!(
            !h_empty.game_beacon_effects_kept(&mut |_| true),
            "BF2: empty targets must not pass beacon_accessor"
        );
    }

    /// BF1: verify against the 26.3 server/client jar that every game method name, field name,
    /// and JVM descriptor mentioned by the PR #778 gates exists verbatim in the declared 26.3 jar.
    #[test]
    #[ignore = "requires DECAF_VANILLA_JAR, the 26.3 server or client jar"]
    fn gate_member_names_and_descriptors_exist_in_26_3_jar() {
        let path = std::env::var_os("DECAF_VANILLA_JAR")
            .expect("set DECAF_VANILLA_JAR to the 26.3 server/client jar");
        let raw_bytes = std::fs::read(&path).unwrap();
        let inner_bytes = {
            let mut outer = zip::ZipArchive::new(std::io::Cursor::new(&raw_bytes)).unwrap();
            if let Ok(mut nested) = outer.by_name("META-INF/versions/26.3/server-26.3.jar") {
                let mut buf = Vec::new();
                std::io::Read::read_to_end(&mut nested, &mut buf).unwrap();
                buf
            } else {
                raw_bytes
            }
        };
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(inner_bytes)).unwrap();
        let mut cache: BTreeMap<String, ClassFile> = BTreeMap::new();
        fn load_class<'a>(
            archive: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
            cache: &'a mut BTreeMap<String, ClassFile>,
            owner: &str,
        ) -> &'a ClassFile {
            cache.entry(owner.to_owned()).or_insert_with(|| {
                let entry_name = format!("{owner}.class");
                let mut entry = archive
                    .by_name(&entry_name)
                    .unwrap_or_else(|e| panic!("missing class {entry_name} in 26.3 jar: {e}"));
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                ClassFile::parse(&bytes).unwrap()
            })
        }

        let mut methods: Vec<(&str, &str, &str)> = Vec::new();
        methods.extend_from_slice(crate::runtime::hotspot_api::particles::GATE_METHODS);
        methods.extend(crate::runtime::item_constructors::gate_methods());
        methods.extend_from_slice(crate::runtime::facade_uuid::GATE_METHODS);
        methods.extend_from_slice(crate::runtime::host_registry_holder::ITEM_HOLDER_GATE_METHODS);
        for &(class, init_desc) in &crate::runtime::vanilla_block_item::BLOCK_ITEM_INITS {
            methods.push((class, "<init>", init_desc));
        }
        methods.extend_from_slice(&[
            (
                "net/minecraft/world/item/DyeColor",
                "<init>",
                "(Ljava/lang/String;IILjava/lang/String;ILnet/minecraft/world/level/material/MapColor;Lnet/minecraft/world/level/material/MapColor;II)V",
            ),
            (
                "net/minecraft/world/item/DyeColor",
                "getMapColor",
                "()Lnet/minecraft/world/level/material/MapColor;",
            ),
            (
                crate::runtime::ITEM_CLASS,
                "byBlock",
                "(Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/world/item/Item;",
            ),
            (
                "net/minecraft/world/item/BlockItem",
                "registerBlocks",
                "(Ljava/util/Map;Lnet/minecraft/world/item/Item;)V",
            ),
            (
                "net/minecraft/world/item/BlockItem",
                "getBlock",
                "()Lnet/minecraft/world/level/block/Block;",
            ),
            (
                crate::runtime::BLOCK_CLASS,
                "asItem",
                "()Lnet/minecraft/world/item/Item;",
            ),
            (
                crate::runtime::BLOCK_CLASS,
                "defaultMapColor",
                "()Lnet/minecraft/world/level/material/MapColor;",
            ),
        ]);

        fn has_method(
            archive: &mut zip::ZipArchive<std::io::Cursor<Vec<u8>>>,
            cache: &mut BTreeMap<String, ClassFile>,
            owner: &str,
            name: &str,
            desc: &str,
        ) -> bool {
            let mut current = owner.to_owned();
            let mut hops = 0;
            while !current.is_empty() && current != "java/lang/Object" && hops < 16 {
                hops += 1;
                let cf = load_class(archive, cache, &current);
                if cf
                    .methods
                    .iter()
                    .any(|m| m.name == name && m.descriptor == desc)
                {
                    return true;
                }
                current = cf.super_name.clone();
            }
            false
        }

        let mut missing = Vec::new();
        for (owner, name, desc) in &methods {
            if !has_method(&mut archive, &mut cache, owner, name, desc) {
                missing.push(format!("METHOD {owner}#{name}{desc}"));
            }
        }

        let mut typed_fields: Vec<(&str, &str, &str)> = Vec::new();
        typed_fields.extend_from_slice(crate::runtime::hotspot_api::particles::GATE_FIELDS);
        typed_fields.extend_from_slice(crate::runtime::facade_uuid::GATE_FIELDS);
        typed_fields.extend_from_slice(crate::runtime::host_registry_holder::ITEM_HOLDER_GATE_FIELDS);
        typed_fields.extend_from_slice(&[
            (BEACON_CLASS, "BEACON_EFFECTS", "Ljava/util/List;"),
            (BEACON_CLASS, "VALID_EFFECTS", "Ljava/util/Set;"),
            (
                crate::runtime::host_ids::IDENTIFIER,
                "STREAM_CODEC",
                "Lnet/minecraft/network/codec/StreamCodec;",
            ),
            (
                "net/minecraft/network/codec/ByteBufCodecs",
                "STRING_UTF8",
                "Lnet/minecraft/network/codec/StreamCodec;",
            ),
            (
                INGREDIENT_CLASS,
                "CODEC",
                "Lcom/mojang/serialization/Codec;",
            ),
            (crate::runtime::ITEM_CLASS, "BY_BLOCK", "Ljava/util/Map;"),
            (
                "net/minecraft/world/item/DyeColor",
                "mapColor",
                "Lnet/minecraft/world/level/material/MapColor;",
            ),
        ]);
        for (owner, name, desc) in &typed_fields {
            let cf = load_class(&mut archive, &mut cache, owner);
            let found = cf
                .fields
                .iter()
                .any(|f| f.name == *name && f.descriptor == *desc);
            if !found {
                missing.push(format!("FIELD {owner}#{name}:{desc}"));
            }
        }

        let untyped_fields = crate::runtime::item_constructors::gate_fields();
        for (owner, name) in &untyped_fields {
            let cf = load_class(&mut archive, &mut cache, owner);
            let found = cf.fields.iter().any(|f| f.name == *name);
            if !found {
                missing.push(format!("FIELD {owner}#{name}"));
            }
        }

        assert!(
            missing.is_empty(),
            "BF1: 26.3 jar is missing {} gate member(s):\n{}",
            missing.len(),
            missing.join("\n")
        );
        eprintln!(
            "BF1 verified {} methods, {} typed fields, {} named fields against 26.3 jar",
            methods.len(),
            typed_fields.len(),
            untyped_fields.len()
        );
    }

    #[test]
    fn bf6_dyecolor_blockitem_init_modify_variable_and_descriptor_parsing() {
        const DYE: &str = "net.minecraft.world.item.DyeColor";
        const BLOCK_ITEM: &str = "net.minecraft.world.item.BlockItem";
        const DOUBLE_HIGH: &str = "net.minecraft.world.item.DoubleHighBlockItem";
        const ITEM: &str = "net.minecraft.world.item.Item";
        const BLOCK: &str = "net.minecraft.world.level.block.Block";
        const LEVEL: &str = "net.minecraft.world.level.Level";
        const SERVER_LEVEL: &str = "net.minecraft.server.level.ServerLevel";
        let Some(classes) = classes(&[
            (
                "org/spongepowered/asm/mixin/injection/ModifyVariable.java".into(),
                "package org.spongepowered.asm.mixin.injection; public @interface ModifyVariable { String[] method() default {}; At at(); boolean argsOnly() default false; int ordinal() default -1; }".into(),
            ),
            (
                "net/minecraft/world/level/material/MapColor.java".into(),
                "package net.minecraft.world.level.material; public class MapColor {}".into(),
            ),
            (
                "net/minecraft/world/item/DyeColor.java".into(),
                "package net.minecraft.world.item; public class DyeColor {}".into(),
            ),
            (
                "net/minecraft/world/level/block/Block.java".into(),
                "package net.minecraft.world.level.block; public class Block {}".into(),
            ),
            (
                "net/minecraft/world/level/block/state/BlockBehaviour.java".into(),
                "package net.minecraft.world.level.block.state; public class BlockBehaviour { \
                 public static class Properties { public Properties mapColor(net.minecraft.world.level.material.MapColor c) { return this; } } }".into(),
            ),
            (
                "net/minecraft/world/item/Item.java".into(),
                "package net.minecraft.world.item; public class Item { public static java.util.Map BY_BLOCK; }".into(),
            ),
            (
                "net/minecraft/world/level/Level.java".into(),
                "package net.minecraft.world.level; public class Level {}".into(),
            ),
            (
                "net/minecraft/server/level/ServerLevel.java".into(),
                "package net.minecraft.server.level; public class ServerLevel {}".into(),
            ),
            mixin(
                "DyeInitSwap",
                DYE,
                "public class DyeInitSwap { \
                 @ModifyVariable(method = \"<init>\", at = @At(\"HEAD\"), argsOnly = true, ordinal = 0) \
                 private static net.minecraft.world.level.material.MapColor swap(net.minecraft.world.level.material.MapColor c) { return c; } }",
            ),
            mixin(
                "BlockItemInitSwap",
                BLOCK_ITEM,
                "public class BlockItemInitSwap { \
                 @ModifyVariable(method = \"<init>\", at = @At(\"HEAD\"), argsOnly = true) \
                 private static net.minecraft.world.level.block.Block swap(net.minecraft.world.level.block.Block b) { return b; } }",
            ),
            mixin(
                "DoubleHighInitSwap",
                DOUBLE_HIGH,
                "public class DoubleHighInitSwap { \
                 @ModifyVariable(method = \"<init>\", at = @At(\"HEAD\"), argsOnly = true) \
                 private static net.minecraft.world.level.block.Block swap(net.minecraft.world.level.block.Block b) { return b; } }",
            ),
            mixin(
                "ReturnsServerLevel",
                ITEM,
                &format!(
                    "public class ReturnsServerLevel {{ @Shadow @Final public static java.util.Map BY_BLOCK; \
                     @Inject(method = \"getLevel\", at = @At(\"HEAD\")) private {SERVER_LEVEL} hook(CallbackInfo ci) {{ BY_BLOCK.clear(); return null; }} }}"
                ),
            ),
            mixin(
                "UniqueLevelHelper",
                BLOCK,
                &format!(
                    "public class UniqueLevelHelper {{ @Shadow protected net.minecraft.world.level.block.state.BlockBehaviour.Properties properties; \
                     @Unique private void helper({LEVEL} l) {{ properties.mapColor(null); }} }}"
                ),
            ),
        ]) else {
            return;
        };
        assert!(
            !host(
                &classes,
                &[("demo/DyeInitSwap", "net/minecraft/world/item/DyeColor")]
            )
            .vanilla_map_color_kept("minecraft:white_wool"),
            "BF6: DyeColor.<init> @ModifyVariable must close vanilla_map_color_kept"
        );
        assert!(
            !host(
                &classes,
                &[(
                    "demo/BlockItemInitSwap",
                    "net/minecraft/world/item/BlockItem"
                )]
            )
            .vanilla_block_items_kept(),
            "BF6: BlockItem.<init> @ModifyVariable must close vanilla_block_items_kept"
        );
        assert!(
            !host(
                &classes,
                &[(
                    "demo/DoubleHighInitSwap",
                    "net/minecraft/world/item/DoubleHighBlockItem"
                )]
            )
            .vanilla_block_items_kept(),
            "BF6: DoubleHighBlockItem.<init> @ModifyVariable must close vanilla_block_items_kept"
        );
        assert!(
            !host(&classes, &[("demo/ReturnsServerLevel", crate::runtime::ITEM_CLASS)])
                .vanilla_block_items_kept(),
            "BF6: return type ServerLevel must NOT trigger needs_server_level exemption"
        );
        assert!(
            !host(&classes, &[("demo/UniqueLevelHelper", crate::runtime::BLOCK_CLASS)])
                .vanilla_map_color_kept("minecraft:white_wool"),
            "BF6: non-injector @Unique taking Level must NOT trigger needs_level exemption"
        );
    }

    #[test]
    fn bf7_leaves_stream_codec_rejects_reflective_unsafe_and_unfollowed_helpers() {
        const IDENTIFIER: &str = crate::runtime::host_ids::IDENTIFIER;
        const DESCRIPTOR: &str = "Lnet/minecraft/network/codec/StreamCodec;";
        let Some(classes) = classes(&[
            (
                "demo/IdHelper.java".into(),
                "package demo; public interface IdHelper { void run(); }".into(),
            ),
            mixin(
                "CleanIdToString",
                "net.minecraft.resources.Identifier",
                "public class CleanIdToString { @Inject(method = \"toString\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {} }",
            ),
            mixin(
                "ReflectiveIdToString",
                "net.minecraft.resources.Identifier",
                "public class ReflectiveIdToString { @Inject(method = \"toString\", at = @At(\"HEAD\")) \
                 private void h(CallbackInfo ci) throws Exception { \
                   java.lang.reflect.Field f = Object.class.getDeclaredField(\"x\"); f.set(null, null); } }",
            ),
            mixin(
                "UnfollowedIdToString",
                "net.minecraft.resources.Identifier",
                "public class UnfollowedIdToString { private static demo.IdHelper H; \
                 @Inject(method = \"toString\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) { H.run(); } }",
            ),
        ]) else {
            return;
        };
        let with_decisions = |mixin_name: &str| {
            let mut h = host(&classes, &[(mixin_name, IDENTIFIER)]);
            h.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin_name}\t1\t{IDENTIFIER}")])
                    .unwrap(),
            );
            h
        };
        // Negative twin: clean complete non-reflective toString hook keeps STREAM_CODEC.
        let clean = with_decisions("demo/CleanIdToString");
        assert!(clean.identifier_stream_codec_exact());
        assert!(clean.game_static_final_kept(IDENTIFIER, "STREAM_CODEC", DESCRIPTOR));

        // Offending 1: reflective write outside <clinit> must fail both leaves_stream_codec and game_static_final_kept.
        let refl = with_decisions("demo/ReflectiveIdToString");
        assert!(
            !refl.identifier_stream_codec_exact(),
            "BF7: reflective Mixin on Identifier must fail identifier_stream_codec_exact"
        );
        assert!(
            !refl.game_static_final_kept(IDENTIFIER, "STREAM_CODEC", DESCRIPTOR),
            "BF7: reflective Mixin on Identifier must fail game_static_final_kept"
        );

        // Offending 2: unfollowed interface helper outside <clinit> must fail both.
        let unfollowed = with_decisions("demo/UnfollowedIdToString");
        assert!(
            !unfollowed.identifier_stream_codec_exact(),
            "BF7: unfollowed helper on Identifier must fail identifier_stream_codec_exact"
        );
        assert!(
            !unfollowed.game_static_final_kept(IDENTIFIER, "STREAM_CODEC", DESCRIPTOR),
            "BF7: unfollowed helper on Identifier must fail game_static_final_kept"
        );
    }

    #[test]
    fn b3_ingredient_codec_static_field_is_counted_under_ingredient_mixin() {
        use crate::runtime::{Host, HostKind, MethodRef, Value};
        const HOLDER_SET_CODEC: &str = "net/minecraft/core/registries/codec/HolderSetCodec";
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            mixin(
                "IngredientRead2",
                "net.minecraft.world.item.crafting.Ingredient",
                "public class IngredientRead2 { @Shadow @Final public static com.mojang.serialization.Codec CODEC; }",
            ),
            mixin(
                "IngredientWrap2",
                "net.minecraft.world.item.crafting.Ingredient",
                "public class IngredientWrap2 { @Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC; \
                 @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void h(CallbackInfo ci) { CODEC = null; } }",
            ),
            mixin(
                "HolderSetWrap2",
                "net.minecraft.core.registries.codec.HolderSetCodec",
                "public class HolderSetWrap2 { @Inject(method = \"decode\", at = @At(\"HEAD\")) private void h(CallbackInfo ci) {} }",
            ),
        ]) else {
            return;
        };
        let field = MethodRef {
            owner: INGREDIENT_CLASS.into(),
            name: "CODEC".into(),
            descriptor: "Lcom/mojang/serialization/Codec;".into(),
        };
        // Negative twin: read-only Mixin still returns DfuCodec with 0 counts.
        let mut clean = host(&classes, &[("demo/IngredientRead2", INGREDIENT_CLASS)]);
        let val = clean.get_static(&field).unwrap();
        assert_eq!(clean.unknown_host_call_count(), 0);
        assert!(matches!(val, Value::Host(h) if h.kind() == HostKind::DfuCodec));

        // Offending 1 (reviewer's smallest input): IngredientMixin mutating CODEC must count and not return DfuCodec.
        let mut mixed = host(&classes, &[("demo/IngredientWrap2", INGREDIENT_CLASS)]);
        let val = mixed.get_static(&field).unwrap();
        assert_eq!(
            mixed.unknown_host_call_count(),
            1,
            "Driver B3: Ingredient.CODEC under IngredientMixin must be counted"
        );
        assert!(!matches!(val, Value::Host(h) if h.kind() == HostKind::DfuCodec));

        // Offending 2 (second of same kind): Mixin on HolderSetCodec must also count Ingredient.CODEC.
        let mut holder_mixed = host(&classes, &[("demo/HolderSetWrap2", HOLDER_SET_CODEC)]);
        let val = holder_mixed.get_static(&field).unwrap();
        assert_eq!(
            holder_mixed.unknown_host_call_count(),
            1,
            "Driver B3: Ingredient.CODEC under HolderSetCodec Mixin must be counted"
        );
        assert!(!matches!(val, Value::Host(h) if h.kind() == HostKind::DfuCodec));
    }

    /// Which Mixins leave `Blocks.STONE.defaultMapColor()` the color `Blocks.<clinit>` gave it.
    #[test]
    fn a_vanilla_map_color_survives_mixins_off_the_builder() {
        const BLOCKS: &str = "net.minecraft.world.level.block.Blocks";
        const BLOCK: &str = "net.minecraft.world.level.block.Block";
        const FENCE: &str = "net.minecraft.world.level.block.FenceBlock";
        const BEHAVIOUR: &str = "net.minecraft.world.level.block.state.BlockBehaviour";
        const PROPERTIES: &str = "net.minecraft.world.level.block.state.BlockBehaviour$Properties";
        const COLOR: &str = "net.minecraft.world.level.material.MapColor";
        const PROPS: &str = "BlockBehaviour.Properties";
        let head = |method: &str, args: &str, code: &str| {
            format!(
                "public class NAME {{ @Shadow protected {PROPS} properties; @Inject(method = \"{method}\", at = @At(\"HEAD\")) private void hook({args}CallbackInfo ci) {{ {code} }} }}"
            )
        };
        let register = |id: &str| {
            format!(
                "public class NAME {{ @ModifyArg(method = \"<clinit>\", at = @At(value = \"FIELD\", target = \"Lnet/minecraft/references/BlockItemIds;{id}:Lnet/minecraft/references/BlockItemId;\")) private static {PROPS} hook({PROPS} old) {{ return old.strength(1f); }} }}"
            )
        };
        let recolor = "properties.mapColor(null);";
        let stored = "public class NAME { @Inject(method = \"bootStrap\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) { demo.Store.held.mapColor(null); } }";
        let rows: Vec<(&str, &str, String, bool)> = vec![
            ("ColorQuiet", FENCE, head("connectsTo", "", ""), true),
            // Reading a builder, and coloring one of the mod's own, are both fine alone.
            ("ColorRead", BEHAVIOUR, head("getSoundType", "", "properties.strength(1f);"), true),
            (
                "ColorOwn",
                FENCE,
                head("connectsTo", "", &format!("new {PROPS}().mapColor(null);"))
                    .replace(&format!("@Shadow protected {PROPS} properties;"), ""),
                true,
            ),
            (
                "ColorLevel",
                BLOCK,
                head("stepOn", "net.minecraft.world.level.Level level, ", recolor),
                true,
            ),
            ("ColorOther", BLOCKS, register("DIRT"), true),
            ("ColorSet", BLOCK, head("popResource", "", recolor), false),
            ("ColorInit", FENCE, head("<init>", "", recolor), false),
            (
                "ColorSwap",
                BEHAVIOUR,
                head("getSoundType", "", "properties = null;")
                    .replace("@Shadow", "@Shadow @Final @Mutable"),
                false,
            ),
            (
                "ColorHandedOn",
                BLOCK,
                head("<init>", "demo.Sink sink, ", "sink.take(properties);"),
                false,
            ),
            (
                "ColorStored",
                "net.minecraft.server.Bootstrap",
                stored.to_owned(),
                false,
            ),
            ("ColorThis", BLOCKS, register("STONE"), false),
            (
                "ColorAnswer",
                FENCE,
                format!("public class NAME {{ public {COLOR} defaultMapColor() {{ return null; }} }}"),
                false,
            ),
            (
                "ColorBuilder",
                PROPERTIES,
                "public class NAME { @Inject(method = \"mapColor\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {} }".into(),
                false,
            ),
            (
                "ColorConstant",
                COLOR,
                "public class NAME { @Shadow @Mutable @Final public static Object STONE; }".into(),
                false,
            ),
        ];
        let mut sources: Vec<(String, String)> = [
            (
                "net/minecraft/world/level/block/state/BlockBehaviour.java",
                "package net.minecraft.world.level.block.state; public class BlockBehaviour { public static class Properties {\n\
                 public Properties mapColor(net.minecraft.world.level.material.MapColor c) { return this; } public Properties strength(float f) { return this; } } }",
            ),
            (
                "net/minecraft/world/level/material/MapColor.java",
                "package net.minecraft.world.level.material; public class MapColor {}",
            ),
            (
                "net/minecraft/world/level/Level.java",
                "package net.minecraft.world.level; public class Level {}",
            ),
            (
                "demo/Sink.java",
                "package demo; public interface Sink { void take(Object value); }",
            ),
            (
                "demo/Store.java",
                "package demo; public class Store { public static net.minecraft.world.level.block.state.BlockBehaviour.Properties held; }",
            ),
        ]
        .map(|(path, text)| (path.to_owned(), text.to_owned()))
        .into();
        sources.extend(rows.iter().map(|(name, target, body, _)| {
            let body = body
                .replace("NAME", name)
                .replace(PROPS, &format!("{BEHAVIOUR}.Properties"));
            mixin(name, target, &body)
        }));
        let Some(classes) = classes(&sources) else {
            return;
        };
        for (name, target, _, kept) in rows {
            let host = host(
                &classes,
                &[(&format!("demo/{name}"), &target.replace('.', "/"))],
            );
            assert_eq!(
                host.vanilla_map_color_kept("minecraft:stone"),
                kept,
                "{name}"
            );
        }
        let mut host = StdHost::new();
        assert!(host.vanilla_map_color_kept("minecraft:stone"));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.vanilla_map_color_kept("minecraft:stone"));
    }

    /// Without pinned bytes `StructurePoolElement.CODEC` gets the class-level rule alone.
    #[test]
    fn pool_element_codec_survives_only_mixins_that_read() {
        let element = |name: &str, body: &str| {
            mixin(
                name,
                &POOL_ELEMENT_CLASS.replace('/', "."),
                &body.replace("NAME", name),
            )
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            element(
                "PoolReader",
                "public interface NAME { @Accessor(\"projection\") Object demo$get(); }",
            ),
            element(
                "PoolSetter",
                "public interface NAME { @Mutable @Accessor(\"CODEC\") static void demo$set(com.mojang.serialization.Codec codec) { throw new AssertionError(); } }",
            ),
            element(
                "PoolMutable",
                "public class NAME { @Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC; }",
            ),
            element(
                "PoolStore",
                "public class NAME { @Shadow public static com.mojang.serialization.Codec CODEC;\n\
                 @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void hook(CallbackInfo ci) { CODEC = null; } }",
            ),
            element(
                "PoolDispatch",
                "public class NAME { @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/Codec;dispatch(Ljava/lang/String;Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static Object key(Object old) { return null; } }",
            ),
        ]) else {
            return;
        };
        for (name, kept) in [
            ("demo/PoolReader", true),
            ("demo/PoolSetter", false),
            ("demo/PoolMutable", false),
            ("demo/PoolStore", false),
            ("demo/PoolDispatch", false),
        ] {
            let host = host(&classes, &[(name, POOL_ELEMENT_CLASS)]);
            assert_eq!(host.game_pool_element_codec_kept(), kept, "{name}");
        }
        // Every selected Mixin has to pass, not one of them.
        let both = host(
            &classes,
            &[
                ("demo/PoolReader", POOL_ELEMENT_CLASS),
                ("demo/PoolStore", POOL_ELEMENT_CLASS),
            ],
        );
        assert!(!both.game_pool_element_codec_kept());
        assert!(StdHost::new().game_pool_element_codec_kept());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.game_pool_element_codec_kept());
    }

    /// `SlotDisplay` has no pinned dataflow. A Mixin that may store its `CODEC` or that has code
    /// in `<clinit>` closes the read, and so does a selection that may have missed one.
    #[test]
    fn slot_display_codec_survives_only_mixins_that_read() {
        const SLOT: &str = "net/minecraft/world/item/crafting/display/SlotDisplay";
        let slot = |name: &str, body: &str| mixin(name, &SLOT.replace('/', "."), body);
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            slot(
                "SlotReader",
                "public interface SlotReader { @Accessor(\"STREAM_CODEC\") Object demo$get(); }",
            ),
            slot(
                "SlotSetter",
                "public interface SlotSetter { @Mutable @Accessor(\"CODEC\") static void demo$set(com.mojang.serialization.Codec codec) { throw new AssertionError(); } }",
            ),
            slot(
                "SlotMutable",
                "public class SlotMutable { @Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC; }",
            ),
            slot(
                "SlotStore",
                "public class SlotStore { @Shadow public static com.mojang.serialization.Codec CODEC;\n\
                 @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void hook(CallbackInfo ci) { CODEC = null; } }",
            ),
            slot(
                "SlotDispatch",
                "public class SlotDispatch { @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lcom/mojang/serialization/Codec;dispatch(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;\"))\n\
                 private static java.util.function.Function type(java.util.function.Function old) { return null; } }",
            ),
        ]) else {
            return;
        };
        let exact = |host: &StdHost| host.game_static_exact(SLOT, "CODEC", BIOME_CODEC_DESC);
        for (name, kept) in [
            ("demo/SlotReader", true),
            ("demo/SlotSetter", false),
            ("demo/SlotMutable", false),
            ("demo/SlotStore", false),
            ("demo/SlotDispatch", false),
        ] {
            assert_eq!(exact(&host(&classes, &[(name, SLOT)])), kept, "{name}");
        }
        // Every selected Mixin has to pass, not one of them.
        assert!(!exact(&host(
            &classes,
            &[("demo/SlotReader", SLOT), ("demo/SlotStore", SLOT)],
        )));
        assert!(exact(&StdHost::new()));
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!exact(&pending));
        let mut selection =
            Selection::build(&BTreeMap::new(), Vec::new(), &|name| classes.get(name));
        selection.mark_incomplete(&[SLOT.to_owned()].into());
        let mut unseen = StdHost::new();
        unseen.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        assert!(!exact(&unseen));
    }

    /// C2ME's Mixin replaces the field and passes by its bytes alone, never by its name, and only
    /// for [`StdHost::game_pool_element_codec_kept`].
    #[test]
    fn the_pool_codec_lock_is_known_by_its_bytes_only() {
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            (
                format!("{LOCKED_POOL_CODEC_MIXIN}.java"),
                "package com.ishland.c2me.fixes.chunkio.threading_issues.mixin;\n\
                 import com.ishland.c2me.fixes.chunkio.threading_issues.common.SynchronizedCodec;\n\
                 import com.mojang.serialization.Codec;\n\
                 import org.spongepowered.asm.mixin.*;\n\
                 import org.spongepowered.asm.mixin.injection.*;\n\
                 import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
                 @Mixin(targets = \"net.minecraft.world.level.levelgen.structure.pools.StructurePoolElement\")\n\
                 public class MixinStructurePoolElement {\n\
                   @Mutable @Shadow @Final public static Codec CODEC;\n\
                   @Inject(method = \"<clinit>\", at = @At(\"RETURN\"))\n\
                   private static void onCLInit(CallbackInfo info) { CODEC = new SynchronizedCodec(CODEC); }\n\
                 }\n"
                    .into(),
            ),
            (
                format!("{POOL_CODEC_LOCK}.java"),
                "package com.ishland.c2me.fixes.chunkio.threading_issues.common;\n\
                 public class SynchronizedCodec implements com.mojang.serialization.Codec {\n\
                   private final Object delegate;\n\
                   public SynchronizedCodec(com.mojang.serialization.Codec delegate) { this.delegate = delegate; }\n\
                 }\n"
                    .into(),
            ),
            mixin(
                "PoolStore",
                &POOL_ELEMENT_CLASS.replace('/', "."),
                "public class PoolStore { @Shadow public static com.mojang.serialization.Codec CODEC;\n\
                 @Inject(method = \"<clinit>\", at = @At(\"RETURN\")) private static void hook(CallbackInfo ci) { CODEC = null; } }",
            ),
        ]) else {
            return;
        };
        let build = |mixins: &[&str]| {
            let selected: BTreeMap<String, BTreeSet<String>> = mixins
                .iter()
                .map(|name| ((*name).to_owned(), [POOL_ELEMENT_CLASS.to_owned()].into()))
                .collect();
            Selection::build(&selected, Vec::new(), &|name| classes.get(name))
        };
        // Answers whether the defaults may capture the field, before and after the cache.
        let kept = |selection: Selection| {
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            let [built, cached] = [selection, cached].map(|selection| {
                let mut host = StdHost::new();
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                assert!(!host.game_static_exact(POOL_ELEMENT_CLASS, "CODEC", BIOME_CODEC_DESC));
                host.game_pool_element_codec_kept()
            });
            assert_eq!(built, cached);
            built
        };
        let alone = [LOCKED_POOL_CODEC_MIXIN];
        assert!(!build(&alone).on(POOL_ELEMENT_CLASS)[0].locked_pool_codec);
        assert!(!kept(build(&alone)));

        // As if the bytes were the pinned ones.
        let pinned = |mixins: &[&str], why: Option<&str>| {
            let mut selection = build(mixins);
            selection.replace_mixins(|_, m| {
                (m.summary.mixin == LOCKED_POOL_CODEC_MIXIN).then(|| {
                    let mut copy = why.map_or_else(|| (**m).clone(), |why| m.opaque(why.into()));
                    copy.locked_pool_codec = true;
                    Arc::new(copy)
                })
            });
            selection
        };
        assert!(kept(pinned(&alone, None)));
        assert!(!kept(pinned(&alone, Some("its plugin may edit the class"))));
        let beside = [LOCKED_POOL_CODEC_MIXIN, "demo/PoolStore"];
        assert!(!kept(pinned(&beside, None)));
        let mut lock = pinned(&alone, None);
        let mixins = lock.by_target[POOL_ELEMENT_CLASS].clone();
        lock.by_target.insert(POOL_CODEC_LOCK.to_owned(), mixins);
        assert!(!kept(lock));
        for target in [POOL_ELEMENT_CLASS, POOL_CODEC_LOCK] {
            let mut selection = pinned(&alone, None);
            selection.mark_incomplete(&[target.to_owned()].into());
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            assert!(!host.game_pool_element_codec_kept(), "{target}");
        }
    }

    /// `PackSource.BUILT_IN` is one object. A Mixin which may change its class's statics counts it,
    /// and so does a selection which is not known yet. The other sources have no answer.
    #[test]
    fn pack_source_built_in_counts_under_a_mixin_on_its_class() {
        const SOURCE: &str = "net/minecraft/server/packs/repository/PackSource";
        const TYPE: &str = "Lnet/minecraft/server/packs/repository/PackSource;";
        let mut plain = StdHost::new();
        let (first, counted) = get(&mut plain, SOURCE, "BUILT_IN", TYPE);
        assert_eq!(counted, 0);
        let (second, counted) = get(&mut plain, SOURCE, "BUILT_IN", TYPE);
        assert_eq!(counted, 0);
        let (Value::Host(a), Value::Host(b)) = (&first, &second) else {
            panic!("{first:?} {second:?}");
        };
        assert_eq!(a.key(), "game/pack-source/BUILT_IN");
        assert_eq!(a.same_object(b), Some(true));
        assert!(plain.is_strongly_reachable_handle(a));
        for name in ["DEFAULT", "FEATURE", "WORLD", "SERVER"] {
            assert_eq!(get(&mut plain, SOURCE, name, TYPE).1, 1, "{name}");
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(get(&mut pending, SOURCE, "BUILT_IN", TYPE).1, 1);

        let mixin = |name: &str, member: &str| {
            (
                format!("demo/{name}.java"),
                format!(
                    "package demo;\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     @Mixin(targets = \"net.minecraft.server.packs.repository.PackSource\")\n\
                     public class {name} {{ {member} }}\n"
                ),
            )
        };
        let extra = [
            mixin(
                "SourceKept",
                "@Unique private static int demo() { return 1; }",
            ),
            mixin(
                "SourceMade",
                "@Overwrite public static Object create(Object name, boolean add) { return null; }",
            ),
        ];
        let Some(classes) = classes(&extra) else {
            return;
        };
        let mut kept = host(&classes, &[("demo/SourceKept", SOURCE)]);
        assert_eq!(get(&mut kept, SOURCE, "BUILT_IN", TYPE).1, 0);
        let mut mixed = host(&classes, &[("demo/SourceMade", SOURCE)]);
        assert_eq!(get(&mut mixed, SOURCE, "BUILT_IN", TYPE).1, 1);
    }

    #[test]
    #[ignore = "requires DECAF_LITHOSTITCHED_JAR for Lithostitched 2.0.8 (Fabric 26.3)"]
    fn real_biome_codec_wrapper_matches_its_pins() {
        let path = std::env::var_os("DECAF_LITHOSTITCHED_JAR").unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut classes: BTreeMap<String, ClassFile> = LAZY_BIOME_CODEC_FILES
            .into_iter()
            .map(|(name, _)| {
                let mut bytes = Vec::new();
                let mut entry = zip.by_name(&format!("{name}.class")).unwrap();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                (name.to_owned(), ClassFile::parse(&bytes).unwrap())
            })
            .collect();
        let wrapped = host(&classes, &[(LAZY_BIOME_CODEC_MIXIN, BIOME_CLASS)]);
        for field in ["CODEC", "LIST_CODEC"] {
            assert!(wrapped.game_biome_codec_kept(field), "{field}");
            assert!(
                !wrapped.game_static_exact(BIOME_CLASS, field, BIOME_CODEC_DESC),
                "{field}"
            );
        }
        classes.remove(BIOME_CODEC_EXTENDER);
        let unread = host(&classes, &[(LAZY_BIOME_CODEC_MIXIN, BIOME_CLASS)]);
        assert!(!unread.game_biome_codec_kept("CODEC"));
        assert!(!unread.game_biome_codec_kept("LIST_CODEC"));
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

    /// Lootr reads `(BrushableBlock) Blocks.SUSPICIOUS_SAND` and `SUSPICIOUS_GRAVEL` and their brush
    /// sounds. The 198 pack's selected Mixins on the two classes (debugify's, registry-sync's and, on
    /// the client, sodium's on `Blocks`, axiom's three cancellable `HEAD` handlers on
    /// `BrushableBlock`) leave all of it, and each Mixin that could change one part counts that part
    /// only.
    #[test]
    fn brushable_blocks_follow_the_mixins_on_blocks_and_their_own_class() {
        const BRUSHABLE: &str = "net/minecraft/world/level/block/BrushableBlock";
        const DOTTED: &str = "net.minecraft.world.level.block.BrushableBlock";
        const SOUND: &str = "Lnet/minecraft/sounds/SoundEvent;";
        for (field, base, sound) in [
            ("SUSPICIOUS_SAND", "SAND", "BRUSH_SAND"),
            ("SUSPICIOUS_GRAVEL", "GRAVEL", "BRUSH_GRAVEL"),
        ] {
            let fact = fact(BLOCKS, field).unwrap();
            let reads: Vec<&str> = fact.reads.iter().map(|(_, name, _)| &**name).collect();
            assert!(reads.contains(&base) && reads.contains(&sound), "{field}");
            assert!(!reads.contains(&"RAW_COPPER_BLOCK"), "{field}");
            assert!(
                fact.calls
                    .iter()
                    .any(|(owner, name, _)| owner == BRUSHABLE && name == "<init>")
            );
            assert!(!fact.calls.iter().any(|(_, name, descriptor)| name == "register"
                && descriptor.starts_with("(Lnet/minecraft/references/BlockItemId;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)")));
        }

        let hook = |name: &str, method: &str, at: &str| {
            mixin(
                name,
                DOTTED,
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"{at}\"), cancellable = {}) private void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}",
                    method != "<init>"
                ),
            )
        };
        // sodium 0.9.4's `core.model.BlocksMixin` shape: the `Properties` argument of the call that
        // also registers both blocks here, for the ids its expression names.
        const REGISTER: &str = "Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Ljava/util/function/Function;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;";
        let argument = |name: &str, index: usize, ids: &[&str], expressions: &str| {
            let ids: String = ids
                .iter()
                .map(|id| {
                    format!(
                        ", @Definition(id = \"{id}\", field = \"Lnet/minecraft/references/BlockItemIds;{id}:Lnet/minecraft/references/BlockItemId;\")"
                    )
                })
                .collect();
            let (path, body) = mixin(
                name,
                "net.minecraft.world.level.block.Blocks",
                &format!(
                    "public class {name} {{ @Definitions({{ @Definition(id = \"register\", method = \"{REGISTER}\"){ids} }}) @Expression({expressions}) @ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\"), index = {index}) private static {} }}",
                    if index == 2 {
                        "BlockBehaviour.Properties edit(BlockBehaviour.Properties original) { return original.noOcclusion(); }"
                    } else {
                        "Object edit(Object original) { return original; }"
                    }
                ),
            );
            let import = "package demo; import com.llamalad7.mixinextras.expression.*; import net.minecraft.world.level.block.state.BlockBehaviour;";
            (path, body.replacen("package demo;", import, 1))
        };
        let Some(classes) = classes(&[
            (
                "net/minecraft/world/level/block/state/BlockBehaviour.java".into(),
                "package net.minecraft.world.level.block.state; public class BlockBehaviour { public static class Properties { public Properties noOcclusion() { return this; } } }".into(),
            ),
            listener("TAIL"),
            argument(
                "Dripleaf",
                2,
                &["BIG_DRIPLEAF"],
                "\"register(BIG_DRIPLEAF, ?, ?)\"",
            ),
            argument(
                "SandFactory",
                1,
                &["SUSPICIOUS_SAND"],
                "\"register(SUSPICIOUS_SAND, ?, ?)\"",
            ),
            argument("AnyFactory", 1, &["BIG_DRIPLEAF"], "\"register(?, ?, ?)\""),
            argument(
                "EitherFactory",
                1,
                &["BIG_DRIPLEAF"],
                "{ \"register(BIG_DRIPLEAF, ?, ?)\", \"register(?, ?, ?)\" }",
            ),
            hook("Gravity", "tick", "HEAD"),
            hook("Quiet", "getBrushSound", "HEAD"),
            hook("Built", "<init>", "TAIL"),
            mixin(
                "Sounds",
                DOTTED,
                "public interface Sounds { @Mutable @Accessor(\"brushCompletedSound\") void decafSetSound(Object sound); }",
            ),
            mixin(
                "SandArg",
                "net.minecraft.world.level.block.Blocks",
                "public class SandArg { @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Ljava/util/function/Function;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;\")) private static Object factory(Object made) { return made; } }",
            ),
        ]) else {
            return;
        };
        let pack = [
            ("demo/CopperSound", BLOCKS),
            ("demo/ListenerTAIL", BLOCKS),
            ("demo/Dripleaf", BLOCKS),
            ("demo/Gravity", BRUSHABLE),
        ];
        // Whether the class, `getBrushSound` and `getBrushCompletedSound` are answered.
        for (extra, expected) in [
            (None, [true, true, true]),
            (Some(("demo/Quiet", BRUSHABLE)), [true, false, true]),
            (Some(("demo/Built", BRUSHABLE)), [true, false, false]),
            (Some(("demo/Sounds", BRUSHABLE)), [true, true, false]),
            (Some(("demo/SandArg", BLOCKS)), [false, false, false]),
            (Some(("demo/AnyFactory", BLOCKS)), [false, false, false]),
            (Some(("demo/EitherFactory", BLOCKS)), [false, false, false]),
        ] {
            let mixins: Vec<_> = pack.into_iter().chain(extra).collect();
            let mut host = host(&classes, &mixins);
            for (field, sound) in [
                ("SUSPICIOUS_SAND", "BRUSH_SAND"),
                ("SUSPICIOUS_GRAVEL", "BRUSH_GRAVEL"),
            ] {
                let block = get(
                    &mut host,
                    BLOCKS,
                    field,
                    "Lnet/minecraft/world/level/block/Block;",
                )
                .0;
                let sound = get(&mut host, "net/minecraft/sounds/SoundEvents", sound, SOUND).0;
                let Value::Host(handle) = &block else {
                    panic!("{block:?}")
                };
                assert_eq!(
                    host.brushable_block_class(handle),
                    expected[0].then_some(BRUSHABLE),
                    "{extra:?} {field}"
                );
                for (name, exact) in ["getBrushSound", "getBrushCompletedSound"]
                    .into_iter()
                    .zip(&expected[1..])
                {
                    let r = MethodRef {
                        owner: BRUSHABLE.into(),
                        name: name.into(),
                        descriptor: format!("(){SOUND}"),
                    };
                    let before = host.unknown_host_call_count();
                    let result = host.invoke_instance(&r, &block, &[]);
                    if *exact {
                        assert_eq!(result.unwrap(), sound, "{extra:?} {field} {name}");
                    } else {
                        // The block facade refuses unknown methods even on a lenient host.
                        assert!(
                            matches!(&result, Err(crate::runtime::NativeError::UnknownHostCall(asked)) if *asked == r),
                            "{extra:?} {field} {name}: {result:?}"
                        );
                    }
                    assert_eq!(host.unknown_host_call_count(), before);
                }
            }
        }

        // The same shape naming one of the two ids may replace that block's factory, and no other.
        let mixins: Vec<_> = pack
            .into_iter()
            .chain([("demo/SandFactory", BLOCKS)])
            .collect();
        let host = host(&classes, &mixins);
        assert!(!host.game_block_static_exact("SUSPICIOUS_SAND"));
        assert!(host.game_block_static_exact("SUSPICIOUS_GRAVEL"));
        // No pinned facts, no answer.
        assert!(!host.game_block_static_exact("BIG_DRIPLEAF"));
    }

    /// `Properties.ofFullCopy(Blocks.NETHERITE_BLOCK)` reads what `Blocks.<clinit>` built only
    /// while no selected Mixin may have changed it (`vanilla_copy_sources.rs`). The first list is
    /// the shapes the 198 pack selects on the four classes; each later Mixin alone counts it.
    #[test]
    fn a_copied_vanilla_builder_follows_the_mixins_that_may_change_it() {
        const BLOCK: &str = "net/minecraft/world/level/block/Block";
        const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
        const BLOCK_DESC: &str = "Lnet/minecraft/world/level/block/Block;";
        const DOOR: &str = "net/minecraft/world/level/block/DoorBlock";
        const SET_TYPE: &str = "net/minecraft/world/level/block/state/properties/BlockSetType";
        const REGISTER: &str = "Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;";
        const DOOR_REGISTER: &str = "Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Ljava/util/function/Function;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;";
        const LIVE: &str = "net.minecraft.world.level.block.state.BlockBehaviour.Properties";
        let on = |name: &str, target: &str, body: &str| {
            mixin(name, &target.replace('/', "."), &format!("public {body}"))
        };
        let expression = |name: &str, field: &str, text: &str| {
            let (path, body) = on(
                name,
                BLOCKS,
                &format!(
                    "class {name} {{ @Definitions({{ @Definition(id = \"register\", method = \"{REGISTER}\"), @Definition(id = \"BLOCK\", field = \"Lnet/minecraft/references/BlockItemIds;{field}:Lnet/minecraft/references/BlockItemId;\") }}) @Expression(\"{text}\") @ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\")) private static Object edit(Object properties) {{ return properties; }} }}"
                ),
            );
            let body = body.replacen(
                "package demo;",
                "package demo; import com.llamalad7.mixinextras.expression.*;",
                1,
            );
            (path, body)
        };
        let Some(classes) = classes(&[
            (
                "net/minecraft/world/level/block/state/BlockBehaviour.java".into(),
                "package net.minecraft.world.level.block.state;\n\
                 public class BlockBehaviour {\n\
                   public static class Properties { public Properties strength(float f) { return this; } }\n\
                 }\n"
                    .into(),
            ),
            (
                "demo/Cache.java".into(),
                "package demo; public class Cache { Cache(int size) {} }".into(),
            ),
            listener("TAIL"),
            // lithium's and c2me's cache: a mod object made in the merged static initializer.
            on(
                "ShapeCache",
                BLOCK,
                "class ShapeCache { @Unique private static final Cache CACHE = new Cache(512); @Overwrite public static boolean isShapeFullBlock() { return CACHE == null; } }",
            ),
            // A handler the walk cannot follow, on a method that is not handed a builder.
            on(
                "Drops",
                BLOCK,
                "class Drops { @Inject(method = \"playerDestroy\", at = @At(\"HEAD\")) private void drop(CallbackInfo ci) { demo.Absent.call(); } }",
            ),
            // Friends & Foes' `LightningRodBlockBlockMixin`: two empty Mixins, one extending the
            // other. Then the same pair with something to weave in either.
            on("EmptyParent", BEHAVIOUR, "class EmptyParent {}"),
            on("EmptyChild", BLOCK, "abstract class EmptyChild extends EmptyParent {}"),
            on(
                "BusyChild",
                BLOCK,
                "abstract class BusyChild extends EmptyParent { BusyChild() { System.nanoTime(); } }",
            ),
            on(
                "BusyParent",
                BEHAVIOUR,
                &format!("class BusyParent {{ @Shadow @Final protected {LIVE} properties; @Inject(method = \"getSoundType\", at = @At(\"HEAD\")) private void edit(CallbackInfo ci) {{ this.properties.strength(1f); }} }}"),
            ),
            on("ChildOfBusy", BLOCK, "abstract class ChildOfBusy extends BusyParent {}"),
            on(
                "Getter",
                BEHAVIOUR,
                &format!("interface Getter {{ @Accessor(\"properties\") {LIVE} getProperties(); }}"),
            ),
            on(
                "Offset",
                PROPS,
                "interface Offset { @Accessor(\"offsetFunction\") void setOffset(Object function); }",
            ),
            on(
                "NetheriteArg",
                BLOCKS,
                &format!("class NetheriteArg {{ @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"{REGISTER}\")) private static Object edit(Object properties) {{ return properties; }} }}"),
            ),
            on(
                "DoorArg",
                BLOCKS,
                &format!("class DoorArg {{ @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"{DOOR_REGISTER}\")) private static Object edit(Object properties) {{ return properties; }} }}"),
            ),
            expression("NetheriteExpression", "NETHERITE_BLOCK", "register(BLOCK, ?)"),
            expression("AnyExpression", "RAW_COPPER_BLOCK", "register(?, ?)"),
            on(
                "ReadAtTail",
                BLOCKS,
                &format!("class ReadAtTail {{ @Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void edit(CallbackInfo ci) {{ live().strength(1f); }} @Shadow private static {LIVE} live() {{ return null; }} }}"),
            ),
            on(
                "Constructed",
                BLOCK,
                &format!("class Constructed {{ @Inject(method = \"<init>\", at = @At(\"TAIL\")) private void edit({LIVE} properties, CallbackInfo ci) {{ properties.strength(1f); }} }}"),
            ),
            on(
                "Stored",
                BEHAVIOUR,
                &format!("class Stored {{ @Shadow @Final protected {LIVE} properties; @Inject(method = \"getSoundType\", at = @At(\"HEAD\")) private void edit(CallbackInfo ci) {{ this.properties.strength(1f); }} }}"),
            ),
            on(
                "Swap",
                BEHAVIOUR,
                &format!("interface Swap {{ @Mutable @Accessor(\"properties\") void setProperties({LIVE} properties); }}"),
            ),
            // moreculling's `DoorBlock_cullAgainstMixin`: one method of its own.
            on(
                "DoorCull",
                DOOR,
                "class DoorCull { public boolean cantCullAgainst(Object state) { return true; } }",
            ),
            on(
                "DoorMade",
                DOOR,
                &format!("class DoorMade {{ @Inject(method = \"<init>\", at = @At(\"TAIL\")) private void edit(Object type, {LIVE} properties, CallbackInfo ci) {{ properties.strength(1f); }} }}"),
            ),
            on(
                "DoorSet",
                SET_TYPE,
                "class DoorSet { @Inject(method = \"soundType\", at = @At(\"HEAD\")) private void edit(CallbackInfo ci) { System.nanoTime(); } }",
            ),
            on(
                "Hardness",
                PROPS,
                "interface Hardness { @Accessor(\"destroyTime\") void setHardness(float hardness); }",
            ),
        ]) else {
            return;
        };
        let netherite =
            crate::runtime::game_object::server_value("game/block/minecraft:netherite_block".into());
        let stone = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
        let doors = ["pale_oak_door", "poplar_door", "iron_door"]
            .map(|id| crate::runtime::game_object::server_value(format!("game/block/minecraft:{id}")));
        let pack = [
            ("demo/CopperSound", BLOCKS),
            ("demo/ListenerTAIL", BLOCKS),
            ("demo/ShapeCache", BLOCK),
            ("demo/Drops", BLOCK),
            ("demo/EmptyChild", BLOCK),
            ("demo/EmptyParent", BEHAVIOUR),
            ("demo/Getter", BEHAVIOUR),
            ("demo/Offset", PROPS),
            ("demo/BlockId", PROPS),
            ("demo/DoorCull", DOOR),
        ];
        for (extra, exact) in [
            (None, true),
            (Some(("demo/DoorMade", DOOR)), true),
            (Some(("demo/DoorSet", SET_TYPE)), true),
            (Some(("demo/DoorArg", BLOCKS)), true),
            (Some(("demo/NetheriteArg", BLOCKS)), false),
            (Some(("demo/NetheriteExpression", BLOCKS)), false),
            (Some(("demo/AnyExpression", BLOCKS)), false),
            (Some(("demo/ReadAtTail", BLOCKS)), false),
            (Some(("demo/Constructed", BLOCK)), false),
            (Some(("demo/BusyChild", BLOCK)), false),
            (Some(("demo/ChildOfBusy", BLOCK)), false),
            (Some(("demo/Stored", BEHAVIOUR)), false),
            (Some(("demo/Swap", BEHAVIOUR)), false),
            (Some(("demo/Hardness", PROPS)), false),
            (Some(("demo/StrengthHook", PROPS)), false),
        ] {
            let mixins: Vec<_> = pack.into_iter().chain(extra).collect();
            let mut host = host(&classes, &mixins);
            assert_eq!(
                host.vanilla_copy_source(&netherite).is_some(),
                exact,
                "{extra:?}"
            );
            // Every door uses the three-argument overload. The wooden ones also
            // read defaultMapColor from planks made by the two-argument overload.
            // An expression requiring NETHERITE_BLOCK can't match those calls.
            let named = extra.map(|(name, _)| name);
            let copied = match named {
                Some("demo/NetheriteExpression") => [true; 3],
                Some("demo/NetheriteArg" | "demo/AnyExpression") => [false, false, true],
                Some("demo/DoorMade" | "demo/DoorArg") => [false; 3],
                _ => [exact; 3],
            };
            for (door, expected) in doors.iter().zip(copied) {
                assert_eq!(
                    host.vanilla_copy_source(door).is_some(),
                    expected,
                    "{extra:?} on {door:?}"
                );
            }
            // Stone is made by the overload netherite is, with another id.
            assert_eq!(
                host.vanilla_copy_source(&stone).is_some(),
                exact || named == Some("demo/NetheriteExpression"),
                "{extra:?} on stone"
            );
            // A mod's own door is built from no `Blocks` constant.
            let on_blocks = extra.is_some_and(|(_, target)| target == BLOCKS);
            let on_builder = extra.is_some_and(|(_, target)| target == PROPS);
            let built = on_blocks
                || on_builder
                || (exact && !matches!(named, Some("demo/DoorMade" | "demo/DoorSet")));
            assert_eq!(host.door_constructor_exact(), built, "{extra:?}");
            // So is its own plain block, which runs no door code. Of the Mixins on the builder,
            // only the setter of a copied field matters to a copy of it (`plain_copies.rs`).
            assert_eq!(
                host.plain_block_builder_kept(),
                exact || on_blocks || on_builder,
                "{extra:?} on a plain block"
            );
            assert_eq!(
                host.copied_fields_kept(),
                named != Some("demo/Hardness"),
                "{extra:?} on the copied fields"
            );
            // The same answer from the launch's cached selection.
            let GameMixins::Selected(selection) = host.game_mixins() else {
                panic!("no selection")
            };
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            host.install_game_mixins(GameMixins::Selected(Arc::new(cached)));
            assert_eq!(
                host.vanilla_copy_source(&netherite).is_some(),
                exact,
                "cached {extra:?}"
            );
        }
        // A config plugin that may edit `Block` still counts the empty pair.
        for vetoed in [false, true] {
            let mut selection = Selection::build(
                &BTreeMap::from([("demo/EmptyChild".into(), BTreeSet::from([BLOCK.into()]))]),
                Vec::new(),
                &|name| classes.get(name),
            );
            if vetoed {
                let configs = selection.plugin_configs(&[], &|_| None);
                let edits = selection.judge_plugins(&configs, &|_| None, &PackScan::new([]));
                assert_eq!(edits.len(), 1);
            }
            assert!(selection.is_opaque(BLOCK, "demo/EmptyChild"));
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            assert_eq!(host.vanilla_copy_source(&netherite).is_some(), !vetoed);
        }
        // The answers that ask for every named member off the dataflow keep doing so.
        let copper = host(&classes, &[("demo/CopperSound", BLOCKS)]);
        assert!(!copper.game_static_exact(BLOCKS, "NETHERITE_BLOCK", BLOCK_DESC));
    }

    /// Which class a vanilla block has decides whether a filtered Mixin adds an interface to it
    /// (`GameMixins.unwovenBlock`), so a Mixin that may change the class leaves it unknown.
    #[test]
    fn a_vanilla_blocks_class_follows_the_mixins_on_blocks() {
        const REGISTER: &str = "Lnet/minecraft/world/level/block/Blocks;register(Lnet/minecraft/references/BlockItemId;Ljava/util/function/Function;Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)Lnet/minecraft/world/level/block/Block;";
        const LITTER: &str = "minecraft:leaf_litter";
        let on = |name: &str, body: &str| {
            mixin(
                name,
                "net.minecraft.world.level.block.Blocks",
                &format!("public class {name} {{ {body} }}"),
            )
        };
        let argument = |name: &str, point: &str| {
            on(
                name,
                &format!(
                    "@ModifyArg(method = \"<clinit>\", at = @At({point})) private static Object edit(Object made) {{ return made; }}"
                ),
            )
        };
        let expression = |name: &str, field: &str, text: &str| {
            let (path, body) = on(
                name,
                &format!(
                    "@Definitions({{ @Definition(id = \"register\", method = \"{REGISTER}\"), @Definition(id = \"BLOCK\", field = \"Lnet/minecraft/references/BlockItemIds;{field}:Lnet/minecraft/references/BlockItemId;\") }}) @Expression(\"{text}\") @ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\")) private static Object edit(Object made) {{ return made; }}"
                ),
            );
            let import = "package demo; import com.llamalad7.mixinextras.expression.*;";
            (path, body.replacen("package demo;", import, 1))
        };
        let Some(classes) = classes(&[
            listener("TAIL"),
            // Fabric registry sync's `BlocksMixin`: javac puts the listener's body in
            // `lambda$initShapeCache$0`, a merged method without `@Unique`.
            on(
                "ShapeCache",
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\")) private static void initShapeCache(CallbackInfo ci) { Runnable added = () -> demo.Absent.call(); added.run(); }",
            ),
            argument(
                "AnyFactory",
                &format!("value = \"INVOKE\", target = \"{REGISTER}\""),
            ),
            argument(
                "AnyStair",
                "value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/Blocks;registerStair(Lnet/minecraft/references/BlockItemId;Lnet/minecraft/world/level/block/Block;)Lnet/minecraft/world/level/block/Block;\"",
            ),
            argument(
                "Strength",
                "value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;strength(F)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;\"",
            ),
            expression("LitterFactory", "LEAF_LITTER", "register(BLOCK, ?, ?)"),
            expression("StoneFactory", "STONE", "register(BLOCK, ?, ?)"),
            expression("Dripleaf", "BIG_DRIPLEAF", "register(BLOCK, ?, ?)"),
            expression("CropFactory", "WHEAT_CROP", "register(BLOCK, ?, ?)"),
            expression("EveryFactory", "STONE", "register(?, ?, ?)"),
            on(
                "Lambda",
                "@Overwrite private static Object lambda$static$44(Object made) { return made; }",
            ),
            on(
                "MergedLambda",
                "private static Object lambda$static$44(Object made) { return made; }",
            ),
            on(
                "StairLambda",
                "private static Object lambda$registerStair$0(Object made) { return made; }",
            ),
            on(
                "UniqueLambda",
                "@Unique private static Object lambda$static$44(Object made) { return made; }",
            ),
            on(
                "LambdaHook",
                "@Inject(method = \"lambda$other$0\", at = @At(\"HEAD\")) private static void hook(CallbackInfo ci) {}",
            ),
            on(
                "Register",
                "@Overwrite private static Object register(Object id, Object made) { return made; }",
            ),
        ]) else {
            return;
        };
        for (extra, exact) in [
            (None, true),
            // Another block's registration, or `Properties` only.
            (Some("demo/StoneFactory"), true),
            (Some("demo/Strength"), true),
            (Some("demo/LitterFactory"), false),
            (Some("demo/AnyFactory"), false),
            (Some("demo/AnyStair"), false),
            (Some("demo/CropFactory"), false),
            (Some("demo/EveryFactory"), false),
            (Some("demo/Lambda"), false),
            // A merged method is judged by whether `Blocks` has its name. An injector is not:
            // any lambda it names counts.
            (Some("demo/ShapeCache"), true),
            (Some("demo/UniqueLambda"), true),
            (Some("demo/MergedLambda"), false),
            (Some("demo/StairLambda"), false),
            (Some("demo/LambdaHook"), false),
            (Some("demo/Register"), false),
        ] {
            let mixins: Vec<_> = ["demo/CopperSound", "demo/ListenerTAIL"]
                .into_iter()
                .chain(extra)
                .map(|name| (name, BLOCKS))
                .collect();
            let host = host(&classes, &mixins);
            assert_eq!(host.game_block_class_exact(LITTER), exact, "{extra:?}");
            // CopperSound names this one, and no constant holds the others.
            for id in [
                "minecraft:raw_copper_block",
                "minecraft:white_wool",
                "demo:stone",
            ] {
                assert!(!host.game_block_class_exact(id), "{extra:?} {id}");
            }
        }
        // The shapes of the three Mixins the 198 pack selects on `Blocks`: Debugify, Fabric
        // registry sync and Sodium. Two of them name a block each.
        let lambda = classes["demo/ShapeCache"]
            .methods
            .iter()
            .any(|m| m.name.as_str() == "lambda$initShapeCache$0");
        assert!(lambda, "javac named the listener's lambda otherwise");
        let pack = host(
            &classes,
            &["demo/CopperSound", "demo/ShapeCache", "demo/Dripleaf"].map(|name| (name, BLOCKS)),
        );
        for (id, exact) in [
            ("minecraft:stone", true),
            ("minecraft:deepslate", true),
            ("minecraft:netherrack", true),
            (LITTER, true),
            ("minecraft:raw_copper_block", false),
            ("minecraft:big_dripleaf", false),
        ] {
            assert_eq!(pack.game_block_class_exact(id), exact, "{id}");
        }
        let mut host = StdHost::new();
        assert!(host.game_block_class_exact(LITTER));
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.game_block_class_exact(LITTER));
        let mut selection = Selection::default();
        selection.mark_incomplete(&BTreeSet::from([BLOCKS.to_owned()]));
        host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
        assert!(!host.game_block_class_exact(LITTER));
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

    /// The `ContextIntProviders` keys count while a selected Mixin may change them: a cancelled
    /// `<clinit>`, or the `createKey` it runs (its pinned reach) replaced.
    #[test]
    fn context_int_provider_keys_follow_the_selection() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let owner =
            "net/minecraft/world/level/storage/loot/providers/number/ints/ContextIntProviders";
        let key = "Lnet/minecraft/resources/ResourceKey;";
        let field = "COOKING_TIME_WOOD_BLOCKS";
        assert_eq!(get(&mut StdHost::new(), owner, field, key).1, 0);
        for (mixin, counted) in [
            ("demo/IntProvidersCancel", 1),
            ("demo/IntProvidersCreateKey", 1),
            ("demo/IntProvidersDuck", 0),
        ] {
            let mut host = host(&classes, &[(mixin, owner)]);
            assert_eq!(get(&mut host, owner, field, key).1, counted, "{mixin}");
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

    /// `Direction$Plane.iterator()` walks 26.3's faces in `<clinit>`'s order. Any Mixin on the
    /// plane closes it, an accessor for the array included, and so does one on `Direction` that
    /// may change its constants. One that keeps them (`DirSteps`, lithium's shape) does not.
    #[test]
    fn plane_faces_follow_the_selection() {
        let plain = StdHost::new();
        assert_eq!(
            plain.direction_plane_faces("HORIZONTAL"),
            Some(&["NORTH", "EAST", "SOUTH", "WEST"][..])
        );
        assert_eq!(
            plain.direction_plane_faces("VERTICAL"),
            Some(&["UP", "DOWN"][..])
        );
        assert_eq!(plain.direction_plane_faces("horizontal"), None);
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(pending.direction_plane_faces("VERTICAL"), None);

        let Some(classes) = classes(&[mixin(
            "PlaneFaces",
            "net.minecraft.core.Direction$Plane",
            "public interface PlaneFaces { @Accessor(\"faces\") Object[] faces(); }",
        )]) else {
            return;
        };
        for (mixin, target, kept) in [
            ("demo/DirSteps", DIRECTION, true),
            ("demo/DirStaticCache", DIRECTION, false),
            ("demo/DirData", DIRECTION, false),
            ("demo/PlaneHook", DIRECTION_PLANE, false),
            ("demo/PlaneFaces", DIRECTION_PLANE, false),
        ] {
            let mut host = host(&classes, &[(mixin, target)]);
            host.set_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("{mixin}\t1\t{target}")]).unwrap(),
            );
            for plane in ["HORIZONTAL", "VERTICAL"] {
                assert_eq!(
                    host.direction_plane_faces(plane).is_some(),
                    kept,
                    "{mixin} {plane}"
                );
            }
        }
    }

    /// `Holder$Reference$Type`'s constants are its enum markers in declaration order, counted
    /// under a Mixin on the enum that may change them; a name 26.3 does not declare is counted.
    #[test]
    fn holder_reference_types_follow_the_selection() {
        let Some(classes) = classes(&[]) else {
            return;
        };
        let desc = format!("L{HOLDER_REFERENCE_TYPE};");
        let mut plain = StdHost::new();
        for name in ["STAND_ALONE", "INTRUSIVE"] {
            let marker = Value::Ref(Some(format!("enum/{HOLDER_REFERENCE_TYPE}/{name}")));
            assert_eq!(
                get(&mut plain, HOLDER_REFERENCE_TYPE, name, &desc),
                (marker, 0)
            );
        }
        assert_eq!(
            crate::runtime::enum_universes_263::game_constants(HOLDER_REFERENCE_TYPE),
            Some(&["STAND_ALONE", "INTRUSIVE"][..])
        );
        assert_eq!(get(&mut plain, HOLDER_REFERENCE_TYPE, "DIRECT", &desc).1, 1);
        let mut hooked = host(&classes, &[("demo/HolderTypeHook", HOLDER_REFERENCE_TYPE)]);
        assert_eq!(
            get(&mut hooked, HOLDER_REFERENCE_TYPE, "STAND_ALONE", &desc).1,
            1
        );
        assert!(!hooked.game_enum_exact(HOLDER_REFERENCE_TYPE));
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

    /// `BeehiveBlock.HONEY_LEVEL` under a Mixin on `useItemOn`, as Subtle Effects and BCLib have
    /// one, and under one that can stop `<clinit>`.
    #[test]
    fn the_beehive_keeps_its_honey_level_under_a_use_hook() {
        let hook = |name: &str, method: &str, modifier: &str| {
            mixin(
                name,
                "net.minecraft.world.level.block.BeehiveBlock",
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private {modifier} void stop(CallbackInfo ci) {{}} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("HiveUse", "useItemOn", ""),
            hook("HiveClinit", "<clinit>", "static"),
        ]) else {
            return;
        };
        let hive = "net/minecraft/world/level/block/BeehiveBlock";
        let integer = "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;";
        let mut plain = StdHost::new();
        let (honey, counted) = get(&mut plain, hive, "HONEY_LEVEL", integer);
        assert!(
            matches!(&honey, Value::Host(h) if h.key() == "LEVEL_HONEY") && counted == 0,
            "{honey:?}"
        );
        let mut kept = host(&classes, &[("demo/HiveUse", hive)]);
        assert!(kept.pack_mixin_configs(hive).is_empty());
        assert_eq!(get(&mut kept, hive, "HONEY_LEVEL", integer), (honey, 0));

        let mut cancel = host(&classes, &[("demo/HiveClinit", hive)]);
        assert!(!cancel.pack_mixin_configs(hive).is_empty());
        assert_eq!(get(&mut cancel, hive, "HONEY_LEVEL", integer).1, 1);
    }

    /// A static that `<clinit>` copies from `BlockStateProperties` stays under a hook whose code
    /// the class-wide rule refuses (Subtle Effects' in `BeehiveBlock.useItemOn` is too long to be
    /// read to its end): no such code can store a `static final`. It does not stay under a Mixin
    /// that takes `final` off, nor where the class that is read inherits the field.
    #[test]
    fn a_copied_block_property_stays_under_code_that_cannot_store_it() {
        const HIVE: &str = "net/minecraft/world/level/block/BeehiveBlock";
        const BED: &str = "net/minecraft/world/level/block/BedBlock";
        const BASE: &str = "net/minecraft/world/level/block/AbstractBedBlock";
        const PROPERTIES: &str = "net/minecraft/world/level/block/state/properties";
        let stub = |name: &str| {
            (
                format!("{PROPERTIES}/{name}.java"),
                format!(
                    "package {}; public class {name} {{}}\n",
                    PROPERTIES.replace('/', ".")
                ),
            )
        };
        // Reads a static of the target and stores into an array.
        let reads = |name: &str, target: &str, field: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Shadow @Final public static Object {field}; @Inject(method = \"useItemOn\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) {{ Object[] seen = new Object[1]; seen[0] = {field}; }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            stub("IntegerProperty"),
            reads("HiveReads", HIVE, "FACING"),
            reads("BedReads", BASE, "FACING"),
            mixin(
                "HiveMutable",
                &HIVE.replace('/', "."),
                &format!(
                    "public class HiveMutable {{ @Shadow @Mutable @Final public static {}.IntegerProperty HONEY_LEVEL; }}",
                    PROPERTIES.replace('/', ".")
                ),
            ),
        ]) else {
            return;
        };
        let integer = format!("L{PROPERTIES}/IntegerProperty;");
        let enumeration = format!("L{PROPERTIES}/EnumProperty;");
        let honey = get(&mut StdHost::new(), HIVE, "HONEY_LEVEL", &integer);
        let mut kept = host(&classes, &[("demo/HiveReads", HIVE)]);
        assert!(!kept.pack_mixin_configs(HIVE).is_empty());
        assert_eq!(get(&mut kept, HIVE, "HONEY_LEVEL", &integer), honey);
        assert_eq!(honey.1, 0);

        let mut mutable = host(&classes, &[("demo/HiveMutable", HIVE)]);
        assert_eq!(get(&mut mutable, HIVE, "HONEY_LEVEL", &integer).1, 1);

        assert_eq!(get(&mut StdHost::new(), BED, "PART", &enumeration).1, 0);
        let mut bed = host(&classes, &[("demo/BedReads", BASE)]);
        assert_eq!(get(&mut bed, BED, "PART", &enumeration).1, 1);

        // A pack whose selection is not read names no Mixin, so nothing says what it stores.
        let mut unread = StdHost::new().with_pack_mixin_targets(
            [(HIVE.to_owned(), vec![("demo.mixins.json".to_owned(), true)])].into(),
        );
        assert_eq!(get(&mut unread, HIVE, "HONEY_LEVEL", &integer).1, 1);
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
        // This simplified handler lacks the audited Direction constructor descriptor.
        assert!(!kept.game_property_values_exact());
        assert_eq!(get(&mut kept, properties, "WATERLOGGED", boolean).1, 1);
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

    /// The bridge answers `new FileToIdConverter(prefix, extension)` while no Mixin has code in
    /// that constructor. Collective's handler is in `listMatchingResources`, and Fabric's
    /// Mixin on the record is an accessor: neither changes what the constructor stores.
    #[test]
    fn a_listing_handler_keeps_the_file_converter_constructor() {
        let target = "net.minecraft.resources.FileToIdConverter";
        let owner = "net/minecraft/resources/FileToIdConverter";
        let ctor = "(Ljava/lang/String;Ljava/lang/String;)V";
        let Some(classes) = classes(&[
            mixin(
                "ConverterList",
                target,
                "public class ConverterList { @Shadow @Final private String prefix; @Inject(method = \"listMatchingResources\", at = @At(\"RETURN\")) private void hook(CallbackInfo ci) { if (prefix.isEmpty()) return; } }",
            ),
            mixin(
                "ConverterMade",
                target,
                "public class ConverterMade { @Shadow @Mutable private String prefix; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void hook(CallbackInfo ci) { prefix = \"other\"; } }",
            ),
            mixin(
                "ConverterPrefix",
                target,
                "public interface ConverterPrefix { @Accessor(\"prefix\") String getDirectoryName(); }",
            ),
        ]) else {
            return;
        };
        let both = host(
            &classes,
            &[
                ("demo/ConverterList", owner),
                ("demo/ConverterPrefix", owner),
            ],
        );
        assert!(both.game_method_exact(owner, "<init>", ctor));
        // The class-level question is too wide for this pack: it says no.
        assert!(!both.game_class_exact(owner));
        let changed = host(&classes, &[("demo/ConverterMade", owner)]);
        assert!(!changed.game_method_exact(owner, "<init>", ctor));
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.game_method_exact(owner, "<init>", ctor));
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

    /// The factory's result is DFU's own only while no handler sits in the static methods it
    /// runs. Lithium's Mixin on the list's constructor leaves them alone.
    #[test]
    fn weighted_list_codecs_follow_the_mixins_in_their_factories() {
        const LIST: &str = "net/minecraft/util/random/WeightedList";
        const ENTRY: &str = "net/minecraft/util/random/Weighted";
        let hook = |name: &str, target: &str, method: &str| {
            let kind = if name == "Made" { "" } else { "static " };
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private {kind}void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("Factory", LIST, "codec"),
            hook("Helper", LIST, "entryToListCodec"),
            hook("NonEmpty", LIST, "nonEmptyCodec"),
            hook("Checked", LIST, "entryToNonEmptyListCodec"),
            hook("Entry", ENTRY, "codec"),
            hook("Fields", ENTRY, "lambda$codec$0"),
            hook("Stream", LIST, "streamCodec"),
            hook("Made", LIST, "<init>(Ljava/util/List;)V"),
        ]) else {
            return;
        };
        for (name, target, exact, nonempty) in [
            ("Factory", LIST, false, true),
            ("Helper", LIST, false, false),
            ("NonEmpty", LIST, true, false),
            ("Checked", LIST, true, false),
            ("Entry", ENTRY, false, false),
            ("Fields", ENTRY, false, false),
            ("Stream", LIST, true, true),
            ("Made", LIST, true, true),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.weighted_list_codec_exact(), exact, "{name}");
            assert_eq!(host.weighted_nonempty_codec_exact(), nonempty, "{name}");
        }
        assert!(StdHost::new().weighted_list_codec_exact());
        assert!(StdHost::new().weighted_nonempty_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.weighted_list_codec_exact());
        assert!(!pending.weighted_nonempty_codec_exact());
    }

    /// The lookup is known only for a vanilla registry, while it takes entries, and while no
    /// handler sits in what makes it. The tag set's own methods are asked apart.
    #[test]
    fn registration_lookups_follow_the_freeze_and_the_mixins() {
        const REGISTRIES: &str = "net/minecraft/core/registries/BuiltInRegistries";
        const REGISTRY: &str = "net/minecraft/core/MappedRegistry";
        const DEFAULTED: &str = "net/minecraft/core/DefaultedMappedRegistry";
        const LOOKUP: &str = "net/minecraft/core/MappedRegistry$1";
        let block = crate::runtime::host_registry::registry("minecraft:block");
        let sound = crate::runtime::host_registry::registry("minecraft:sound_event");

        let mut open = StdHost::new();
        // Nobody said whether the registries are frozen.
        assert!(!open.registration_lookup_exact(&block));
        open.set_root_registry_open(true);
        assert!(open.registration_lookup_exact(&block));
        assert!(open.registration_lookup_exact(&sound));
        for other in [
            crate::runtime::host_registry::registry("demo:custom"),
            Value::Ref(None),
            Value::Ref(Some("minecraft:block".into())),
        ] {
            assert!(!open.registration_lookup_exact(&other), "{other:?}");
        }
        open.set_root_registry_open(false);
        assert!(!open.registration_lookup_exact(&block));
        // The set exists after the freeze too.
        assert!(open.registration_tag_set_exact());

        let mut pending = StdHost::new();
        pending.set_root_registry_open(true);
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.registration_lookup_exact(&block));
        assert!(!pending.registration_tag_set_exact());

        let hook = |name: &str, target: &str, method: &str, is_static: bool| {
            let kind = if is_static { "static " } else { "" };
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private {kind}void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook(
                "Acquire",
                REGISTRIES,
                "acquireBootstrapRegistrationLookup",
                true,
            ),
            hook("Boot", REGISTRIES, "freeze", true),
            hook("Create", REGISTRY, "createRegistrationLookup", false),
            hook("Validate", REGISTRY, "validateWrite", false),
            hook("Freeze", REGISTRY, "freeze", false),
            hook("TagSet", REGISTRY, "createTag", false),
            hook("Inherited", DEFAULTED, "createRegistrationLookup", false),
            hook("Lookup", LOOKUP, "getOrThrow", false),
        ]) else {
            return;
        };
        for (name, target, lookup, tag_set) in [
            ("Acquire", REGISTRIES, false, true),
            // Fabric's registry sync: the freeze itself, moved.
            ("Boot", REGISTRIES, true, true),
            ("Create", REGISTRY, false, true),
            ("Validate", REGISTRY, false, true),
            ("Freeze", REGISTRY, true, true),
            ("TagSet", REGISTRY, true, false),
            ("Inherited", DEFAULTED, false, true),
            ("Lookup", LOOKUP, true, false),
        ] {
            let mut host = host(&classes, &[(&format!("demo/{name}"), target)]);
            host.set_root_registry_open(true);
            assert_eq!(host.registration_lookup_exact(&block), lookup, "{name}");
            assert_eq!(host.registration_tag_set_exact(), tag_set, "{name}");
        }
    }

    #[test]
    fn tag_key_stream_codec_requires_the_factory_and_its_inputs() {
        assert!(StdHost::new().tag_key_stream_factory_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.tag_key_stream_factory_exact());
        const TAG: &str = "net/minecraft/tags/TagKey";
        let targets = [
            ("TagFactory", TAG, "streamCodec", false),
            ("TagLambda", TAG, "lambda$streamCodec$0", false),
            ("OtherTag", TAG, "unrelated", true),
            (
                "TagBase",
                "net/minecraft/resources/Identifier",
                "<clinit>",
                false,
            ),
            (
                "TagByteBuf",
                "net/minecraft/network/codec/ByteBufCodecs",
                "<clinit>",
                false,
            ),
            (
                "TagMapper",
                "net/minecraft/network/codec/StreamCodec",
                "map",
                false,
            ),
            (
                "TagMapped",
                "net/minecraft/network/codec/StreamCodec$4",
                "<init>",
                false,
            ),
        ];
        let edits = targets.map(|(name, target, method, _)| {
            mixin(name, &target.replace('/', "."), &format!(r#"public class {name} {{ @Inject(method = "{method}", at = @At("RETURN")) private static void edit(CallbackInfo ci) {{ demo.Absent.call(); }} }}"#))
        });
        let Some(classes) = classes(&edits) else {
            return;
        };
        for (name, target, _, exact) in targets {
            let h = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(h.tag_key_stream_factory_exact(), exact, "{name}");
        }
    }

    /// The pack's own files on `Identifier` and `TagKey`, in every set a config plugin could leave,
    /// then the same launch with one thing about it changed.
    #[test]
    #[ignore = "requires the Fabric 198 mod jars in DECAF_FACTORY_HELPER_JARS"]
    fn the_packs_mixins_leave_the_tag_key_stream_codec() {
        use crate::runtime::helper_mixins::tests::{launch_with, pack_files, row};
        use crate::runtime::helper_mixins::{BUILD_PINS, Pin};
        const ID: &str = "net/minecraft/resources/Identifier";
        const TAG: &str = "net/minecraft/tags/TagKey";
        const C2ME: (&str, &str) = ("com/ishland/c2me/opts/allocs/mixin/MixinIdentifier", ID);
        const MODERNFIX: (&str, &str) = (
            "org/embeddedt/modernfix/common/mixin/perf/deduplicate_location/MixinIdentifier",
            ID,
        );
        const FABRIC: (&str, &str) = ("net/fabricmc/fabric/mixin/tag/convention/TagKeyMixin", TAG);
        const MRU: (&str, &str) = ("cc/cassian/mru/mixin/TagKeyMixin", TAG);
        const POOL: &str = "org/embeddedt/modernfix/dedup/DeduplicationCache";
        // Only to read these two from the jars by hash. The gate has no pin for them.
        const TAG_FILES: &[Pin] = &[
            Pin {
                target: TAG,
                mixin: FABRIC.0,
                sha256: "9b82247c921c7f87a2de8822e0e5583c705d5e15dc56d538c48de8b1a8756246",
                declared: &[],
                used: &[(
                    "net/fabricmc/fabric/api/tag/FabricTagKey",
                    "b4bc5ae199eebdfe334bd715915997e255bec7ff8e4bf98ca747270fa8302b7e",
                )],
                refmap: None,
                opened: None,
            },
            Pin {
                target: TAG,
                mixin: MRU.0,
                sha256: "594c07d3e46c28876b81ea973930242f141f26cf9a06e9ba0d4f9cbea55be5ce",
                declared: &[],
                used: &[(
                    "cc/cassian/mru/util/Identifiable",
                    "0c46d9400e0cccfbd442ef16a6a4a080782a01d86fecc001fcd20da6f2cf71e9",
                )],
                refmap: None,
                opened: None,
            },
        ];
        type Files = BTreeMap<String, Vec<u8>>;
        // The warm launch reads the same proof back.
        let launch = |files: &Files, selected: &[(&str, &str)], rows: &[String]| {
            launch_with(files, selected, rows, |selection| {
                *selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
            })
        };
        let mut files = pack_files(BUILD_PINS);
        files.extend(pack_files(TAG_FILES));
        let mut edits: Vec<_> = BUILD_PINS
            .iter()
            .filter(|pin| pin.target == ID)
            .map(|pin| (pin.mixin, pin.target))
            .collect();
        assert!(edits.len() == 3 && edits.contains(&C2ME) && edits.contains(&MODERNFIX));
        edits.extend([FABRIC, MRU]);
        for vote in ["1", "0", "early"] {
            for set in 0_usize..1 << edits.len() {
                let selected: Vec<_> = edits
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| (set >> at) & 1 == 1)
                    .map(|(_, &edit)| edit)
                    .collect();
                let rows: Vec<_> = selected.iter().map(|&edit| row(vote, edit)).collect();
                let host = launch(&files, &selected, &rows);
                assert!(host.tag_key_stream_factory_exact(), "{vote} {selected:?}");
                // The class-level rule alone counts every one of them on `Identifier`.
                assert_eq!(
                    host.game_static_exact(
                        ID,
                        "STREAM_CODEC",
                        "Lnet/minecraft/network/codec/StreamCodec;"
                    ),
                    selected.iter().all(|(_, target)| *target != ID),
                    "{vote} {selected:?}"
                );
            }
        }

        // What the pack's launch selects: ModernFix's plugin decision alone is not certain.
        let selected = [C2ME, MODERNFIX, FABRIC, MRU];
        let rows = [
            row("1", C2ME),
            row("0", MODERNFIX),
            row("1", FABRIC),
            row("1", MRU),
        ];
        let exact = |files: &Files, more: &[(&str, &str)], other: &[String]| {
            let selected: Vec<_> = selected.iter().chain(more).copied().collect();
            let mut rows = rows.to_vec();
            rows.extend(more.iter().map(|&edit| row("1", edit)));
            rows.extend_from_slice(other);
            launch(files, &selected, &rows).tag_key_stream_factory_exact()
        };
        assert!(exact(&files, &[], &[]));
        // Another file under a listed name, for a Mixin and for the code it runs. Only the
        // SourceFile text differs. Then one the launch cannot supply.
        for name in [C2ME.0, MODERNFIX.0, POOL] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(name).unwrap();
            let at = bytes.windows(5).position(|w| w == b".java").unwrap();
            bytes[at + 1] = b'J';
            assert!(!exact(&changed, &[], &[]), "{name}");
        }
        let mut lost = files.clone();
        lost.remove(POOL);
        assert!(!exact(&lost, &[], &[]));
        // A target the launch is not sure of, and a Mixin it names that the selection lacks.
        assert!(!exact(&files, &[], &[format!("?\t{ID}")]));
        assert!(!exact(&files, &[], &[row("0", ("demo/Unseen", ID))]));
        let mut late = launch(&files, &selected, &rows);
        assert!(late.tag_key_stream_factory_exact());
        late.note_late_selection();
        assert!(!late.tag_key_stream_factory_exact());

        // One more Mixin beside the real ones.
        let more = [
            ("StreamInit", ID, "<clinit>", "static "),
            ("StreamText", ID, "toString", ""),
            ("StreamPool", POOL, "deduplicate", ""),
            ("StreamTag", TAG, "streamCodec", "static "),
        ];
        let sources = more.map(|(name, target, method, kind)| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"RETURN\"), cancellable = true) private {kind}void edit(CallbackInfo ci) {{ ci.cancel(); }} }}"
                ),
            )
        });
        let sources: Vec<_> = sources
            .iter()
            .map(|(path, body)| (path.as_str(), body.as_str()))
            .collect();
        let built = javac("tag-key-stream-codec", &sources).expect("the pack test requires javac");
        files.extend(
            built
                .into_iter()
                .filter(|(name, _)| name.starts_with("demo/")),
        );
        assert!(exact(&files, &[], &[]));
        for (name, target, ..) in more {
            let edit = format!("demo/{name}");
            assert!(files.contains_key(&edit), "{name}");
            assert!(!exact(&files, &[(&edit, target)], &[]), "{name}");
        }
    }

    #[test]
    fn stream_dfu_capture_depends_on_factory_constructor_and_ops() {
        assert!(StdHost::new().stream_dfu_factories_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.stream_dfu_factories_exact());
        let targets = [
            ("Factory", "net/minecraft/network/codec/ByteBufCodecs"),
            ("Tag", "net/minecraft/network/codec/ByteBufCodecs$18"),
            ("Codec", "net/minecraft/network/codec/ByteBufCodecs$19"),
            ("Registry", "net/minecraft/network/codec/ByteBufCodecs$20"),
            ("Ops", "net/minecraft/nbt/NbtOps"),
            ("Unrelated", "net/minecraft/network/codec/ByteBufCodecs$37"),
        ];
        let edits = targets.map(|(name, target)| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!("public class {name} {{ @Unique private int extra; }}"),
            )
        });
        let Some(classes) = classes(&edits) else {
            return;
        };
        for (name, target) in targets {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(
                host.stream_dfu_factories_exact(),
                name == "Unrelated",
                "{name}"
            );
        }
    }

    /// Any Mixin on the record or its builder ends the exact answers, whatever it does there.
    /// One on another class does not.
    #[test]
    fn state_predicates_stay_exact_only_without_mixins_on_them() {
        const PREDICATE: &str = "net/minecraft/advancements/predicates/StatePropertiesPredicate";
        const BUILDER: &str =
            "net/minecraft/advancements/predicates/StatePropertiesPredicate$Builder";
        const BLOCK: &str = "net/minecraft/advancements/predicates/BlockPredicate";
        let plain = |name: &str, target: &str, body: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!("public class {name} {{ {body} }}"),
            )
        };
        let hook = "@Inject(method = \"build\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) { demo.Absent.call(); }";
        let added = "@Unique private void demo$added() {}";
        let Some(classes) = classes(&[
            plain("Build", BUILDER, hook),
            plain("BuilderAdded", BUILDER, added),
            plain("RecordAdded", PREDICATE, added),
            plain("Other", BLOCK, added),
        ]) else {
            return;
        };
        for (name, target, exact) in [
            ("Build", BUILDER, false),
            ("BuilderAdded", BUILDER, false),
            ("RecordAdded", PREDICATE, false),
            ("Other", BLOCK, true),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.state_predicates_exact(), exact, "{name}");
        }
        assert!(StdHost::new().state_predicates_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.state_predicates_exact());
    }

    /// Any Mixin on the interface or on `forClass`'s product ends the exact answers. One on
    /// `forExactClass`'s product does not.
    #[test]
    fn entity_type_tests_stay_exact_only_without_mixins_on_them() {
        const TEST: &str = "net/minecraft/world/level/entity/EntityTypeTest";
        const FOR_CLASS: &str = "net/minecraft/world/level/entity/EntityTypeTest$1";
        const FOR_EXACT: &str = "net/minecraft/world/level/entity/EntityTypeTest$2";
        let added = |name: &str, target: &str, kind: &str, body: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!("public {kind} {name} {{ {body} }}"),
            )
        };
        let unique = "@Unique private void demo$added() {}";
        let Some(classes) = classes(&[
            added(
                "OnTest",
                TEST,
                "interface",
                "@Unique default void demo$added() {}",
            ),
            added("OnProduct", FOR_CLASS, "class", unique),
            added("OnExact", FOR_EXACT, "class", unique),
        ]) else {
            return;
        };
        for (name, target, exact) in [
            ("OnTest", TEST, false),
            ("OnProduct", FOR_CLASS, false),
            ("OnExact", FOR_EXACT, true),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.entity_type_tests_exact(), exact, "{name}");
        }
        assert!(StdHost::new().entity_type_tests_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.entity_type_tests_exact());
    }

    /// `Climate.ParameterList.codec` answers only while no handler sits in what it runs. The
    /// pack's Mixins on the list sit on its constructor, fields and lookups.
    #[test]
    fn climate_list_codec_follows_the_mixins_in_its_factory() {
        const LIST: &str = "net/minecraft/world/level/biome/Climate$ParameterList";
        const POINT: &str = "net/minecraft/world/level/biome/Climate$ParameterPoint";
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        let hook = |name: &str, target: &str, method: &str| {
            let kind = if matches!(name, "Made" | "Found") {
                ""
            } else {
                "static "
            };
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private {kind}void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("Factory", LIST, "codec"),
            hook("Fields", LIST, "lambda$codec$0"),
            hook("Made", LIST, "<init>(Ljava/util/List;)V"),
            hook("Found", LIST, "findValue"),
            hook("Checked", EXTRA, "nonEmptyList"),
            hook("Vector", EXTRA, "lambda$static$0"),
            hook("Point", POINT, "<clinit>"),
        ]) else {
            return;
        };
        for (name, target, exact) in [
            ("Factory", LIST, false),
            ("Fields", LIST, false),
            ("Made", LIST, true),
            ("Found", LIST, true),
            ("Checked", EXTRA, false),
            ("Vector", EXTRA, true),
            ("Point", POINT, false),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.climate_list_codec_exact(), exact, "{name}");
        }
        assert!(StdHost::new().climate_list_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.climate_list_codec_exact());
    }

    /// `ExtraCodecs.compactListCodec` runs as in 26.3 only while no handler sits in it, in the
    /// overload it calls or in the lambdas that convert its data.
    #[test]
    fn compact_list_codec_follows_the_mixins_in_its_factory() {
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        const PROCESSOR: &str =
            "net/minecraft/world/level/levelgen/structure/templatesystem/StructureProcessorType";
        let cases = [
            ("Both", EXTRA, "compactListCodec", false),
            (
                "One",
                EXTRA,
                "compactListCodec(Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                false,
            ),
            (
                "Two",
                EXTRA,
                "compactListCodec(Lcom/mojang/serialization/Codec;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;",
                false,
            ),
            ("Decoded", EXTRA, "lambda$compactListCodec$0", false),
            ("Whole", EXTRA, "lambda$compactListCodec$1", false),
            ("Encoded", EXTRA, "lambda$compactListCodec$2", false),
            ("Every", EXTRA, "*", false),
            ("Checked", EXTRA, "nonEmptyList", true),
            ("Vector", EXTRA, "lambda$static$0", true),
            ("Stored", PROCESSOR, "<clinit>", true),
        ];
        let Some(classes) = classes(&cases.map(|(name, target, method, _)| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        })) else {
            return;
        };
        for (name, target, _, exact) in cases {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.compact_list_codec_exact(), exact, "{name}");
            for field in ["SINGLE_CODEC", "LIST_OBJECT_CODEC"] {
                assert_eq!(
                    host.game_static_exact(PROCESSOR, field, BIOME_CODEC_DESC),
                    name != "Stored",
                    "{name}: {field}"
                );
            }
        }
        assert!(StdHost::new().compact_list_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.compact_list_codec_exact());
        assert!(!pending.game_static_exact(PROCESSOR, "SINGLE_CODEC", BIOME_CODEC_DESC));
    }

    /// `ExtraCodecs.nonEmptyHolderSet` runs as in 26.3 only while no handler sits in it or in the
    /// lambdas that check its data.
    #[test]
    fn nonempty_holder_set_codec_follows_the_mixins_in_its_factory() {
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        let cases = [
            ("SetFactory", "nonEmptyHolderSet", false),
            ("SetCheck", "lambda$nonEmptyHolderSet$0", false),
            ("SetMessage", "lambda$nonEmptyHolderSet$1", false),
            ("SetEvery", "*", false),
            ("SetList", "nonEmptyList", true),
            ("SetVector", "lambda$static$0", true),
        ];
        let Some(classes) = classes(&cases.map(|(name, method, _)| {
            mixin(
                name,
                &EXTRA.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        })) else {
            return;
        };
        for (name, _, exact) in cases {
            let host = host(&classes, &[(&format!("demo/{name}"), EXTRA)]);
            assert_eq!(host.nonempty_holder_set_codec_exact(), exact, "{name}");
        }
        assert!(StdHost::new().nonempty_holder_set_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.nonempty_holder_set_codec_exact());
    }

    /// Lithostitched's own accessor makes `PlacedFeature.feature` mutable, which does not reach
    /// `LIST_CODEC`. Nor does a handler on the `holder` call, which makes `CODEC` alone. One on
    /// the `holderSet` call or on the record does.
    #[test]
    fn placed_feature_list_codec_survives_only_mixins_off_its_dataflow() {
        const PLACED: &str = "net/minecraft/world/level/levelgen/placement/PlacedFeature";
        let placed = |name: &str, body: &str| {
            mixin(
                name,
                "net.minecraft.world.level.levelgen.placement.PlacedFeature",
                body,
            )
        };
        let argument = |name: &str, target: &str| {
            placed(
                name,
                &format!(
                    "public class {name} {{ @ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"{target}\")) private static Object element(Object old) {{ return null; }} }}"
                ),
            )
        };
        const OF_KEY: &str = "(Lnet/minecraft/resources/ResourceKey;Lcom/mojang/serialization/Codec;)Lcom/mojang/serialization/Codec;";
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            placed(
                "PlacedFeatureSetter",
                "public interface PlacedFeatureSetter { @Mutable @Accessor(\"feature\") void demo$set(Object feature); }",
            ),
            placed(
                "PlacedCodecSetter",
                "public interface PlacedCodecSetter { @Mutable @Accessor(\"LIST_CODEC\") static void demo$set(com.mojang.serialization.Codec codec) { throw new AssertionError(); } }",
            ),
            argument(
                "PlacedHolder",
                &format!("Lnet/minecraft/core/registries/codec/RegistryCodecs;holder{OF_KEY}"),
            ),
            argument(
                "PlacedSet",
                &format!("Lnet/minecraft/core/registries/codec/RegistryCodecs;holderSet{OF_KEY}"),
            ),
            argument(
                "PlacedRecord",
                "Lcom/mojang/serialization/codecs/RecordCodecBuilder;create(Ljava/util/function/Function;)Lcom/mojang/serialization/Codec;",
            ),
            placed(
                "PlacedLambda",
                "public class PlacedLambda { @Overwrite private static Object lambda$static$0(Object instance) { return null; } }",
            ),
        ]) else {
            return;
        };
        for (name, exact) in [
            ("PlacedFeatureSetter", true),
            ("PlacedHolder", true),
            ("PlacedCodecSetter", false),
            ("PlacedSet", false),
            ("PlacedRecord", false),
            ("PlacedLambda", false),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), PLACED)]);
            assert_eq!(
                host.game_static_exact(PLACED, "LIST_CODEC", BIOME_CODEC_DESC),
                exact,
                "{name}"
            );
        }
    }

    /// Not Enough Crashes and Villages & Pillages wrap `Structure.generate`, and Lithostitched
    /// makes `Timeline.tracks` mutable. Neither reaches the `CODEC` those classes store. A
    /// handler on the calls that make it, or on `<clinit>` as a whole, does.
    #[test]
    fn structure_and_timeline_codecs_survive_only_mixins_off_their_dataflow() {
        const STRUCTURE: &str = "net/minecraft/world/level/levelgen/structure/Structure";
        const TIMELINE: &str = "net/minecraft/world/timeline/Timeline";
        const RULE: &str = "net/minecraft/world/level/levelgen/material/rule/MaterialRule";
        const HOLDER: &str = "Lnet/minecraft/core/registries/codec/RegistryCodecs;holder";
        const KEY: &str = "Lnet/minecraft/resources/ResourceKey;";
        let on = |name: &str, target: &str, body: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!("public class {name} {{ {body} }}"),
            )
        };
        let argument = |name: &str, target: &str, call: &str| {
            on(
                name,
                target,
                &format!(
                    "@ModifyArg(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"{call}\")) private static Object changed(Object old) {{ return null; }}"
                ),
            )
        };
        let wrap = |name: &str, method: &str, access: &str| {
            on(
                name,
                STRUCTURE,
                &format!(
                    "@com.llamalad7.mixinextras.injector.wrapmethod.WrapMethod(method = \"{method}\") private {access} Object wrapped(Object key, com.llamalad7.mixinextras.injector.wrapoperation.Operation original) {{ return original.call(key); }}"
                ),
            )
        };
        let setter = |name: &str, target: &str, field: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public interface {name} {{ @Mutable @Accessor(\"{field}\") void demo$set(Object value); }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            (
                "com/llamalad7/mixinextras/injector/wrapmethod/WrapMethod.java".into(),
                "package com.llamalad7.mixinextras.injector.wrapmethod; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface WrapMethod { String[] method(); }".into(),
            ),
            (
                "com/llamalad7/mixinextras/injector/wrapoperation/Operation.java".into(),
                "package com.llamalad7.mixinextras.injector.wrapoperation; public interface Operation { Object call(Object... args); }".into(),
            ),
            wrap("StructureGenerate", "generate", ""),
            wrap("StructureWhole", "<clinit>", "static"),
            setter("StructureCodecSetter", STRUCTURE, "CODEC"),
            argument(
                "StructureHolder",
                STRUCTURE,
                &format!("{HOLDER}({KEY}{BIOME_CODEC_DESC}){BIOME_CODEC_DESC}"),
            ),
            argument(
                "StructureDispatch",
                STRUCTURE,
                &format!(
                    "Lcom/mojang/serialization/Codec;dispatch(Ljava/util/function/Function;Ljava/util/function/Function;){BIOME_CODEC_DESC}"
                ),
            ),
            setter("TimelineTracks", TIMELINE, "tracks"),
            setter("TimelineCodecSetter", TIMELINE, "CODEC"),
            argument(
                "TimelineMemoized",
                TIMELINE,
                "Lnet/minecraft/util/Util;memoize(Ljava/util/function/Function;)Ljava/util/function/Function;",
            ),
            argument(
                "TimelineHolder",
                TIMELINE,
                &format!("{HOLDER}({KEY}){BIOME_CODEC_DESC}"),
            ),
            argument(
                "RuleHolder",
                RULE,
                &format!("{HOLDER}({KEY}{BIOME_CODEC_DESC}){BIOME_CODEC_DESC}"),
            ),
        ]) else {
            return;
        };
        for (name, target, field, exact) in [
            ("StructureGenerate", STRUCTURE, "CODEC", true),
            ("StructureWhole", STRUCTURE, "CODEC", false),
            ("StructureCodecSetter", STRUCTURE, "CODEC", false),
            ("StructureHolder", STRUCTURE, "CODEC", false),
            ("StructureDispatch", STRUCTURE, "CODEC", false),
            ("TimelineTracks", TIMELINE, "CODEC", true),
            ("TimelineMemoized", TIMELINE, "CODEC", true),
            ("TimelineCodecSetter", TIMELINE, "CODEC", false),
            ("TimelineHolder", TIMELINE, "CODEC", false),
            ("RuleHolder", RULE, "HOLDER_CODEC", false),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(
                host.game_static_exact(target, field, BIOME_CODEC_DESC),
                exact,
                "{name}"
            );
        }
    }

    /// `InclusiveRange.codec` keeps its name only while no handler sits in what it runs, and `INT`
    /// also needs its own `<clinit>` unchanged.
    #[test]
    fn inclusive_range_codecs_follow_the_mixins_in_their_factory() {
        const RANGE: &str = "net/minecraft/util/InclusiveRange";
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        const DESC: &str = "Lcom/mojang/serialization/Codec;";
        let hook = |name: &str, target: &str, method: &str| {
            let kind = if name == "Inside" { "" } else { "static " };
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private {kind}void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            hook("Factory", RANGE, "codec"),
            hook("Stored", RANGE, "<clinit>"),
            hook("Inside", RANGE, "isValueInRange"),
            hook("Interval", EXTRA, "intervalCodec"),
            hook("Fields", EXTRA, "lambda$intervalCodec$3"),
            hook("Every", EXTRA, "*"),
            hook("Decoded", EXTRA, "lambda$intervalCodec$4"),
            hook("Vector", EXTRA, "lambda$static$0"),
        ]) else {
            return;
        };
        for (name, target, factory, field) in [
            ("Factory", RANGE, false, None),
            ("Stored", RANGE, true, Some(false)),
            ("Inside", RANGE, true, None),
            ("Interval", EXTRA, false, Some(true)),
            ("Fields", EXTRA, false, Some(true)),
            ("Every", EXTRA, false, Some(true)),
            ("Decoded", EXTRA, true, Some(true)),
            ("Vector", EXTRA, true, Some(true)),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.inclusive_range_codec_exact(), factory, "{name}");
            if let Some(field) = field {
                assert_eq!(host.game_static_exact(RANGE, "INT", DESC), field, "{name}");
            }
        }
        assert!(StdHost::new().inclusive_range_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.inclusive_range_codec_exact());
        assert!(!pending.game_static_exact(RANGE, "INT", DESC));
    }

    /// `Heightmap.Types.CODEC` keeps DFU's default-valued field while no Mixin could store another
    /// codec, change the factory or give the codec class its own method. C2ME's Mixin adds an
    /// interface and a field to the constants from their constructor, which changes none of these.
    #[test]
    fn heightmap_codecs_follow_the_mixins_that_could_replace_them() {
        const TYPES: &str = "net/minecraft/world/level/levelgen/Heightmap$Types";
        const NAMES: &str = "net/minecraft/util/StringRepresentable";
        const ENUM: &str = "net/minecraft/util/StringRepresentable$EnumCodec";
        const BASE: &str = "net/minecraft/util/StringRepresentable$StringRepresentableCodec";
        const CODEC: &str = "com/mojang/serialization/Codec";
        const DESC: &str = "Lcom/mojang/serialization/Codec;";
        let on = |name: &str, target: &str, body: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!("public class {name} {body}"),
            )
        };
        let hook = |name: &str, target: &str, method: &str| {
            on(
                name,
                target,
                &format!(
                    "{{ @Inject(method = \"{method}\", at = @At(\"TAIL\")) private static void hook(CallbackInfo ci) {{ demo.Absent.call(); }} }}"
                ),
            )
        };
        let own = "{ public Object optionalFieldOf(String name, Object value) { return null; } }";
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/Codec.java".into(),
                "package com.mojang.serialization; public interface Codec {}".into(),
            ),
            (
                "demo/HeightBytes.java".into(),
                "package demo; public interface HeightBytes { byte[] getNameBytes(); }".into(),
            ),
            on(
                "HeightNames",
                TYPES,
                "implements HeightBytes { private byte[] nameBytes; \
                 @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void postInit(CallbackInfo ci) { this.nameBytes = new byte[0]; } \
                 public byte[] getNameBytes() { return this.nameBytes; } }",
            ),
            on(
                "HeightUnread",
                TYPES,
                "{ @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void postInit(CallbackInfo ci) { demo.Absent.call(); } }",
            ),
            hook("HeightClinit", TYPES, "<clinit>"),
            hook("HeightEvery", TYPES, "*"),
            on(
                "HeightMutable",
                TYPES,
                "{ @Shadow @Mutable @Final public static com.mojang.serialization.Codec CODEC; }",
            ),
            mixin(
                "HeightSetter",
                &TYPES.replace('/', "."),
                "public interface HeightSetter { @Accessor(\"CODEC\") static void demo$set(com.mojang.serialization.Codec codec) { throw new AssertionError(); } }",
            ),
            hook("NamesFactory", NAMES, "fromEnum"),
            hook("NamesMapping", NAMES, "fromEnumWithMapping"),
            hook("NamesLookup", NAMES, "createNameLookup"),
            on("EnumOwn", ENUM, own),
            on("BaseOwn", BASE, own),
            on(
                "EnumDuck",
                ENUM,
                "implements HeightBytes { public byte[] getNameBytes() { return null; } }",
            ),
            on("CodecOwn", CODEC, own),
        ]) else {
            return;
        };
        for (name, target, kept) in [
            ("HeightNames", TYPES, true),
            ("HeightUnread", TYPES, false),
            ("HeightClinit", TYPES, false),
            ("HeightEvery", TYPES, false),
            ("HeightMutable", TYPES, false),
            ("HeightSetter", TYPES, false),
            ("NamesFactory", NAMES, false),
            ("NamesMapping", NAMES, false),
            ("NamesLookup", NAMES, true),
            ("EnumOwn", ENUM, false),
            ("BaseOwn", BASE, false),
            ("EnumDuck", ENUM, false),
            ("CodecOwn", CODEC, false),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.heightmap_codec_kept(), kept, "{name}");
        }
        // The kept shape is still no evidence for the codec's names or data.
        let names = host(&classes, &[("demo/HeightNames", TYPES)]);
        assert!(!names.game_static_exact(TYPES, "CODEC", DESC));
        assert!(StdHost::new().heightmap_codec_kept());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.heightmap_codec_kept());
    }

    /// ModernFix's `method = "*"` redirect passes on `Climate.ParameterPoint` by its bytes alone.
    /// The same handler in other bytes, whatever the name, leaves the ordinary placeholder.
    #[test]
    fn the_climate_parameter_redirect_is_known_by_its_bytes_only() {
        const BODY: &str = "{ @Redirect(method = \"*\", at = @At(value = \"NEW\", target = \"net/minecraft/world/level/biome/Climate$Parameter\")) private static Object intern(long min, long max) { return null; } }";
        let (name, _) = CLIMATE_PARAMETER_MIXIN;
        let (package, class) = name.rsplit_once('/').unwrap();
        let Some(classes) = classes(&[
            (
                format!("{name}.java"),
                format!(
                    "package {};\n\
                     import org.spongepowered.asm.mixin.*;\n\
                     import org.spongepowered.asm.mixin.injection.*;\n\
                     @Mixin(targets = \"net.minecraft.world.level.biome.Climate$ParameterPoint\")\n\
                     public class {class} {BODY}\n",
                    package.replace('/', ".")
                ),
            ),
            mixin(
                "Interned",
                "net.minecraft.world.level.biome.Climate$ParameterPoint",
                &format!("public class Interned {BODY}"),
            ),
            (
                "org/spongepowered/asm/mixin/injection/Redirect.java".into(),
                "package org.spongepowered.asm.mixin.injection; public @interface Redirect { String[] method() default {}; At at(); }".into(),
            ),
        ]) else {
            return;
        };
        for mixin in [name, "demo/Interned"] {
            assert!(!climate_point_kept(mixin, CLIMATE_POINT_CLASS, &|n| {
                classes.get(n)
            }));
            let host = host(&classes, &[(mixin, CLIMATE_POINT_CLASS)]);
            assert!(!host.climate_list_codec_exact(), "{mixin}");
        }

        // As if the bytes were the pinned ones, before and after the cache.
        let selected: BTreeMap<String, BTreeSet<String>> =
            [(name.to_owned(), [CLIMATE_POINT_CLASS.to_owned()].into())].into();
        let exact = |why: Option<&str>, other: bool, incomplete: bool| {
            let mut selected = selected.clone();
            if other {
                selected.insert(
                    "demo/Interned".into(),
                    [CLIMATE_POINT_CLASS.to_owned()].into(),
                );
            }
            let mut selection = Selection::build(&selected, Vec::new(), &|n| classes.get(n));
            selection.replace_mixins(|_, m| {
                (m.summary.mixin == name).then(|| {
                    let mut copy = why.map_or_else(|| (**m).clone(), |why| m.opaque(why.into()));
                    copy.statics_kept
                        .insert(CLIMATE_POINT_CLASS.to_owned(), true);
                    Arc::new(copy)
                })
            });
            if incomplete {
                selection.mark_incomplete(&[CLIMATE_POINT_CLASS.to_owned()].into());
            }
            let cached = Selection::from_bytes(&selection.to_bytes()).unwrap();
            let [built, cached] = [selection, cached].map(|selection| {
                let mut host = StdHost::new();
                host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
                host.climate_list_codec_exact()
            });
            assert_eq!(built, cached);
            built
        };
        assert!(exact(None, false, false));
        assert!(!exact(Some("its plugin may edit the point"), false, false));
        assert!(!exact(None, true, false));
        assert!(!exact(None, false, true));
    }

    #[test]
    #[ignore = "requires DECAF_MODERNFIX_JAR for ModernFix 5.27.21 (Fabric 26.3)"]
    fn real_climate_parameter_redirect_matches_its_pin() {
        let path = std::env::var_os("DECAF_MODERNFIX_JAR").unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let (name, _) = CLIMATE_PARAMETER_MIXIN;
        let mut bytes = Vec::new();
        let mut entry = zip.by_name(&format!("{name}.class")).unwrap();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        let classes: BTreeMap<String, ClassFile> =
            [(name.to_owned(), ClassFile::parse(&bytes).unwrap())].into();
        let lookup = |n: &str| classes.get(n);
        assert!(climate_point_kept(name, CLIMATE_POINT_CLASS, &lookup));
        // The proof is about the point's initializer, not the parameter's.
        const PARAMETER: &str = "net/minecraft/world/level/biome/Climate$Parameter";
        assert!(!climate_point_kept(name, PARAMETER, &lookup));
        let host = host(&classes, &[(name, CLIMATE_POINT_CLASS), (name, PARAMETER)]);
        assert!(host.climate_list_codec_exact());
        assert!(!host.game_static_exact(PARAMETER, "CODEC", "Lcom/mojang/serialization/Codec;"));
    }

    /// `MAP_CODEC` of the client model records answers only while no handler sits in the
    /// initializer or the factory lambda and nothing may set the field. Fusion's `bake` handler
    /// and Snow Real Magic's two on `Variant` run on instances only. `Variant`'s record holds the
    /// state's, so a Mixin that may change the state's codec ends both.
    #[test]
    fn model_map_codecs_follow_the_mixins_in_their_initializers() {
        const VARIANT: &str = "net/minecraft/client/renderer/block/dispatch/Variant";
        const STATE: &str = "net/minecraft/client/renderer/block/dispatch/Variant$SimpleModelState";
        const UNBAKED: &str = "net/minecraft/client/renderer/item/CuboidItemModelWrapper$Unbaked";
        let hook = |name: &str, target: &str, kind: &str, method: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private {kind} void hook(CallbackInfo ci) {{}} }}"
                ),
            )
        };
        let setter = |name: &str, target: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public interface {name} {{ @Mutable @Accessor(\"MAP_CODEC\") static void demo$set(com.mojang.serialization.MapCodec codec) {{ throw new AssertionError(); }} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            (
                "com/mojang/serialization/MapCodec.java".into(),
                "package com.mojang.serialization; public interface MapCodec {}".into(),
            ),
            hook("Baked", UNBAKED, "", "bake"),
            hook("UnbakedInit", UNBAKED, "static", "<clinit>"),
            hook("UnbakedKeys", UNBAKED, "static", "lambda$static$0"),
            setter("UnbakedSet", UNBAKED),
            hook("StateInit", STATE, "static", "<clinit>"),
            hook("StateKeys", STATE, "static", "lambda$static$0"),
            setter("StateSet", STATE),
            hook("VariantBaked", VARIANT, "", "bake"),
            hook("VariantModels", VARIANT, "", "resolveDependencies"),
            hook("VariantInit", VARIANT, "static", "<clinit>"),
            hook("VariantKeys", VARIANT, "static", "lambda$static$0"),
            setter("VariantSet", VARIANT),
        ]) else {
            return;
        };
        for (name, target, exact) in [
            ("Baked", UNBAKED, true),
            ("UnbakedInit", UNBAKED, false),
            ("UnbakedKeys", UNBAKED, false),
            ("UnbakedSet", UNBAKED, false),
            ("StateInit", STATE, false),
            ("StateKeys", STATE, false),
            ("StateSet", STATE, false),
            ("VariantBaked", VARIANT, true),
            ("VariantModels", VARIANT, true),
            ("VariantInit", VARIANT, false),
            ("VariantKeys", VARIANT, false),
            ("VariantSet", VARIANT, false),
        ] {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.model_map_codec_exact(target), exact, "{name}");
            let other = if target == STATE { UNBAKED } else { STATE };
            assert!(host.model_map_codec_exact(other), "{name} on {other}");
            let variant = exact || target == UNBAKED;
            assert_eq!(
                host.model_map_codec_exact(VARIANT),
                variant,
                "{name} on Variant"
            );
        }
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        for owner in [VARIANT, STATE, UNBAKED] {
            assert!(StdHost::new().model_map_codec_exact(owner), "{owner}");
            assert!(!pending.model_map_codec_exact(owner), "{owner}");
        }
    }

    /// Serene Seasons' `bootstrap` handler leaves the select property mapper and `Type.create`
    /// answered; code in the initializer, the map's class or the factory does not.
    #[test]
    fn select_properties_follow_the_mixins_that_edit_them() {
        const SELECT: &str =
            "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperties";
        const TYPE: &str =
            "net/minecraft/client/renderer/item/properties/select/SelectItemModelProperty$Type";
        const MAPPER: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
        const CASE: &str = "net/minecraft/client/renderer/item/SelectItemModel$SwitchCase";
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        const MODELS: &str = "net/minecraft/client/renderer/item/ItemModels";
        // Name, target, static handler, method, mapper exact, type exact.
        let rows = [
            ("Season", SELECT, "static", "bootstrap", true, true),
            ("SelectInit", SELECT, "static", "<clinit>", false, true),
            ("MapPut", MAPPER, "", "put", false, true),
            ("TypeCreate", TYPE, "static", "create", true, false),
            ("TypeKeys", TYPE, "static", "lambda$create$0", true, false),
            ("CaseCodec", CASE, "static", "codec", true, false),
            (
                "ListCodec",
                EXTRA,
                "static",
                "compactListCodec",
                true,
                false,
            ),
            (
                "OtherCodec",
                EXTRA,
                "static",
                "catchDecoderException",
                true,
                true,
            ),
            ("ModelInit", MODELS, "static", "<clinit>", true, false),
            ("ModelBoot", MODELS, "static", "bootstrap", true, true),
        ];
        let mut sources: Vec<_> = rows
            .iter()
            .map(|(name, target, kind, method, ..)| {
                mixin(
                    name,
                    &target.replace('/', "."),
                    &format!(
                        "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private {kind} void hook(CallbackInfo ci) {{}} }}"
                    ),
                )
            })
            .collect();
        sources.push((
            "net/minecraft/util/ExtraCodecs.java".into(),
            "package net.minecraft.util; public class ExtraCodecs { public static class LateBoundIdMapper {} }".into(),
        ));
        sources.push(mixin(
            "SelectSet",
            &SELECT.replace('/', "."),
            "public interface SelectSet { @Mutable @Accessor(\"ID_MAPPER\") static void demo$set(net.minecraft.util.ExtraCodecs.LateBoundIdMapper mapper) { throw new AssertionError(); } }",
        ));
        let Some(classes) = classes(&sources) else {
            return;
        };
        let rows = rows
            .iter()
            .map(|&(name, target, _, _, mapper, made)| (name, target, mapper, made))
            .chain([("SelectSet", SELECT, false, true)]);
        for (name, target, mapper, made) in rows {
            let mut host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.select_property_mapper_exact(), mapper, "{name}");
            assert_eq!(host.select_property_type_exact(), made, "{name}");
            // An installed selection is what the enforced hooks wait for.
            host.enforce_game_mixin_hooks();
            assert_eq!(host.select_property_mapper_exact(), mapper, "{name}");
        }
        let mut host = StdHost::new();
        assert!(host.select_property_mapper_exact() && host.select_property_type_exact());
        host.enforce_game_mixin_hooks();
        assert!(!host.select_property_mapper_exact() && !host.select_property_type_exact());
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Pending);
        assert!(!host.select_property_mapper_exact() && !host.select_property_type_exact());
    }

    /// Collective's accessor on `ConditionalItemModelProperties`, and code in `bootstrap`, leave
    /// its mapper answered. Code in the initializer or in the map's `put`, a setter, a Mixin whose
    /// plugin may edit the class and an incomplete selection do not.
    #[test]
    fn conditional_properties_follow_the_mixins_that_edit_them() {
        const PROPERTIES: &str = "net/minecraft/client/renderer/item/properties/conditional/ConditionalItemModelProperties";
        const MAPPER: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
        let hook = |name: &str, target: &str, kind: &str, method: &str| {
            mixin(
                name,
                &target.replace('/', "."),
                &format!(
                    "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private {kind} void hook(CallbackInfo ci) {{}} }}"
                ),
            )
        };
        let Some(classes) = classes(&[
            (
                "net/minecraft/util/ExtraCodecs.java".into(),
                "package net.minecraft.util; public class ExtraCodecs { public static class LateBoundIdMapper {} }".into(),
            ),
            mixin(
                "Getter",
                &PROPERTIES.replace('/', "."),
                "public interface Getter { @Accessor(\"ID_MAPPER\") static net.minecraft.util.ExtraCodecs.LateBoundIdMapper demo$get() { throw new AssertionError(); } }",
            ),
            mixin(
                "Setter",
                &PROPERTIES.replace('/', "."),
                "public interface Setter { @Mutable @Accessor(\"ID_MAPPER\") static void demo$set(net.minecraft.util.ExtraCodecs.LateBoundIdMapper mapper) { throw new AssertionError(); } }",
            ),
            hook("Boot", PROPERTIES, "static", "bootstrap"),
            hook("Init", PROPERTIES, "static", "<clinit>"),
            hook("MapPut", MAPPER, "", "put"),
        ]) else {
            return;
        };
        for (name, target, exact) in [
            ("Getter", PROPERTIES, true),
            ("Boot", PROPERTIES, true),
            ("Setter", PROPERTIES, false),
            ("Init", PROPERTIES, false),
            ("MapPut", MAPPER, false),
        ] {
            let mut host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.conditional_property_mapper_exact(), exact, "{name}");
            // The two classes are asked about apart; the map's own class is shared.
            assert_eq!(
                host.select_property_mapper_exact(),
                target == PROPERTIES,
                "{name}"
            );
            host.enforce_game_mixin_hooks();
            assert_eq!(host.conditional_property_mapper_exact(), exact, "{name}");
        }

        let getter: BTreeMap<String, BTreeSet<String>> =
            [("demo/Getter".to_owned(), [PROPERTIES.to_owned()].into())].into();
        let exact = |edited: bool, incomplete: bool| {
            let mut selection = Selection::build(&getter, Vec::new(), &|n| classes.get(n));
            if edited {
                selection.replace_mixins(|_, m| {
                    Some(Arc::new(m.opaque("its plugin may edit the class".into())))
                });
            }
            if incomplete {
                selection.mark_incomplete(&[PROPERTIES.to_owned()].into());
            }
            let mut host = StdHost::new();
            host.install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            host.conditional_property_mapper_exact()
        };
        assert!(exact(false, false));
        assert!(!exact(true, false));
        assert!(!exact(false, true));
        assert!(StdHost::new().conditional_property_mapper_exact());
    }

    /// `ItemTintSources.CODEC` and its mapper follow the class's initializer and the methods each
    /// one uses, and `ExtraCodecs.ARGB_COLOR_CODEC` its own. Code in `bootstrap` changes none.
    #[test]
    fn item_tint_codecs_follow_the_mixins_that_edit_them() {
        const TINTS: &str = "net/minecraft/client/color/item/ItemTintSources";
        const MAPPER: &str = "net/minecraft/util/ExtraCodecs$LateBoundIdMapper";
        const EXTRA: &str = "net/minecraft/util/ExtraCodecs";
        // Name, target, static handler, method, mapper exact, codec exact, colour exact.
        let rows = [
            ("TintBoot", TINTS, "static", "bootstrap", true, true, true),
            ("TintInit", TINTS, "static", "<clinit>", false, false, true),
            ("TintPut", MAPPER, "", "put", false, true, true),
            ("TintIds", MAPPER, "", "codec", false, false, true),
            (
                "TintResolve",
                EXTRA,
                "static",
                "idResolverCodec",
                true,
                false,
                true,
            ),
            (
                "TintId",
                crate::runtime::host_ids::IDENTIFIER,
                "static",
                "<clinit>",
                true,
                false,
                true,
            ),
            ("ColourInit", EXTRA, "static", "<clinit>", true, true, false),
        ];
        let mut sources: Vec<_> = rows
            .iter()
            .map(|(name, target, kind, method, ..)| {
                mixin(
                    name,
                    &target.replace('/', "."),
                    &format!(
                        "public class {name} {{ @Inject(method = \"{method}\", at = @At(\"HEAD\"), cancellable = true) private {kind} void hook(CallbackInfo ci) {{}} }}"
                    ),
                )
            })
            .collect();
        sources.push((
            "net/minecraft/util/ExtraCodecs.java".into(),
            "package net.minecraft.util; public class ExtraCodecs { public static class LateBoundIdMapper {} }".into(),
        ));
        let Some(classes) = classes(&sources) else {
            return;
        };
        for (name, target, _, _, mapper, codec, colour) in rows {
            let host = host(&classes, &[(&format!("demo/{name}"), target)]);
            assert_eq!(host.item_tint_mapper_exact(), mapper, "{name}");
            assert_eq!(host.item_tint_codec_exact(), codec, "{name}");
            assert_eq!(host.argb_color_codec_exact(), colour, "{name}");
        }
        assert!(StdHost::new().item_tint_mapper_exact() && StdHost::new().item_tint_codec_exact());
        let mut pending = StdHost::new();
        pending.install_game_mixins(GameMixins::Pending);
        assert!(!pending.item_tint_mapper_exact() && !pending.item_tint_codec_exact());
        assert!(StdHost::new().argb_color_codec_exact() && !pending.argb_color_codec_exact());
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
                "public class Added { @Unique public int demo$ordinal() { return 1; } }",
            ),
            mixin(
                "Collision",
                &dotted,
                "public class Collision { public int demo$ordinal() { return 1; } }",
            ),
        ]) else {
            return;
        };
        let properties = "net/minecraft/world/level/block/state/properties/BlockStateProperties";
        let boolean = "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;";
        let integer = "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;";
        for (name, kept) in [
            ("demo/Added", true),
            ("demo/Collision", false),
            ("demo/Renamed", false),
        ] {
            let mut host = host(&classes, &[(name, half)]);
            assert_eq!(host.game_property_values_exact(), kept, "{name}");
            for owner in [properties, "net/minecraft/world/level/block/WallBlock"] {
                assert_eq!(
                    get(&mut host, owner, "WATERLOGGED", boolean).1,
                    usize::from(!kept),
                    "{name} {owner}"
                );
            }
            // DUSTED reads no enum, but the same initializer makes it: one rule for the class.
            let (dusted, counted) = get(&mut host, properties, "DUSTED", integer);
            assert_eq!(counted, usize::from(!kept), "{name}");
            assert_eq!(matches!(dusted, Value::Host(_)), kept, "{name}: {dusted:?}");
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
            // Round-2 P2-B: readable super-Mixin declaring an `@Inject`, plain superclass
            // declaring a method, and a superinterface carrying `@Implements` all fail closed.
            mixin(
                "SuperInject",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public abstract class SuperInject { @Inject(method = \"strength\", at = @At(\"HEAD\"), cancellable = true) private void hook(float f, CallbackInfo ci) {} }",
            ),
            mixin(
                "SubInject",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubInject extends SuperInject {}",
            ),
            (
                "demo/SuperWithMethod.java".to_owned(),
                "package demo; public abstract class SuperWithMethod { protected int helper() { return 1; } }".to_owned(),
            ),
            mixin(
                "SubWithMethod",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubWithMethod extends SuperWithMethod {}",
            ),
            (
                "demo/SoftIface.java".to_owned(),
                "package demo; import org.spongepowered.asm.mixin.*; @Implements(\"x\") public interface SoftIface {}".to_owned(),
            ),
            (
                "demo/MiddleIface.java".to_owned(),
                "package demo; public interface MiddleIface extends SoftIface {}".to_owned(),
            ),
            mixin(
                "SubSoftIface",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubSoftIface implements MiddleIface {}",
            ),
            mixin(
                "SuperNonTrivialInit",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public abstract class SuperNonTrivialInit { public SuperNonTrivialInit() { System.nanoTime(); } }",
            ),
            mixin(
                "SubNonTrivialInit",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class SubNonTrivialInit extends SuperNonTrivialInit {}",
            ),
            // Empty shell super-Mixin (FriendsAndFoes `LightningRodAbstractBlockMixin` shape):
            // 0 fields, 0 interfaces, 0 non-`<init>` methods, trivial `super()` constructor.
            mixin(
                "EmptySuperMixin",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public class EmptySuperMixin {}",
            ),
            mixin(
                "SubEmptySuper",
                "net.minecraft.world.level.block.state.BlockBehaviour$Properties",
                "public abstract class SubEmptySuper extends EmptySuperMixin {}",
            ),
        ]) else {
            return;
        };
        assert!(!host(&classes, &[("demo/Soft", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubSoft", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubInject", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubWithMethod", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubSoftIface", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubNonTrivialInit", PROPS)]).game_class_exact(PROPS));
        assert!(!host(&classes, &[("demo/SubEmptySuper", PROPS)]).game_class_exact(PROPS));
        // The block rules may inspect an empty pair. The general gate above
        // still rejects the superclass, including after a cache hit.
        for (name, empty) in [
            ("demo/SubEmptySuper", true),
            ("demo/SubNonTrivialInit", false),
            ("demo/SubSoft", false),
            ("demo/SubInject", false),
            ("demo/SubWithMethod", false),
            ("demo/SubSoftIface", false),
        ] {
            let mut selected = Selection::build(
                &BTreeMap::from([(name.to_owned(), BTreeSet::from([PROPS.to_owned()]))]),
                vec![],
                &|class| classes.get(class),
            );
            let decoded = Selection::from_bytes(&selected.to_bytes()).unwrap();
            for selection in [&selected, &decoded] {
                assert!(selection.is_opaque(PROPS, name));
                assert_eq!(selection.on(PROPS)[0].empty_mixin_chain, empty, "{name}");
            }
            // A plugin veto must survive even when inheritance was why
            // the general summary had already been marked opaque.
            let configs = selected.plugin_configs(&[], &|_| None);
            assert_eq!(
                selected
                    .judge_plugins(&configs, &|_| None, &crate::runtime::PackScan::new([]))
                    .len(),
                1
            );
            let decoded = Selection::from_bytes(&selected.to_bytes()).unwrap();
            assert!(!selected.on(PROPS)[0].empty_mixin_chain);
            assert!(!decoded.on(PROPS)[0].empty_mixin_chain);
        }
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
                "net/minecraft/core/Direction$Axis.java".into(), "package net.minecraft.core; public class Direction$Axis {}".into()),
                ("net/minecraft/core/Direction$AxisDirection.java".into(), "package net.minecraft.core; public class Direction$AxisDirection {}".into()),
                ("net/minecraft/core/Vec3i.java".to_owned(),
                "package net.minecraft.core; public class Vec3i { public int getX() { return 0; } public int getY() { return 0; } public int getZ() { return 0; } public Vec3i setX(int x) { return this; } }".to_owned(),
            ),
            (
                "net/minecraft/core/Direction$Plane.java".to_owned(),
                "package net.minecraft.core; public class Direction$Plane { public static Direction$Plane HORIZONTAL; public static Direction$Plane[] values() { return new Direction$Plane[0]; } }".to_owned(),
            ),
            mixin(
                "LithiumDir",
                "net.minecraft.core.Direction",
                "public class LithiumDir { private int offsetX, offsetY, offsetZ; @Inject(method = \"<init>\", at = @At(\"RETURN\")) private void reinit(String n, int i, int j, int k, int l, String id, net.minecraft.core.Direction$AxisDirection ad, net.minecraft.core.Direction$Axis axis, net.minecraft.core.Vec3i v, CallbackInfo ci) { this.offsetX = v.getX(); this.offsetY = v.getY(); this.offsetZ = v.getZ(); } }",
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
            // Round-2 P1-B: field initializers (`Role::Initializer` / `Role::StaticInitializer`)
            // reading external statics (re-entrant `<clinit>`) or calling non-allowlisted methods.
            mixin(
                "DirReentrantInit",
                "net.minecraft.core.Direction",
                "public class DirReentrantInit { private final Object plane = net.minecraft.core.Direction$Plane.HORIZONTAL; }",
            ),
            mixin(
                "DirInitCall",
                "net.minecraft.core.Direction",
                "public class DirInitCall { private final int n = net.minecraft.core.Direction$Plane.values().length; }",
            ),
            // Round-2 P2-A: hooking `Vec3i#getX()I` invalidates `PURE_CTOR_CALLS`, while a
            // cicada-lib-style duck Mixin on `Vec3i` that does not touch `getX/Y/Z` stays exact.
            mixin(
                "Vec3iGetXHook",
                "net.minecraft.core.Vec3i",
                "public class Vec3iGetXHook { @Inject(method = \"getX\", at = @At(\"HEAD\"), cancellable = true) private void hook(CallbackInfo ci) {} }",
            ),
            mixin(
                "Vec3iStaticRead",
                "net.minecraft.core.Vec3i",
                "public class Vec3iStaticRead { @Inject(method = \"getX()I\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) { Object p = net.minecraft.core.Direction$Plane.HORIZONTAL; } }",
            ),
            mixin(
                "Vec3iGetYHook",
                "net.minecraft.core.Vec3i",
                "public class Vec3iGetYHook { @Inject(method = \"getY\", at = @At(\"RETURN\")) private void hook(CallbackInfo ci) {} }",
            ),
            mixin(
                "Vec3iGetZHook",
                "net.minecraft.core.Vec3i",
                "public class Vec3iGetZHook { @Inject(method = \"getZ()I\", at = @At(\"HEAD\")) private void hook(CallbackInfo ci) { throw null; } }",
            ),
            mixin(
                "Vec3iDuck",
                "net.minecraft.core.Vec3i",
                "public class Vec3iDuck { @Shadow private int x; @Unique public int extra() { return x; } }",
            ),
        ]) else {
            return;
        };
        let vec3i = "net/minecraft/core/Vec3i";
        let check = |mixins: &[(&str, &str)], expected: bool| {
            let cold = host(&classes, mixins);
            let GameMixins::Selected(original) = cold.game_mixins() else {
                unreachable!()
            };
            let decoded = Selection::from_bytes(&original.to_bytes()).unwrap();
            let mut warm = StdHost::new();
            warm.install_game_mixins(GameMixins::Selected(Arc::new(decoded)));
            for h in [cold, warm] {
                assert_eq!(h.game_property_values_exact(), expected, "{mixins:?}");
                assert_eq!(
                    h.game_class_statics_exact(
                        "net/minecraft/world/level/block/state/properties/BlockStateProperties"
                    ),
                    expected,
                    "{mixins:?}"
                );
            }
        };
        check(&[("demo/LithiumDir", DIRECTION)], true);
        check(
            &[("demo/LithiumDir", DIRECTION), ("demo/Vec3iDuck", vec3i)],
            true,
        );
        for hook in [
            "demo/Vec3iGetXHook",
            "demo/Vec3iStaticRead",
            "demo/Vec3iGetYHook",
            "demo/Vec3iGetZHook",
        ] {
            check(&[("demo/LithiumDir", DIRECTION), (hook, vec3i)], false);
            check(&[(hook, vec3i)], false);
        }
        for bad in [
            "demo/DirValuesExt",
            "demo/DirMutateVec",
            "demo/DirHead",
            "demo/DirStaticRead",
            "demo/DirArrayStore",
            "demo/DirReentrantInit",
            "demo/DirInitCall",
        ] {
            check(&[(bad, DIRECTION)], false);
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
        // A target no match is without: its identifier is in every expression and names one member.
        let required = |tags: &[Annotation]| {
            expression_targets(tags).map(|targets| {
                targets
                    .iter()
                    .map(|t| (t.target.name.clone(), t.required))
                    .collect::<Vec<_>>()
            })
        };
        let flags = |f: bool, g: bool| Some(vec![("f".to_owned(), f), ("g".to_owned(), g)]);
        let other = def("g", "La/B;g()I");
        for (texts, expected) in [
            (&["f(g())"][..], flags(true, true)),
            (&["f(?)"][..], flags(true, false)),
            (&["f(g())", "f(?)"][..], flags(true, false)),
            (&["f(?)", "g()"][..], flags(false, false)),
        ] {
            let mut tags = vec![call.clone(), other.clone()];
            tags.extend(texts.iter().map(|text| expr(text)));
            assert_eq!(required(&tags), expected, "{texts:?}");
        }
        // One identifier for two members: either may be the match.
        assert_eq!(
            required(&[call.clone(), def("f", "La/B;h(I)V"), expr("f(?)")]),
            Some(vec![("f".to_owned(), false), ("h".to_owned(), false)])
        );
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
        let mut original = Selection::build(
            &rows
                .iter()
                .map(|r| (r.mixin.clone(), r.targets.iter().cloned().collect()))
                .collect(),
            rows.clone(),
            &lookup,
        );
        original.bootstrap_once = true;
        original.source_silent_unstored = true;
        original.language_uninjected = true;
        original.brush_unwritten = true;
        original.potion_remainder_unwritten = true;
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
        for (target, mixins) in &original.by_target {
            assert_eq!(mixins.len(), decoded.on(target).len());
            for (before, after) in mixins.iter().zip(decoded.on(target)) {
                assert_eq!(before.property_code_kept, after.property_code_kept);
                assert_eq!(before.empty_mixin_chain, after.empty_mixin_chain);
                assert_eq!(before.super_mixin, after.super_mixin);
                assert_eq!(before.client_fields, after.client_fields);
                assert_eq!(before.main_argument_unread, after.main_argument_unread);
                assert_eq!(before.late_client_injector, after.late_client_injector);
                assert_eq!(before.lazy_biome_codec, after.lazy_biome_codec);
                assert_eq!(before.locked_pool_codec, after.locked_pool_codec);
                assert_eq!(before.initializers, after.initializers);
                assert_eq!(before.separate_biome_codecs, after.separate_biome_codecs);
                assert_eq!(before.summary.members.len(), after.summary.members.len());
                for (a, b) in before.summary.members.iter().zip(&after.summary.members) {
                    assert_eq!(a.effects, b.effects);
                }
            }
        }
        // Deterministic encoding: re-encoding the decoded selection yields identical bytes.
        assert_eq!(decoded.to_bytes(), encoded);
        assert_eq!(decoded.mixin_count(), original.mixin_count());
        assert_eq!(
            decoded.rows().cloned().collect::<Vec<_>>(),
            original.rows().cloned().collect::<Vec<_>>()
        );
        assert_eq!(decoded.pack_targets(), original.pack_targets());
        assert_eq!(decoded.arrays_kept, original.arrays_kept);
        assert!(decoded.bootstrap_once);
        assert!(decoded.source_silent_unstored);
        assert!(decoded.language_uninjected);
        assert!(decoded.brush_unwritten);
        assert!(decoded.potion_remainder_unwritten);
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
        let empty = Selection::build(&BTreeMap::new(), Vec::new(), &|_| None);
        let valid = empty.to_bytes();
        assert!(Selection::from_bytes(&valid).is_some());
        let mut v12 = valid.clone();
        v12[..8].copy_from_slice(b"DCGM0008");
        assert!(Selection::from_bytes(&v12).is_none());
        // v19 did not record a Mixin that names `Minecraft.gameDirectory`.
        let mut v19 = valid.clone();
        v19[..8].copy_from_slice(b"DCGM0019");
        assert!(Selection::from_bytes(&v19).is_none());
        // Neither draft cache had both the field summary and parent links.
        let mut v20 = valid.clone();
        v20[..8].copy_from_slice(b"DCGM0020");
        assert!(Selection::from_bytes(&v20).is_none());
        // v21 did not record which handlers of the client's `main` never load its argument.
        let mut v21 = valid.clone();
        v21[..8].copy_from_slice(b"DCGM0021");
        assert!(Selection::from_bytes(&v21).is_none());
        let mut v22 = valid.clone();
        v22[..8].copy_from_slice(b"DCGM0022");
        assert!(Selection::from_bytes(&v22).is_none());
        // v25 did not record the pinned `Biome` codec wrapper.
        let mut v25 = valid.clone();
        v25[..8].copy_from_slice(b"DCGM0025");
        assert!(Selection::from_bytes(&v25).is_none());
        // v26 did not record the classes that a pinned registry path Mixin runs.
        let mut v26 = valid.clone();
        v26[..8].copy_from_slice(b"DCGM0026");
        assert!(Selection::from_bytes(&v26).is_none());
        // v27 did not distinguish the four audited neighbour reads from other opaque rows.
        let mut v27 = valid.clone();
        v27[..8].copy_from_slice(b"DCGM0027");
        assert!(Selection::from_bytes(&v27).is_none());
        // v28 did not record the `Item` constructor Mixins known by their own files.
        let mut v28 = valid.clone();
        v28[..8].copy_from_slice(b"DCGM0028");
        assert!(Selection::from_bytes(&v28).is_none());
        // v29 did not say whether a class of the pack may replace the default `Language`.
        let mut v29 = valid.clone();
        v29[..8].copy_from_slice(b"DCGM0029");
        assert!(Selection::from_bytes(&v29).is_none());
        // v30 did not record the read Mixin on `StructurePlaceSettings`.
        let mut v30 = valid.clone();
        v30[..8].copy_from_slice(b"DCGM0030");
        assert!(Selection::from_bytes(&v30).is_none());
        // v31 did not record the pinned lock around `StructurePoolElement.CODEC`.
        let mut v31 = valid.clone();
        v31[..8].copy_from_slice(b"DCGM0031");
        assert!(Selection::from_bytes(&v31).is_none());
        // v32 described only one of the two independent selection additions.
        let mut v32 = valid.clone();
        v32[..8].copy_from_slice(b"DCGM0032");
        assert!(Selection::from_bytes(&v32).is_none());
        // Earlier summaries lack the beehive handler closure or the potion write audit.
        for old in [
            b"DCGM0034",
            b"DCGM0035",
            b"DCGM0036",
            b"DCGM0037",
            b"DCGM0038",
        ] {
            let mut stale = valid.clone();
            stale[..8].copy_from_slice(old);
            assert!(Selection::from_bytes(&stale).is_none());
        }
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
        let mut huge = valid[..8].to_vec();
        huge.extend_from_slice(&u32::MAX.to_be_bytes());
        assert!(Selection::from_bytes(&huge).is_none());
    }
}

/// Compact string-interned binary codec for [`Selection`].
///
/// Intern strings and share mixins across targets without discarding proof inputs.
mod codec {
    use super::{ExpressionTarget, SelectedMixin, SelectedRow, Selection, Target};
    use crate::runtime::array_alias::ArrayAccessor;
    use crate::runtime::mixin_handlers::{
        CallKey, Effects, FieldKey, MemberSummary, MixinSummary, Owner, Point, Role, Selector,
    };
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    // Other builds wrote v35 and v36 with other fields. This layout has a number of its own.
    const MAGIC: &[u8; 8] = b"DCGM0039";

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

        fn config(&mut self, config: &Option<crate::runtime::MixinConfig>) {
            self.bool(config.is_some());
            let Some(c) = config else { return };
            self.string(&c.path);
            self.opt_string(c.package.as_deref());
            for list in [&c.mixins, &c.client, &c.server] {
                self.len(list.len());
                for item in list {
                    self.string(item);
                }
            }
            self.bool(c.required);
            for priority in [c.priority, c.mixin_priority] {
                self.bool(priority.is_some());
                if let Some(value) = priority {
                    self.body.extend_from_slice(&value.to_be_bytes());
                }
            }
            self.opt_string(c.plugin.as_deref());
            self.opt_string(c.refmap.as_deref());
            self.opt_string(c.parent.as_deref());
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

        fn strings(&mut self, set: &BTreeSet<String>) {
            self.len(set.len());
            for item in set {
                self.string(item);
            }
        }

        fn pairs(&mut self, set: &BTreeSet<(String, String)>) {
            self.len(set.len());
            for (a, b) in set {
                self.string(a);
                self.string(b);
            }
        }

        fn effects(&mut self, e: &Effects) {
            for fields in [&e.writes, &e.reads] {
                self.len(fields.len());
                for f in fields {
                    self.field_key(f);
                }
            }
            self.len(e.calls.len());
            for c in &e.calls {
                self.call_key(c);
            }
            self.u8(u8::from(e.array_stores) | (u8::from(e.cut) << 1));
            for set in [
                &e.initializes,
                &e.instances,
                &e.reflection,
                &e.harmless_reflection,
                &e.opaque,
            ] {
                self.strings(set);
            }
        }

        fn selected_mixin(&mut self, m: &SelectedMixin) {
            self.string(&m.mod_id);
            self.bool(m.property_code_kept);
            self.bool(m.empty_mixin_chain);
            self.bool(m.appends_pose);
            self.bool(m.placement_read_kept);
            self.bool(m.place_settings_kept);
            self.opt_string(m.super_mixin.as_deref());
            self.bool(m.client_fields.is_some());
            if let Some(fields) = &m.client_fields {
                self.strings(fields);
            }
            self.pairs(&m.main_argument_unread);
            self.bool(m.late_client_injector);
            self.bool(m.lazy_biome_codec);
            self.bool(m.locked_pool_codec);
            for stores in [&m.initializers.instance, &m.initializers.class] {
                self.bool(stores.is_some());
                if let Some(stores) = stores {
                    self.pairs(stores);
                }
            }
            self.bool(m.separate_biome_codecs);
            let s = &*m.summary;
            self.string(&s.mixin);
            self.len(s.targets.len());
            for t in &s.targets {
                self.string(t);
            }
            self.len(s.interfaces.len());
            for iface in &s.interfaces {
                self.string(iface);
            }
            self.len(s.added_fields.len());
            for (n, d) in &s.added_fields {
                self.string(n);
                self.string(d);
            }
            self.len(s.mutable.len());
            for (n, d) in &s.mutable {
                self.string(n);
                self.string(d);
            }
            self.opt_string(s.opaque.as_deref());
            self.len(s.members.len());
            for member in &s.members {
                self.string(&member.name);
                self.string(&member.descriptor);
                self.u16(member.access);
                self.role(&member.role);
                self.len(member.selectors.len());
                for sel in &member.selectors {
                    self.selector(sel);
                }
                self.len(member.points.len());
                for p in &member.points {
                    self.point(p);
                }
                self.bool(member.cancellable);
                self.effects(&member.effects);
            }
            self.len(m.expressions.len());
            for ((name, desc), targets) in &m.expressions {
                self.string(name);
                self.string(desc);
                match targets {
                    None => self.u8(0),
                    Some(targets) => {
                        self.u8(1);
                        self.len(targets.len());
                        for ExpressionTarget {
                            target: t,
                            required,
                        } in targets
                        {
                            self.opt_string(t.owner.as_deref());
                            self.string(&t.name);
                            self.opt_string(t.descriptor.as_deref());
                            self.bool(t.field);
                            self.bool(*required);
                        }
                    }
                }
            }
            self.pairs(&m.unique);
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
        enc.strings(&selection.incomplete);
        enc.pairs(&selection.graph.proven);
        enc.strings(&selection.graph.harmless);
        enc.pairs(&selection.graph.array_caches);
        // Keep the exact ordered rows (including unknowns) for late ownership checks.
        enc.len(selection.graph.configs.len());
        for config in &selection.graph.configs {
            enc.config(config);
        }

        enc.bool(selection.launch_classes.is_some());
        if let Some(classes) = &selection.launch_classes {
            enc.len(classes.mixins.len());
            for (name, (hash, edges)) in &classes.mixins {
                enc.string(name);
                enc.body.extend_from_slice(hash);
                enc.bool(edges.is_interface);
                enc.bool(edges.accessor);
                for list in [&edges.declared, &edges.soft] {
                    enc.len(list.len());
                    for interface in list {
                        enc.string(interface);
                    }
                }
            }
            enc.strings(&classes.unresolved);
            enc.len(classes.helpers.len());
            for (name, hash) in &classes.helpers {
                enc.string(name);
                enc.body.extend_from_slice(hash);
            }
            enc.len(classes.ordinary.len());
            for (name, facts) in &classes.ordinary {
                enc.string(name);
                enc.string(&facts.super_name);
                enc.len(facts.interfaces.len());
                for interface in &facts.interfaces {
                    enc.string(interface);
                }
            }
            enc.len(classes.interfaces.len());
            for (name, facts) in &classes.interfaces {
                enc.string(name);
                enc.bool(facts.default_initializer);
                enc.len(facts.parents.len());
                for parent in &facts.parents {
                    enc.string(parent);
                }
            }
        }

        // Deduplicate shared Mixins in deterministic visit order.
        let mut ptr_to_id: HashMap<*const SelectedMixin, u32> = HashMap::new();
        let mut unique_mixins: Vec<&Arc<SelectedMixin>> = Vec::new();
        let mut targets: Vec<(&str, Vec<u32>)> = Vec::with_capacity(selection.by_target.len());
        for (target, mixins) in &selection.by_target {
            let mut ids = Vec::with_capacity(mixins.len());
            for m in mixins {
                let ptr = Arc::as_ptr(m);
                let id = *ptr_to_id.entry(ptr).or_insert_with(|| {
                    let id = u32::try_from(unique_mixins.len()).expect("mixin table overflow");
                    unique_mixins.push(m);
                    id
                });
                ids.push(id);
            }
            targets.push((target.as_str(), ids));
        }

        enc.len(unique_mixins.len());
        for m in unique_mixins {
            enc.selected_mixin(m);
        }
        enc.len(targets.len());
        for (target, ids) in targets {
            enc.string(target);
            enc.len(ids.len());
            for id in ids {
                enc.u32(id);
            }
        }
        for rows in [
            selection.rows.iter().collect::<Vec<_>>(),
            selection.unlisted.iter().collect(),
        ] {
            enc.len(rows.len());
            for row in rows {
                enc.string(&row.mod_id);
                enc.string(&row.mixin);
                enc.len(row.targets.len());
                for t in &row.targets {
                    enc.string(t);
                }
            }
        }
        enc.len(selection.arrays_kept.len());
        for accessor in &selection.arrays_kept {
            enc.string(&accessor.mixin);
            enc.string(&accessor.name);
            enc.string(&accessor.descriptor);
            enc.string(&accessor.field);
        }
        enc.u8(u8::from(selection.bootstrap_once));
        enc.bool(selection.source_silent_unstored);
        enc.bool(selection.language_uninjected);
        enc.bool(selection.brush_unwritten);
        enc.bool(selection.potion_remainder_unwritten);
        enc.bool(selection.category_sort_verified);
        enc.strings(&selection.reviewed_key_mixins);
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

        fn string_list(&mut self) -> Option<Vec<String>> {
            (0..self.len()?).map(|_| self.string()).collect()
        }

        fn config(&mut self) -> Option<Option<crate::runtime::MixinConfig>> {
            if !self.bool()? {
                return Some(None);
            }
            let priority = |dec: &mut Self| {
                if dec.bool()? {
                    Some(Some(i32::from_be_bytes(dec.take(4)?.try_into().ok()?)))
                } else {
                    Some(None)
                }
            };
            Some(Some(crate::runtime::MixinConfig {
                path: self.string()?,
                package: self.opt_string()?,
                mixins: self.string_list()?,
                client: self.string_list()?,
                server: self.string_list()?,
                required: self.bool()?,
                priority: priority(self)?,
                mixin_priority: priority(self)?,
                plugin: self.opt_string()?,
                refmap: self.opt_string()?,
                parent: self.opt_string()?,
            }))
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

        fn pairs(&mut self) -> Option<BTreeSet<(String, String)>> {
            let n = self.len()?;
            if n > self.remaining() / 8 {
                return None;
            }
            (0..n)
                .map(|_| Some((self.string()?, self.string()?)))
                .collect()
        }

        fn selected_mixin(&mut self) -> Option<SelectedMixin> {
            let mod_id = self.string()?;
            let property_code_kept = self.bool()?;
            let empty_mixin_chain = self.bool()?;
            let appends_pose = self.bool()?;
            let placement_read_kept = self.bool()?;
            let place_settings_kept = self.bool()?;
            let super_mixin = self.opt_string()?;
            let client_fields = if self.bool()? {
                Some(self.string_set()?)
            } else {
                None
            };
            let main_argument_unread = self.pairs()?;
            let late_client_injector = self.bool()?;
            let lazy_biome_codec = self.bool()?;
            let locked_pool_codec = self.bool()?;
            let mut stores = || {
                Some(if self.bool()? {
                    Some(self.pairs()?)
                } else {
                    None
                })
            };
            let initializers = crate::runtime::inert_initializers::Initializers {
                instance: stores()?,
                class: stores()?,
            };
            let separate_biome_codecs = self.bool()?;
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
                        if t_len > self.remaining() / 8 {
                            return None;
                        }
                        let mut ts = Vec::with_capacity(t_len);
                        for _ in 0..t_len {
                            let target = Target {
                                owner: self.opt_string()?,
                                name: self.string()?,
                                descriptor: self.opt_string()?,
                                field: self.bool()?,
                            };
                            let required = self.bool()?;
                            ts.push(ExpressionTarget { target, required });
                        }
                        Some(ts)
                    }
                    _ => return None,
                };
                expressions.insert(key, val);
            }
            let unique = self.pairs()?;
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
                property_code_kept,
                empty_mixin_chain,
                appends_pose,
                placement_read_kept,
                place_settings_kept,
                super_mixin,
                client_fields,
                main_argument_unread,
                late_client_injector,
                lazy_biome_codec,
                locked_pool_codec,
                initializers,
                separate_biome_codecs,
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
        let incomplete = dec.string_set()?;
        let graph = crate::runtime::graph_mixins::GraphVerdicts {
            proven: dec.pairs()?,
            harmless: dec.string_set()?,
            array_caches: dec.pairs()?,
            configs: (0..dec.len()?)
                .map(|_| dec.config())
                .collect::<Option<_>>()?,
        };
        let launch_classes = if dec.bool()? {
            let mut classes = crate::runtime::hotspot_api::blocks::selected::LaunchClasses::default();
            for _ in 0..dec.len()? {
                let name = dec.string()?;
                let hash = dec.take(32)?.try_into().ok()?;
                let edges = crate::runtime::hotspot_api::blocks::selected::MixinInterfaces {
                    is_interface: dec.bool()?,
                    accessor: dec.bool()?,
                    declared: dec.string_list()?,
                    soft: dec.string_list()?,
                };
                classes.mixins.insert(name, (hash, edges));
            }
            classes.unresolved = dec.string_set()?;
            for _ in 0..dec.len()? {
                let name = dec.string()?;
                classes.helpers.insert(name, dec.take(32)?.try_into().ok()?);
            }
            for _ in 0..dec.len()? {
                let name = dec.string()?;
                let facts = crate::runtime::hotspot_api::blocks::selected::ClassParents {
                    super_name: dec.string()?,
                    interfaces: dec.string_list()?,
                };
                classes.ordinary.insert(name, facts);
            }
            for _ in 0..dec.len()? {
                let name = dec.string()?;
                let default_initializer = dec.bool()?;
                let parents = dec.string_list()?;
                classes.interfaces.insert(
                    name,
                    crate::runtime::jar_classes::InterfaceFacts {
                        parents,
                        default_initializer,
                    },
                );
            }
            Some(classes)
        } else {
            None
        };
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
        let mut read_rows = || {
            let rows_len = dec.len()?;
            if rows_len > dec.remaining() / 12 {
                return None;
            }
            let mut rows = Vec::new();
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
                rows.push(SelectedRow {
                    mod_id,
                    mixin,
                    targets,
                });
            }
            Some(rows)
        };
        let rows = read_rows()?.into_iter().collect();
        let unlisted = read_rows()?;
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
        let bootstrap_once = match dec.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let source_silent_unstored = dec.bool()?;
        let language_uninjected = dec.bool()?;
        let brush_unwritten = dec.bool()?;
        let potion_remainder_unwritten = dec.bool()?;
        let category_sort_verified = dec.bool()?;
        let reviewed_key_mixins = dec.string_set()?;
        if dec.pos != dec.bytes.len() {
            return None;
        }
        Some(Selection {
            incomplete,
            by_target,
            rows,
            late: AtomicBool::new(false),
            arrays_kept,
            bootstrap_once,
            source_silent_unstored,
            language_uninjected,
            brush_unwritten,
            potion_remainder_unwritten,
            category_sort_verified,
            reviewed_key_mixins,
            launch_classes,
            player_uuid_kept: Default::default(),
            refused: Default::default(),
            graph,
            unlisted,
        })
    }
}
