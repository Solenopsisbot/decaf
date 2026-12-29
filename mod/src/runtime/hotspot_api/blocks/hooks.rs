//! Check the session's side-, config- and plugin-selected mixins, including
//! inherited vanilla targets. A hook on a gameplay method such as playerDestroy
//! does not intercept state construction. An unresolved selector may do so.
use super::client_graph::Review;
use super::hook_memo::Chain;
use super::*;
use crate::runtime::mixin_handlers::{self, Order, Point, Role, StoreFact};
use crate::runtime::{AnnotationValue, game_hooks::member_annotation_values};

pub(super) const STATE_BASE: &str =
    "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
pub(super) const DEFINITION_FIELD: &str = "stateDefinition";
pub(super) const DEFINITION_DESC: &str = "Lnet/minecraft/world/level/block/state/StateDefinition;";

/// 26.3 `Block.<init>(Properties)`, javap of the real server class: every
/// invoke and its offset, around the `putfield stateDefinition` at 47.
const BLOCK_INIT: StoreFact = StoreFact {
    method: "<init>",
    descriptor: "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V",
    offset: 47,
    invokes: &[
        ("<init>", 2),
        ("createIntrusiveHolder", 10),
        ("<init>", 23),
        ("createBlockStateDefinition", 29),
        ("apply", 34),
        ("create", 39),
        ("create", 44),
        ("any", 55),
        ("registerDefaultState", 61),
        ("getClass", 71),
        ("getSimpleName", 74),
        ("endsWith", 82),
        ("error", 95),
    ],
};

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct BlockHooks {
    pub graph: bool,
    pub register: bool,
    pub(crate) conditional_property: Option<String>,
    /// The guarded registerDefaultState handler's body past its guard is not
    /// fully known. A no-op only for owners without the guarded property.
    pub(crate) guarded_unknown: bool,
    /// The Mixin, name and descriptor of that guarded handler.
    pub(crate) guarded: Option<(String, String, String)>,
}

impl BlockHooks {
    pub fn intercepted_calls(&self, ctor: &MethodRef) -> usize {
        if self.graph {
            1
        } else if self.register {
            if let Some(base) = super::bases::base(&ctor.owner) {
                return base.registers;
            }
            // 26.3 javap: Block.<init> at 61, then these constructors
            // at 91, 42, 22, 30 and 29 respectively.
            1 + usize::from(matches!(
                ctor.owner.as_str(),
                FENCE
                    | TURTLE_EGG
                    | "net/minecraft/world/level/block/RotatedPillarBlock"
                    | "net/minecraft/world/level/block/CropBlock"
                    | "net/minecraft/world/level/block/SnowLayerBlock"
            ))
        } else {
            0
        }
    }

    fn selector(&mut self, target: &str, raw: &str) {
        // Only simple names and literal method descriptors. Qualified,
        // dynamic, wildcard, slice-like or remapped forms fail closed.
        let name = raw.split('(').next().unwrap_or_default();
        if name.is_empty()
            || raw.contains(['*', '{', '}', '@', '|'])
            || !(matches!(name, "<init>" | "<clinit>")
                || name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')))
        {
            self.graph = true;
            return;
        }
        // The value getters are here because StdHost answers them from the stored
        // graph: a cancellable handler or an overwrite there returns its own value.
        // 26.3 javap `StateHolder`: `getValue`, `getOptionalValue` and
        // `getValueOrElse` all call `getNullableValue`, so a hook on that one
        // changes the other three.
        // The same goes for `is`: 26.3 `TypedInstance.is(T)` compares
        // `typeHolder().value()`, and `BlockStateBase.typeHolder` returns
        // `getBlock().builtInRegistryHolder()` (javap); the TagKey, Holder,
        // HolderSet and ResourceKey overloads start from the same holder.
        match name {
            "registerDefaultState" => {
                self.register = true;
                self.conditional_property = None;
                self.guarded = None;
            }
            "<init>"
            | "<clinit>"
            | "createBlockStateDefinition"
            | "getStateDefinition"
            | "defaultBlockState"
            | "add"
            | "validateProperty"
            | "create"
            | "createSingletonState"
            | "createSinglePropertyStates"
            | "createMultiPropertyStates"
            | "emptyNeighbors"
            | "initializeNeighbors"
            | "any"
            | "getPossibleStates"
            | "getOwner"
            | "getBlock"
            | "valueIndex"
            | "hasProperty"
            | "getValue"
            | "getNullableValue"
            | "getOptionalValue"
            | "getValueOrElse"
            | "is"
            | "typeHolder"
            | "builtInRegistryHolder"
            | "setValue"
            | "trySetValue"
            | "setValueInternal"
            | "lambda$createMultiPropertyStates$0" => self.graph = true,
            // What else MultifaceBlock builds its definition and default with
            // (`bases`). getShapeForEachState and makeShapes choose neither.
            "isFaceSupported" | "getFaceProperty" | "getDefaultMultifaceState"
                if matches!(
                    target,
                    super::bases::MULTIFACE | super::bases::MULTIFACE_SPREADEABLE
                ) =>
            {
                self.graph = true
            }
            // The bridge answers a verified state's `hashCode` and `equals` as
            // 26.3 `StateHolder` does, with `Object`'s. Only these classes
            // decide them. A block's or a property's own is never answered.
            "hashCode" | "equals" if matches!(target, HOLDER | STATE_BASE | STATE) => {
                self.graph = true
            }
            _ => {}
        }
    }

    fn inspect(&mut self, ctx: &HostContext<'_, '_>, target: &str, file: &ClassFile) -> Option<()> {
        if !file.meta.reparsable {
            return None;
        }
        let (_, annotations) = member_annotation_values(file).ok()?;
        let soft = &file.meta.soft_implements;
        for m in &file.methods {
            if m.name == "<init>" {
                initializers::constant(file, m)?;
                continue;
            }
            let tags = annotations
                .get(&format!("{}|{}", m.name, m.descriptor))
                .map_or(&[][..], Vec::as_slice);
            if !tags
                .iter()
                .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Shadow;")
            {
                if m.name == "<clinit>" {
                    // A Mixin's own static initializer on a graph or property class may
                    // mutate static graph/property state. On `Block` or a `Block` subclass,
                    // `<clinit>` runs once before any instance exists and is checked by
                    // `bodies` (own added static caches only, e.g. c2me/lithium shape caches).
                    if GRAPH_CLASSES.contains(&target) || PROPERTY_CLASSES.contains(&target) {
                        self.graph = true;
                    }
                } else {
                    // Covers @Overwrite and unannotated methods merged by name,
                    // or by the name an `@Implements` prefix leaves.
                    self.selector(target, &m.name);
                }
                for replaced in soft.selectors(&m.name, &m.descriptor) {
                    match replaced {
                        mixin_handlers::Selector::Exact { name, .. } => {
                            self.selector(target, &name)
                        }
                        mixin_handlers::Selector::Unresolved(_) => self.graph = true,
                    }
                }
            }
            if mixin_handlers::unknown_injector(m).is_some() {
                self.graph = true;
            }
            for tag in tags {
                let ty = tag.descriptor.as_str();
                if !ty.starts_with("Lorg/spongepowered/asm/mixin/injection/")
                    && !ty.starts_with("Lcom/llamalad7/mixinextras/injector/")
                {
                    continue;
                }
                if tag.values.contains_key("target") {
                    return None;
                }
                let AnnotationValue::Array(names) = tag.values.get("method")? else {
                    return None;
                };
                if names.is_empty() {
                    return None;
                }
                for value in names.iter() {
                    let AnnotationValue::String(name) = value else {
                        return None;
                    };
                    if !self.register && target == BLOCK_CLASS && name == "registerDefaultState" {
                        self.register = true;
                        self.conditional_property = ctx.return_guard(file, m, tag);
                        self.guarded = self.conditional_property.as_ref().map(|_| {
                            (
                                file.name.clone(),
                                m.name.to_string(),
                                m.descriptor.to_string(),
                            )
                        });
                    } else {
                        self.selector(target, name);
                    }
                }
            }
        }
        Some(())
    }
}

impl BlockHooks {
    /// The selected handler bodies, from [`mixin_handlers::summarize`]. The
    /// selector check above says which methods a handler is on; this says
    /// what it does there. `stateDefinition` is `protected final` (javap), so
    /// after `Block.<init>` stores it at 47 only a `@Mutable` shadow or
    /// accessor, or reflection, can replace it.
    ///
    /// * No selected member may store `stateDefinition` or make it mutable.
    /// * A member that runs during `Block.<init>` after the store, or where
    ///   that is not decidable, must have a complete, non-reflective closure
    ///   that constructs no mod object, builds no definition and never calls
    ///   `createBlockStateDefinition`. The guarded registerDefaultState
    ///   handler is exempt only for owners without its property
    ///   ([`BlockHooks::guarded_unknown`]).
    /// * A member that runs before the store, or only on other methods, can
    ///   affect neither the stored graph nor its default: the store overwrites
    ///   anything earlier, and a later write needs the first rule.
    fn bodies(
        &mut self,
        ctx: &HostContext<'_, '_>,
        target: &str,
        review: &Review,
        chain_registers: bool,
    ) -> bool {
        let lookup = |name: &str| ctx.runtime.mixin_class(name);
        let summary = &review.summary;
        let mixin = summary.mixin.as_str();
        if summary.opaque.is_some()
            || summary.mutable.iter().any(|(name, desc)| {
                name == DEFINITION_FIELD && (desc.is_empty() || desc == DEFINITION_DESC)
            })
        {
            return false;
        }
        for member in &summary.members {
            let effects = &member.effects;
            if effects.may_write(DEFINITION_FIELD, DEFINITION_DESC) {
                return false;
            }
            // `defaultBlockState` is a plain private field and
            // registerDefaultState a protected final method (javap 26.3). A
            // member that stores the one or calls the other, on whatever
            // method it runs or whenever mod code calls it, may replace the
            // default after construction: default reads count. The guarded
            // handler is the registerDefaultState handler itself.
            let guarded_member = self.guarded.as_ref().is_some_and(|(m, name, desc)| {
                m == mixin && *name == member.name && *desc == member.descriptor
            });
            if !guarded_member && replaces_default(member, chain_registers, review) {
                self.register = true;
                self.conditional_property = None;
                self.guarded = None;
            }
            if member.role == Role::Shadow || member.role == Role::Accessor {
                continue;
            }
            if member.role == Role::StaticInitializer {
                // Check the instructions too. A complete effects walk says
                // nothing about throws or arithmetic traps.
                let Some(file) = lookup(mixin) else {
                    return false;
                };
                if !(initializers::bounded(effects)
                    && effects.calls.is_empty()
                    && file
                        .method("<clinit>", "()V")
                        .and_then(|m| initializers::constant(file, m))
                        .is_some())
                    && !initializers::block_cache(ctx, target, file)
                {
                    return false;
                }
                continue;
            }
            let points: &[Point] = if member.points.is_empty() {
                // An overwrite or merged method replaces the whole body.
                &[Point::Head, Point::Return]
            } else {
                &member.points
            };
            let window = member.selectors.iter().any(|selector| {
                points.iter().any(|point| {
                    matches!(
                        mixin_handlers::order(selector, point, &BLOCK_INIT),
                        Order::After | Order::Unknown
                    )
                })
            });
            if !window {
                continue;
            }
            let known = effects.complete()
                && !effects.reflective()
                && effects.instances.is_empty()
                && !effects.may_call("createBlockStateDefinition")
                && !effects.calls.iter().any(|call| {
                    call.name == "<init>"
                        && matches!(&call.owner, mixin_handlers::Owner::Class(o) if o == BUILDER || o == DEFINITION)
                });
            if known {
                continue;
            }
            if self.conditional_property.is_some()
                && self.guarded.as_ref().is_some_and(|(m, name, desc)| {
                    m == mixin && *name == member.name && *desc == member.descriptor
                })
            {
                self.guarded_unknown = true;
                continue;
            }
            return false;
        }
        true
    }
}

/// Whether a selected member may store `Block.defaultBlockState` or call
/// `registerDefaultState` ([`BlockHooks::bodies`]): an accessor setter or an
/// invoker naming them (mod code may call either at any time), or a body
/// whose closure stores the field, names the method or uses reflection
/// beyond the exact operations reviewed in `client_graph`.
///
/// A body whose closure is not fully known (`Effects::opaque`) replaces the
/// default only when `chain_registers` ([`HostContext::chain_registers_later`]).
/// Code past the unknown call is not merged into Block (a class nested in
/// the Mixin is part of the closure, not past it), unless the walk left some
/// of the merged code itself unread (`Effects::cut`, reflective too), which
/// always replaces it. The field is private, so without reflection only merged code or an accessor stores it.
/// The method is `protected final`, so only a Block subclass calls it, and
/// on this block only a class in the block's own chain (JVMS 4.10.1.8: the
/// receiver must be the caller's class or a subclass). The game's own
/// classes call it only in constructors (javap 26.3, every caller). Reflection
/// from code Decaf never follows is the same for a handler on any class and
/// is not what this proof reads.
fn replaces_default(
    member: &mixin_handlers::MemberSummary,
    chain_registers: bool,
    review: &Review,
) -> bool {
    match member.role {
        Role::Shadow => false,
        Role::Accessor => {
            member.descriptor.ends_with(")V")
                && member.selectors.iter().any(|s| s.may_select(DEFAULT_FIELD))
        }
        Role::Invoker => member
            .selectors
            .iter()
            .any(|s| s.may_select("registerDefaultState")),
        _ => {
            (chain_registers && !member.effects.complete())
                || (member.effects.reflective() && !review.default_reflection_kept())
                || member.effects.may_write(DEFAULT_FIELD, STATE_DESC)
                || member.effects.may_call("registerDefaultState")
        }
    }
}

/// The classes a state graph is built from and kept in: StateDefinition and
/// its Builder, StateHolder (javap 26.3: non-final `neighbors`, final
/// arrays `propertyKeys` and `propertyValues`), BlockStateBase and
/// BlockState.
const GRAPH_CLASSES: [&str; 5] = [BUILDER, DEFINITION, HOLDER, STATE_BASE, STATE];

/// The interface whose default methods are a block state's `is` overloads
/// and `tags` (javap 26.3: BlockStateBase implements it and overrides none
/// of them). Only its selectors matter: it holds no state.
const TYPED_INSTANCE: &str = "net/minecraft/core/TypedInstance";

const BLOCK_PROPERTIES: &str = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
const BLOCK_PROPERTIES_DESC: &str =
    "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;";
const BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
/// MixinExtras parameters that can replace a local of the target method.
const LOCAL_REF: &str = "Lcom/llamalad7/mixinextras/sugar/ref/";
/// The arguments `@ModifyArgs` hands its handler, each read by index.
const ARGS_DESC: &str = "Lorg/spongepowered/asm/mixin/injection/invoke/arg/Args;";

/// What decides one answer `events.rs` gives from a block id alone: `getBlock`
/// and `isAir` on a block state (`block_state_answer` there), and the default
/// state of a `game/block/` handle.
struct StateAnswer {
    kind: Decided,
    /// The classes a Mixin can change the answer in, with the methods there
    /// whose result it is.
    methods: &'static [(&'static str, &'static str)],
    /// The field the method returns, and its descriptor.
    field: (&'static str, &'static str),
}

/// The slot of an answer in `SharedRuntimeCache::state_answers`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decided {
    Owner,
    Air,
    Default,
}

/// javap 26.3: `BlockStateBase.getBlock` is `(Block) this.owner`, a protected
/// final field `StateHolder.<init>` stores.
const GET_BLOCK: StateAnswer = StateAnswer {
    kind: Decided::Owner,
    methods: &[
        (HOLDER, "getBlock"),
        (STATE_BASE, "getBlock"),
        (STATE, "getBlock"),
    ],
    field: ("owner", "Ljava/lang/Object;"),
};

/// javap 26.3: `BlockStateBase.isAir` is `this.isAir`, a private final field
/// its constructor copies from `Properties.isAir`, which `Properties.air`
/// sets. The properties themselves are made elsewhere: [`AIR_SOURCES`].
const IS_AIR: StateAnswer = StateAnswer {
    kind: Decided::Air,
    methods: &[
        (HOLDER, "isAir"),
        (STATE_BASE, "isAir"),
        (STATE, "isAir"),
        (BLOCK_PROPERTIES, "air"),
    ],
    field: ("isAir", "Z"),
};

/// javap 26.3: `Block.defaultBlockState` is `public final` and returns the
/// private field `registerDefaultState` stores.
const DEFAULT_STATE: StateAnswer = StateAnswer {
    kind: Decided::Default,
    methods: &[(BLOCK_CLASS, DEFAULT_FIELD)],
    field: (DEFAULT_FIELD, STATE_DESC),
};

/// Where a vanilla block gets the `Properties` its states copy `isAir` from,
/// with the methods that make or pass them on (javap 26.3: `Blocks.<clinit>`
/// and its private helpers; `BlockBehaviour.<init>` stores its argument in
/// `properties`, which `Block.<init>` hands up). The constructors of Block's
/// own subclasses are not listed.
const AIR_SOURCES: [(&str, &[&str]); 3] = [
    (
        BLOCKS,
        &[
            "<clinit>",
            "register",
            "registerLegacyStair",
            "registerStair",
            "registerSlab",
            "registerWall",
            "wallVariant",
            "logProperties",
            "netherStemProperties",
            "leavesProperties",
            "shulkerBoxProperties",
            "pistonProperties",
            "buttonProperties",
            "flowerPotProperties",
            "candleProperties",
        ],
    ),
    (BLOCK_CLASS, &["<init>"]),
    (BEHAVIOUR, &["<init>"]),
];

/// The [`StateAnswer`] behind `r` on `receiver`, when `events.rs` would answer
/// it from the block id. `is` is not here: 26.3 has no `is(Block)`, and the
/// overloads it has are not answered for these states.
fn state_answer(r: &MethodRef, receiver: &Value) -> Option<&'static StateAnswer> {
    let answer = match (r.name.as_str(), r.descriptor.as_str()) {
        ("getBlock", "()Lnet/minecraft/world/level/block/Block;") => &GET_BLOCK,
        ("isAir", "()Z") => &IS_AIR,
        (DEFAULT_FIELD, "()Lnet/minecraft/world/level/block/state/BlockState;") => &DEFAULT_STATE,
        _ => return None,
    };
    let key = crate::runtime::game_object::text(receiver)?;
    if answer.kind == Decided::Default {
        key.starts_with("game/block/")
    } else {
        key.starts_with(crate::runtime::server_values::BLOCK_STATE)
            || key.starts_with(crate::runtime::server_values::DEFAULT_BLOCK_STATE)
    }
    .then_some(answer)
}

/// Whether `r` on `receiver` is an answer from a block id that a selected
/// Mixin could change: ask [`HostContext::block_state_answer_hooked`] before
/// taking it.
pub fn block_state_answer(r: &MethodRef, receiver: &Value) -> bool {
    state_answer(r, receiver).is_some()
}

impl StateAnswer {
    /// Whether the Mixin `summary` describes (`file`), woven into `target`, one
    /// of [`Self::methods`]' classes, may change this answer:
    ///
    /// * a member on one of the methods, one that stores the field (an accessor
    ///   setter too) or is reflective, or merged code left unread. With
    ///   `reflection_kept` every reflective operation was reviewed and none
    ///   reaches the field ([`Review::reflection_kept`]); the other rules stay;
    /// * an injector in a state's constructor that can replace a value it
    ///   stores: any but `@Inject`, unless every point is an `INVOKE` other
    ///   than the super constructor's (its result reaches neither field). A
    ///   `@ModifyVariable`, or any handler with a [`LOCAL_REF`], can replace
    ///   the local the properties are read from at every point;
    /// * for `isAir`, a member that may make a `Properties` air ([`calls_air`]).
    ///   One in `StateHolder.<init>` runs before `isAir` is copied;
    /// * for the default, an invoker of `registerDefaultState`, or a member whose
    ///   closure calls Block's own: the method is `protected final` (javap 26.3),
    ///   so on a vanilla block only code merged into the game can. A mod block's
    ///   call on itself names its own class.
    fn changed_by(
        &self,
        target: &str,
        summary: &mixin_handlers::MixinSummary,
        file: Option<&ClassFile>,
        reflection_kept: bool,
    ) -> bool {
        if summary.opaque.is_some() {
            return true;
        }
        let (field, descriptor) = self.field;
        let on_target = |owner: &mixin_handlers::Owner| match owner {
            mixin_handlers::Owner::Target => true,
            mixin_handlers::Owner::Class(owner) => self.methods.iter().any(|(c, _)| c == owner),
        };
        summary.members.iter().any(|member| {
            let selects = |name: &str| member.selectors.iter().any(|s| s.may_select(name));
            let on_method = match &member.role {
                Role::Shadow => return false,
                Role::Invoker => {
                    return self.kind == Decided::Default && selects("registerDefaultState");
                }
                Role::Accessor => return member.descriptor.ends_with(")V") && selects(field),
                Role::Initializer | Role::StaticInitializer => false,
                role => {
                    self.methods
                        .iter()
                        .any(|&(class, name)| class == target && selects(name))
                        || (matches!(target, HOLDER | STATE_BASE | STATE)
                            && selects("<init>")
                            && replaces_a_stored_value(role, member))
                }
            };
            on_method
                || member.effects.cut
                || (member.effects.reflective() && !reflection_kept)
                || (self.kind == Decided::Air && calls_air(target, &member.effects))
                || (self.kind == Decided::Default
                    && member
                        .effects
                        .calls
                        .iter()
                        .any(|call| call.name == "registerDefaultState" && on_target(&call.owner)))
                || (member.effects.writes.iter().any(|write| {
                    write.name == field && write.descriptor == descriptor && on_target(&write.owner)
                }) && !(self.kind == Decided::Default
                    && file.is_some_and(|file| sets_own_default(file, member))))
        })
    }
}

/// The constructor rule of [`StateAnswer::changed_by`].
fn replaces_a_stored_value(role: &Role, member: &mixin_handlers::MemberSummary) -> bool {
    let Role::Injector(kind) = role else {
        return false;
    };
    member.descriptor.contains(LOCAL_REF)
        || kind == "ModifyVariable"
        || (kind != "Inject"
            && (member.points.is_empty()
                || !member.points.iter().all(
                    |point| matches!(point, Point::Invoke(Some(at)) if !at.contains("<init>")),
                )))
}

/// Whether code with `effects`, in a Mixin on `target`, may make some block's
/// `Properties` air: it calls `Properties.air()` or stores the flag.
fn calls_air(target: &str, effects: &mixin_handlers::Effects) -> bool {
    effects.calls.iter().any(|call| {
        call.name == "air"
            && (call.owner.is(target, BLOCK_PROPERTIES)
                || crate::runtime::return_desc(&call.descriptor) == BLOCK_PROPERTIES_DESC)
    }) || effects.writes.iter().any(|write| {
        write.name == "isAir" && write.descriptor == "Z" && write.owner.is(target, BLOCK_PROPERTIES)
    })
}

/// Whether a selected Mixin on one of [`AIR_SOURCES`] may give a vanilla block
/// other properties than the game does, as far as `isAir` goes:
///
/// * a member that may make properties air ([`calls_air`]), that replaces
///   `BlockBehaviour.properties`, or merged code left unread;
/// * an overwrite of, or a cancellable `@Inject` or one with a [`LOCAL_REF`]
///   in, one of the `makers`;
/// * another injector there, unless what it puts in place cannot carry other
///   properties: a primitive or nothing, or the `Properties` it was given,
///   changed only by the setters, which all return `this` (javap 26.3). That
///   is debugify's and sodium's `@ModifyArg` on `Blocks.<clinit>`. One that
///   replaces an instruction rather than a value must also name a call, other
///   than `air()`, that it replaces.
fn changes_air(
    target: &str,
    makers: &[&str],
    summary: &mixin_handlers::MixinSummary,
    file: Option<&ClassFile>,
) -> bool {
    if summary.opaque.is_some() {
        return true;
    }
    summary.members.iter().any(|member| {
        let selects = |name: &str| member.selectors.iter().any(|s| s.may_select(name));
        let made_here = || makers.iter().any(|name| selects(name));
        let replaced = match &member.role {
            Role::Shadow | Role::Invoker => return false,
            Role::Accessor => {
                return member.descriptor.ends_with(")V") && selects("properties");
            }
            Role::Initializer | Role::StaticInitializer => false,
            Role::Overwrite | Role::Merged => made_here(),
            Role::Injector(kind) => {
                made_here()
                    && (member.descriptor.contains(LOCAL_REF)
                        || if kind == "Inject" {
                            member.cancellable
                        } else {
                            !keeps_properties(kind, member, file)
                        })
            }
        };
        replaced
            || member.effects.cut
            || calls_air(target, &member.effects)
            || member
                .effects
                .may_write("properties", BLOCK_PROPERTIES_DESC)
    })
}

/// The last rule of [`changes_air`], for an injector other than `@Inject`.
fn keeps_properties(
    kind: &str,
    member: &mixin_handlers::MemberSummary,
    file: Option<&ClassFile>,
) -> bool {
    let replaces_only_a_value = matches!(
        kind,
        "ModifyArg"
            | "ModifyVariable"
            | "ModifyConstant"
            | "ModifyExpressionValue"
            | "ModifyReturnValue"
            | "ModifyReceiver"
    );
    let named_call = !member.points.is_empty()
        && member.points.iter().all(|point| {
            matches!(point, Point::Invoke(Some(at)) if mixin_handlers::invoke_target_name(at)
                .is_some_and(|name| name != "air"))
        });
    // `@ModifyArgs` returns nothing and sets any argument.
    if kind == "ModifyArgs" || !(replaces_only_a_value || named_call) {
        return false;
    }
    match crate::runtime::return_desc(&member.descriptor) {
        BLOCK_PROPERTIES_DESC => file.is_some_and(|file| {
            file.method(&member.name, &member.descriptor)
                .is_some_and(|method| {
                    own_values(file, method, BLOCK_PROPERTIES, None, &|op, callee| {
                        op == 0xb6 && callee.owner == BLOCK_PROPERTIES && callee.name != "air"
                    })
                })
        }),
        returned => returned.len() == 1,
    }
}

/// Whether `member`, which stores `Block.defaultBlockState`, only ever stores
/// a state of the block it runs on, so the default keeps its `getBlock` and
/// `isAir`: a `registerDefaultState` handler (Snow! Real Magic!'s and Kiwi's)
/// whose own body puts nothing into the field of `this` but the state it is
/// given, the field's own value, or what `setValue` or a mod method makes from
/// such a state. The mod method is the one step not proved: that a helper
/// handed the block's state while its default is registered answers a state of
/// the same block. Nothing but the handler's own body may store it: a helper
/// method of the Mixin is a member of its own, and a nested class is refused.
fn sets_own_default(file: &ClassFile, member: &mixin_handlers::MemberSummary) -> bool {
    let own_handler = matches!(&member.role, Role::Injector(kind) if kind == "Inject")
        && member.selectors.iter().all(|s| {
            matches!(s, mixin_handlers::Selector::Exact { name, .. } if name == "registerDefaultState")
        })
        && !member.descriptor.contains(LOCAL_REF)
        && crate::runtime::descriptor_arguments(&member.descriptor)
            .iter()
            .filter(|argument| argument.contains(STATE_DESC))
            .count()
            == 1
        && member
            .effects
            .writes
            .iter()
            .filter(|write| write.name == DEFAULT_FIELD)
            .all(|write| write.owner == mixin_handlers::Owner::Target)
        && crate::runtime::field_access::has_nest_members(file) == Some(false);
    own_handler
        && file
            .method(&member.name, &member.descriptor)
            .is_some_and(|method| {
                own_values(file, method, STATE, Some(DEFAULT_FIELD), &|_, callee| {
                    if matches!(callee.owner.as_str(), STATE | STATE_BASE | HOLDER) {
                        matches!(callee.name.as_str(), "setValue" | "trySetValue")
                    } else {
                        !callee.owner.starts_with("net/minecraft/")
                            && crate::runtime::return_desc(&callee.descriptor) == STATE_DESC
                            && crate::runtime::descriptor_arguments(&callee.descriptor)
                                .iter()
                                .any(|argument| argument == STATE_DESC)
                    }
                }) && own_values(file, method, &file.name, None, &|_, _| false)
            })
}

/// Whether every value of class `ty` in `method`'s own code is one it was
/// given, read from `own_field` of its class, or answered by a call `keeps`
/// accepts (opcode, callee), directly or by an immediate cast. The verifier
/// lets a `ty` into a method in no other way (JVMS 4.10.1): so this refuses any
/// other read, call, cast, allocation or array of it, and code whose jumps it
/// does not follow.
fn own_values(
    file: &ClassFile,
    method: &Method,
    ty: &str,
    own_field: Option<&str>,
    keeps: &dyn Fn(u8, &MethodRef) -> bool,
) -> bool {
    let Some(code) = method.code.as_deref() else {
        return false;
    };
    let descriptor = format!("L{ty};");
    let holds = |text: &str| text == ty || text.contains(&descriptor);
    if crate::runtime::descriptor_arguments(&method.descriptor)
        .iter()
        .any(|argument| argument.starts_with('[') && holds(argument))
    {
        return false;
    }
    // Where a cast sits, and where a jump lands: a cast joined from elsewhere
    // is not of the call before it.
    let (mut casts, mut jumps) = (Vec::new(), Vec::new());
    let mut kept_call = false;
    let mut pc = 0;
    while pc < code.len() {
        let Some(len) = crate::runtime::reference_identity::instruction_length(code, pc) else {
            return false;
        };
        let operand = || Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
        let after_kept = std::mem::take(&mut kept_call);
        let ok = match code[pc] {
            op @ (0xb2 | 0xb4) => operand()
                .and_then(|i| file.field_ref_cached(i).ok())
                .is_some_and(|field| {
                    !holds(&field.descriptor)
                        || (op == 0xb4
                            && field.descriptor == descriptor
                            && field.owner == file.name
                            && own_field == Some(field.name.as_str()))
                }),
            op @ 0xb6..=0xb9 => operand()
                .and_then(|i| file.method_site(i).ok())
                .is_some_and(|site| {
                    kept_call = keeps(op, &site.method);
                    kept_call || !holds(crate::runtime::return_desc(&site.method.descriptor))
                }),
            0xba => operand()
                .and_then(|i| file.invoke_dynamic_descriptor(i).ok())
                .is_some_and(|d| !holds(crate::runtime::return_desc(&d))),
            op @ (0xbb | 0xbd | 0xc0 | 0xc5) => operand()
                .and_then(|i| crate::runtime::class_name(&file.pool, i).ok())
                .is_some_and(|class| {
                    if op == 0xc0 && class == ty {
                        casts.push(pc);
                        after_kept
                    } else {
                        !holds(&class)
                    }
                }),
            // Every two-byte jump.
            0x99..=0xa7 | 0xc6 | 0xc7 => operand().is_some_and(|offset| {
                jumps.push(pc.wrapping_add_signed(isize::from(offset as i16)));
                true
            }),
            // jsr, ret, the switches and the wide jumps.
            0xa8..=0xab | 0xc8 | 0xc9 => false,
            _ => true,
        };
        if !ok {
            return false;
        }
        pc += len;
    }
    !casts.iter().any(|cast| jumps.contains(cast))
}

/// Property (abstract) and its three subclasses (final), javap 26.3.
/// StateDefinition's constructor and its create*States methods call their
/// getPossibleValues, getName, equals and hashCode, and BooleanProperty /
/// EnumProperty / IntegerProperty.create shape every vanilla property.
const PROPERTY_CLASSES: [&str; 4] = [
    PROPERTY,
    "net/minecraft/world/level/block/state/properties/BooleanProperty",
    "net/minecraft/world/level/block/state/properties/EnumProperty",
    "net/minecraft/world/level/block/state/properties/IntegerProperty",
];

/// Whether a selected Mixin on a graph or property class is proved to leave
/// the graph Decaf answers as the game builds and keeps it. Without a
/// proof the answer counts. Everything else is the caller's.
///
/// A member on one of the methods the graph is built through is already a
/// graph hook ([`BlockHooks::selector`]). What is left is whether the
/// Mixin's code, merged into the class, can change a built graph later.
/// Only merged code can reach the graph's private state without
/// reflection: `propertyKeys`, `propertyValues` and `neighbors` are
/// private, no public game method hands one out (`getProperties` copies
/// with `List.of`, javap 26.3), the only non-public mutator,
/// `initializeNeighbors`, throws once `neighbors` is set (javap 0..14), and
/// the receivers are the game's own `BlockState`s, so a mod subclass gets
/// no protected access to them (JVMS 4.10.1.8). So the proof reads the
/// merged bytecode and every Mixin-made way in:
///
/// * No `@Mutable` field or accessor, and no accessor setter. No accessor
///   getter that hands out a `java.util` object, and none that hands out an
///   array unless nothing in the pack stores into it (`crate::runtime::array_alias`,
///   w1220-p1b): mod code could store through it into `propertyKeys`,
///   `propertyValues` or `neighbors`.
/// * On a property class nothing else: any handler, overwrite or merged
///   method may replace one of the methods the graph calls (Mixin merges
///   an unannotated method with a target method's signature as an
///   overwrite, and the target's method list is not known here).
/// * On a graph class every other member (the Mixin's own constructor
///   too) is non-reflective where it is read, stores no field of the target
///   (other than one the Mixin adds) or of another graph class, and reads
///   no array field of them: an array it reads it could store into or hand
///   to code that does. For the same reason no handler is handed one: an
///   array parameter (`@ModifyExpressionValue` on the read of
///   `propertyKeys`), or a MixinExtras `LocalRef` or Mixin's `Args`, which
///   hold values of any type. Calls into the game's own methods
///   (`setValue`, `trySetValue`) keep the game's rules.
/// * A class nested in the Mixin has the merged code's access as a nestmate.
///   When the member creates one, the summary's effects include all of its
///   methods, so the rules above read those too.
///   Merged or nested code the walk left unread is no proof: such a closure
///   is reflective (`Effects::cut`).
/// * Other code past an unknown call (`Effects::opaque`) is not merged into
///   the class, so it has none of that access: it can reach the graph's state
///   only through one of the ways in above, each checked where it is
///   declared, or through reflection. Reflection from code Decaf never
///   follows is not something a check on graph-class Mixins can see: a
///   handler on any other class could do the same. The proof covers the
///   access a Mixin on a graph class adds, and says so.
fn graph_inputs_kept(ctx: &HostContext<'_, '_>, target: &str, review: &Review) -> bool {
    let property = PROPERTY_CLASSES.contains(&target);
    if !property && !GRAPH_CLASSES.contains(&target) {
        return true;
    }
    let lookup = |name: &str| ctx.runtime.mixin_class(name);
    let summary = &review.summary;
    let mixin = summary.mixin.as_str();
    if summary.opaque.is_some() || !summary.mutable.is_empty() {
        return false;
    }
    // The body rule (see above): non-reflective where read, storing no field
    // of the target (other than one the Mixin adds), of another target or of
    // a graph class, and reading no array field of them.
    // javap 26.3: `BlockBehaviour$BlockStateBase.isRandomlyTicking:Z` is a
    // random-tick cache flag declared on `BlockStateBase` itself, never read by
    // the state graph (`StateHolder`/`StateDefinition` declare no such field);
    // Fabric API's `content/registry/BlockBehaviourBlockStateBaseMixin` refreshes it.
    let game_field = |field: &mixin_handlers::FieldKey| match &field.owner {
        // A field the Mixin adds itself is not the game's.
        mixin_handlers::Owner::Target => !lookup(mixin)
            .is_some_and(|file| initializers::unique(file, &field.name, &field.descriptor)),
        mixin_handlers::Owner::Class(owner) => {
            summary.targets.contains(owner) || GRAPH_CLASSES.contains(&owner.as_str())
        }
    };
    let is_random_tick_cache = |field: &mixin_handlers::FieldKey| {
        target == STATE_BASE
            && field.name == "isRandomlyTicking"
            && field.descriptor == "Z"
            && field.owner.is(target, STATE_BASE)
    };
    let body_kept = |effects: &mixin_handlers::Effects| {
        !effects.cut
            && (!effects.reflective() || review.reflection_kept())
            && !effects.writes.iter().any(|field| {
                game_field(field) && !is_random_tick_cache(field) && !review.private_cache(field)
            })
            && !effects.reads.iter().any(|field| {
                field.descriptor.starts_with('[') && game_field(field) && !review.shape_input(field)
            })
    };
    let handed_an_array = |member: &mixin_handlers::MemberSummary| {
        matches!(member.role, Role::Injector(_))
            && (member.descriptor.contains(LOCAL_REF)
                || crate::runtime::descriptor_arguments(&member.descriptor)
                    .iter()
                    .any(|argument| argument.starts_with('[') || argument == ARGS_DESC))
    };
    summary.members.iter().all(|member| match member.role {
        _ if handed_an_array(member) => false,
        Role::Shadow => true,
        Role::Accessor => {
            let returns = member.descriptor.rsplit(')').next().unwrap_or_default();
            match returns.as_bytes().first() {
                Some(b'V') => false,
                Some(b'[') => ctx.runtime.host.game_array_kept(
                    &summary.mixin,
                    &member.name,
                    &member.descriptor,
                ),
                _ => !returns.starts_with("Ljava/util/"),
            }
        }
        // The Mixin's own constructor (a plain super call plus optional own
        // constant field stores, `inspect`) is still checked by `body_kept`.
        Role::Initializer => body_kept(&member.effects),
        _ if property => false,
        _ => body_kept(&member.effects),
    })
}

/// `private BlockState defaultBlockState` (javap 26.3 Block).
const DEFAULT_FIELD: &str = "defaultBlockState";

impl HostContext<'_, '_> {
    // Count every injected write. Separately prove what the unhooked
    // getter can observe *before* an explicit write. A sole non-cancellable
    // RETURN handler of the form "if (!state.hasProperty(P)) return;"
    // cannot have written the field on that branch. Never execute the
    // handler, resolve P in Java, or assume identity from a matching name.
    fn return_guard(
        &self,
        file: &ClassFile,
        method: &Method,
        tag: &crate::runtime::Annotation,
    ) -> Option<String> {
        if tag.descriptor != "Lorg/spongepowered/asm/mixin/injection/Inject;"
            || tag.values.keys().count() != 2
            || method.access != 2
            || method.descriptor
                != "(Lnet/minecraft/world/level/block/state/BlockState;Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V"
            || !file
                .exception_handlers(&method.name, &method.descriptor)
                .ok()?
                .is_empty()
        {
            return None;
        }
        let AnnotationValue::Array(points) = tag.values.get("at")? else {
            return None;
        };
        let [AnnotationValue::Annotation(point)] = points.as_ref() else {
            return None;
        };
        if point.descriptor != "Lorg/spongepowered/asm/mixin/injection/At;"
            || point.values.keys().count() != 1
            || !matches!(point.values.get("value"), Some(AnnotationValue::String(v)) if v=="RETURN")
        {
            return None;
        }
        let mut code = method.code.as_deref()?.strip_prefix(&[0x2b])?;
        let field = file.field_ref_cached(index(&mut code, 0xb2)?).ok()?;
        let read = &file.method_site(index(&mut code, 0xb6)?).ok()?.method;
        let jump = usize::from(index(&mut code, 0x99)?);
        if read.owner != STATE
            || read.name != "hasProperty"
            || read.descriptor != "(Lnet/minecraft/world/level/block/state/properties/Property;)Z"
            || jump != code.len() + 2
            || code.last() != Some(&0xb1)
        {
            return None;
        }
        self.literal_property_name(field)
    }

    // A single fresh integer property stored by the declaring interface's
    // entire initializer. With an absent name there can be no alias to it.
    fn literal_property_name(&self, field: &MethodRef) -> Option<String> {
        const INTEGER: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";
        let source = self.runtime.class(&field.owner)?;
        if !source.meta.reparsable
            || source.name != field.owner
            || source.access_flags()? & 0x200 == 0
            || self.runtime.mixed_for_proof(&field.owner)
            || self.runtime.mixed_for_proof(INTEGER)
            || field.descriptor != format!("L{INTEGER};")
            || !source.fields.iter().any(|f| {
                f.access == 0x19 && f.name == field.name && f.descriptor == field.descriptor
            })
            || !source
                .exception_handlers("<clinit>", "()V")
                .ok()?
                .is_empty()
        {
            return None;
        }
        let [
            0x12,
            text,
            0x03,
            0x10,
            1..=127,
            0xb8,
            a,
            b,
            0xb3,
            c,
            d,
            0xb1,
        ] = source.method("<clinit>", "()V")?.code.as_deref()?
        else {
            return None;
        };
        let create = &source
            .method_site(u16::from_be_bytes([*a, *b]))
            .ok()?
            .method;
        if create.owner != INTEGER
            || create.name != "create"
            || create.descriptor != format!("(Ljava/lang/String;II)L{INTEGER};")
            || source.field_ref_cached(u16::from_be_bytes([*c, *d])).ok()? != field
        {
            return None;
        }
        let crate::runtime::Cp::String(i) = source.pool.get(usize::from(*text))? else {
            return None;
        };
        let crate::runtime::Cp::Utf8(name) = source.pool.get(usize::from(*i))? else {
            return None;
        };
        (!name.is_empty() && name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'))
            .then(|| name.to_string())
    }

    /// Whether a class in the block's own chain may call
    /// `registerDefaultState` on it after construction: a mod class with a
    /// method other than a constructor that invokes it, or that names it in
    /// a method handle (`this::registerDefaultState`), or a class Decaf can
    /// read neither as a mod class nor as a game class. The game's classes
    /// call it only in constructors (javap 26.3: every caller in the jar), but
    /// one the host table lacks is known only if [`bases`] pins it.
    /// Only these classes can reach the protected method on this block
    /// without reflection ([`replaces_default`]).
    fn chain_registers_later(&self, ctor: &MethodRef, bases: &[String]) -> bool {
        const REGISTER: &str = "registerDefaultState";
        std::iter::once(ctor.owner.as_str())
            .chain(bases.iter().map(String::as_str))
            .any(|class| {
                let Some(file) = self.runtime.class(class) else {
                    return crate::runtime::interface_mixins::vanilla_supertypes(class).is_none()
                        && !self.pinned_constructor_registers(class);
                };
                if !file.meta.reparsable {
                    return true;
                }
                let handle = file.pool.iter().any(|entry| match entry {
                    // A field handle names no method; anything unreadable counts.
                    crate::runtime::Cp::MethodHandle {
                        reference_kind,
                        reference_index,
                    } => {
                        *reference_kind >= 5
                            && !file
                                .method_ref(*reference_index)
                                .is_ok_and(|m| m.name != REGISTER)
                    }
                    _ => false,
                });
                handle
                    || file.methods.iter().filter(|m| m.name != "<init>").any(|m| {
                        let Some(code) = m.code.as_deref() else {
                            return false;
                        };
                        let mut pc = 0;
                        while pc < code.len() {
                            if matches!(code[pc], 0xb6..=0xb9) {
                                let Some(&[hi, lo]) = code.get(pc + 1..pc + 3) else {
                                    return true;
                                };
                                match file.method_site(u16::from_be_bytes([hi, lo])) {
                                    Ok(site) if site.method.name != REGISTER => {}
                                    _ => return true,
                                }
                            }
                            let Some(len) = crate::runtime::reference_identity::instruction_length(code, pc)
                            else {
                                return true;
                            };
                            pc += len;
                        }
                        false
                    })
            })
    }

    /// [`bases::registers_only_in_constructors`] for the class this launch
    /// loads: Fabric's game class, with no jar providing another.
    fn pinned_constructor_registers(&self, class: &str) -> bool {
        let host = &*self.runtime.host;
        bases::registers_only_in_constructors(class)
            && !host.is_neoforge_game_classes()
            && !host.linked_classes.contains_key(class)
            && self.runtime.linked.get(class).is_none()
    }

    /// Whether `Block` and the classes its states are built from are the ones
    /// this launch's Fabric game provides, with no jar replacing any. A block
    /// made by `new Block(..)` has no mod class whose superclass chain says
    /// so. Mixins on them are judged separately ([`Self::block_hooks`]).
    pub(super) fn loads_game_block_graph(&self) -> bool {
        let host = &*self.runtime.host;
        !host.is_neoforge_game_classes()
            && [BLOCK_CLASS, BEHAVIOUR]
                .into_iter()
                .chain(GRAPH_CLASSES)
                .chain(PROPERTY_CLASSES)
                .all(|class| {
                    !host.linked_classes.contains_key(class)
                        && self.runtime.linked.get(class).is_none()
                })
    }

    /// Whether a selected Mixin may change the answer `events.rs` gives for
    /// `r` on `receiver` from the block id alone ([`StateAnswer`]). Real Mixin
    /// weaves these classes and the host runs none of it, so the embedder
    /// counts such a call instead. This asks the selection
    /// [`Self::block_hooks`] does ([`Self::judged_mixins`]): an in-game session
    /// settles no Mixin hooks (`game_mixin_hooks.rs`) and would hook every
    /// state. Reuse the answer only while the same selection is installed.
    pub fn block_state_answer_hooked(&self, r: &MethodRef, receiver: &Value) -> bool {
        state_answer(r, receiver).is_some_and(|answer| {
            let known = &self.runtime.mixin_index.cache.state_answers[answer.kind as usize];
            let selection = &self.runtime.host.game_mixins;
            if let Some((source, changed)) = known.get()
                && source.as_ptr() == std::sync::Arc::as_ptr(selection)
            {
                return *changed;
            }
            let Some(changed) = self.state_answer_changed(answer) else {
                return true;
            };
            known.get_or_init(|| (std::sync::Arc::downgrade(selection), changed));
            changed
        })
    }

    /// `None` while the launch's selection is not known.
    fn state_answer_changed(&self, answer: &StateAnswer) -> Option<bool> {
        let lookup = |name: &str| self.runtime.mixin_class(name);
        let judge =
            |target: &str, changes: &dyn Fn(&mixin_handlers::MixinSummary, &str) -> bool| {
                let selected = self.judged_mixins(target)?;
                Some(
                    !self.runtime.host.block_plugins_harmless(target)
                        || selected.iter().any(|mixin| {
                            // `proven` covers `getBlock` alone of these answers (below).
                            !self.graph_proofs(target, mixin).plugin_harmless
                                || changes(&mixin_handlers::summarize(mixin, &lookup), mixin)
                        }),
                )
            };
        let mut changed = false;
        for (target, _) in answer.methods {
            changed |= judge(target, &|summary, mixin| {
                // The state graph's two reviews say `getBlock` stays vanilla's: the
                // equivalence proof names it, and the reviewed reflection stores no
                // field of a state. Neither was asked about `isAir` or a default.
                // The default has its own review, the one `replaces_default` reads:
                // those reflective sites neither store nor register a default.
                if answer.kind == Decided::Air {
                    return answer.changed_by(target, summary, lookup(mixin), false);
                }
                if answer.kind == Decided::Owner && self.graph_proofs(target, mixin).proven {
                    return false;
                }
                let review = Review::for_mixin(self, target, mixin);
                let kept = if answer.kind == Decided::Default {
                    review.default_reflection_kept()
                } else {
                    review.reflection_kept()
                };
                answer.changed_by(target, &review.summary, lookup(mixin), kept)
            })?;
        }
        if answer.kind == Decided::Air {
            for (target, makers) in AIR_SOURCES {
                changed |= judge(target, &|summary, mixin| {
                    changes_air(target, makers, summary, lookup(mixin))
                })?;
            }
        }
        Some(changed)
    }

    /// A direct vanilla allocation has no superclass entry for the owner
    /// itself. Always include it alongside the actual JVM superclass chain.
    pub fn block_hooks(
        &mut self,
        ctor: &MethodRef,
        bases: &[String],
    ) -> Result<BlockHooks, NativeError> {
        let hooks = self.constructor_hooks(ctor, bases)?;
        self.count_default_writes(ctor, &hooks)?;
        Ok(hooks)
    }

    /// [`Self::block_hooks`] without the counts of the constructor's own `registerDefaultState`
    /// calls. The caller owes them ([`Self::count_default_writes`]) unless the block it then
    /// made keeps the default its constructors registered
    /// ([`StdHost::constructor_default_kept`]).
    pub fn constructor_hooks(
        &mut self,
        ctor: &MethodRef,
        bases: &[String],
    ) -> Result<BlockHooks, NativeError> {
        let chain = self.judged_chain(ctor, bases);
        let hooks = self.settled_block_hooks(chain);
        // Every constructor counts, whether or not its verdict was known.
        if hooks.graph {
            self.record_unknown_host_call(ctor)?;
        }
        Ok(hooks)
    }

    /// Count each `registerDefaultState` call `ctor`'s chain makes under a selected handler.
    /// A graph hook already counted the whole constructor.
    pub fn count_default_writes(
        &mut self,
        ctor: &MethodRef,
        hooks: &BlockHooks,
    ) -> Result<(), NativeError> {
        if hooks.graph {
            return Ok(());
        }
        for _ in 0..hooks.intercepted_calls(ctor) {
            self.record_unknown_host_call(&MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "registerDefaultState".into(),
                descriptor: format!("({STATE_DESC})V"),
            })?;
        }
        Ok(())
    }

    /// The kept verdict for `chain`, or the one proved now. Counts nothing.
    fn settled_block_hooks(&mut self, chain: Chain) -> BlockHooks {
        if let Some(known) = self.known_block_hooks(&chain) {
            return known;
        }
        let (hooks, settled) = self.judge_block_hooks(&chain);
        if settled {
            self.keep_block_hooks(chain, &hooks);
        }
        hooks
    }

    /// The verdict for the game's own block of `class`, a direct `Block` subclass made by
    /// its `(Properties)` constructor. No constructor runs here, so nothing is counted. A
    /// jar's replacement of any class the states come from is a changed graph.
    pub(super) fn vanilla_block_hooks(&mut self, class: &str) -> BlockHooks {
        let bases = [class, BLOCK_CLASS, BEHAVIOUR].map(str::to_owned);
        let linked = &self.runtime.host.linked_classes;
        if bases
            .iter()
            .map(String::as_str)
            .chain(GRAPH_CLASSES)
            .chain(PROPERTY_CLASSES)
            .any(|class| linked.contains_key(class))
        {
            return BlockHooks {
                graph: true,
                ..Default::default()
            };
        }
        let ctor = MethodRef {
            owner: class.into(),
            name: "<init>".into(),
            descriptor: PROPS_CTOR.into(),
        };
        let chain = self.judged_chain(&ctor, &bases);
        self.settled_block_hooks(chain)
    }

    /// All a verdict takes from one constructor.
    fn judged_chain(&self, ctor: &MethodRef, bases: &[String]) -> Chain {
        let targets = std::iter::once(&ctor.owner)
            .chain(bases.iter().filter(|&b| *b != ctor.owner))
            .cloned()
            .collect();
        (targets, self.chain_registers_later(ctor, bases))
    }

    /// The verdict for `chain`, and whether every Mixin it had to judge was known. If not,
    /// the block counts now and the same question may have another answer later.
    fn judge_block_hooks(&self, (targets, chain_registers): &Chain) -> (BlockHooks, bool) {
        let mut hooks = BlockHooks::default();
        for target in targets
            .iter()
            .map(String::as_str)
            .chain(GRAPH_CLASSES)
            .chain(PROPERTY_CLASSES)
            .chain([TYPED_INSTANCE])
        {
            // Every Mixin real Mixin weaves here, including one Decaf could
            // not run itself: the proof is about what the game runs.
            let Some(mixins) = self.judged_mixins(target) else {
                hooks.graph = true;
                return (hooks, false);
            };
            hooks.graph |= !self.runtime.host.block_plugins_harmless(target);
            let graph_class = GRAPH_CLASSES.contains(&target) || PROPERTY_CLASSES.contains(&target);
            for name in &mixins {
                let proofs = self.graph_proofs(target, name);
                hooks.graph |= !proofs.plugin_harmless;
                if (graph_class && proofs.proven) || self.wall_shape_cache(target, name) {
                    continue;
                }
                let review = Review::for_mixin(self, target, name);
                if self
                    .runtime
                    .mixin_class(name)
                    .and_then(|file| hooks.inspect(self, target, file))
                    .is_none()
                    || !hooks.bodies(self, target, &review, *chain_registers)
                    || !graph_inputs_kept(self, target, &review)
                {
                    hooks.graph = true;
                }
            }
        }
        (hooks, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac_release;

    /// Game stubs to compile against. Only the Mixin and mod classes go in
    /// the jar; the game classes stay outside, as in a real session.
    const GAME: &[(&str, &str)] = &[
        (
            "net/minecraft/core/Vec3i.java",
            "package net.minecraft.core; public class Vec3i { public int getX(){return 0;} }",
        ),
        (
            "net/minecraft/core/Direction.java",
            "package net.minecraft.core; public enum Direction { UP, DOWN; public enum AxisDirection { POSITIVE } public enum Axis { X } public Direction getOpposite() { return this; } public enum Plane { HORIZONTAL; public boolean test(Direction d) { return true; } } }",
        ),
        (
            "net/minecraft/core/TypedInstance.java",
            "package net.minecraft.core; public interface TypedInstance<T> { default boolean is(Object o) { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/state/properties/Property.java",
            "package net.minecraft.world.level.block.state.properties; public abstract class Property<T> {}",
        ),
        (
            "net/minecraft/world/level/block/state/properties/IntegerProperty.java",
            "package net.minecraft.world.level.block.state.properties; public final class IntegerProperty extends Property<Integer> { public static IntegerProperty create(String n, int a, int b) { return null; } }",
        ),
        (
            "net/minecraft/world/level/block/state/properties/BlockStateProperties.java",
            "package net.minecraft.world.level.block.state.properties; public final class BlockStateProperties { public static void touch() {} }",
        ),
        (
            "net/minecraft/world/level/block/state/StateDefinition.java",
            "package net.minecraft.world.level.block.state; public class StateDefinition<O, S> {}",
        ),
        (
            "net/minecraft/world/level/block/state/StateHolder.java",
            "package net.minecraft.world.level.block.state; public abstract class StateHolder<O, S> { private final Comparable<?>[] propertyValues = null; private S[][] neighbors; public Object getValues() { return null; } }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockState.java",
            "package net.minecraft.world.level.block.state; public class BlockState { public boolean hasProperty(net.minecraft.world.level.block.state.properties.Property<?> p) { return false; } public Object setValue(net.minecraft.world.level.block.state.properties.Property<?> p, Comparable<?> v) { return this; } }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockBehaviour.java",
            "package net.minecraft.world.level.block.state; public abstract class BlockBehaviour { public Properties properties() { return null; } public static class Properties { public static Properties of() { return null; } public Properties air() { return this; } public Properties sound(Object o) { return this; } } public static abstract class BlockStateBase extends StateHolder<Object, Object> {} }",
        ),
        (
            "net/minecraft/world/level/block/HorizontalDirectionalBlock.java",
            "package net.minecraft.world.level.block; public abstract class HorizontalDirectionalBlock extends Block {}",
        ),
        (
            "net/minecraft/world/level/block/AbstractBedBlock.java",
            "package net.minecraft.world.level.block; public abstract class AbstractBedBlock extends HorizontalDirectionalBlock { public static final Object PART = null; public void setPlacedBy() {} }",
        ),
        (
            "net/minecraft/world/level/block/FenceBlock.java",
            "package net.minecraft.world.level.block; public class FenceBlock extends Block { public boolean connectsTo() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/DoublePlantBlock.java",
            "package net.minecraft.world.level.block; public class DoublePlantBlock extends Block { public boolean canSurvive() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/ChainBlock.java",
            "package net.minecraft.world.level.block; public class ChainBlock extends Block { public static final Object AXIS = null; }",
        ),
        (
            "net/minecraft/world/level/block/LanternBlock.java",
            "package net.minecraft.world.level.block; public class LanternBlock extends Block { public static final Object HANGING = null; public boolean canSurvive() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/PipeBlock.java",
            "package net.minecraft.world.level.block; public abstract class PipeBlock extends Block {}",
        ),
        (
            "net/minecraft/world/level/block/MultifaceBlock.java",
            "package net.minecraft.world.level.block; public class MultifaceBlock extends Block { public static final Object WATERLOGGED = null; protected boolean isFaceSupported(net.minecraft.core.Direction d) { return true; } protected Object getShapeForEachState(Object f) { return f; } public boolean canBeReplaced() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/MultifaceSpreadeableBlock.java",
            "package net.minecraft.world.level.block; public abstract class MultifaceSpreadeableBlock extends MultifaceBlock {}",
        ),
        (
            "net/minecraft/world/level/block/VineBlock.java",
            "package net.minecraft.world.level.block; public class VineBlock extends Block { public boolean canSurvive() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/TurtleEggBlock.java",
            "package net.minecraft.world.level.block; public class TurtleEggBlock extends Block { public static final Object HATCH = null; public void fallOn() {} public boolean canDestroyEgg() { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/BeehiveBlock.java",
            "package net.minecraft.world.level.block; public class BeehiveBlock extends Block { public static final net.minecraft.world.level.block.state.properties.IntegerProperty HONEY_LEVEL = null; public void useItemOn() {} }",
        ),
        (
            "net/minecraft/world/level/block/DirectionalBlock.java",
            "package net.minecraft.world.level.block; public abstract class DirectionalBlock extends Block {}",
        ),
        (
            "net/minecraft/world/level/block/Block.java",
            "package net.minecraft.world.level.block; public class Block extends net.minecraft.world.level.block.state.BlockBehaviour { protected final net.minecraft.world.level.block.state.StateDefinition<Block, net.minecraft.world.level.block.state.BlockState> stateDefinition = null; protected final void registerDefaultState(net.minecraft.world.level.block.state.BlockState s) {} public final net.minecraft.world.level.block.state.BlockState defaultBlockState() { return null; } public void playerDestroy() {} }",
        ),
        (
            "net/minecraft/world/level/block/Blocks.java",
            "package net.minecraft.world.level.block; public class Blocks { public static final Block STONE = null; }",
        ),
    ];

    const RETURNABLE: (&str, &str) = (
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
        "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R r) {} }",
    );

    const REDIRECT: (&str, &str) = (
        "org/spongepowered/asm/mixin/injection/Redirect.java",
        "package org.spongepowered.asm.mixin.injection; public @interface Redirect { String[] method(); At at(); }",
    );

    /// Mixin and MixinExtras stubs for the answers from a block id.
    const ANSWER_STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyVariable.java",
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyVariable { String[] method(); At at(); boolean argsOnly() default false; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/ModifyArg.java",
            "package org.spongepowered.asm.mixin.injection; public @interface ModifyArg { String[] method(); At at(); int index() default -1; }",
        ),
        (
            "org/spongepowered/asm/mixin/Implements.java",
            "package org.spongepowered.asm.mixin; public @interface Implements { Interface[] value(); }",
        ),
        (
            "org/spongepowered/asm/mixin/Interface.java",
            "package org.spongepowered.asm.mixin; public @interface Interface { Class<?> iface(); String prefix(); }",
        ),
        (
            "com/llamalad7/mixinextras/sugar/ref/LocalRef.java",
            "package com.llamalad7.mixinextras.sugar.ref; public interface LocalRef<T> { T get(); void set(T t); }",
        ),
        (
            "com/llamalad7/mixinextras/injector/ModifyExpressionValue.java",
            "package com.llamalad7.mixinextras.injector; public @interface ModifyExpressionValue { String[] method(); org.spongepowered.asm.mixin.injection.At[] at(); }",
        ),
        (
            "demo/Settings.java",
            "package demo; public class Settings { static Settings of(Object o) { return null; } net.minecraft.world.level.block.state.BlockState tune(net.minecraft.world.level.block.state.BlockState s) { return s; } static net.minecraft.world.level.block.state.BlockState other() { return null; } }",
        ),
    ];

    const HEADER: &str = "package demo;\n\
        import org.spongepowered.asm.mixin.*;\n\
        import org.spongepowered.asm.mixin.injection.*;\n\
        import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;\n\
        import net.minecraft.world.level.block.Block;\n\
        import net.minecraft.world.level.block.state.*;\n";

    /// Mod classes the fixtures share: a reflective helper, a counter with a
    /// static initializer, and a fresh integer property on an interface.
    const MOD: &[(&str, &str)] = &[
        (
            "demo/Helper.java",
            "package demo; public class Helper { public static void poke(Object o) throws Exception { java.lang.reflect.Field f = o.getClass().getDeclaredField(\"stateDefinition\"); f.setAccessible(true); f.set(o, null); } }",
        ),
        (
            "demo/Counter.java",
            "package demo; public class Counter { static int n; static { n = 0; } public static void bump() { n++; } }",
        ),
        (
            "demo/ModBlock.java",
            "package demo; public class ModBlock extends net.minecraft.world.level.block.Block { }",
        ),
        (
            "demo/Resettable.java",
            "package demo; public interface Resettable { void reset(); }",
        ),
        (
            "demo/ResetBlock.java",
            "package demo; public class ResetBlock extends net.minecraft.world.level.block.Block implements Resettable { public void reset() { registerDefaultState(null); } }",
        ),
        (
            "demo/Star.java",
            "package demo; public class Star extends net.minecraft.world.level.block.MultifaceSpreadeableBlock { private Object makeShapes() { return null; } }",
        ),
        (
            "demo/Floor.java",
            "package demo; public class Floor extends Star { protected boolean isFaceSupported(net.minecraft.core.Direction d) { return d == net.minecraft.core.Direction.DOWN; } }",
        ),
        (
            "demo/Shaped.java",
            "package demo; public class Shaped extends Star { protected Object getShapeForEachState(Object f) { registerDefaultState(null); return f; } }",
        ),
        (
            "demo/Layers.java",
            "package demo; public interface Layers { net.minecraft.world.level.block.state.properties.IntegerProperty LAYERS = net.minecraft.world.level.block.state.properties.IntegerProperty.create(\"layers\", 0, 8); }",
        ),
    ];

    /// A session whose jar holds one Mixin body on `target` (a class
    /// literal), its config and the mod classes. Its host's pack map is
    /// empty, as on the configured CLI launch.
    fn probe_session(target: &str, body: &str) -> Option<HostSession> {
        let jar = probe_jar(target, "", body)?;
        Some(HostSession::new(
            jar,
            StdHost::with_counted_history(),
            std::sync::Arc::new(Routes::default()),
        ))
    }

    /// The jar of [`probe_session`]: one Mixin `Probe{head}` on `target`. A
    /// `target` may start with another class annotation and a space.
    fn probe_jar(target: &str, head: &str, body: &str) -> Option<NativeJar> {
        probe_jar_listed("mixins", target, head, body)
    }

    /// [`probe_jar`] with the Mixin in the config's `list` (`mixins`, `client`).
    fn probe_jar_listed(list: &str, target: &str, head: &str, body: &str) -> Option<NativeJar> {
        let (tag, target) = target.rsplit_once(' ').unwrap_or(("", target));
        let source = format!(
            "{HEADER}{tag} @Mixin({target}.class)\npublic abstract class Probe{head} {{\n{body}\n}}\n"
        );
        let mut sources: Vec<(&str, &str)> = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.push(RETURNABLE);
        sources.push(REDIRECT);
        sources.extend_from_slice(ANSWER_STUBS);
        sources.push(("demo/Probe.java", &source));
        // Java 21: the pattern switches of wover's Mixin.
        let mut classes = javac_release("21", "block-hooks", &sources)?;
        classes.retain(|n, _| n.starts_with("demo/") && !n.ends_with("$Gone"));
        let config = format!(r#"{{"package":"demo","{list}":["Probe"]}}"#);
        Some(classes_jar(&classes, &config))
    }

    fn classes_jar(
        classes: &std::collections::BTreeMap<String, Vec<u8>>,
        config: &str,
    ) -> NativeJar {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in classes {
            zip.start_file(format!("{name}.class"), opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        for (name, bytes) in [
            ("demo.mixins.json", config.as_bytes()),
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
            ),
        ] {
            zip.start_file(name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    /// A session whose primary jar is empty and whose host links the jar of
    /// [`probe_jar`]: a selected linked Mixin, as from a nested or sibling
    /// mod jar. `None` without a JDK to compile the fixture.
    fn linked_session(target: &str, head: &str, body: &str) -> Option<HostSession> {
        let host = StdHost::with_counted_history();
        Some(session_linking(&probe_jar(target, head, body)?, host))
    }

    fn session_linking(linked: &NativeJar, mut host: StdHost) -> HostSession {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"primary","version":"1.0"}"#)
            .unwrap();
        let primary = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
        host.link_jar("probe", linked).unwrap();
        HostSession::new(primary, host, std::sync::Arc::new(Routes::default()))
    }

    /// Block hooks for one Mixin body on Block.
    fn hooks_for(body: &str) -> Option<(BlockHooks, usize)> {
        hooks_for_owner(BLOCK_CLASS, body)
    }

    /// [`hooks_for`] for a block of class `owner`, a direct Block subclass
    /// or Block itself.
    fn hooks_for_owner(owner: &str, body: &str) -> Option<(BlockHooks, usize)> {
        let mut session = probe_session("Block", body)?;
        let mut ctx = session.enter();
        assert!(ctx.runtime.has_mixin_for_target(BLOCK_CLASS));
        let ctor = MethodRef {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: if owner == BLOCK_CLASS {
                BLOCK_INIT.descriptor
            } else {
                "()V"
            }
            .into(),
        };
        let bases = [BLOCK_CLASS.to_owned()];
        let hooks = ctx.block_hooks(&ctor, &bases).unwrap();
        let counted = ctx.host().unknown_host_call_count();
        Some((hooks, counted))
    }

    /// Compile a whole family once, then select each probe independently.
    fn probes(cases: &[(&str, &str)]) -> Option<std::collections::BTreeMap<String, Vec<u8>>> {
        let mut src = HEADER.to_string();
        for (i, (target, body)) in cases.iter().enumerate() {
            src.push_str(&format!(
                "@Mixin({target}.class) abstract class M{i} {{ {body} }}\n"
            ));
        }
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.extend_from_slice(ANSWER_STUBS);
        sources.push(("demo/Probes.java", &src));
        let mut classes = javac_release("21", "block-initializers", &sources)?;
        classes.retain(|n, _| n.starts_with("demo/") && !n.ends_with("$Gone"));
        Some(classes)
    }

    fn selected_session(
        classes: &std::collections::BTreeMap<String, Vec<u8>>,
        mixins: &[&str],
    ) -> HostSession {
        let config = serde_json::json!({"package":"demo","mixins":mixins}).to_string();
        session_linking(
            &classes_jar(classes, &config),
            StdHost::with_counted_history(),
        )
    }

    fn graph_count(session: &mut HostSession) -> usize {
        let mut ctx = session.enter();
        let ctor = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        };
        let hooks = ctx.block_hooks(&ctor, &[BEHAVIOUR.to_owned()]).unwrap();
        let count = ctx.host().unknown_host_call_count();
        assert_eq!(count, usize::from(hooks.graph));
        count
    }

    #[test]
    fn woven_interface_ancestry_tracks_the_launch() {
        use crate::runtime::{Assignable, GameMixins, HostKind, HostRef, LaunchMixinDecisions};
        const PARENT: &str = "net/fabricmc/fabric/api/AttachmentTarget";
        const IMPL: &str = "net/fabricmc/fabric/impl/AttachmentTargetImpl";
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.extend_from_slice(&[
            ("net/fabricmc/fabric/api/AttachmentTarget.java", "package net.fabricmc.fabric.api; public interface AttachmentTarget {}"),
            ("net/fabricmc/fabric/impl/AttachmentTargetImpl.java", "package net.fabricmc.fabric.impl; public interface AttachmentTargetImpl extends net.fabricmc.fabric.api.AttachmentTarget {}"),
            ("demo/Base.java", "package demo; public interface Base {}"),
            ("demo/Child.java", "package demo; public class Child implements Base {}"),
            ("net/fabricmc/fabric/mixin/Probes.java", r#"package net.fabricmc.fabric.mixin;
                import org.spongepowered.asm.mixin.Mixin;
                @Mixin(demo.Helper.class) abstract class Attachment implements net.fabricmc.fabric.impl.AttachmentTargetImpl {}
                @Mixin(demo.Base.class) interface OnInterface extends demo.Resettable { default void reset(){} }
            "#),
        ]);
        let Some(mut classes) = javac_release("21", "woven-ancestry", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("demo/") || n.starts_with("net/fabricmc/"));
        let config =
            r#"{"package":"net.fabricmc.fabric.mixin","mixins":["Attachment","OnInterface"]}"#;
        let mut host = StdHost::with_counted_history();
        let jar = classes_jar(&classes, config);
        host.link_jar("first", &jar).unwrap();
        // A shadow copy loses even on the link_classes path and after
        // dropping parsed classes and rehoming the host.
        let mut shadow = classes[IMPL].clone();
        let at = shadow
            .windows(PARENT.len())
            .position(|w| w == PARENT.as_bytes())
            .unwrap();
        shadow[at] = b'x';
        host.link_classes("shadow", [ClassFile::parse(&shadow).unwrap()])
            .unwrap();
        host.make_linked_classes_dormant();
        let mut primary = NativeJar::from_classes(std::iter::empty::<ClassFile>());
        crate::runtime::rehome_after_resolve(&mut primary, &mut host);
        let mut session = HostSession::new(primary, host, std::sync::Arc::new(Routes::default()));
        for (selection, expected) in [
            (None, None),
            (Some("1"), Some(true)),
            (Some("0"), None),
            (Some("-"), Some(false)),
            (Some("1"), Some(true)),
        ] {
            if let Some(selection) = selection {
                session.host_mut().install_game_mixins(GameMixins::Absent);
                let row = |name: &str, target: &str| {
                    let answer = match selection {
                        "1" => format!("1\t{target}"),
                        "0" => "0\t-".into(),
                        _ => "1\t".into(),
                    };
                    format!("net.fabricmc.fabric.mixin.{name}\t{answer}")
                };
                session.follow_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[
                        row("Attachment", "demo.Helper"),
                        row("OnInterface", "demo.Base"),
                    ])
                    .unwrap(),
                );
            } else {
                session.host_mut().install_game_mixins(GameMixins::Pending);
            }
            let mut ctx = session.enter();
            let rt = &mut ctx.runtime;
            assert!(rt.class(IMPL).is_none() && rt.mixin_class(IMPL).is_none());
            assert!(!rt.interface_extends(IMPL, PARENT));
            assert!(matches!(
                rt.class_assignable(PARENT, IMPL, 0),
                Assignable::Known(true)
            ));
            assert!(!rt.has_mixin_for_target("demo/Base"));
            for (source, target) in [("demo/Helper", PARENT), ("demo/Child", "demo/Resettable")] {
                let object = Value::Host(HostRef::new(HostKind::JarObject, format!("{source}#1")));
                assert_eq!(
                    rt.known_instance_of(&object, target),
                    expected,
                    "{selection:?} {target}"
                );
                assert_eq!(
                    rt.library_instance_of(&object, target),
                    expected == Some(true)
                );
                let assign = match rt.class_assignable(target, source, 0) {
                    Assignable::Known(v) => Some(v),
                    Assignable::Counted => None,
                    Assignable::Host => panic!("delegated held class"),
                };
                assert_eq!(assign, expected);
                let before = rt.host.unknown_host_call_count();
                assert_eq!(
                    rt.checkcast(&object, target).is_ok(),
                    expected != Some(false)
                );
                assert_eq!(
                    rt.host.unknown_host_call_count() - before,
                    usize::from(expected.is_none())
                );
                assert_eq!(rt.known_instance_of(&object, "demo/Counter"), Some(false));
            }
        }
    }

    #[test]
    fn platform_mixin_body_comes_from_first_provider_even_without_configs() {
        use crate::runtime::LaunchMixinDecisions;
        const NAME: &str = "net/fabricmc/fabric/mixin/Probe";
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(&[
            ("demo/Safe.java","package demo; public interface Safe {}"),
            ("demo/Bomb.java", "package demo; public interface Bomb { int N = fail(); static int fail(){ throw new IllegalStateException(); } default int read(){return N;} }"),
            ("net/fabricmc/fabric/mixin/Probe.java", r#"package net.fabricmc.fabric.mixin;
                @org.spongepowered.asm.mixin.Mixin(net.minecraft.world.level.block.Block.class)
                public abstract class Probe implements demo.Bomb {}"#),
        ]);
        let Some(mut classes) = javac_release("21", "platform-first", &sources) else {
            return;
        };
        let first = NativeJar::from_classes([ClassFile::parse(&classes[NAME]).unwrap()]);
        // The declaring jar's copy implements a harmless marker instead.
        let bytes = classes.get_mut(NAME).unwrap();
        let pos = bytes.windows(9).position(|w| w == b"demo/Bomb").unwrap();
        bytes[pos..pos + 9].copy_from_slice(b"demo/Safe");
        classes.retain(|n, _| n == NAME || n.starts_with("demo/"));
        let declared = classes_jar(
            &classes,
            r#"{"package":"net.fabricmc.fabric.mixin","mixins":["Probe"]}"#,
        );
        for early in [true, false] {
            for row in ["1\tnet.minecraft.world.level.block.Block", "0\t-", "1\t"] {
                let mut host = StdHost::with_counted_history().with_environment_type("SERVER");
                let (a, b) = if early {
                    (&first, &declared)
                } else {
                    (&declared, &first)
                };
                host.link_jar("a", a).unwrap();
                host.link_jar("b", b).unwrap();
                let mut root = NativeJar::from_classes([]);
                host.make_linked_classes_dormant();
                crate::runtime::rehome_after_resolve(&mut root, &mut host);
                let mut session =
                    HostSession::new(root, host, std::sync::Arc::new(Routes::default()));
                session.follow_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[format!(
                        "net.fabricmc.fabric.mixin.Probe\t{row}"
                    )])
                    .unwrap(),
                );
                {
                    let ctx = session.enter();
                    assert!(ctx.runtime.class(NAME).is_none());
                    assert_eq!(
                        ctx.runtime.mixin_class(NAME).unwrap().interfaces(),
                        &[if early { "demo/Bomb" } else { "demo/Safe" }]
                    );
                    assert_eq!(
                        ctx.mixin_selection(BLOCK_CLASS)
                            .unwrap()
                            .mixins
                            .first()
                            .map(|m| m.certain),
                        (row != "1\t").then_some(row.starts_with('1'))
                    );
                }
                assert_eq!(
                    graph_count(&mut session),
                    usize::from(early && row != "1\t"),
                    "{early} {row}"
                );
            }
        }
    }

    #[test]
    fn woven_interface_initialization_requires_proof() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, Selection};
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(ANSWER_STUBS);
        sources.extend_from_slice(&[
            ("demo/Bomb.java", "package demo; public interface Bomb { int N = fail(); static int fail(){ throw new IllegalStateException(); } default int read(){return N;} }"),
            ("demo/Passive.java","package demo; public interface Passive { int N = Bomb.fail(); }"),
            ("demo/Safe.java","package demo; public interface Safe { default int read(){return 1;} }"),
            ("net/fabricmc/fabric/api/Ancestor.java","package net.fabricmc.fabric.api; public interface Ancestor { int N = demo.Bomb.fail(); default int read(){return N;} }"),
            ("net/fabricmc/fabric/api/Child.java","package net.fabricmc.fabric.api; public interface Child extends Ancestor {}"),
            ("net/fabricmc/fabric/mixin/Probes.java", r#"package net.fabricmc.fabric.mixin;
                import org.spongepowered.asm.mixin.Mixin;
                import net.minecraft.world.level.block.Block;
                @Mixin(Block.class) abstract class Direct implements demo.Bomb {}
                @Mixin(Block.class) abstract class Inherited implements net.fabricmc.fabric.api.Child {}
                @Mixin(Block.class) abstract class NoDefaults implements demo.Passive {}
                @Mixin(Block.class) abstract class Safe implements demo.Safe, java.io.Serializable {}
                @Mixin(Block.class) @org.spongepowered.asm.mixin.Implements(
                    @org.spongepowered.asm.mixin.Interface(iface=demo.Bomb.class, prefix="bomb$"))
                abstract class Soft {}
            "#),
        ]);
        let Some(mut classes) = javac_release("21", "woven-initialization", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("demo/") || n.starts_with("net/fabricmc/"));
        for (name, unsafe_init) in [
            ("Direct", true),
            ("Inherited", true),
            ("Soft", true),
            ("NoDefaults", false),
            ("Safe", false),
            ("Missing", true),
        ] {
            let kind = if name == "Missing" {
                classes.remove("net/fabricmc/fabric/api/Ancestor");
                "Inherited"
            } else {
                name
            };
            let config = serde_json::json!({"package":"net.fabricmc.fabric.mixin","mixins":[kind]})
                .to_string();
            let jar = classes_jar(&classes, &config);
            for row in ["1\tnet.minecraft.world.level.block.Block", "0\t-", "1\t"] {
                let mut session = session_linking(&jar, StdHost::with_counted_history());
                session.follow_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[format!(
                        "net.fabricmc.fabric.mixin.{kind}\t{row}"
                    )])
                    .unwrap(),
                );
                let mut selection = {
                    let ctx = session.enter();
                    Selection::build(&ctx.runtime.selected_game_mixins(), Vec::new(), &|n| {
                        ctx.runtime.mixin_class(n)
                    })
                };
                selection.judge_graph(
                    &crate::runtime::GraphPins::default(),
                    &crate::runtime::GraphEvidence {
                        configs: &[crate::runtime::MixinConfig::read(
                            "demo.mixins.json",
                            config.as_bytes(),
                        )],
                        refmaps: &Default::default(),
                        bytes: &|_| None,
                        certain: &|_, _| !row.starts_with('0'),
                        names: None,
                    },
                );
                session
                    .host_mut()
                    .install_game_mixins(GameMixins::Selected(std::sync::Arc::new(selection)));
                assert_eq!(
                    graph_count(&mut session),
                    usize::from(unsafe_init && row != "1\t"),
                    "{name} {row:?}"
                );
            }
        }
    }

    #[test]
    fn woven_interface_walk_counts_incomplete_paths_but_not_diamonds() {
        use crate::runtime::{Assignable, HostKind, HostRef};
        let mut chain = String::from("package demo; interface I0 {}\n");
        for i in 0..=crate::runtime::MAX_SUPERCLASS_WALK {
            chain.push_str(&format!("interface I{} extends I{i} {{}}\n", i + 1));
        }
        chain.push_str(&format!("@org.spongepowered.asm.mixin.Mixin({{Helper.class,net.minecraft.world.level.block.Block.class}}) abstract class Deep implements I{} {{}}",crate::runtime::MAX_SUPERCLASS_WALK+1));
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.extend_from_slice(&[
            ("demo/Deep.java", chain.as_str()),
            ("demo/Branch.java", r#"package demo;
                interface Top {}
                interface One extends Top {}
                interface Two extends Top {}
                @org.spongepowered.asm.mixin.Mixin({Helper.class,net.minecraft.world.level.block.Block.class})
                abstract class Branch implements One, Two {}"#),
        ]);
        let Some(mut classes) = javac_release("21", "woven-limits", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("demo/"));
        let check =
            |classes: &std::collections::BTreeMap<String, Vec<u8>>, kind: &str, unknown: bool| {
                let config = serde_json::json!({"package":"demo","mixins":[kind]}).to_string();
                let mut session = session_linking(
                    &classes_jar(classes, &config),
                    StdHost::with_counted_history(),
                );
                assert_eq!(graph_count(&mut session), usize::from(unknown), "{kind}");
                let mut ctx = session.enter();
                let rt = &mut ctx.runtime;
                let object = Value::Host(HostRef::new(HostKind::JarObject, "demo/Helper#1"));
                let target = "demo/Resettable";
                assert_eq!(
                    rt.known_instance_of(&object, target),
                    (!unknown).then_some(false)
                );
                assert!(matches!(
                    (rt.class_assignable(target, "demo/Helper", 0), unknown),
                    (Assignable::Counted, true) | (Assignable::Known(false), false)
                ));
                let before = rt.host.unknown_host_call_count();
                assert_eq!(rt.checkcast(&object, target).is_ok(), unknown);
                assert_eq!(
                    rt.host.unknown_host_call_count() - before,
                    usize::from(unknown)
                );
                assert_eq!(rt.known_instance_of(&object, "demo/Counter"), Some(false));
                if kind == "Branch" {
                    // The second branch still proves Top even if the first is unresolved.
                    assert_eq!(rt.known_instance_of(&object, "demo/Top"), Some(true));
                }
            };
        check(&classes, "Deep", true);
        check(&classes, "Branch", false);
        // Replace One's parent with itself, keeping the constant pool well-formed.
        let one = classes.get_mut("demo/One").unwrap();
        let at = one.windows(8).position(|w| w == b"demo/Top").unwrap();
        one[at..at + 8].copy_from_slice(b"demo/One");
        check(&classes, "Branch", true);
        classes.remove("demo/One");
        check(&classes, "Branch", true);
    }

    #[test]
    #[ignore = "requires DECAF_FABRIC_API_JAR for Fabric API 0.168.0+26.3"]
    fn real_fabric_interface_proofs() {
        use std::io::Read;
        let file = std::fs::File::open(std::env::var_os("DECAF_FABRIC_API_JAR").unwrap()).unwrap();
        let mut api = zip::ZipArchive::new(file).unwrap();
        let mut host = StdHost::with_counted_history().with_environment_type("SERVER");
        for module in [
            "fabric-block-api-v1-3.1.2+0ae6f9115d",
            "fabric-data-attachment-api-v1-2.2.37+af2d4d095d",
        ] {
            let mut bytes = Vec::new();
            api.by_name(&format!("META-INF/jars/{module}.jar"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            host.link_jar(module, &NativeJar::from_bytes(&bytes).unwrap())
                .unwrap();
        }
        let mut primary = NativeJar::from_classes(std::iter::empty::<ClassFile>());
        host.make_linked_classes_dormant();
        crate::runtime::rehome_after_resolve(&mut primary, &mut host);
        let mut session = HostSession::new(primary, host, std::sync::Arc::new(Routes::default()));
        let ctx = session.enter();
        let rt = &ctx.runtime;
        let parent = "net/fabricmc/fabric/api/attachment/v1/AttachmentTarget";
        let child = "net/fabricmc/fabric/impl/attachment/AttachmentTargetImpl";
        assert!(rt.class(child).is_none() && rt.mixin_class(child).is_none());
        assert!(matches!(
            rt.class_assignable(parent, child, 0),
            crate::runtime::Assignable::Known(true)
        ));
        assert!(rt.mixin_adds_interface("net/minecraft/world/entity/Entity", parent));
        let mixin = rt
            .mixin_class("net/fabricmc/fabric/mixin/block/BlockMixin")
            .unwrap();
        ctx.prove_interface_initialization(mixin)
            .expect("FabricBlock has no initializer");
    }

    #[test]
    fn block_initializers_only_store_noncolliding_literals() {
        let cases = [
            ("Block", "@Unique private static int cache = 512;"),
            (
                "BlockBehaviour.BlockStateBase",
                "@Unique private int flags = -1;",
            ),
            ("StateHolder", "protected Object owner = null;"),
            ("StateHolder", "private Object[][] neighbors = null;"),
            ("StateHolder", "@Unique public Object owner = null;"),
            (
                "StateHolder",
                "private Object[][] neighbors; void replace(){ neighbors = null; }",
            ),
            ("Block", "private static int cache = 1;"),
            ("Block", "static { Counter.n = 5; }"),
            (
                "Block",
                "static { System.setProperty(\"unsafe\", \"true\"); }",
            ),
            ("Block", "static { new Helper(); }"),
            (
                "Block",
                "@Shadow static int[] shared; static { shared[0] = 1; }",
            ),
            ("Block", "static { if (true) throw null; }"),
            ("Block", "static { int zero = 0; int broken = 1 / zero; }"),
            (
                "Block",
                "static { Gone.call(); } static class Gone { static void call(){} }",
            ),
            (
                "Block",
                "static { net.minecraft.world.level.block.state.properties.BlockStateProperties.touch(); }",
            ),
            (
                "Block",
                "@Unique private static int cache; static { cache = Counter.n; }",
            ),
        ];
        let Some(classes) = probes(&cases) else {
            return;
        };
        for (i, (_, body)) in cases.iter().enumerate() {
            let mut session = selected_session(&classes, &[&format!("M{i}")]);
            assert_eq!(
                session.enter().runtime.selected_game_mixins().len(),
                1,
                "{body}"
            );
            assert_eq!(graph_count(&mut session), usize::from(i >= 2), "{body}");
        }
    }

    #[test]
    fn invisible_unique_does_not_protect_a_store() {
        let Some(classes) = javac_release(
            "21",
            "invisible-unique",
            &[
                (
                    "org/spongepowered/asm/mixin/Unique.java",
                    "package org.spongepowered.asm.mixin; public @interface Unique {}",
                ),
                (
                    "demo/Collision.java",
                    "package demo; class Collision { @org.spongepowered.asm.mixin.Unique private Object owner = null; }",
                ),
            ],
        ) else {
            return;
        };
        let file = ClassFile::parse(&classes["demo/Collision"]).unwrap();
        assert!(initializers::constant(&file, file.method("<init>", "()V").unwrap()).is_none());
    }

    fn install_selection(session: &mut HostSession, harmless: bool) {
        let mut selection = {
            let ctx = session.enter();
            crate::runtime::Selection::build(&ctx.runtime.selected_game_mixins(), Vec::new(), &|name| {
                ctx.runtime.mixin_class(name)
            })
        };
        let config: &[u8] = if harmless {
            br#"{"package":"demo"}"#
        } else {
            br#"{"package":"demo","plugin":"demo.Unreadable"}"#
        };
        selection.judge_graph(
            &crate::runtime::GraphPins::default(),
            &crate::runtime::GraphEvidence {
                configs: &[crate::runtime::MixinConfig::read("demo.mixins.json", config)],
                refmaps: &Default::default(),
                bytes: &|_| None,
                certain: &|_, _| true,
                names: None,
            },
        );
        session
            .host_mut()
            .install_game_mixins(crate::runtime::GameMixins::Selected(std::sync::Arc::new(selection)));
        session.follow_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
    }

    /// The default of a `new Block(properties)` under each kind of Mixin on `Block`: answered
    /// only where no selected handler can replace the one state its constructor registers.
    #[test]
    fn a_direct_blocks_default_follows_the_mixins_on_block() {
        #[derive(Debug, PartialEq)]
        enum Answer {
            Known,
            Unknown,
            NoGraph,
        }
        let plain = "net/minecraft/world/level/block/Block#07";
        let builder = "block/properties/3";
        for (body, want) in [
            (
                "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { Counter.bump(); }",
                Answer::Known,
            ),
            // Snow! Real Magic's shape: it returns for a state without `layers`, and the
            // only state of this block has no property.
            (
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState state, CallbackInfo ci) {\n\
                   if (state.hasProperty(Layers.LAYERS)) { this.defaultBlockState = null; }\n\
                 }",
                Answer::Known,
            ),
            // Without the guard the handler may store anything.
            (
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState state, CallbackInfo ci) { this.defaultBlockState = null; }",
                Answer::Unknown,
            ),
            (
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { this.defaultBlockState = null; }",
                Answer::Unknown,
            ),
            (
                "@org.spongepowered.asm.mixin.gen.Accessor(\"defaultBlockState\") public abstract void put(BlockState s);",
                Answer::Unknown,
            ),
            (
                "@org.spongepowered.asm.mixin.gen.Invoker(\"registerDefaultState\") public abstract void put(BlockState s);",
                Answer::Unknown,
            ),
            (
                "@Inject(method = \"defaultBlockState\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(CallbackInfo ci) { }",
                Answer::NoGraph,
            ),
            (
                "protected void createBlockStateDefinition(Object builder) {}",
                Answer::NoGraph,
            ),
        ] {
            let Some(mut session) = probe_session("Block", body) else {
                return;
            };
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let mut row = BuilderSettings::default();
            row.set_id(Some(Value::Ref(Some("demo:tiles".into()))));
            ctx.runtime
                .host
                .block_property_builders
                .insert(builder.into(), row.into());
            let hooks = ctx.block_hooks(&ctor, &[BEHAVIOUR.to_owned()]).unwrap();
            let counted = ctx.host().unknown_host_call_count();
            let object = Value::Host(HostRef::new(HostKind::JarObject, plain));
            let args = [Value::Ref(Some(builder.into()))];
            let Some(plan) = ctx.block_declaration(hooks, &ctor, &object, &args) else {
                assert_eq!(want, Answer::NoGraph, "{body}");
                continue;
            };
            let host = &mut ctx.runtime.host;
            assert!(plan.finish(host, &[]), "{body}");
            let get = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "defaultBlockState".into(),
                descriptor: format!("(){STATE_DESC}"),
            };
            let block = Value::Host(host.jvm_block_owners[plain].block.clone());
            let known = host.jvm_block_call(&get, &block, &[]).unwrap().is_some();
            let got = if known {
                Answer::Known
            } else {
                Answer::Unknown
            };
            assert_eq!(got, want, "{body}");
            // The constructor's own count stands, and the answer adds none.
            assert_eq!(host.unknown_host_call_count(), counted, "{body}");
        }
    }

    /// The default of `demo/{name}`, a mod's subclass of MultifaceSpreadeableBlock, right after the
    /// vanilla constructor. `None` when it is not known. Nothing asked here may count.
    fn multiface_default(
        session: &mut HostSession,
        name: &str,
    ) -> Option<std::collections::BTreeMap<String, String>> {
        use super::super::bases;
        let builder = "block/properties/3";
        let mut ctx = session.enter();
        let mut chain = vec!["demo/Star".to_owned()];
        if name != "Star" {
            chain.insert(0, format!("demo/{name}"));
        }
        chain.extend(chain_of(&[
            bases::MULTIFACE_SPREADEABLE,
            bases::MULTIFACE,
            BLOCK_CLASS,
            BEHAVIOUR,
        ]));
        let mut row = BuilderSettings::default();
        row.set_id(Some(Value::Ref(Some("demo:star".into()))));
        ctx.runtime
            .host
            .block_property_builders
            .insert(builder.into(), row.into());
        let ctor = block_ctor(bases::MULTIFACE_SPREADEABLE);
        let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
        let counted = ctx.host().unknown_host_call_count();
        let owner = format!("demo/{name}#07");
        let object = Value::Host(HostRef::new(HostKind::JarObject, owner.as_str()));
        let args = [Value::Ref(Some(builder.into()))];
        let plan = ctx.block_declaration(hooks, &ctor, &object, &args)?;
        let values: Vec<_> = plan
            .fields()
            .iter()
            .map(|source| match source {
                PropertySource::Captured(value) => value.clone(),
                _ => panic!("not the game's own property"),
            })
            .collect();
        let host = &mut ctx.runtime.host;
        assert!(plan.finish(host, &values));
        let get = MethodRef {
            owner: bases::MULTIFACE_SPREADEABLE.into(),
            name: "defaultBlockState".into(),
            descriptor: format!("(){STATE_DESC}"),
        };
        let block = Value::Host(host.jvm_block_owners[&owner].block.clone());
        let answer = host.jvm_block_call(&get, &block, &[]).unwrap();
        assert_eq!(host.unknown_host_call_count(), counted);
        let Value::Host(state) = answer? else {
            panic!("typed state")
        };
        Some(host.block_states[state.key()].1.clone())
    }

    /// A mod's MultifaceSpreadeableBlock starts with every face off and dry, unless a class of
    /// its own or a Mixin may change what MultifaceBlock's constructor adds or registers.
    #[test]
    fn a_multiface_subclass_starts_with_every_face_off() {
        const FACES: &str = "net.minecraft.world.level.block.MultifaceBlock";
        const SPREADS: &str = "net.minecraft.world.level.block.MultifaceSpreadeableBlock";
        const PIPE: &str = "net.minecraft.world.level.block.PipeBlock";
        for (target, body, known) in [
            (
                FACES,
                "@Inject(method = \"canBeReplaced\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { ci.hashCode(); }",
                true,
            ),
            (
                FACES,
                "@Inject(method = \"isFaceSupported\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(CallbackInfo ci) { }",
                false,
            ),
            (
                FACES,
                "@Inject(method = \"getDefaultMultifaceState\", at = @At(\"RETURN\"), cancellable = true)\n\
                 private static void h(CallbackInfo ci) { }",
                false,
            ),
            (
                FACES,
                "@Inject(method = \"getFaceProperty\", at = @At(\"RETURN\"), cancellable = true)\n\
                 private static void h(CallbackInfo ci) { }",
                false,
            ),
            // Merged into the class between, it overrides MultifaceBlock's.
            (
                SPREADS,
                "protected boolean isFaceSupported(net.minecraft.core.Direction d) { return false; }",
                false,
            ),
            (FACES, "private static Object WATERLOGGED;", false),
            // The six face properties are PipeBlock's, which is not in the chain.
            (
                PIPE,
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
                 private static void h(CallbackInfo ci) { }",
                false,
            ),
            // Snow! Real Magic's shape: no state here has `layers`.
            (
                "Block",
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState state, CallbackInfo ci) {\n\
                   if (state.hasProperty(Layers.LAYERS)) { this.defaultBlockState = null; }\n\
                 }",
                true,
            ),
            (
                "Block",
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState state, CallbackInfo ci) { this.defaultBlockState = null; }",
                false,
            ),
        ] {
            let Some(mut session) = linked_session(target, "", body) else {
                return;
            };
            let default = multiface_default(&mut session, "Star");
            assert_eq!(default.is_some(), known, "{target} {body}");
            if let Some(row) = default {
                assert_eq!(row.len(), 7, "{body}");
                assert!(row.values().all(|value| value == "false"), "{row:?}");
                // Both run inside the vanilla constructor, on the mod's own class.
                for name in ["Floor", "Shaped"] {
                    assert_eq!(multiface_default(&mut session, name), None, "{name}");
                }
            }
        }
    }

    /// A Mixin on `BlockState` alone leaves the graph unknown. A plain `Block` then still keeps
    /// the settings it copied, and nothing else: the constructor stays counted once, and no
    /// state is answered or declared.
    #[test]
    fn a_plain_block_keeps_its_settings_without_a_state_graph() {
        const DEFINE: &str = "protected void createBlockStateDefinition(Object builder) {}";
        let cases = [
            (
                "BlockState",
                "public boolean hasProperty(net.minecraft.world.level.block.state.properties.Property<?> p) { return true; }",
            ),
            (
                "Block",
                "@Inject(method=\"playerDestroy\", at=@At(\"HEAD\")) private void broken(CallbackInfo ci) {}",
            ),
            // The block's settings stand, but not the color its states copy.
            (
                "targets=\"net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase\", value=BlockState",
                "@Inject(method=\"getMapColor\", at=@At(\"HEAD\")) private void read(CallbackInfo ci) {}",
            ),
            (
                "Block",
                "@Inject(method=\"<init>\", at=@At(\"TAIL\")) private void made(CallbackInfo ci) {}",
            ),
            (
                "BlockBehaviour",
                "@Inject(method=\"<init>\", at=@At(\"TAIL\")) private void made(CallbackInfo ci) {}",
            ),
            ("Block", DEFINE),
            ("Block", "public float getFriction() { return 1; }"),
            (
                "BlockBehaviour",
                "@Shadow @Mutable protected float friction;",
            ),
            (
                "BlockBehaviour",
                "@Inject(method=\"properties\", at=@At(\"HEAD\")) private void read(CallbackInfo ci) {}",
            ),
            (
                "targets=\"net.minecraft.world.level.block.state.StateDefinition$Builder\", value=BlockState",
                "public void create() {}",
            ),
            ("StateDefinition", "public void any() {}"),
        ];
        let Some(classes) = probes(&cases) else {
            return;
        };
        let ctor = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        };
        let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
        let plain = "net/minecraft/world/level/block/Block#07";
        let builder = [Value::Ref(Some("block/properties/3".into()))];
        let unnamed = [Value::Ref(Some("block/properties/4".into()))];
        for i in 0..cases.len() {
            let name = format!("M{i}");
            let mut session =
                selected_session(&classes, &["M0", name.as_str()][..1 + usize::from(i > 0)]);
            for launch in [false, true] {
                if launch {
                    install_selection(&mut session, true);
                }
                let mut ctx = session.enter();
                let host = &mut ctx.runtime.host;
                for args in [&builder, &unnamed] {
                    let key = expect_ref(&args[0]).unwrap().to_owned();
                    host.block_property_builders.entry(key).or_default();
                }
                let row = host.block_property_builders.get_mut("block/properties/3");
                let row = std::sync::Arc::make_mut(row.unwrap());
                row.set_id(Some(Value::Ref(Some("demo:metal".into()))));
                assert!(row.insert("destroyTime".into(), "5.0".into()));
                row.set_map_color(Some(13));

                let before = ctx.host().unknown_host_call_count();
                let hooks = ctx.block_hooks(&ctor, &[BEHAVIOUR.to_owned()]).unwrap();
                assert!(hooks.graph, "{i}");
                // Not a plain Block, not a JVM object, no id, and no graph hook at all.
                for (key, args) in [
                    ("demo/ModBlock#08", &builder),
                    ("net/minecraft/world/level/block/Block#7", &builder),
                    (plain, &unnamed),
                ] {
                    assert!(!ctx.retain_plain_block(&hooks, &ctor, &object(key), args));
                }
                let known = BlockHooks::default();
                assert!(!ctx.retain_plain_block(&known, &ctor, &object(plain), &builder));

                let kept = ctx.retain_plain_block(&hooks, &ctor, &object(plain), &builder);
                assert_eq!(kept, launch && i < 3, "launch={launch} {}", cases[i].1);
                assert_eq!(ctx.host().unknown_host_call_count(), before + 1);

                let block = object(plain);
                let host = &mut ctx.runtime.host;
                let declared = host.inferred_declaration("minecraft:block", &block);
                assert_eq!(declared.is_some(), kept);
                let Some(RegistryDeclaration::Block { properties, .. }) = &declared else {
                    continue;
                };
                assert_eq!(properties["hardness"], "5.0");
                let color = properties.get("map_color").map(String::as_str);
                assert_eq!(color, (i < 2).then_some("13"), "{}", cases[i].1);
                assert!(!properties.keys().any(|key| key.contains("state")));
                assert!(host.has_unknown_block_state_definition(plain));
                let state = MethodRef {
                    owner: BLOCK_CLASS.into(),
                    name: "defaultBlockState".into(),
                    descriptor: format!("(){STATE_DESC}"),
                };
                assert_eq!(host.jvm_block_call(&state, &block, &[]).unwrap(), None);

                // The item built with it names it, with no omission counted.
                let item = object("net/minecraft/world/item/BlockItem#09");
                host.note_block_item("net/minecraft/world/item/BlockItem#09", &block);
                host.inferred_declarations
                    .insert("minecraft:item/demo:metal".into());
                for (registry, value, declaration) in [
                    ("minecraft:block", block, declared),
                    (
                        "minecraft:item",
                        item,
                        Some(RegistryDeclaration::Item {
                            template: INFERRED_ITEM_TEMPLATE.to_owned(),
                            properties: BTreeMap::new(),
                        }),
                    ),
                ] {
                    host.registrations.push(RegistryEntry {
                        registry: registry.into(),
                        id: "demo:metal".into(),
                        value,
                        declaration,
                    });
                }
                let counted = host.unknown_host_call_count();
                NativeJar::default().link_block_items(host);
                assert_eq!(host.unknown_host_call_count(), counted);
                let Some(RegistryDeclaration::Item { properties, .. }) =
                    &host.registrations[1].declaration
                else {
                    panic!("item declaration")
                };
                assert_eq!(properties["block"], "demo:metal");
            }
        }
    }

    #[test]
    fn direction_initializers_require_pure_getters_on_the_actual_vector() {
        let direction = "net.minecraft.core.Direction";
        let vec = "net.minecraft.core.Vec3i";
        let cache = r#"private int offsetX;
            @Inject(method="<init>", at=@At("RETURN"))
            private void reinit(String s, int i, int x, int y, int z, String n,
            net.minecraft.core.Direction.AxisDirection ad, net.minecraft.core.Direction.Axis a,
            net.minecraft.core.Vec3i v, CallbackInfo ci) { offsetX = v.getX(); }"#;
        let null = cache.replace("v.getX()", "((net.minecraft.core.Vec3i)null).getX()");
        let collision = cache.replace("offsetX", "data3d");
        let read = cache.replace(
            "offsetX =",
            "Object o = net.minecraft.core.Direction.Plane.HORIZONTAL; offsetX =",
        );
        let throwing = cache.replace("offsetX =", "if (true) throw null; offsetX =");
        let cases = [
            (direction, cache),
            (direction, &null),
            (direction, &collision),
            (direction, &read),
            (direction, &throwing),
            (direction, "private static Object $values(){return null;}"),
            (
                direction,
                "@Inject(method=\"$values\", at=@At(\"RETURN\")) private static void extend(CallbackInfo ci){}",
            ),
            (direction, "static { Counter.n++; }"),
            (direction, "{ if(true) throw null; }"),
            (direction, "static { if(true) throw null; }"),
            (direction, "private int data3d = 2;"),
            (direction, "@Unique public int data3d = 2;"),
            (direction, "@Unique private int seen = -1;"),
            (vec, "public int getX(){throw null;}"),
            (
                vec,
                "@Inject(method=\"getX\", at=@At(\"HEAD\")) private void h(CallbackInfo ci){throw null;}",
            ),
        ];
        let Some(classes) = probes(&cases) else {
            return;
        };
        for (i, (target, body)) in cases.iter().enumerate() {
            let name = format!("M{i}");
            let mut names = vec![name.as_str()];
            if *target == vec {
                names.push("M0");
            }
            let mixed = i != 0 && i != 12;
            for launch in [false, true] {
                let mut session = selected_session(&classes, &names);
                if launch {
                    install_selection(&mut session, true);
                }
                let ctx = session.enter();
                assert_eq!(
                    ctx.mixed_sources()(PROPERTIES),
                    mixed,
                    "launch={launch} {body}"
                );
                if launch {
                    assert_eq!(
                        ctx.host().game_class_statics_exact(PROPERTIES),
                        !mixed,
                        "{body}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_block_proof_checks_plugins_even_on_an_empty_mixin() {
        let cases = [
            ("Block", ""),
            ("BlockBehaviour", ""),
            ("net.minecraft.core.TypedInstance", ""),
            ("net.minecraft.world.level.block.Blocks", ""),
            ("BlockBehaviour.Properties", ""),
            ("net.minecraft.core.Direction", ""),
            (
                "net.minecraft.world.level.block.state.properties.BlockStateProperties",
                "",
            ),
            ("net.minecraft.world.level.block.FenceBlock", ""),
        ];
        let Some(classes) = probes(&cases) else {
            return;
        };
        for (i, (target, _)) in cases.iter().enumerate() {
            for harmless in [true, false] {
                let mut session = selected_session(&classes, &[&format!("M{i}")]);
                install_selection(&mut session, harmless);
                if i <= 2 {
                    assert_eq!(
                        graph_count(&mut session),
                        usize::from(!harmless),
                        "{target}"
                    );
                }
                let ctx = session.enter();
                if matches!(i, 0 | 1 | 3 | 4) {
                    assert_eq!(answers_hooked(&ctx)[1], !harmless, "{target}");
                }
                if i == 4 {
                    assert_eq!(
                        ctx.host().game_method_exact(
                            BLOCK_PROPERTIES,
                            "air",
                            &format!("(){BLOCK_PROPERTIES_DESC}")
                        ),
                        harmless
                    );
                }
                if i >= 5 {
                    let source = if i == 7 { FENCE } else { PROPERTIES };
                    assert_eq!(ctx.mixed_sources()(source), !harmless, "{target}");
                    assert_eq!(
                        ctx.host().game_class_statics_exact(source),
                        harmless,
                        "{target}"
                    );
                }
            }
        }
    }

    /// Run with DECAF_BLOCK_CACHE_JARS pointing at the 26.3 pack. Use just the
    /// audited classes and a plain config, isolating these proofs from plugin
    /// selection and other mods. Changing even a SourceFile byte loses a pin.
    #[test]
    #[ignore = "requires the 26.3 Lithium and C2ME jars"]
    fn real_block_cache_initializers() {
        use std::io::{Cursor, Read};
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let entry = |bytes: &[u8], name: &str| {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let mut out = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut out).unwrap();
            out
        };
        let lithium = std::fs::read(root.join("lithium-fabric-0.26.5+mc26.3.jar")).unwrap();
        let c2me = entry(
            &std::fs::read(root.join("c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar")).unwrap(),
            "META-INF/jars/c2me-fabric-opts-worldgen-vanilla-mc26.3-0.4.2-alpha.0.126.jar",
        );
        let cache = "net/caffeinemc/mods/lithium/common/util/collections/Object2BooleanCacheTable";
        let node = format!("{cache}$Node");
        let block = "shapes/blockstate_cache/BlockMixin";
        for (jar, pkg, names, helpers) in [
            (
                &lithium,
                "net/caffeinemc/mods/lithium/mixin",
                vec![
                    block,
                    "math/fast_blockpos/DirectionMixin",
                    "math/fast_util/DirectionMixin",
                    "util/block_tracking/BlockStateBaseMixin",
                ],
                vec![cache, node.as_str()],
            ),
            (
                &c2me,
                "com/ishland/c2me/opts/worldgen/vanilla/mixin",
                vec!["tlcache/MixinBlock"],
                vec!["com/ishland/c2me/opts/worldgen/vanilla/mixin/tlcache/MixinBlock$1"],
            ),
        ] {
            let config = serde_json::json!({
                "package": pkg.replace('/', "."),
                "mixins": names.iter().map(|n| n.replace('/', ".")).collect::<Vec<_>>()
            })
            .to_string();
            let mut classes = std::collections::BTreeMap::new();
            for name in names
                .iter()
                .map(|n| format!("{pkg}/{n}"))
                .chain(helpers.iter().map(|s| s.to_string()))
            {
                classes.insert(name.clone(), entry(jar, &format!("{name}.class")));
            }
            let session = |cs: &std::collections::BTreeMap<String, Vec<u8>>| {
                session_linking(&classes_jar(cs, &config), StdHost::with_counted_history())
            };
            if names[0] == block {
                // The reduced Lithium fixture must supply BlockStateBaseMixin's
                // actual interface. Without its definition initialization is unknown.
                assert_eq!(graph_count(&mut session(&classes)), 1);
                let flags = "net/caffeinemc/mods/lithium/common/block/BlockStateFlagHolder";
                classes.insert(flags.into(), entry(jar, &format!("{flags}.class")));
            }
            let mut actual = session(&classes);
            {
                let ctx = actual.enter();
                assert_eq!(ctx.runtime.selected_mixins_targeting(BLOCK_CLASS).len(), 1);
                if names[0] == block {
                    assert_eq!(
                        ctx.runtime
                            .selected_mixins_targeting("net/minecraft/core/Direction")
                            .len(),
                        2
                    );
                    assert_eq!(ctx.runtime.selected_mixins_targeting(STATE_BASE).len(), 1);
                    assert!(!ctx.mixed_sources()(PROPERTIES));
                }
            }
            assert_eq!(graph_count(&mut actual), 0, "{pkg}");
            for class in std::iter::once(format!("{pkg}/{}", names[0]))
                .chain(helpers.iter().map(|s| s.to_string()))
            {
                let mut changed = classes.clone();
                let bytes = changed.get_mut(&class).unwrap();
                let i = bytes.windows(5).position(|w| w == b".java").unwrap();
                bytes[i + 1] = b'J';
                assert_eq!(graph_count(&mut session(&changed)), 1, "{class}");
            }
        }
    }

    /// A constructor's default writes are counted apart from its verdict, once for each call its
    /// chain makes. A changed graph counts the constructor itself, and nothing more.
    #[test]
    fn verified_block_default_writes_count_apart_from_the_verdict() {
        for (body, graph) in [
            (
                "@Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState s, CallbackInfo ci) { Counter.bump(); }",
                false,
            ),
            (
                "@Inject(method = \"<init>\", at = @At(\"RETURN\"))\n\
                 private void h(CallbackInfo ci) throws Exception { Helper.poke(this); }",
                true,
            ),
        ] {
            let Some(mut session) = probe_session("Block", body) else {
                return;
            };
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: FENCE.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let bases = [BLOCK_CLASS.to_owned(), BEHAVIOUR.to_owned()];
            let hooks = ctx.constructor_hooks(&ctor, &bases).unwrap();
            assert_eq!(hooks.graph, graph, "{body}");
            assert_eq!(
                ctx.host().unknown_host_call_count(),
                usize::from(graph),
                "{body}"
            );
            ctx.count_default_writes(&ctor, &hooks).unwrap();
            let owed = if graph {
                1
            } else {
                hooks.intercepted_calls(&ctor)
            };
            assert!(graph || owed > 1);
            assert_eq!(ctx.host().unknown_host_call_count(), owed, "{body}");
        }
    }

    #[test]
    fn verified_block_hooks_read_linked_mixins_decaf_cannot_run() {
        // A selected linked Mixin with a non-Object superclass and a written
        // added field: Decaf's own index leaves it out (it cannot run its
        // initializer), real Mixin weaves it. The proof still reads it.
        let Some(mut session) = linked_session(
            "Block",
            " extends BlockBehaviour",
            "private int extra = 5;\n\
             @Inject(method = \"registerDefaultState\", at = @At(\"HEAD\"))\n\
             private void h(BlockState s, CallbackInfo ci) throws Exception { Helper.poke(this); }",
        ) else {
            return;
        };
        let mut ctx = session.enter();
        assert!(ctx.runtime.mixins_targeting(BLOCK_CLASS).is_empty());
        assert_eq!(
            ctx.runtime.selected_mixins_targeting(BLOCK_CLASS),
            ["demo/Probe".to_owned()]
        );
        let ctor = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        };
        assert!(ctx.block_hooks(&ctor, &[]).unwrap().graph);
    }

    #[test]
    fn verified_block_property_sources_read_the_runtime_mixin_selection() {
        // The configured CLI launch leaves the pack map empty; only the
        // runtime's selection names a Mixin on a property source class.
        let properties = "net.minecraft.world.level.block.state.properties.BlockStateProperties";
        // A duck Mixin (methods only) keeps the declared statics.
        let Some(mut duck) = probe_session(properties, "public boolean sticky() { return true; }")
        else {
            return;
        };
        {
            let ctx = duck.enter();
            assert!(ctx.runtime.has_mixin_for_target(PROPERTIES));
            assert!(!ctx.mixed_sources()(PROPERTIES));
        }
        // A handler on the lambda its <clinit> passes to EnumProperty.create
        // for FACING_HOPPER (javap; the pinned reach) may not.
        let mut lambda = probe_session(
            properties,
            "@Inject(method = \"lambda$static$0\", at = @At(\"HEAD\"), cancellable = true)\n\
             private static void h(Object d, CallbackInfo ci) { }",
        )
        .unwrap();
        {
            let ctx = lambda.enter();
            assert!(ctx.mixed_sources()(PROPERTIES));
        }
        // A handler in its static initializer may not.
        let mut session = probe_session(
            properties,
            "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
             private static void h(CallbackInfo ci) { }",
        )
        .unwrap();
        let ctx = session.enter();
        assert!(ctx.runtime.host.pack_mixin_configs(PROPERTIES).is_empty());
        let mixed = ctx.mixed_sources();
        assert!(mixed(PROPERTIES));
        assert!(!mixed(super::bases::DOOR));
        let facing = MethodRef {
            owner: super::bases::DOOR.into(),
            name: "FACING".into(),
            descriptor: "Lnet/minecraft/world/level/block/state/properties/EnumProperty;".into(),
        };
        let host: &StdHost = &*ctx.runtime.host;
        assert_eq!(
            super::bases::alias(host, &|_: &str| false, &facing),
            Some(Value::Host(HostRef::new(
                HostKind::BlockStateProperty,
                "HORIZONTAL_FACING"
            )))
        );
        assert_eq!(super::bases::alias(host, &mixed, &facing), None);
        let chain = super::bases::base(super::bases::CHAIN).unwrap();
        assert!(super::bases::fields(host, &|_: &str| false, chain).is_some());
        assert!(super::bases::fields(host, &mixed, chain).is_none());
    }

    #[test]
    fn verified_block_hooks_read_selected_handler_bodies() {
        // A gameplay handler that stores the final field through a mutable
        // shadow, or only declares one, can replace the definition later.
        for body in [
            "@Shadow @Mutable @Final protected StateDefinition<Block, BlockState> stateDefinition;\n\
             @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { this.stateDefinition = null; }",
            "@Shadow @Mutable @Final protected StateDefinition<Block, BlockState> stateDefinition;\n\
             @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { }",
        ] {
            let Some((hooks, counted)) = hooks_for(body) else {
                return;
            };
            assert!(hooks.graph, "{body}");
            assert_eq!(counted, 1);
        }
        // A handler during construction (registerDefaultState runs at 61,
        // after the store at 47) must be fully known: reflection is not.
        let Some((hooks, _)) = hooks_for(
            "@Inject(method = \"registerDefaultState\", at = @At(\"HEAD\"))\n\
             private void h(BlockState s, CallbackInfo ci) throws Exception { Helper.poke(this); }",
        ) else {
            return;
        };
        assert!(hooks.graph);
        // The same reflection on a gameplay method runs only when that method
        // does: not a definition hook, but it may replace the default then
        // (review R-P2-1), so default reads count.
        let (hooks, counted) = hooks_for(
            "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) throws Exception { Helper.poke(this); }",
        )
        .unwrap();
        assert!(!hooks.graph && hooks.register);
        assert_eq!(counted, 1);
        // A known gameplay body does not.
        let (hooks, counted) = hooks_for(
            "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { Counter.bump(); }",
        )
        .unwrap();
        assert!(!hooks.graph && !hooks.register);
        assert_eq!(counted, 0);
        // A known construction handler only counts the intercepted write.
        let (hooks, counted) = hooks_for(
            "@Inject(method = \"registerDefaultState\", at = @At(\"HEAD\"))\n\
             private void h(BlockState s, CallbackInfo ci) { Counter.bump(); }",
        )
        .unwrap();
        assert!(!hooks.graph && hooks.register && !hooks.guarded_unknown);
        assert_eq!(hooks.conditional_property, None);
        assert_eq!(counted, 1);
    }

    #[test]
    fn verified_block_hooks_defer_a_guarded_unknown_body_to_the_owner() {
        // The guard returns for a state without "layers"; past it the body is
        // reflective. Only owners with a "layers" property must refuse.
        let Some((hooks, counted)) = hooks_for(
            "@Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
             private void h(BlockState state, CallbackInfo ci) throws Exception {\n\
               if (state.hasProperty(Layers.LAYERS)) { Helper.poke(this); }\n\
             }",
        ) else {
            return;
        };
        assert!(!hooks.graph && hooks.register);
        assert_eq!(hooks.conditional_property.as_deref(), Some("layers"));
        assert!(hooks.guarded_unknown);
        assert_eq!(counted, 1);
        // A known body past the same guard needs no deferral.
        let (hooks, _) = hooks_for(
            "@Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
             private void h(BlockState state, CallbackInfo ci) {\n\
               if (state.hasProperty(Layers.LAYERS)) { Counter.bump(); }\n\
             }",
        )
        .unwrap();
        assert!(!hooks.graph && !hooks.guarded_unknown);
        assert_eq!(hooks.conditional_property.as_deref(), Some("layers"));
    }

    const WALL: &str = super::super::bases::WALL;
    const WALL_SHAPES: &str = "org/embeddedt/modernfix/common/mixin/perf/deduplicate_wall_shapes";

    /// Whether the one Mixin `classes` holds is taken for the reviewed wall shape cache, hooks
    /// a wall's graph and hides its statics.
    fn wall_verdict(classes: &std::collections::BTreeMap<String, Vec<u8>>) -> (bool, bool, bool) {
        let config = serde_json::json!({
            "package": WALL_SHAPES.replace('/', "."), "mixins": ["WallBlockMixin"]
        });
        let mut session = session_linking(
            &classes_jar(classes, &config.to_string()),
            StdHost::with_counted_history(),
        );
        let mut ctx = session.enter();
        assert_eq!(ctx.runtime.selected_mixins_targeting(WALL).len(), 1);
        let ctor = MethodRef {
            owner: WALL.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        };
        let bases = [BLOCK_CLASS.to_owned(), BEHAVIOUR.to_owned()];
        let hooks = ctx.block_hooks(&ctor, &bases).unwrap();
        (
            ctx.wall_shape_cache(WALL, &format!("{WALL_SHAPES}/WallBlockMixin")),
            hooks.graph,
            ctx.mixed_sources()(WALL),
        )
    }

    /// The name of ModernFix's class proves nothing: other bytes are judged as any Mixin.
    #[test]
    fn a_look_alike_of_the_wall_shape_cache_is_judged() {
        let source = format!(
            "package {};\n\
             import org.spongepowered.asm.mixin.*;\n\
             @Mixin(net.minecraft.world.level.block.WallBlock.class)\n\
             public class WallBlockMixin {{\n\
               @Unique private static final java.util.Map<Object, Object> CACHE = new java.util.concurrent.ConcurrentHashMap<>();\n\
             }}\n",
            WALL_SHAPES.replace('/', ".")
        );
        let path = format!("{WALL_SHAPES}/WallBlockMixin.java");
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.extend_from_slice(ANSWER_STUBS);
        sources.push((
            "net/minecraft/world/level/block/WallBlock.java",
            "package net.minecraft.world.level.block; public class WallBlock extends Block {}",
        ));
        sources.push((&path, &source));
        let Some(mut classes) = javac_release("21", "block-wall-shapes", &sources) else {
            return;
        };
        classes.retain(|name, _| name.starts_with(WALL_SHAPES));
        let (cache, graph, _) = wall_verdict(&classes);
        assert!(!cache && graph);
    }

    /// The real class is admitted, and one changed SourceFile byte loses the pin.
    /// `DECAF_BLOCK_CACHE_JARS` is the folder of the jars, as for the block caches.
    #[test]
    #[ignore = "requires the 26.3 ModernFix jar"]
    fn real_wall_shape_cache() {
        use std::io::Read as _;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let jar = std::fs::File::open(root.join("modernfix-5.27.21-build.1.jar")).unwrap();
        let name = format!("{WALL_SHAPES}/WallBlockMixin");
        let mut bytes = Vec::new();
        zip::ZipArchive::new(jar)
            .unwrap()
            .by_name(&format!("{name}.class"))
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        let mut classes = std::collections::BTreeMap::from([(name.clone(), bytes)]);
        assert_eq!(wall_verdict(&classes), (true, false, false));
        let bytes = classes.get_mut(&name).unwrap();
        let i = bytes.windows(5).position(|w| w == b".java").unwrap();
        bytes[i + 1] = b'J';
        assert_eq!(wall_verdict(&classes), (false, true, true));
    }

    #[test]
    fn verified_block_counts_pinned_base_constructor_defaults() {
        let hooks = BlockHooks {
            register: true,
            ..Default::default()
        };
        for (base, descriptor, count) in [
            (super::super::bases::CHAIN, BLOCK_INIT.descriptor, 3),
            (super::super::bases::DOOR, super::super::bases::DOOR_CTOR, 2),
            (
                super::super::bases::SHULKER,
                super::super::bases::DYED_CTOR,
                2,
            ),
            (super::super::bases::BED, super::super::bases::DYED_CTOR, 2),
            (
                super::super::bases::STAINED_GLASS,
                super::super::bases::DYED_CTOR,
                1,
            ),
            (super::super::bases::SLAB, BLOCK_INIT.descriptor, 2),
            (super::super::bases::WALL, BLOCK_INIT.descriptor, 2),
            (
                super::super::bases::STAIR,
                super::super::bases::STAIR_CTOR,
                2,
            ),
            (super::super::bases::DOUBLE_PLANT, BLOCK_INIT.descriptor, 2),
            (super::super::bases::VEGETATION, BLOCK_INIT.descriptor, 1),
            (super::super::bases::LANTERN, BLOCK_INIT.descriptor, 2),
            (super::super::bases::BEEHIVE, BLOCK_INIT.descriptor, 2),
            (super::super::bases::MULTIFACE, BLOCK_INIT.descriptor, 2),
            (
                super::super::bases::MULTIFACE_SPREADEABLE,
                BLOCK_INIT.descriptor,
                2,
            ),
        ] {
            let ctor = MethodRef {
                owner: base.into(),
                name: "<init>".into(),
                descriptor: descriptor.into(),
            };
            assert_eq!(hooks.intercepted_calls(&ctor), count, "{base}");
        }
    }

    /// Review (w1220-p3): DoorBlock.FACING is HorizontalDirectionalBlock's and
    /// ShulkerBoxBlock.FACING is DirectionalBlock's (their `<clinit>`s copy
    /// them, javap 26.3). Neither class is in the receiver's superclass chain,
    /// so `block_hooks` never reads its Mixins: only `bases::fields` can.
    #[test]
    fn review_p3_base_fields_read_their_alias_source_classes() {
        for (source, base) in [
            (
                "net.minecraft.world.level.block.HorizontalDirectionalBlock",
                super::super::bases::DOOR,
            ),
            (
                "net.minecraft.world.level.block.HorizontalDirectionalBlock",
                super::super::bases::BEEHIVE,
            ),
            (
                "net.minecraft.world.level.block.HorizontalDirectionalBlock",
                super::super::bases::BED,
            ),
            (
                "net.minecraft.world.level.block.AbstractBedBlock",
                super::super::bases::BED,
            ),
            (
                "net.minecraft.world.level.block.DirectionalBlock",
                super::super::bases::SHULKER,
            ),
        ] {
            let Some(mut session) = probe_session(
                source,
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
                 private static void h(CallbackInfo ci) { }",
            ) else {
                return;
            };
            let ctx = session.enter();
            let mixed = ctx.mixed_sources();
            assert!(mixed(source.replace('.', "/").as_str()), "{source}");
            let host: &StdHost = &*ctx.runtime.host;
            let base = super::super::bases::base(base).unwrap();
            assert!(
                super::super::bases::fields(host, &|_: &str| false, base).is_some(),
                "{}",
                base.class
            );
            assert!(
                super::super::bases::fields(host, &mixed, base).is_none(),
                "{} takes its FACING through {source}, whose <clinit> a selected handler runs in",
                base.class
            );
        }
    }

    /// farmersdelight's `RopeFenceConnectionMixin` handles
    /// `FenceBlock.connectsTo`. FenceBlock has no `<clinit>` and no static of
    /// its own (javap 26.3), so its five property fields are still the ones
    /// it inherits; a Mixin that adds a `NORTH` shadows one.
    #[test]
    fn a_gameplay_mixin_keeps_the_inherited_fence_properties() {
        for (body, kept) in [
            (
                "@Inject(method = \"connectsTo\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { }",
                true,
            ),
            ("private static Object NORTH;", false),
        ] {
            let Some(mut session) =
                probe_session("net.minecraft.world.level.block.FenceBlock", body)
            else {
                return;
            };
            let ctx = session.enter();
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed("net/minecraft/world/level/block/FenceBlock"), kept);
            assert_eq!(
                super::super::inherited_fence(&*ctx.runtime.host, &mixed).is_some(),
                kept
            );
        }
    }

    /// Subtle Effects and BCLib hook `BeehiveBlock.useItemOn`. No such code can store a
    /// `static final`, so a beehive keeps its definition under it, in a settled selection only.
    /// A Mixin that may change a static, the definition or the constructor leaves none.
    #[test]
    fn a_use_hook_keeps_a_beehives_definition() {
        use super::super::bases;
        const BUILDER: &str = "block/properties/3";
        const USE: &str = "@Inject(method = \"useItemOn\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) ";
        // The class-wide rule refuses any Mixin here: nobody pinned what the `<clinit>` runs.
        let reads = format!(
            "{USE}{{ Counter.bump(); Object o = net.minecraft.world.level.block.BeehiveBlock.HONEY_LEVEL; }}"
        );
        for (body, settled, harmless, kept) in [
            (format!("{USE}{{ }}"), true, true, true),
            (reads.clone(), true, true, true),
            (reads.clone(), true, false, false),
            (reads, false, true, false),
            (
                "@Shadow @Mutable @Final public static net.minecraft.world.level.block.state.properties.IntegerProperty HONEY_LEVEL;".to_owned(),
                true,
                true,
                false,
            ),
            ("private static Object EXTRA;".to_owned(), true, true, false),
            (
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
                 private static void h(CallbackInfo ci) { }"
                    .to_owned(),
                true,
                true,
                false,
            ),
            (
                "protected void createBlockStateDefinition(Object builder) {}".to_owned(),
                true,
                true,
                false,
            ),
        ] {
            let target = "net.minecraft.world.level.block.BeehiveBlock";
            let Some(mut session) = linked_session(target, "", &body) else {
                return;
            };
            if settled {
                install_selection(&mut session, harmless);
            }
            let mut ctx = session.enter();
            let mut row = BuilderSettings::default();
            row.set_id(Some(Value::Ref(Some("demo:hive".into()))));
            ctx.runtime
                .host
                .block_property_builders
                .insert(BUILDER.into(), row.into());
            let ctor = MethodRef {
                owner: bases::BEEHIVE.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let chain = [ENTITY_BASE, BLOCK_CLASS, BEHAVIOUR].map(str::to_owned);
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            let object = Value::Host(HostRef::new(
                HostKind::JarObject,
                format!("{}#07", bases::BEEHIVE),
            ));
            let plan = ctx.block_declaration(
                hooks,
                &ctor,
                &object,
                &[Value::Ref(Some(BUILDER.into()))],
            );
            assert_eq!(plan.is_some(), kept, "{body} {settled} {harmless}");
        }
    }

    /// A gameplay handler on AbstractBedBlock hooks no bed constructor. An
    /// unpinned one keeps the bed statics under the shared rule only: if its
    /// closure reads `PART` and stores into an array, it still mixes them.
    #[test]
    fn verified_block_bed_mixins_are_judged_by_the_shared_statics_rule() {
        use super::super::bases;
        const HANDLER: &str = "@Inject(method = \"setPlacedBy\", at = @At(\"TAIL\"))\n\
             private void h(CallbackInfo ci) ";
        const READ: &str = "net.minecraft.world.level.block.AbstractBedBlock.PART.hashCode();";
        for (body, kept) in [
            (format!("{HANDLER}{{ }}"), true),
            (format!("{HANDLER}{{ {READ} }}"), true),
            (
                format!("{HANDLER}{{ Object[] a = new Object[1]; a[0] = ci; {READ} }}"),
                false,
            ),
            ("private static Object PART;".to_owned(), false),
        ] {
            let target = "net.minecraft.world.level.block.AbstractBedBlock";
            let Some(mut session) = linked_session(target, "", &body) else {
                return;
            };
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: bases::BED.into(),
                name: "<init>".into(),
                descriptor: bases::DYED_CTOR.into(),
            };
            let chain = [
                bases::ABSTRACT_BED.to_owned(),
                "net/minecraft/world/level/block/HorizontalDirectionalBlock".to_owned(),
                BLOCK_CLASS.to_owned(),
            ];
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            assert!(!hooks.graph && !hooks.register, "{body}");
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed(bases::ABSTRACT_BED), kept, "{body}");
            let base = bases::base(bases::BED).unwrap();
            assert_eq!(
                bases::fields(&*ctx.runtime.host, &mixed, base).is_some(),
                kept,
                "{body}"
            );
        }
    }

    /// Run with DECAF_BLOCK_CACHE_JARS pointing at the 26.3 pack. The real
    /// Mixins wover and XaeroPlus weave into AbstractBedBlock leave a bed's
    /// definition and default the game's. Other bytes in a class the review
    /// read do not: wover's then mix the bed statics, XaeroPlus' hook the default.
    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_bed_mixins_keep_a_bed_definition_and_default() {
        use super::super::bases;
        use std::collections::BTreeMap;
        use std::io::{Cursor, Read};
        type Classes = BTreeMap<String, Vec<u8>>;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let read = |jar: &[u8], keep: &dyn Fn(&str) -> bool| {
            let mut zip = zip::ZipArchive::new(Cursor::new(jar)).unwrap();
            let mut out = Classes::new();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let path = entry.name().unwrap().into_owned();
                if keep(&path) {
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes).unwrap();
                    out.insert(path.trim_end_matches(".class").to_owned(), bytes);
                }
            }
            out
        };
        // (hooks.graph, hooks.register, AbstractBedBlock mixed, bed fields known)
        let verdict = |classes: &Classes, mixin: &str| {
            let (package, name) = mixin.rsplit_once('/').unwrap();
            let config =
                serde_json::json!({"package": package.replace('/', "."), "mixins": [name]})
                    .to_string();
            let mut session = session_linking(
                &classes_jar(classes, &config),
                StdHost::with_counted_history(),
            );
            let mut ctx = session.enter();
            assert_eq!(
                ctx.runtime.selected_mixins_targeting(bases::ABSTRACT_BED),
                [mixin]
            );
            let ctor = MethodRef {
                owner: bases::BED.into(),
                name: "<init>".into(),
                descriptor: bases::DYED_CTOR.into(),
            };
            let chain = [
                bases::ABSTRACT_BED.to_owned(),
                "net/minecraft/world/level/block/HorizontalDirectionalBlock".to_owned(),
                BLOCK_CLASS.to_owned(),
            ];
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            let mixed = ctx.mixed_sources();
            let base = bases::base(bases::BED).unwrap();
            (
                hooks.graph,
                hooks.register,
                mixed(bases::ABSTRACT_BED),
                bases::fields(&*ctx.runtime.host, &mixed, base).is_some(),
            )
        };
        let changed = |classes: &Classes, name: &str| {
            let mut changed = classes.clone();
            changed.get_mut(name).unwrap()[5] ^= 1;
            changed
        };
        let kept = (false, false, false, true);

        let wover = std::fs::read(root.join("worldweaver-26.302.2.jar")).unwrap();
        // The nested jars that hold every wover class the handler's closure reads.
        let nested = read(&wover, &|path| {
            [
                "wover-story-api-26.302.2.jar",
                "wover-core-api-26.302.2.jar",
                "wover-structure-api-26.302.2.jar",
                "wover-event-api-26.302.2.jar",
                "wunderlib-26.302.0.jar",
            ]
            .iter()
            .any(|jar| path.strip_prefix("META-INF/jars/") == Some(*jar))
        });
        assert_eq!(nested.len(), 5);
        let mut classes = Classes::new();
        for jar in nested.values() {
            classes.extend(read(jar, &|path| {
                path.starts_with("de/ambertation/") && path.ends_with(".class")
            }));
        }
        let mixin = "de/ambertation/wover/story/mixin/AbstractBedBlockMixin";
        assert_eq!(verdict(&classes, mixin), kept);
        for name in [mixin, "de/ambertation/wover/story/impl/HomeLogic"] {
            let verdict = verdict(&changed(&classes, name), mixin);
            assert_eq!(verdict, (false, false, true, false), "{name}");
        }

        let xaero =
            std::fs::read(root.join("XaeroPlus-2.37.3+fabric-26.3-WM1.47.3-MM26.6.3.jar")).unwrap();
        let mixin = "xaeroplus/mixin/client/mc/MixinAbstractBedBlock";
        let pinned = [
            mixin,
            "xaeroplus/XaeroPlus",
            "net/lenni0451/lambdaevents/LambdaManager",
            "net/lenni0451/lambdaevents/generator/LambdaMetaFactoryGenerator",
        ];
        let classes = read(&xaero, &|path| {
            path.strip_suffix(".class")
                .is_some_and(|n| n == "xaeroplus/event/RespawnPointSetEvent" || pinned.contains(&n))
        });
        assert_eq!(classes.len(), 5);
        assert_eq!(verdict(&classes, mixin), kept);
        for name in pinned {
            let verdict = verdict(&changed(&classes, name), mixin);
            assert_eq!(verdict, (false, true, false, true), "{name}");
        }
    }

    /// The forms of Axiom's `MixinDoublePlantBlock` (a constructor that only
    /// throws) and SnowRealMagic's `DoublePlantBlockMixin` (a gameplay handler
    /// reading the shadowed `HALF`) keep the block's definition. A
    /// constructor with another body, or an added `HALF`, does not.
    #[test]
    fn verified_block_double_plant_mixins_are_judged_by_their_own_code() {
        use super::super::bases;
        for (head, body, graph, kept) in [
            (
                " extends Block",
                "Probe() { throw new UnsupportedOperationException(); }",
                false,
                true,
            ),
            (
                " extends Block",
                "Probe() { throw new IllegalStateException(); }",
                true,
                true,
            ),
            (
                "",
                "@Shadow public static Object HALF;\n\
                 @Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { if (HALF == null) ci.hashCode(); }",
                false,
                true,
            ),
            ("", "private static Object HALF;", false, false),
        ] {
            let target = "net.minecraft.world.level.block.DoublePlantBlock";
            let Some(mut session) = linked_session(target, head, body) else {
                return;
            };
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: bases::DOUBLE_PLANT.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let chain = [
                "net/minecraft/world/level/block/VegetationBlock".to_owned(),
                BLOCK_CLASS.to_owned(),
            ];
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            assert_eq!(hooks.graph, graph, "{body}");
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed(bases::DOUBLE_PLANT), kept, "{body}");
            let base = bases::base(bases::DOUBLE_PLANT).unwrap();
            assert_eq!(
                bases::fields(&*ctx.runtime.host, &mixed, base).is_some(),
                kept,
                "{body}"
            );
        }
    }

    /// Only the exact Axiom Mixin on DoublePlantBlock has been read. One of
    /// the same shape from any other mod still replaces the default when it is
    /// reflective, and still mixes `HALF` when it reads `stateDefinition` and
    /// its closure stores into an array.
    #[test]
    fn verified_block_double_plant_review_covers_no_other_mixin() {
        use super::super::bases;
        let Some(classes) = probes(&[
            (
                "net.minecraft.world.level.block.DoublePlantBlock",
                "@Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) throws Exception { Class.forName(\"x\"); }",
            ),
            (
                "net.minecraft.world.level.block.DoublePlantBlock",
                "@Shadow protected StateDefinition stateDefinition;\n\
                 @Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { Object[] a = new Object[1]; a[0] = ci; if (stateDefinition == null) a[0] = null; }",
            ),
            (
                "net.minecraft.world.level.block.DoublePlantBlock",
                "@Shadow protected StateDefinition stateDefinition;\n\
                 @Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { if (stateDefinition == null) ci.hashCode(); }",
            ),
        ]) else {
            return;
        };
        let ctor = block_ctor(bases::DOUBLE_PLANT);
        let chain = chain_of(&[
            "net/minecraft/world/level/block/VegetationBlock",
            BLOCK_CLASS,
        ]);
        for (mixin, register, kept) in [
            ("M0", true, true),
            ("M1", false, false),
            ("M2", false, true),
        ] {
            let mut session = selected_session(&classes, &[mixin]);
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            assert_eq!((hooks.graph, hooks.register), (false, register), "{mixin}");
            // Both of the constructor chain's writes stay counted.
            let counted = ctx.host().unknown_host_call_count() - before;
            assert_eq!(counted, if register { 2 } else { 0 }, "{mixin}");
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed(bases::DOUBLE_PLANT), kept, "{mixin}");
        }
    }

    /// Only Carpet's exact ChainBlock Mixin and Axiom's exact LanternBlock one
    /// have been read. One of the same shape from any other mod still mixes the
    /// statics it reads beside an array store, still replaces the default when
    /// it is reflective, and keeps every constructor write counted.
    #[test]
    fn verified_block_chain_and_lantern_reviews_cover_no_other_mixin() {
        use super::super::bases;
        const CHAIN: &str = "net.minecraft.world.level.block.ChainBlock";
        const LANTERN: &str = "net.minecraft.world.level.block.LanternBlock";
        const PILLAR: &str = "net/minecraft/world/level/block/RotatedPillarBlock";
        let Some(classes) = probes(&[
            (
                CHAIN,
                "public boolean sticky() { Object[] a = new Object[1]; a[0] = \"x\"; return net.minecraft.world.level.block.ChainBlock.AXIS == null; }",
            ),
            (
                CHAIN,
                "public boolean sticky() { return net.minecraft.world.level.block.ChainBlock.AXIS == null; }",
            ),
            (
                LANTERN,
                "@Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) throws Exception { Class.forName(\"x\"); }",
            ),
            (
                LANTERN,
                "public boolean lit() { Object[] a = new Object[1]; a[0] = \"x\"; return net.minecraft.world.level.block.LanternBlock.HANGING == null; }",
            ),
            (
                LANTERN,
                "@Inject(method = \"canSurvive\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { ci.hashCode(); }",
            ),
        ]) else {
            return;
        };
        for (mixin, base, above, register, kept) in [
            ("M0", bases::CHAIN, &[PILLAR, BLOCK_CLASS][..], false, false),
            ("M1", bases::CHAIN, &[PILLAR, BLOCK_CLASS][..], false, true),
            ("M2", bases::LANTERN, &[BLOCK_CLASS][..], true, true),
            ("M3", bases::LANTERN, &[BLOCK_CLASS][..], false, false),
            ("M4", bases::LANTERN, &[BLOCK_CLASS][..], false, true),
        ] {
            let mut session = selected_session(&classes, &[mixin]);
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let hooks = ctx
                .block_hooks(&block_ctor(base), &chain_of(above))
                .unwrap();
            assert_eq!((hooks.graph, hooks.register), (false, register), "{mixin}");
            let counted = ctx.host().unknown_host_call_count() - before;
            assert_eq!(counted, if register { 2 } else { 0 }, "{mixin}");
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed(base), kept, "{mixin}");
            let pinned = bases::base(base).unwrap();
            assert_eq!(
                bases::fields(&*ctx.runtime.host, &mixed, pinned).is_some(),
                kept,
                "{mixin}"
            );
        }
    }

    /// Only Axiom's exact TurtleEggBlock Mixins have been read. A handler of the
    /// same shape from any other mod still leaves the egg unverified, and still
    /// replaces its default when it is reflective. A handler on
    /// `canDestroyEgg` alone needs no review, and a second HATCH mixes the statics.
    #[test]
    fn verified_block_turtle_egg_review_covers_no_other_mixin() {
        const EGG: &str = "net.minecraft.world.level.block.TurtleEggBlock";
        let Some(classes) = probes(&[
            (
                EGG,
                "@Inject(method = \"canDestroyEgg\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { ci.hashCode(); }",
            ),
            (
                EGG,
                "@Inject(method = \"fallOn\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { ci.hashCode(); }",
            ),
            (
                EGG,
                "@Inject(method = \"fallOn\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) throws Exception { Class.forName(\"x\"); }",
            ),
            (EGG, "private static Object HATCH;"),
        ]) else {
            return;
        };
        let ctor = block_ctor(TURTLE_EGG);
        let chain = chain_of(&[BLOCK_CLASS]);
        // (Mixins, default hooked, every Mixin verified, statics kept)
        for (mixins, register, verified, kept) in [
            (&["M0"][..], false, true, true),
            (&["M1"][..], false, false, true),
            (&["M2"][..], true, false, true),
            (&["M3"][..], false, false, false),
            (&["M0", "M1"][..], false, false, true),
        ] {
            let mut session = selected_session(&classes, mixins);
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let hooks = ctx.block_hooks(&ctor, &chain).unwrap();
            assert_eq!(
                (hooks.graph, hooks.register),
                (false, register),
                "{mixins:?}"
            );
            let counted = ctx.host().unknown_host_call_count() - before;
            assert_eq!(counted, if register { 2 } else { 0 }, "{mixins:?}");
            assert_eq!(
                ctx.state_mixins_verified(TURTLE_EGG),
                verified,
                "{mixins:?}"
            );
            let mixed = ctx.mixed_sources();
            assert_eq!(!mixed(TURTLE_EGG), kept, "{mixins:?}");
            assert_eq!(
                super::super::inherited_eggs(&*ctx.runtime.host, &mixed).is_some(),
                kept,
                "{mixins:?}"
            );
        }
    }

    /// Run with DECAF_BLOCK_CACHE_JARS pointing at the 26.3 pack. The three
    /// real Mixins woven into TurtleEggBlock there leave the definition and the
    /// default of Naturalist's eggs the game's. Other bytes in a class the
    /// review read do not.
    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_turtle_egg_mixins_keep_an_egg_definition_and_default() {
        use std::collections::BTreeMap;
        use std::io::Read;
        type Classes = BTreeMap<String, Vec<u8>>;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        let read = |jar: &str, prefixes: &[&str]| {
            let file = std::fs::File::open(root.join(jar)).unwrap();
            let mut zip = zip::ZipArchive::new(file).unwrap();
            let mut out = Classes::new();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).unwrap();
                let path = entry.name().unwrap().into_owned();
                if let Some(name) = path.strip_suffix(".class")
                    && prefixes.iter().any(|prefix| name.starts_with(prefix))
                {
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes).unwrap();
                    out.insert(name.to_owned(), bytes);
                }
            }
            out
        };
        // (hooks.graph, hooks.register, every Mixin verified, egg fields known)
        let verdict = |classes: &Classes, package: &str, mixins: &[&str]| {
            let config = serde_json::json!({
                "package": package.replace('/', "."), "mixins": mixins,
            })
            .to_string();
            let mut session = session_linking(
                &classes_jar(classes, &config),
                StdHost::with_counted_history(),
            );
            let mut ctx = session.enter();
            assert_eq!(
                ctx.runtime.selected_mixins_targeting(TURTLE_EGG).len(),
                mixins.len()
            );
            let hooks = ctx
                .block_hooks(&block_ctor(TURTLE_EGG), &chain_of(&[BLOCK_CLASS]))
                .unwrap();
            let mixed = ctx.mixed_sources();
            (
                hooks.graph,
                hooks.register,
                ctx.state_mixins_verified(TURTLE_EGG),
                super::super::inherited_eggs(&*ctx.runtime.host, &mixed).is_some(),
            )
        };
        let kept = (false, false, true, true);

        let claims = read(
            "open-parties-and-claims-fabric-26.3-0.34.1.jar",
            &["xaero/pac/common/"],
        );
        assert_eq!(
            verdict(
                &claims,
                "xaero/pac/common/mixin",
                &["MixinFabricTurtleEggBlock"]
            ),
            kept
        );

        // Axiom's own slf4j is left out: a launch models that package itself.
        let axiom = read(
            "Axiom-6.2.0-for-MC26.3.jar",
            &["com/moulberry/axiom/", "com/github/luben/zstd/"],
        );
        let package = "com/moulberry/axiom/mixin/no_physical_trigger";
        let both = ["MixinCancelFallOn", "MixinCancelStepOn"];
        assert_eq!(verdict(&axiom, package, &both), kept);
        for (name, verified) in [
            (format!("{package}/MixinCancelFallOn"), false),
            (format!("{package}/MixinCancelStepOn"), false),
            ("com/moulberry/axiom/AxiomServer".to_owned(), true),
            ("com/moulberry/axiom/AxiomClient".to_owned(), true),
            ("com/github/luben/zstd/Zstd".to_owned(), true),
        ] {
            let mut changed = axiom.clone();
            changed.get_mut(&name).unwrap()[5] ^= 1;
            assert_eq!(
                verdict(&changed, package, &both),
                (false, true, verified, true),
                "{name}"
            );
        }
    }

    /// Review (w1220-p3): `Block.defaultBlockState` is a plain private field
    /// (javap 26.3: `private BlockState defaultBlockState`). A handler on any
    /// Block method can store it, or call registerDefaultState, without a
    /// selector naming registerDefaultState. After that the default is not
    /// the one Decaf answers.
    #[test]
    fn review_p3_gameplay_handlers_that_replace_the_default_are_register_hooks() {
        for body in [
            "@Shadow private BlockState defaultBlockState;\n\
             @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { this.defaultBlockState = null; }",
            "@Shadow protected abstract void registerDefaultState(BlockState s);\n\
             @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { this.registerDefaultState(null); }",
        ] {
            let Some((hooks, _)) = hooks_for(body) else {
                return;
            };
            assert!(hooks.graph || hooks.register, "{body}: {hooks:?}");
        }
        // Review R-P2-1: an incomplete closure (a virtual call into mod
        // code) may do the same when a class in the block's own chain calls
        // the protected registerDefaultState outside a constructor: here
        // ResetBlock.reset, which the call may reach on this block. A chain
        // that calls it only in constructors (Block's own, ModBlock) cannot
        // be made to by code that is not merged into Block.
        let unknown = "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { ((Resettable) (Object) this).reset(); }";
        for (owner, register) in [
            ("demo/ResetBlock", true),
            ("demo/ModBlock", false),
            (BLOCK_CLASS, false),
        ] {
            let (hooks, _) = hooks_for_owner(owner, unknown).unwrap();
            assert!(!hooks.graph, "{owner}");
            assert_eq!(hooks.register, register, "{owner}");
        }
        // An accessor setter or an invoker lets mod code do the same at any
        // time; a getter does not.
        for (body, register) in [
            (
                "@org.spongepowered.asm.mixin.gen.Accessor(\"defaultBlockState\") public abstract void setDefault(BlockState s);",
                true,
            ),
            (
                "@org.spongepowered.asm.mixin.gen.Invoker(\"registerDefaultState\") public abstract void callRegister(BlockState s);",
                true,
            ),
            (
                "@org.spongepowered.asm.mixin.gen.Accessor(\"defaultBlockState\") public abstract BlockState getDefault();",
                false,
            ),
        ] {
            let (hooks, _) = hooks_for(body).unwrap();
            assert!(!hooks.graph, "{body}");
            assert_eq!(hooks.register, register, "{body}");
        }
    }

    /// Review (w1220-p3): the refuse-if-mixed checks (the mod-class chain in
    /// `block_declaration`, `state_mixins_verified`, the Representable and
    /// property-interface checks, the opaque builder store) read
    /// `mixin_woven_into`, which sees a selected linked Mixin Decaf cannot
    /// run; real Mixin (H7 on HotSpot) weaves it.
    #[test]
    fn review_p3_mod_chain_check_sees_unrunnable_linked_mixins() {
        let Some(mut session) = linked_session(
            "demo.ModBlock",
            " extends BlockBehaviour",
            "private int extra = 5;\n\
             @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { }",
        ) else {
            return;
        };
        let ctx = session.enter();
        assert_eq!(
            ctx.runtime.selected_mixins_targeting("demo/ModBlock"),
            ["demo/Probe".to_owned()]
        );
        assert!(!ctx.runtime.has_mixin_for_target("demo/ModBlock"));
        assert!(
            ctx.runtime.mixin_woven_into("demo/ModBlock"),
            "the chain check in block_declaration cannot see a woven Mixin"
        );
        assert!(!ctx.state_mixins_verified("demo/ModBlock"));
        assert!(ctx.state_mixins_verified("demo/Helper"));
    }

    /// The opaque builder-store exception for accessor-only Mixins on
    /// BlockBehaviour$Properties reads every selected Mixin: one Decaf cannot
    /// run (a non-Object superclass and an added field its constructor
    /// writes) is no accessor, and the class counts as woven.
    #[test]
    fn verified_block_property_accessor_exception_reads_unrunnable_mixins() {
        let Some(mut session) = linked_session(
            "BlockBehaviour.Properties",
            " extends Counter",
            "private int extra = 5;",
        ) else {
            return;
        };
        let ctx = session.enter();
        let target = crate::runtime::BLOCK_PROPERTIES_CLASS;
        assert!(ctx.runtime.mixins_targeting(target).is_empty());
        assert_eq!(
            ctx.runtime.selected_mixins_targeting(target),
            ["demo/Probe".to_owned()]
        );
        assert!(ctx.runtime.mixin_woven_into(target));
        assert!(!ctx.runtime.block_property_mixins_are_accessors());
    }

    /// Review (w1220-p3) P2-3 and P2-4: a Mixin on a graph class may rewrite
    /// the graph it keeps from a method no selector list names (StateHolder:
    /// non-final `neighbors`, final `propertyValues` array, javap 26.3), and
    /// one on a property class may change what the graph is built from.
    /// Without a proof the answer counts.
    #[test]
    fn verified_block_graph_and_property_class_mixins_count_unless_proved() {
        let graph_for = |target: &str, body: &str| -> Option<bool> {
            let mut session = probe_session(target, body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let integer = "net.minecraft.world.level.block.state.properties.IntegerProperty";
        let Some(neighbors) = graph_for(
            "StateHolder",
            "@Shadow private Object[][] neighbors;\n\
             @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { this.neighbors = null; }",
        ) else {
            return;
        };
        assert!(neighbors);
        for (target, body, graph) in [
            (
                "StateHolder",
                "@Shadow @Final private Comparable<?>[] propertyValues;\n\
                 @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { this.propertyValues[0] = null; }",
                true,
            ),
            (
                "StateHolder",
                "@Shadow @Final private Comparable<?>[] propertyValues;\n\
                 @org.spongepowered.asm.mixin.gen.Accessor(\"propertyValues\") public abstract Comparable<?>[] values();",
                true,
            ),
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) throws Exception { Helper.poke(this); }",
                true,
            ),
            (
                integer,
                "@Inject(method = \"getName\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { }",
                true,
            ),
            (integer, "public String getName() { return \"x\"; }", true),
            // A graph array read in merged code may be stored into or handed on.
            (
                "StateHolder",
                "@Shadow @Final private Comparable<?>[] propertyValues;\n\
                 @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { Object kept = this.propertyValues; Counter.bump(); }",
                true,
            ),
            // Proved: a known gameplay handler that only writes a field the
            // Mixin adds, and a primitive accessor getter.
            (
                "StateHolder",
                "@Unique private int seen;\n\
                 @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { this.seen = 1; Counter.bump(); }",
                false,
            ),
            (
                integer,
                "@org.spongepowered.asm.mixin.gen.Accessor(\"min\") public abstract int min();",
                false,
            ),
            // Proved: a gameplay handler whose closure is not fully known.
            // Code past the unknown call is not merged into the class and
            // has no way into the graph's private state (the 198's
            // BlockStateBase gameplay injectors are this shape).
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { ((Resettable) (Object) this).reset(); }",
                false,
            ),
            // Proved: allocating an array by class (balm's
            // `BlockStateBaseMixin`) and a pattern switch (wover's) reach no
            // field the handler does not name (w1220-p1b, F-2).
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { Object[] own = (Object[]) java.lang.reflect.Array.newInstance(String.class, 1); Counter.bump(); }",
                false,
            ),
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { Object o = this; int kind = switch (o) { case Resettable r -> 1; case String s -> 2; default -> 3; }; }",
                false,
            ),
            // Proved: wover's codec names, read from a class's public fields.
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) throws Exception { for (java.lang.reflect.Field f : Counter.class.getFields()) { f.get(null); } }",
                false,
            ),
            // `Array.set` stores into an array the summary cannot name.
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { java.lang.reflect.Array.set(this, 0, null); }",
                true,
            ),
            // Proved: an array store into the handler's own array.
            (
                "StateHolder",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { int[] own = new int[1]; own[0] = 1; Counter.bump(); }",
                false,
            ),
        ] {
            assert_eq!(graph_for(target, body), Some(graph), "{target}: {body}");
        }
    }

    /// 1220c review P2-1: StdHost answers the value getters from the stored
    /// graph, and `getNullableValue` is what the other three call (javap
    /// 26.3). A handler that returns its own value, or a merged body, on any
    /// of them makes that answer wrong while leaving the graph itself alone,
    /// so only the selector can see it.
    #[test]
    fn verified_block_value_getter_mixins_count() {
        let graph_for = |body: &str| -> Option<bool> {
            let mut session = probe_session("StateHolder", body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let inject = |name: &str| {
            format!(
                "@Inject(method = \"{name}\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(Object p, org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<Object> cir) {{\n\
                   cir.setReturnValue(Boolean.FALSE);\n\
                 }}"
            )
        };
        // The control: the same handler on a method no answer reads.
        let Some(control) = graph_for(&inject("getValues")) else {
            return;
        };
        assert!(!control);
        for name in [
            "getValue",
            "getNullableValue",
            "getOptionalValue",
            "getValueOrElse",
        ] {
            assert_eq!(graph_for(&inject(name)), Some(true), "@Inject {name}");
            let merged = format!("public Object {name}(Object p) {{ return null; }}");
            assert_eq!(graph_for(&merged), Some(true), "overwrite {name}");
        }
    }

    /// The bridge answers `getPossibleStates` from the stored graph, so a
    /// handler or merged body that returns another list must count the block.
    #[test]
    fn verified_block_possible_states_mixins_count() {
        let graph_for = |body: &str| -> Option<bool> {
            let mut session = probe_session("StateDefinition", body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let inject = |name: &str| {
            format!(
                "@Inject(method = \"{name}\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<Object> cir) {{\n\
                   cir.setReturnValue(null);\n\
                 }}"
            )
        };
        // The control: the same handler on a method no answer reads.
        let Some(control) = graph_for(&inject("getProperties")) else {
            return;
        };
        assert!(!control);
        assert_eq!(graph_for(&inject("getPossibleStates")), Some(true));
        assert_eq!(
            graph_for("public Object getPossibleStates() { return null; }"),
            Some(true)
        );
    }

    /// The bridge answers a verified state's `hashCode` with the object's
    /// identity hash, so a handler or merged body on a state class that
    /// returns another number must count the block. One on another class of
    /// the graph changes no state's hash.
    #[test]
    fn verified_block_state_hash_mixins_count() {
        let graph_for = |target: &str, body: &str| -> Option<bool> {
            let mut session = probe_session(target, body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let inject = "@Inject(method = \"hashCode\", at = @At(\"HEAD\"), cancellable = true)\n\
             private void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<Integer> cir) {\n\
               cir.setReturnValue(7);\n\
             }";
        let merged = "public int hashCode() { return 7; }";
        let equals = "@Inject(method = \"equals\", at = @At(\"HEAD\"), cancellable = true)\n\
             private void h(Object other, org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<Boolean> cir) {\n\
               cir.setReturnValue(true);\n\
             }";
        // The control: the same members on a class whose hash is not a state's.
        let Some(control) = graph_for("StateDefinition", inject) else {
            return;
        };
        assert!(!control);
        assert_eq!(graph_for("StateDefinition", merged), Some(false));
        assert_eq!(graph_for("StateDefinition", equals), Some(false));
        for target in ["StateHolder", "BlockBehaviour.BlockStateBase", "BlockState"] {
            for body in [inject, merged, equals] {
                assert_eq!(graph_for(target, body), Some(true), "{target}: {body}");
            }
        }
    }

    /// w1220 P3 follow-up: `BlockState.is` is `TypedInstance.is`, a default
    /// method over `typeHolder()` (javap 26.3). A handler or merged body on it,
    /// or on a method it reads the block through, returns its own answer and
    /// leaves the graph alone, so only the selector can see it.
    #[test]
    fn review_p3_block_state_is_mixins_count() {
        let graph_for = |target: &str, body: &str| -> Option<bool> {
            let mut session = probe_session(target, body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let inject = |name: &str| {
            format!(
                "@Inject(method = \"{name}\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<Object> cir) {{\n\
                   cir.setReturnValue(Boolean.TRUE);\n\
                 }}"
            )
        };
        let state = "BlockState";
        let typed = "net.minecraft.core.TypedInstance";
        // The controls: the same handler on a method no answer reads.
        let Some(control) = graph_for(state, &inject("isSolid")) else {
            return;
        };
        assert!(!control);
        assert_eq!(graph_for(typed, &inject("tags")), Some(false));
        for (target, name) in [
            ("StateHolder", "is"),
            (state, "is"),
            (state, "is(Ljava/lang/Object;)Z"),
            (state, "is(Lnet/minecraft/tags/TagKey;)Z"),
            (state, "typeHolder"),
            (typed, "is"),
            ("Block", "builtInRegistryHolder"),
        ] {
            assert_eq!(
                graph_for(target, &inject(name)),
                Some(true),
                "{target} {name}"
            );
        }
        for target in ["StateHolder", state, typed] {
            let merged = "public boolean is(Object other) { return true; }";
            assert_eq!(graph_for(target, merged), Some(true), "merged on {target}");
        }
    }

    /// w1220 P3 follow-up: `getBlock` and `isAir` on a state known by its
    /// block id are hooked exactly when a Mixin can change that one answer.
    #[test]
    fn review_p3_block_state_answers_are_hooked_per_member() {
        let member = |name: &str, descriptor: &str| MethodRef {
            owner: STATE.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let get = member("getBlock", "()Lnet/minecraft/world/level/block/Block;");
        let air = member("isAir", "()Z");
        let base = "BlockBehaviour.BlockStateBase";
        let properties = "BlockBehaviour.Properties";
        let inject = |name: &str| {
            format!(
                "@Inject(method = \"{name}\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(CallbackInfo ci) {{ Counter.bump(); }}"
            )
        };
        let redirect = |at: &str| {
            format!(
                "@Redirect(method = \"<init>\", at = @At({at}))\n\
                 private boolean h(BlockBehaviour.Properties p) {{ return true; }}"
            )
        };
        let mut first = true;
        for (name, target, body, on_block, on_air) in [
            ("isAir handler", base, inject("isAir"), false, true),
            ("getBlock handler", base, inject("getBlock"), true, false),
            ("wildcard", base, inject("is*"), true, true),
            (
                "merged isAir on the subclass",
                "BlockState",
                "public boolean isAir() { return true; }".into(),
                false,
                true,
            ),
            (
                "owner store",
                "StateHolder",
                "@Shadow @Final @Mutable protected Object owner;\n\
                 @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { owner = null; }"
                    .into(),
                true,
                false,
            ),
            (
                "isAir setter",
                base,
                "@Mutable @org.spongepowered.asm.mixin.gen.Accessor(\"isAir\") public abstract void air(boolean b);"
                    .into(),
                false,
                true,
            ),
            ("Properties.air", properties, inject("air"), false, true),
            (
                "constructor field redirect",
                base,
                redirect("value = \"FIELD\", target = \"Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;isAir:Z\""),
                true,
                true,
            ),
            // Controls: the state's class is woven, these answers are not.
            ("other method", base, inject("getMapColor"), false, false),
            ("constructor inject", base, inject("<init>"), false, false),
            (
                "constructor call redirect",
                base,
                redirect("value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/Block;useShapeForLightOcclusion(Lnet/minecraft/world/level/block/state/BlockState;)Z\""),
                false,
                false,
            ),
            (
                "added field",
                base,
                "private int extra = 3; public int extra() { return extra; }".into(),
                false,
                false,
            ),
            (
                "isAir getter",
                base,
                "@org.spongepowered.asm.mixin.gen.Accessor(\"isAir\") public abstract boolean air();"
                    .into(),
                false,
                false,
            ),
            ("other property", properties, inject("strength"), false, false),
        ] {
            let Some(mut session) = probe_session(target, &body) else {
                assert!(first, "{name}: fixture did not compile");
                return;
            };
            first = false;
            let ctx = session.enter();
            for key in [
                "game/block-state/minecraft:stone",
                "game/default-block-state/minecraft:stone",
            ] {
                let state = crate::runtime::game_object::server_value(key.into());
                for (r, hooked) in [(&get, on_block), (&air, on_air)] {
                    assert!(block_state_answer(r, &state));
                    assert_eq!(
                        ctx.block_state_answer_hooked(r, &state),
                        hooked,
                        "{name}: {} on {key}",
                        r.name
                    );
                }
            }
            // The answer is worked out once and kept.
            let kept = &ctx.runtime.mixin_index.cache.state_answers;
            assert_eq!(kept[Decided::Air as usize].get().map(|(_, value)| *value), Some(on_air));
            // Another receiver is not one of these answers.
            let block = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
            assert!(!block_state_answer(&air, &block));
            assert!(!ctx.block_state_answer_hooked(&air, &block));
        }
    }

    /// A reviewed reflection excuses only itself: unread code, a store of the
    /// owner and a handler on the method still change `getBlock`. A Mixin no
    /// review names is hooked by its reflection, as before.
    #[test]
    fn a_reviewed_reflection_excuses_nothing_else() {
        let Some(mut session) = probe_session(
            "BlockBehaviour.BlockStateBase",
            "@Inject(method = \"getMapColor\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) throws Exception { Helper.poke(this); }",
        ) else {
            return;
        };
        let ctx = session.enter();
        assert!(answers_hooked(&ctx)[0]);
        let lookup = |name: &str| ctx.runtime.mixin_class(name);
        let summary = mixin_handlers::summarize("demo/Probe", &lookup);
        assert!(summary.members.iter().any(|m| m.effects.reflective()));
        let changed = |summary: &mixin_handlers::MixinSummary, kept| {
            GET_BLOCK.changed_by(STATE_BASE, summary, lookup("demo/Probe"), kept)
        };
        assert!(changed(&summary, false));
        assert!(!changed(&summary, true));
        let with = |edit: &dyn Fn(&mut mixin_handlers::MemberSummary)| {
            let mut summary = (*summary).clone();
            let handler = summary.members.iter_mut().find(|m| m.name == "h");
            edit(handler.unwrap());
            changed(&summary, true)
        };
        assert!(with(&|m| m.effects.cut = true));
        assert!(with(&|m| {
            m.selectors = vec![mixin_handlers::Selector::Exact {
                name: "getBlock".into(),
                descriptor: None,
            }];
        }));
        for owner in [
            mixin_handlers::Owner::Target,
            mixin_handlers::Owner::Class(HOLDER.into()),
        ] {
            assert!(with(&|m| {
                m.effects.writes.insert(mixin_handlers::FieldKey {
                    owner: owner.clone(),
                    name: "owner".into(),
                    descriptor: "Ljava/lang/Object;".into(),
                });
            }));
        }
    }

    /// The same for `Blocks.X.defaultBlockState()`: an unreviewed reflection
    /// hooks it, and a reviewed one excuses no store of the default, no call
    /// that registers one on the block, no handler on the getter, no unread code.
    #[test]
    fn a_reviewed_reflection_excuses_no_change_of_a_default() {
        let Some(mut session) = probe_session(
            "Block",
            "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) throws Exception { Helper.poke(this); }",
        ) else {
            return;
        };
        let ctx = session.enter();
        assert!(answers_hooked(&ctx)[2]);
        let lookup = |name: &str| ctx.runtime.mixin_class(name);
        let summary = mixin_handlers::summarize("demo/Probe", &lookup);
        assert!(summary.members.iter().any(|m| m.effects.reflective()));
        let changed = |summary: &mixin_handlers::MixinSummary, kept| {
            DEFAULT_STATE.changed_by(BLOCK_CLASS, summary, lookup("demo/Probe"), kept)
        };
        assert!(changed(&summary, false));
        assert!(!changed(&summary, true));
        let with = |edit: &dyn Fn(&mut mixin_handlers::MemberSummary)| {
            let mut summary = (*summary).clone();
            let handler = summary.members.iter_mut().find(|m| m.name == "h");
            edit(handler.unwrap());
            changed(&summary, true)
        };
        assert!(with(&|m| m.effects.cut = true));
        assert!(with(&|m| {
            m.selectors = vec![mixin_handlers::Selector::Exact {
                name: "defaultBlockState".into(),
                descriptor: None,
            }];
        }));
        for (owner, hooked) in [
            (mixin_handlers::Owner::Target, true),
            (mixin_handlers::Owner::Class(BLOCK_CLASS.into()), true),
            // A mod block registering its own default.
            (mixin_handlers::Owner::Class("demo/ModBlock".into()), false),
        ] {
            let call = with(&|m| {
                m.effects.calls.insert(mixin_handlers::CallKey {
                    opcode: 0xb6,
                    owner: owner.clone(),
                    name: "registerDefaultState".into(),
                    descriptor: format!("({STATE_DESC})V"),
                });
            });
            assert_eq!(call, hooked, "{owner:?}");
            let store = with(&|m| {
                m.effects.writes.insert(mixin_handlers::FieldKey {
                    owner: owner.clone(),
                    name: DEFAULT_FIELD.into(),
                    descriptor: STATE_DESC.into(),
                });
            });
            assert_eq!(store, hooked, "{owner:?}");
        }
    }

    /// Run with DECAF_BLOCK_CACHE_JARS pointing at the 26.3 pack. Puzzles Lib's
    /// and Open Parties and Claims' real Mixins on Block, whose reflection was
    /// reviewed for a block's default, leave `Blocks.X.defaultBlockState()`
    /// answered. Other bytes in the Mixin or a class the review read do not.
    #[test]
    #[ignore = "requires the 26.3 client jars"]
    fn real_reviewed_block_mixins_keep_a_default_state_from_a_block_id() {
        use std::io::Read;
        let root = std::path::PathBuf::from(std::env::var_os("DECAF_BLOCK_CACHE_JARS").unwrap());
        for (jar, package, mixin, helpers) in [
            (
                "puzzleslib-v26.3.19-mc26.3.x+fabric.jar",
                "fuzs/puzzleslib/fabric/mixin",
                "BlockFabricMixin",
                [
                    "fuzs/puzzleslib/fabric/api/event/v1/FabricLevelEvents",
                    "fuzs/puzzleslib/fabric/api/event/v1/core/FabricEventFactory",
                ],
            ),
            (
                "open-parties-and-claims-fabric-26.3-0.34.1.jar",
                "xaero/pac/common/mixin",
                "MixinFabricBlock",
                [
                    "xaero/pac/common/server/core/ServerCore",
                    "xaero/pac/common/reflect/Reflection",
                ],
            ),
        ] {
            let file = std::fs::File::open(root.join(jar)).unwrap();
            let mut zip = zip::ZipArchive::new(file).unwrap();
            let mut classes = std::collections::BTreeMap::new();
            for name in std::iter::once(format!("{package}/{mixin}"))
                .chain(helpers.iter().map(|name| name.to_string()))
            {
                let mut bytes = Vec::new();
                let mut entry = zip.by_name(&format!("{name}.class")).unwrap();
                entry.read_to_end(&mut bytes).unwrap();
                classes.insert(name, bytes);
            }
            let config =
                serde_json::json!({"package": package.replace('/', "."), "mixins": [mixin]})
                    .to_string();
            let hooked = |classes: &std::collections::BTreeMap<String, Vec<u8>>| {
                let mut session = session_linking(
                    &classes_jar(classes, &config),
                    StdHost::with_counted_history(),
                );
                let ctx = session.enter();
                assert_eq!(ctx.runtime.selected_mixins_targeting(BLOCK_CLASS).len(), 1);
                answers_hooked(&ctx)[2]
            };
            assert!(!hooked(&classes), "{mixin}");
            for name in classes.keys() {
                let mut changed = classes.clone();
                changed.get_mut(name).unwrap()[5] ^= 1;
                assert!(hooked(&changed), "{name}");
            }
        }
    }

    /// Which of `getBlock`, `isAir` and `Blocks.X.defaultBlockState()` a Mixin
    /// with `body` on `target` hooks. `None` without a JDK.
    fn hooked_answers(target: &str, body: &str) -> Option<[bool; 3]> {
        Some(answers_hooked(&probe_session(target, body)?.enter()))
    }

    /// [`hooked_answers`] of a session.
    fn answers_hooked(ctx: &HostContext<'_, '_>) -> [bool; 3] {
        let hooked = |owner: &str, name: &str, descriptor: &str, key: &str| {
            let receiver = crate::runtime::game_object::server_value(key.into());
            let r = MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert!(block_state_answer(&r, &receiver), "{name}");
            ctx.block_state_answer_hooked(&r, &receiver)
        };
        let state = "game/default-block-state/minecraft:stone";
        [
            hooked(
                STATE,
                "getBlock",
                "()Lnet/minecraft/world/level/block/Block;",
                state,
            ),
            hooked(STATE, "isAir", "()Z", state),
            hooked(
                BLOCK_CLASS,
                "defaultBlockState",
                &format!("(){STATE_DESC}"),
                "game/block/minecraft:stone",
            ),
        ]
    }

    /// Follow-up review P2-3: `BlockStateBase.<init>` copies `isAir` from a
    /// local holding the block's `Properties` (javap 26.3: `astore 4` at 21,
    /// `getfield isAir` at 56), and `Properties.air()` is public. A Mixin that
    /// swaps the local, makes the properties air, or gives a block others
    /// changes the answer without naming `isAir`.
    #[test]
    fn review_p3_what_builds_a_state_is_read_for_is_air() {
        const P: &str = "BlockBehaviour.Properties";
        let blocks = "net.minecraft.world.level.block.Blocks";
        let base = "BlockBehaviour.BlockStateBase";
        let inject = |method: &str, at: &str, body: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"{at}\"))\n\
                 private void h(CallbackInfo ci) {{ {body} }}"
            )
        };
        let modify_arg = |ret: &str, body: &str| {
            format!(
                "@ModifyArg(method = \"<clinit>\", at = @At(\"MIXINEXTRAS:EXPRESSION\"))\n\
                 private static {ret} h({ret} p) {{ {body} }}"
            )
        };
        let redirect = |call: &str| {
            format!(
                "@Redirect(method = \"<clinit>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;{call}\"))\n\
                 private static {P} h({P} p) {{ return p; }}"
            )
        };
        let mut first = true;
        for (name, target, body, on_block, on_air) in [
            (
                "constructor @ModifyVariable",
                base,
                format!(
                    "@ModifyVariable(method = \"<init>\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase;asState()Lnet/minecraft/world/level/block/state/BlockState;\"))\n\
                     private {P} h({P} p) {{ return p; }}"
                ),
                true,
                true,
            ),
            (
                "constructor LocalRef",
                base,
                format!(
                    "@Inject(method = \"<init>\", at = @At(value = \"INVOKE\", target = \"asState\"))\n\
                     private void h(CallbackInfo ci, com.llamalad7.mixinextras.sugar.ref.LocalRef<{P}> p) {{ p.set(null); }}"
                ),
                true,
                true,
            ),
            (
                "air() before the copy",
                "StateHolder",
                format!(
                    "@Shadow @Final protected Object owner;\n{}",
                    inject("<init>", "RETURN", "((Block) owner).properties().air();")
                ),
                false,
                true,
            ),
            (
                "air() on new properties",
                P,
                format!(
                    "@Inject(method = \"of\", at = @At(\"RETURN\"))\n\
                     private static void h(org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable<{P}> cir) {{ {P}.of().air(); }}"
                ),
                false,
                true,
            ),
            (
                "air() after registration",
                blocks,
                inject(
                    "<clinit>",
                    "TAIL",
                    "net.minecraft.world.level.block.Blocks.STONE.properties().air();",
                )
                .replace("private void", "private static void"),
                false,
                true,
            ),
            (
                "air() in a block's constructor",
                "Block",
                inject(
                    "<init>",
                    "RETURN",
                    "((Block) (Object) this).properties().air();",
                ),
                false,
                true,
            ),
            (
                "other properties registered",
                blocks,
                modify_arg(P, &format!("return {P}.of();")),
                false,
                true,
            ),
            (
                "properties of either branch",
                blocks,
                modify_arg(P, &format!("return p == null ? {P}.of() : p.sound(null);")),
                false,
                true,
            ),
            (
                "another factory",
                blocks,
                modify_arg("java.util.function.Function<Object, Object>", "return p;"),
                false,
                true,
            ),
            (
                "air() skipped",
                blocks,
                redirect("air()Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"),
                false,
                true,
            ),
            (
                "register cancelled",
                blocks,
                "@Inject(method = \"register\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private static void h(CallbackInfo ci) { }"
                    .into(),
                false,
                true,
            ),
            (
                "register overwritten",
                blocks,
                "private static Block register(Object id) { return null; }".into(),
                false,
                true,
            ),
            (
                "BlockBehaviour's argument replaced",
                "BlockBehaviour",
                format!(
                    "@ModifyVariable(method = \"<init>\", at = @At(\"HEAD\"), argsOnly = true)\n\
                     private static {P} h({P} p) {{ return {P}.of(); }}"
                ),
                false,
                true,
            ),
            // Controls. debugify's and sodium's `@ModifyArg` on Blocks.<clinit>
            // return the properties they are given, through a setter.
            (
                "own properties",
                blocks,
                modify_arg(P, "return p.sound(\"copper\");"),
                false,
                false,
            ),
            (
                "a number",
                blocks,
                modify_arg("float", "return p * 2;"),
                false,
                false,
            ),
            (
                "another call replaced",
                blocks,
                redirect(
                    "sound(Ljava/lang/Object;)Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;",
                ),
                false,
                false,
            ),
            // Fabric API's.
            (
                "plain <clinit> handler",
                blocks,
                inject("<clinit>", "TAIL", "Counter.bump();")
                    .replace("private void", "private static void"),
                false,
                false,
            ),
            (
                "helper no block is made with",
                blocks,
                "private static Boolean never(Object s) { return true; }".into(),
                false,
                false,
            ),
            (
                "other Block method",
                "Block",
                inject("playerDestroy", "HEAD", ""),
                false,
                false,
            ),
            (
                "Block constructor",
                "Block",
                inject("<init>", "RETURN", "Counter.bump();"),
                false,
                false,
            ),
        ] {
            let Some(hooked) = hooked_answers(target, &body) else {
                assert!(first, "{name}: fixture did not compile");
                return;
            };
            first = false;
            assert_eq!(hooked, [on_block, on_air, false], "{name}");
        }
    }

    /// Follow-up review P2-4: `Blocks.X.defaultBlockState()` is answered from
    /// the block id. A handler on it, or a store of another block's state in
    /// the field it returns, changes that; a `registerDefaultState` handler
    /// that changes a property of the block's own state (Snow! Real Magic!'s
    /// and Kiwi's shapes) does not change what is answered from the default.
    #[test]
    fn review_p3_a_default_state_from_a_block_id_is_hooked() {
        let on_register = |store: &str| {
            format!(
                "@Shadow private BlockState defaultBlockState;\n\
                 private void put(BlockState s) {{ }}\n\
                 @Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState s, CallbackInfo ci) {{ {store} }}"
            )
        };
        let mut first = true;
        for (name, body, hooked) in [
            (
                "handler on the getter",
                "@Inject(method = \"defaultBlockState\", at = @At(\"HEAD\"), cancellable = true)\n\
                 private void h(CallbackInfo ci) { }"
                    .to_owned(),
                true,
            ),
            (
                "store from another method",
                "@Shadow private BlockState defaultBlockState;\n\
                 @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { this.defaultBlockState = null; }"
                    .into(),
                true,
            ),
            (
                "setter accessor",
                "@org.spongepowered.asm.mixin.gen.Accessor(\"defaultBlockState\") public abstract void put(BlockState s);"
                    .into(),
                true,
            ),
            (
                "call of the setter from another method",
                "@Shadow protected abstract void registerDefaultState(BlockState s);\n\
                 @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { this.registerDefaultState(null); }"
                    .into(),
                true,
            ),
            (
                "invoker of the setter",
                "@org.spongepowered.asm.mixin.gen.Invoker(\"registerDefaultState\") public abstract void put(BlockState s);"
                    .into(),
                true,
            ),
            (
                "another block's state",
                on_register(
                    "defaultBlockState = net.minecraft.world.level.block.Blocks.STONE.defaultBlockState();",
                ),
                true,
            ),
            (
                "a state from nowhere known",
                on_register("defaultBlockState = Settings.other();"),
                true,
            ),
            (
                "a cast joined from two branches",
                on_register(
                    "defaultBlockState = (BlockState) (s == null ? new java.util.ArrayList<Object>().get(0) : s.setValue(null, null));",
                ),
                true,
            ),
            (
                "another block's field",
                on_register("((Probe) new java.util.ArrayList<Object>().get(0)).defaultBlockState = s;"),
                true,
            ),
            (
                "store from a nested class",
                on_register("Object o = new Runnable() { public void run() { defaultBlockState = null; } };"),
                true,
            ),
            // Controls.
            (
                "Snow! Real Magic!",
                on_register(
                    "if (s.hasProperty(Layers.LAYERS)) { defaultBlockState = (BlockState) s.setValue(Layers.LAYERS, 0); }",
                ),
                false,
            ),
            (
                "Kiwi",
                on_register(
                    "Settings t = Settings.of(this); if (t != null) { defaultBlockState = t.tune(defaultBlockState); }",
                ),
                false,
            ),
            ("no store", on_register("Counter.bump();"), false),
            (
                "getter accessor",
                "@org.spongepowered.asm.mixin.gen.Accessor(\"defaultBlockState\") public abstract BlockState get();"
                    .into(),
                false,
            ),
        ] {
            let Some(answers) = hooked_answers("Block", &body) else {
                assert!(first, "{name}: fixture did not compile");
                return;
            };
            first = false;
            assert_eq!(answers, [false, false, hooked], "{name}");
        }
        // Only a block known by its id is answered so.
        let r = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "defaultBlockState".into(),
            descriptor: format!("(){STATE_DESC}"),
        };
        let state = crate::runtime::game_object::server_value("game/block-state/minecraft:stone".into());
        assert!(!block_state_answer(&r, &state));
    }

    /// An annotation nothing here knows leaves a member its own role, and may put it anywhere.
    #[test]
    fn an_unknown_annotation_hides_no_setter_and_may_be_an_injector() {
        const TAG: &str = "@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) \
                           @interface Tag { String method() default \"\"; }\n";
        let gen_ = "org.spongepowered.asm.mixin.gen";
        let mut wrong = Vec::new();
        for (member, plain) in [
            (
                format!(
                    "@{gen_}.Accessor(\"defaultBlockState\") public abstract void put(BlockState s);"
                ),
                true,
            ),
            (
                format!(
                    "@{gen_}.Invoker(\"registerDefaultState\") public abstract void put(BlockState s);"
                ),
                true,
            ),
            (
                "public BlockState defaultBlockState() { return null; }".to_owned(),
                true,
            ),
            ("private void helper() { }".to_owned(), false),
        ] {
            for (tag, hooked) in [("", plain), ("@Tag ", true)] {
                let Some(answers) = hooked_answers("Block", &format!("{TAG}{tag}{member}")) else {
                    return;
                };
                if answers[2] != hooked {
                    wrong.push(format!("{tag}{member}"));
                }
            }
        }
        for method in ["defaultBlockState", "getStateDefinition", "<init>"] {
            let body = format!("{TAG}@Tag(method = \"{method}\") private void h() {{ }}");
            if !hooks_for(&body).unwrap().0.graph {
                wrong.push(body);
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let plain = hooks_for(&format!("{TAG}private void h() {{ }}"))
            .unwrap()
            .0;
        assert!(!plain.graph);
    }

    /// Follow-up review P2-5: Mixin renames a method whose name starts with an
    /// `@Interface` prefix before it merges it, so it overwrites the target's.
    /// The stub is `CLASS`-retained, as sponge-mixin's `@Implements` is.
    #[test]
    fn review_p3_soft_implemented_methods_are_overwrites() {
        let soft = "@Implements(@Interface(iface=Resettable.class,prefix=\"foo$\")) ";
        let base = format!("{soft}BlockBehaviour.BlockStateBase");
        let Some(air) = hooked_answers(&base, "public boolean foo$isAir() { return true; }") else {
            return;
        };
        assert_eq!(air, [false, true, false]);
        for (target, name) in [
            (base.as_str(), "foo$reset"),
            (base.as_str(), "bar$isAir"),
            ("BlockBehaviour.BlockStateBase", "foo$isAir"),
        ] {
            let body = format!("public boolean {name}() {{ return true; }}");
            assert_eq!(hooked_answers(target, &body), Some([false; 3]), "{name}");
        }
        // The graph's own names too.
        for (name, graph) in [("foo$getValue", true), ("foo$reset", false)] {
            let body = format!("public Object {name}(Object p) {{ return null; }}");
            let mut session = probe_session(&format!("{soft}StateHolder"), &body).unwrap();
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            assert_eq!(ctx.block_hooks(&ctor, &[]).unwrap().graph, graph, "{name}");
        }
    }

    /// P1b graphs review P1-1: every block rule judges the launch's own Mixin
    /// selection. The Mixin here is one the runtime's index leaves out (a
    /// `client` entry on a server, as a config plugin Decaf can't run leaves
    /// ferritecore's `FastMapStateHolderMixin`), and only the decisions real
    /// Mixin hands over list it.
    #[test]
    fn a_mixin_only_the_launchs_selection_lists_is_judged() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, Selection};
        const TARGET: &str = "net.minecraft.world.level.block.state.StateHolder";
        // What each rule says of a StateHolder Mixin with a handler on `methods`:
        // whether a block's graph counts, the three answers from a block id, and
        // whether the class is not proved to declare what vanilla's does.
        let judged = |methods: &str,
                      launch: fn(&mut HostSession) -> GameMixins,
                      decisions: Option<&str>| {
            let body = format!(
                "@Inject(method = {{ {methods} }}, at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ }}"
            );
            let jar = probe_jar_listed("client", "StateHolder", "", &body)?;
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            let launch = launch(&mut session);
            session.host_mut().install_game_mixins(launch);
            if let Some(row) = decisions {
                let rows: Vec<String> = (!row.is_empty())
                    .then(|| format!("demo.Probe\t{row}"))
                    .into_iter()
                    .collect();
                session.follow_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
            }
            let mut ctx = session.enter();
            let verified = ctx.state_mixins_verified(&TARGET.replace('.', "/"));
            let answers = answers_hooked(&ctx);
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let graph = ctx.block_hooks(&ctor, &[]).unwrap().graph;
            Some((graph, answers, !verified))
        };
        let (known, uncertain) = (format!("1\t{TARGET}"), "0\t-");
        // Supply the actual selected class. An unresolved launch summary is
        // opaque even if a runtime copy of the class happens to be available.
        let selected = |session: &mut HostSession| {
            let ctx = session.enter();
            let mut selection = Selection::build(
                &std::collections::BTreeMap::from([(
                    "demo/Probe".to_owned(),
                    std::collections::BTreeSet::from([TARGET.replace('.', "/")]),
                )]),
                Vec::new(),
                &|name| ctx.runtime.mixin_class(name),
            );
            selection.judge_graph(
                &crate::runtime::GraphPins::default(),
                &crate::runtime::GraphEvidence {
                    configs: &[crate::runtime::MixinConfig::read(
                        "demo.mixins.json",
                        br#"{"package":"demo"}"#,
                    )],
                    refmaps: &Default::default(),
                    bytes: &|_| None,
                    certain: &|_, _| true,
                    names: None,
                },
            );
            GameMixins::Selected(std::sync::Arc::new(selection))
        };
        let state = "\"getBlock\", \"isAir\"";
        // No launch: the runtime's own index, which does not list it.
        let Some(alone) = judged(state, |_| GameMixins::Absent, None) else {
            return;
        };
        let clear = (false, [false; 3], false);
        assert_eq!(alone, clear);
        // Not handed over yet: everything counts.
        let unknown = Some((true, [true; 3], true));
        assert_eq!(judged(state, |_| GameMixins::Pending, None), unknown);
        assert_eq!(
            judged(state, |_| GameMixins::Pending, Some(&known)),
            unknown
        );
        assert_eq!(judged(state, selected, None), unknown);
        // Applied, or not known to be: judged by what it does.
        let hooked = Some((true, [true, true, false], true));
        assert_eq!(judged(state, selected, Some(&known)), hooked);
        assert_eq!(judged(state, selected, Some(uncertain)), hooked);
        // Harmless whether or not it applies, and declined, for the first two
        // rules. The third accepts only the handlers it lists.
        let harmless = Some((false, [false; 3], true));
        assert_eq!(judged("\"getValues\"", selected, Some(&known)), harmless);
        assert_eq!(judged("\"getValues\"", selected, Some(uncertain)), harmless);
        assert_eq!(judged(state, selected, Some("1\t")), Some(clear));
        // No plugin decided anything: the index is the selection.
        assert_eq!(judged(state, selected, Some("")), Some(clear));
    }

    /// An answer asked for before the selection is handed over is not kept.
    #[test]
    fn a_pending_selection_is_asked_again() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions};
        let Some(mut session) = probe_session("StateHolder", "") else {
            return;
        };
        session.host_mut().install_game_mixins(GameMixins::Pending);
        assert_eq!(answers_hooked(&session.enter()), [true; 3]);
        session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
        session.host_mut().install_game_mixins(GameMixins::Absent);
        assert_eq!(answers_hooked(&session.enter()), [false; 3]);
    }

    /// P1b graphs review, P3: a handler can be handed a graph's array, which
    /// names no field when it is stored into.
    #[test]
    fn a_handler_handed_a_graphs_array_counts() {
        const PROPERTY_ARRAY: &str =
            "net.minecraft.world.level.block.state.properties.Property<?>[]";
        const MODIFY: &str = "@com.llamalad7.mixinextras.injector.ModifyExpressionValue(method = \"getValues\", at = @At(\"HEAD\"))";
        let mut first = true;
        for (name, body, graph) in [
            (
                "stored into",
                format!("{MODIFY} private {PROPERTY_ARRAY} h({PROPERTY_ARRAY} keys) {{ keys[0] = null; return keys; }}"),
                true,
            ),
            (
                "handed on",
                format!("{MODIFY} private {PROPERTY_ARRAY} h({PROPERTY_ARRAY} keys) {{ java.util.Arrays.fill(keys, null); return keys; }}"),
                true,
            ),
            (
                "from a local",
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci, com.llamalad7.mixinextras.sugar.ref.LocalRef<Object[]> keys) { java.util.Arrays.fill(keys.get(), null); }"
                    .into(),
                true,
            ),
            (
                "no array",
                format!("{MODIFY} private Object h(Object value) {{ return value; }}"),
                false,
            ),
        ] {
            let Some(mut session) = probe_session("StateHolder", &body) else {
                assert!(first, "{name}: fixture did not compile");
                return;
            };
            first = false;
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            let hooks = session.enter().block_hooks(&ctor, &[]).unwrap();
            assert_eq!(hooks.graph, graph, "{name}");
        }
    }

    /// Follow-up review P2-6: both rules excuse unknown calls because all code
    /// merged into the class was read, so merged code the walk had to leave
    /// unread is no proof: a class nested in the Mixin that the jar lacks
    /// ([`probe_jar`] leaves `Gone` out).
    #[test]
    fn review_p3_unread_merged_code_is_no_proof() {
        let handler = |nested: &str| {
            format!(
                "@Inject(method = \"getValues\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ Object o = new {nested}(); }}\n\
                 static class {nested} {{ }}"
            )
        };
        let Some(here) = hooked_answers("StateHolder", &handler("Here")) else {
            return;
        };
        assert_eq!(here, [false; 3]);
        assert_eq!(
            hooked_answers("StateHolder", &handler("Gone")),
            Some([true, true, false])
        );
        for (nested, graph) in [("Here", false), ("Gone", true)] {
            let mut session = probe_session("StateHolder", &handler(nested)).unwrap();
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            assert_eq!(
                ctx.block_hooks(&ctor, &[]).unwrap().graph,
                graph,
                "{nested}"
            );
        }
    }

    /// 1220c review P2-2: javac 11+ gives a class nested in the Mixin direct
    /// access to the Mixin's private members, so a store or an array read can
    /// sit in a method the handler only creates an instance for. Harmless
    /// nested classes, and other mod classes, stay proved.
    #[test]
    fn review_p3_nested_classes_a_handler_creates_are_read() {
        let hooks_for = |target: &str, body: &str| -> Option<BlockHooks> {
            let mut session = probe_session(target, body)?;
            let mut ctx = session.enter();
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap())
        };
        let values = "@Shadow @Final private Comparable<?>[] propertyValues;\n\
             static void later(Object o) { }\n\
             @Inject(method = \"getValues\", at = @At(\"HEAD\"))\n";
        let mut first = true;
        for (name, body, graph) in [
            (
                "anonymous store into a graph array",
                "private void h(CallbackInfo ci) { later(new Runnable() { public void run() { propertyValues[0] = null; } }); }",
                true,
            ),
            (
                "inherited from a nested superclass",
                "private void h(CallbackInfo ci) { later(new Leaf()); }\n\
                 private class Base { public void run() { propertyValues[0] = null; } }\n\
                 private class Leaf extends Base { }",
                true,
            ),
            (
                "constructor reference",
                "private void h(CallbackInfo ci) { java.util.function.Supplier<Object> s = Taker::new; }\n\
                 private class Taker { Object take() { return propertyValues; } }",
                true,
            ),
            (
                "created inside another nested class",
                "private void h(CallbackInfo ci) { later(new Runnable() { public void run() { later(new Runnable() { public void run() { propertyValues[0] = null; } }); } }); }",
                true,
            ),
            (
                "reflection in a nested class",
                "private void h(CallbackInfo ci) { later(new Runnable() { public void run() { try { Helper.poke(this); } catch (Exception e) { } } }); }",
                true,
            ),
            (
                "harmless nested class",
                "private void h(CallbackInfo ci) { later(new Runnable() { int[] own = new int[1]; public void run() { own[0]++; Counter.bump(); ((Resettable) (Object) this).reset(); } }); }",
                false,
            ),
            (
                "another mod class",
                "private void h(CallbackInfo ci) { later(new Helper()); }",
                false,
            ),
        ] {
            let Some(hooks) = hooks_for("StateHolder", &format!("{values}{body}")) else {
                assert!(first, "{name}: fixture did not compile");
                return;
            };
            first = false;
            assert_eq!(hooks.graph, graph, "{name}");
        }
        // The same for Block's default state.
        for (name, run, register) in [
            ("field store", "defaultBlockState = null;", true),
            ("method call", "registerDefaultState(null);", true),
            ("harmless", "Counter.bump();", false),
        ] {
            let body = format!(
                "@Shadow private BlockState defaultBlockState;\n\
                 @Shadow protected abstract void registerDefaultState(BlockState s);\n\
                 static void later(Object o) {{ }}\n\
                 @Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ later(new Runnable() {{ public void run() {{ {run} }} }}); }}"
            );
            let hooks = hooks_for("Block", &body).unwrap();
            assert!(!hooks.graph, "{name}");
            assert_eq!(hooks.register, register, "{name}");
        }
    }

    /// w1220-p1b, F-1: an accessor getter that hands out a graph's array
    /// (ferritecore's `StateHolderAccess.getPropertyKeys`) keeps the graph only
    /// when the launch scanned the pack and nothing stores into the array.
    #[test]
    fn an_array_accessor_keeps_the_graph_only_with_the_packs_proof() {
        use crate::runtime::{GameMixins, PackScan, Selection};
        const KEYS: &str = "[Lnet/minecraft/world/level/block/state/properties/Property;";
        // Whether the graph counts, with the selection the launcher makes from `scan`.
        let graph = |scan: Option<PackScan>| -> Option<bool> {
            let mut session = probe_session(
                "StateHolder",
                "@org.spongepowered.asm.mixin.gen.Accessor(\"propertyKeys\") public abstract net.minecraft.world.level.block.state.properties.Property<?>[] keys();",
            )?;
            session.follow_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::default());
            let mut ctx = session.enter();
            if let Some(scan) = scan {
                let runtime = std::collections::BTreeMap::from([(
                    "demo/Probe".to_owned(),
                    std::collections::BTreeSet::from([
                        "net/minecraft/world/level/block/state/StateHolder".to_owned(),
                    ]),
                )]);
                let mut selection =
                    Selection::build(&runtime, Vec::new(), &|name| ctx.runtime.class(name));
                selection.judge_graph(
                    &crate::runtime::GraphPins::default(),
                    &crate::runtime::GraphEvidence {
                        configs: &[crate::runtime::MixinConfig::read(
                            "demo.mixins.json",
                            br#"{"package":"demo"}"#,
                        )],
                        refmaps: &Default::default(),
                        bytes: &|_| None,
                        certain: &|_, _| true,
                        names: None,
                    },
                );
                let accessors = selection.array_accessors();
                assert_eq!(accessors.len(), 1);
                assert_eq!(accessors[0].array(), Some(KEYS));
                let unproved = selection.prove_arrays(&scan);
                assert_eq!(
                    unproved.is_empty(),
                    scan.never_stored(&accessors[0]).is_ok()
                );
                ctx.runtime
                    .host
                    .install_game_mixins(GameMixins::Selected(std::sync::Arc::new(selection)));
            }
            let ctor = MethodRef {
                owner: BLOCK_CLASS.into(),
                name: "<init>".into(),
                descriptor: BLOCK_INIT.descriptor.into(),
            };
            Some(ctx.block_hooks(&ctor, &[]).unwrap().graph)
        };
        let Some(unscanned) = graph(None) else {
            return;
        };
        assert!(unscanned);
        assert_eq!(graph(Some(PackScan::new([KEYS.to_owned()]))), Some(false));
        let mut unread = PackScan::new([KEYS.to_owned()]);
        unread.fail("a jar it could not open".into());
        assert_eq!(graph(Some(unread)), Some(true));
    }

    /// Review R-P2-2: BlockStateProperties.<clinit> builds HORIZONTAL_FACING
    /// with `Direction$Plane.HORIZONTAL` as the filter (javap 26.3), and
    /// every enum property from its class's `values()`. A Mixin that may
    /// change those mixes every captured property; one on an unrelated
    /// method does not.
    #[test]
    fn verified_block_property_values_read_their_value_classes() {
        let mixed = |target: &str, body: &str| -> Option<bool> {
            let mut session = probe_session(target, body)?;
            let ctx = session.enter();
            Some(ctx.mixed_sources()(PROPERTIES))
        };
        let (direction, plane) = (
            "net.minecraft.core.Direction",
            "net.minecraft.core.Direction.Plane",
        );
        let Some(test_hook) = mixed(
            plane,
            "@Inject(method = \"test\", at = @At(\"HEAD\"), cancellable = true)\n\
             private void h(net.minecraft.core.Direction d, CallbackInfo ci) { }",
        ) else {
            return;
        };
        assert!(test_hook);
        for (target, body, expect) in [
            (
                direction,
                "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
                 private static void h(CallbackInfo ci) { }",
                true,
            ),
            (
                direction,
                "@Inject(method = \"*\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) { }",
                true,
            ),
            (
                plane,
                "public boolean test(net.minecraft.core.Direction d) { return false; }",
                true,
            ),
            // A Lithium-style overwrite of an unrelated method.
            (
                direction,
                "public net.minecraft.core.Direction getOpposite() { return null; }",
                false,
            ),
        ] {
            assert_eq!(mixed(target, body), Some(expect), "{target}: {body}");
        }
    }

    /// Macaw's roofs: `RoofBlock.isRoof` asks `getBlock() instanceof RoofBlock` of each
    /// neighbour. Of a vanilla block whose class is known, the "no" is exact while nothing may
    /// have changed that class's superclasses. Everything else is still counted, and so is every
    /// cast.
    #[test]
    fn a_vanilla_block_is_no_instance_of_a_jars_class_while_its_superclasses_stand() {
        use crate::runtime::{GameMixins, HostKind, HostRef, LaunchMixinDecisions, Selection};
        use std::collections::{BTreeMap, BTreeSet};
        use std::sync::Arc;
        const AIR: &str = "minecraft:air";
        const AIR_CLASS: &str = "net/minecraft/world/level/block/AirBlock";
        const BLOCKS: &str = "net/minecraft/world/level/block/Blocks";
        const ROOF: &str = "demo/ModBlock";
        const EXACT: (bool, usize) = (false, 0);
        const COUNTED: (bool, usize) = (false, 1);
        type Edit<'a> = &'a dyn Fn(&mut Selection);

        // A Mixin class on Block, with an interface of its own.
        let Some(jar) = probe_jar("Block", " implements Resettable", "public void reset() { }")
        else {
            return;
        };
        let launch = |edit: Edit| {
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            session.follow_launch_mixin_decisions(
                LaunchMixinDecisions::parse(&[
                    "demo.Probe\t1\tnet.minecraft.world.level.block.Block".to_owned(),
                ])
                .unwrap(),
            );
            let selection = {
                let ctx = session.enter();
                let mut selection = Selection::build(
                    &BTreeMap::from([(
                        "demo/Probe".to_owned(),
                        BTreeSet::from([BLOCK_CLASS.to_owned()]),
                    )]),
                    Vec::new(),
                    &|name| ctx.runtime.mixin_class(name),
                );
                edit(&mut selection);
                selection
            };
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(Arc::new(selection)));
            session
        };
        let ask = |session: &mut HostSession, id: &str, wanted: &str| {
            let block = Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                format!("game/block/{id}"),
            ));
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let answer = ctx.carrier_instance_of(&block, wanted).unwrap();
            (answer, ctx.host().unknown_host_call_count() - before)
        };

        // `AirBlock`, `Block` itself and a deeper chain.
        let mut session = launch(&|_| ());
        for id in [
            AIR,
            "minecraft:stone",
            "minecraft:oak_fence",
            // No constant of `Blocks` holds it. Its class is in `vanilla_block_order.rs`.
            "minecraft:white_wool",
        ] {
            assert_eq!(ask(&mut session, id, ROOF), EXACT, "{id}");
        }
        // An added interface is still found, and a cast is still counted.
        let added = ask(&mut session, "minecraft:stone", "demo/Resettable");
        assert_eq!(added, (true, 0));
        {
            let block = Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                "game/block/minecraft:air",
            ));
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            assert!(ctx.carrier_check_cast(&block, ROOF).unwrap().is_some());
            assert_eq!(ctx.host().unknown_host_call_count() - before, 1);
        }
        for (id, wanted, why) in [
            (AIR, "demo/Layers", "an interface no Mixin is known to add"),
            (AIR, "demo/Probe", "a Mixin class"),
            (AIR, "demo/Missing", "a class no jar holds"),
        ] {
            assert_eq!(ask(&mut session, id, wanted), COUNTED, "{why}");
        }

        // What may have changed the block's class, or a superclass of it.
        let edited: Edit = &|s| {
            s.replace_mixins(|_, m| Some(Arc::new(m.opaque("its plugin may edit it".into()))));
        };
        let judged = |config: &'static str| {
            move |s: &mut Selection| {
                s.replace_mixins(|_, m| Some(Arc::new(m.opaque("its super-Mixin".into()))));
                s.judge_graph(
                    &crate::runtime::GraphPins::default(),
                    &crate::runtime::GraphEvidence {
                        configs: &[crate::runtime::MixinConfig::read(
                            "demo.mixins.json",
                            config.as_bytes(),
                        )],
                        refmaps: &Default::default(),
                        bytes: &|_| None,
                        certain: &|_, _| true,
                        names: None,
                    },
                );
            }
        };
        let incomplete = |class: &'static str| {
            move |s: &mut Selection| s.mark_incomplete(&[class.to_owned()].into())
        };
        let cases: [(Edit, (bool, usize), &str); 7] = [
            (edited, COUNTED, "a plugin may edit Block"),
            (
                &judged(r#"{"package":"demo"}"#),
                EXACT,
                "opaque for another reason, and no plugin",
            ),
            (
                &judged(r#"{"package":"demo","plugin":"demo.Plugin"}"#),
                COUNTED,
                "an unread plugin",
            ),
            (&incomplete(AIR_CLASS), COUNTED, "unseen Mixins on AirBlock"),
            (&incomplete(BLOCK_CLASS), COUNTED, "unseen Mixins on Block"),
            (
                &incomplete(BEHAVIOUR),
                COUNTED,
                "unseen Mixins on BlockBehaviour",
            ),
            (&incomplete(BLOCKS), COUNTED, "unseen Mixins on Blocks"),
        ];
        for (edit, expected, why) in cases {
            assert_eq!(ask(&mut launch(edit), AIR, ROOF), expected, "{why}");
        }
        let wool = ask(
            &mut launch(&incomplete(
                "net/minecraft/world/level/block/ColorCollection",
            )),
            "minecraft:white_wool",
            ROOF,
        );
        assert_eq!(wool, COUNTED, "unseen Mixins on what makes the wools");

        // With every type above the block known, the answer is known for a type of the game, of
        // the JDK or of a jar. The caller knows that no Mixin adds it.
        let is = |session: &mut HostSession, id: &str, wanted: &str, injected: Option<&str>| {
            let block = Value::Host(HostRef::new(
                HostKind::GameRegistryObject,
                format!("game/block/{id}"),
            ));
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let in_game = wanted == "net/minecraft/world/item/Item";
            let answer = ctx
                .carrier_block_instance(&block, wanted, injected, in_game)
                .unwrap();
            assert_eq!(ctx.host().unknown_host_call_count(), before);
            answer
        };
        const FENCE: &str = "minecraft:oak_fence";
        const LAYERS: &str = "demo/Layers";
        const LIKE: &str = "net/minecraft/world/level/ItemLike";
        let mut session = launch(&|_| ());
        for (id, wanted, answer) in [
            (FENCE, "net/minecraft/world/level/block/FenceBlock", true),
            (
                FENCE,
                "net/minecraft/world/level/block/CrossCollisionBlock",
                true,
            ),
            (FENCE, "net/minecraft/world/level/block/BucketPickup", true),
            (FENCE, LIKE, true),
            (FENCE, "net/minecraft/world/level/block/WallBlock", false),
            (FENCE, "net/minecraft/world/level/block/EntityBlock", false),
            (AIR, "net/minecraft/world/level/block/FenceBlock", false),
            (
                "minecraft:white_wool",
                "net/minecraft/world/level/block/FenceBlock",
                false,
            ),
            (AIR, "net/minecraft/world/item/Item", false),
            (AIR, "java/lang/Comparable", false),
            (AIR, LAYERS, false),
            (AIR, ROOF, false),
        ] {
            assert_eq!(
                is(&mut session, id, wanted, None),
                Some(answer),
                "{id} {wanted}"
            );
        }
        for (wanted, injected, why) in [
            ("demo/Probe", None, "a Mixin class"),
            ("demo/Missing", None, "a class no jar holds"),
            ("net/minecraft/client/Minecraft", None, "not in this game"),
            (
                LAYERS,
                Some(";net.minecraft.world.level.block.Block;"),
                "a tweak adds it",
            ),
        ] {
            assert_eq!(is(&mut session, AIR, wanted, injected), None, "{why}");
        }
        let elsewhere = Some(";net.minecraft.world.level.block.FenceBlock;");
        assert_eq!(is(&mut session, AIR, LAYERS, elsewhere), Some(false));
        assert_eq!(is(&mut session, "demo:lamp", LAYERS, None), None);
        for (edit, why) in [
            (edited, "a plugin may edit Block"),
            (&incomplete(LIKE), "unseen Mixins on an interface"),
            (&incomplete(BLOCKS), "unseen Mixins on Blocks"),
        ] {
            for wanted in [LAYERS, AIR_CLASS] {
                assert_eq!(is(&mut launch(edit), AIR, wanted, None), None, "{why}");
            }
        }
        let mut session = launch(&|_| ());
        session.host_mut().note_late_selection();
        assert_eq!(is(&mut session, AIR, LAYERS, None), None, "a late config");

        // The launch itself: not handed over, changed since, or NeoForge's classes.
        for mixins in [GameMixins::Pending, GameMixins::Absent] {
            let mut session = launch(&|_| ());
            session.host_mut().install_game_mixins(mixins);
            assert_eq!(ask(&mut session, AIR, ROOF), COUNTED);
        }
        let mut session = launch(&|_| ());
        session.clear_launch_mixin_decisions();
        assert_eq!(ask(&mut session, AIR, ROOF), COUNTED, "no decisions");
        let mut session = launch(&|_| ());
        session.host_mut().note_late_selection();
        assert_eq!(ask(&mut session, AIR, ROOF), COUNTED, "a late config");
        let mut session = launch(&|_| ());
        session.host_mut().neoforge_game_classes = Some(true);
        assert_eq!(ask(&mut session, AIR, ROOF), COUNTED, "NeoForge");

        // A jar that supplies a class of the chain.
        let Some(copy) = javac_release(
            "21",
            "own-block",
            &[(
                "net/minecraft/world/level/block/Block.java",
                "package net.minecraft.world.level.block; public class Block {}",
            )],
        ) else {
            return;
        };
        let copy = NativeJar::from_classes(copy.values().map(|b| ClassFile::parse(b).unwrap()));
        let mut session = launch(&|_| ());
        session.host_mut().link_jar("own-block", &copy).unwrap();
        assert!(
            session
                .host_mut()
                .linked_classes()
                .contains_key(BLOCK_CLASS)
        );
        assert_eq!(ask(&mut session, AIR, ROOF), COUNTED, "a jar's own Block");
    }

    /// P3 follow-up: `checkcast::mixin_adds_interface` (reached on HotSpot via
    /// `Bridge.carrierInstanceOf` / `Bridge.carrierCheckCast` on id-only blocks
    /// and block states) must never give an uncounted `true` for a Mixin still
    /// in `mixins_targeting` whose launch decision is uncertain or pending.
    #[test]
    fn an_uncertain_mixin_never_answers_carrier_instanceof_or_checkcast_uncounted() {
        use crate::runtime::{GameMixins, HostKind, HostRef, LaunchMixinDecisions, Selection};
        const RESETTABLE: &str = "demo/Resettable";
        const STONE_BLOCK: &str = "game/block/minecraft:stone";
        const STONE_STATE: &str = "game/block-state/minecraft:stone";
        const STONE_DEFAULT: &str = "game/default-block-state/minecraft:stone";
        let selected = GameMixins::Selected(std::sync::Arc::new(Selection::build(
            &Default::default(),
            Vec::new(),
            &|_| None,
        )));

        // Duck-interface Mixin implementing `demo/Resettable` on both `Block`
        // and `BlockState`: listed in `mixins`, so it stays in `mixins_targeting`
        // even when `LaunchMixinDecisions` marks it uncertain (`0\t-`).
        for (target_src, target_dot, target_internal, handles) in [
            (
                "Block",
                "net.minecraft.world.level.block.Block",
                BLOCK_CLASS,
                &[STONE_BLOCK][..],
            ),
            (
                "BlockState",
                "net.minecraft.world.level.block.state.BlockState",
                "net/minecraft/world/level/block/state/BlockState",
                &[STONE_STATE, STONE_DEFAULT][..],
            ),
        ] {
            let Some(jar) = probe_jar(
                target_src,
                " implements Resettable",
                "public void reset() { }",
            ) else {
                return;
            };
            let check = |launch: &GameMixins, decisions: Option<&str>| {
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let mut session = session_linking(&jar, host);
                session.host_mut().install_game_mixins(launch.clone());
                if let Some(row) = decisions {
                    let rows: Vec<String> = (!row.is_empty())
                        .then(|| format!("demo.Probe\t{row}"))
                        .into_iter()
                        .collect();
                    session
                        .follow_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
                }
                let mut ctx = session.enter();
                // Verify the setup pins the actual gap: the uncertain mixin is still
                // present in `mixins_targeting`, not dropped.
                if decisions == Some("0\t-") {
                    assert_eq!(
                        ctx.runtime.mixins_targeting(target_internal),
                        ["demo/Probe".to_owned()],
                        "{target_src}: uncertain mixin should still be in mixins_targeting"
                    );
                }
                let mut results = Vec::new();
                for &key in handles {
                    let value = Value::Host(HostRef::new(HostKind::GameRegistryObject, key));
                    let before = ctx.host().unknown_host_call_count();
                    let inst = ctx.carrier_instance_of(&value, RESETTABLE).unwrap();
                    let inst_counted = ctx.host().unknown_host_call_count() - before;
                    let before = ctx.host().unknown_host_call_count();
                    let cast = ctx.carrier_check_cast(&value, RESETTABLE).unwrap();
                    let cast_counted = ctx.host().unknown_host_call_count() - before;
                    results.push((inst, inst_counted, cast.is_some(), cast_counted));
                }
                results
            };

            let known = format!("1\t{target_dot}");
            let counted = vec![(false, 1, true, 1); handles.len()];
            let uncounted_yes = vec![(true, 0, false, 0); handles.len()];

            // Uncertain launch decision (`0\t-`): must count, never uncounted true.
            assert_eq!(
                check(&selected, Some("0\t-")),
                counted,
                "{target_src}: uncertain under Selected"
            );
            assert_eq!(
                check(&GameMixins::Absent, Some("0\t-")),
                counted,
                "{target_src}: uncertain under Absent"
            );
            // Pending / missing launch decisions: must count.
            assert_eq!(
                check(&GameMixins::Pending, None),
                counted,
                "{target_src}: pending without decisions"
            );
            assert_eq!(
                check(&GameMixins::Pending, Some(&known)),
                counted,
                "{target_src}: pending with decisions"
            );
            assert_eq!(
                check(&selected, None),
                counted,
                "{target_src}: selected without decisions"
            );
            // Declined launch decision (`1\t`): counted (no mixin adds interface).
            assert_eq!(
                check(&selected, Some("1\t")),
                counted,
                "{target_src}: declined"
            );
            // Controls: certain Applies (`1\t<target>`), no-plugin launch (`""`),
            // and pure interpreter (`Absent`, `None`) answer uncounted true.
            assert_eq!(
                check(&selected, Some(&known)),
                uncounted_yes,
                "{target_src}: certain applies"
            );
            assert_eq!(
                check(&selected, Some("")),
                uncounted_yes,
                "{target_src}: no-plugin launch"
            );
            assert_eq!(
                check(&GameMixins::Absent, None),
                uncounted_yes,
                "{target_src}: pure interpreter"
            );
        }

        // Held jar class (`demo/Helper` extends `Object`) with an uncertain Mixin
        // implementing `demo/Resettable`: `checkcast` / `known_instance_of` must
        // stay unknown (counted), neither uncounted true nor uncounted false.
        if let Some(jar) = probe_jar(
            "Helper",
            " implements Resettable",
            "public void reset() { }",
        ) {
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            session.host_mut().install_game_mixins(selected);
            session.follow_launch_mixin_decisions(
                LaunchMixinDecisions::parse(&["demo.Probe\t0\t-".into()]).unwrap(),
            );
            let ctx = session.enter();
            let obj = Value::Host(HostRef::new(HostKind::JarObject, "demo/Helper#1"));
            assert_eq!(
                ctx.runtime.known_instance_of(&obj, RESETTABLE),
                None,
                "held class with uncertain mixin must be unknown, not yes or no"
            );
            let before = ctx.host().unknown_host_call_count();
            ctx.runtime.checkcast(&obj, RESETTABLE).unwrap();
            assert_eq!(
                ctx.host().unknown_host_call_count() - before,
                1,
                "checkcast on held class with uncertain mixin must count"
            );
        }

        // Accessor-interface Mixin (`mixin.name == target`) on `Block`: same
        // certainty rule when the launch decision is uncertain.
        let accessor_source =
            format!("{HEADER}@Mixin(Block.class)\npublic interface Probe {{\n}}\n");
        let mut sources: Vec<(&str, &str)> = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.push(("demo/Probe.java", &accessor_source));
        if let Some(classes) = javac_release("21", "block-hooks", &sources) {
            use std::io::Write as _;
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, bytes) in &classes {
                if name.starts_with("demo/") {
                    zip.start_file(format!("{name}.class"), opts).unwrap();
                    zip.write_all(bytes).unwrap();
                }
            }
            for (name, bytes) in [
                (
                    "demo.mixins.json",
                    br#"{"package":"demo","mixins":["Probe"]}"#.as_slice(),
                ),
                (
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#,
                ),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            let jar = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
            let selected = GameMixins::Selected(std::sync::Arc::new(Selection::build(
                &Default::default(),
                Vec::new(),
                &|_| None,
            )));
            let run = |row: &str| {
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let mut session = session_linking(&jar, host);
                session.host_mut().install_game_mixins(selected.clone());
                session.follow_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[format!("demo.Probe\t{row}")]).unwrap(),
                );
                let mut ctx = session.enter();
                let block = Value::Host(HostRef::new(HostKind::GameRegistryObject, STONE_BLOCK));
                let before = ctx.host().unknown_host_call_count();
                let inst = ctx.carrier_instance_of(&block, "demo/Probe").unwrap();
                let inst_c = ctx.host().unknown_host_call_count() - before;
                let before = ctx.host().unknown_host_call_count();
                let cast = ctx.carrier_check_cast(&block, "demo/Probe").unwrap();
                let cast_c = ctx.host().unknown_host_call_count() - before;
                (inst, inst_c, cast.is_some(), cast_c)
            };
            assert_eq!(run("0\t-"), (false, 1, true, 1), "uncertain accessor");
            assert_eq!(
                run("1\tnet.minecraft.world.level.block.Block"),
                (true, 0, false, 0),
                "certain accessor"
            );
        }
    }

    #[test]
    fn loader_target_interface_ancestry_and_kind_survive_selection_round_trip() {
        use crate::runtime::host_ref::ClassHierarchy;
        use crate::runtime::{GameMixins, HostKind, HostRef, LaunchMixinDecisions, Selection, Supplied};
        const TARGET: &str = "demo/Target";
        const MID: &str = "demo/Middle";
        let compile = |parents: &str| {
            let target = format!("package demo; public interface Target extends {parents} {{}}");
            let mut sources = GAME.to_vec();
            sources.extend_from_slice(&[
                ("demo/Target.java", &target),
                (
                    "demo/Types.java",
                    r#"package demo;
                    interface Old {}
                    interface Added {}
                    interface Middle extends Added {}
                    class Impl implements Target {}
                    class Base {}
                    interface Direct {}"#,
                ),
                (
                    "demo/Helper.java",
                    r#"package demo;
                    public class Helper extends Base implements Direct {
                        public static boolean kind(Class<?> c) { return c.isInterface(); }
                        public static boolean root(Class<?> c) { return c.getSuperclass() == null; }
                        public static boolean inherited() {
                            Class<?> c = Target.class.getInterfaces()[0];
                            return c.isInterface() && c.getSuperclass() == null
                                && Added.class.isAssignableFrom(c);
                        }
                    }"#,
                ),
                (
                    "patch/Probes.java",
                    r#"package patch;
                    import org.spongepowered.asm.mixin.Mixin;
                    @Mixin(demo.Target.class) interface Probe { default int number() { return 1; } }
                    @Mixin(demo.Helper.class) class Other {}"#,
                ),
            ]);
            javac_release("21", "loader-targets", &sources)
        };
        let Some(mut base) = compile("Old") else {
            return;
        };
        base.retain(|n, _| n != MID && (n.starts_with("demo/") || n.starts_with("patch/")));
        let jar = classes_jar(&base, r#"{"package":"patch","mixins":["Probe","Other"]}"#);
        let files = compile("Middle").unwrap();
        let probe = ClassFile::parse(&files["patch/Probe"]).unwrap();
        let other = ClassFile::parse(&files["patch/Other"]).unwrap();
        let lookup = |name: &str| match name {
            "patch/Probe" => Some(&probe),
            "patch/Other" => Some(&other),
            _ => None,
        };
        let mut session = session_linking(&jar, StdHost::with_counted_history());
        session.follow_launch_mixin_decisions(
            LaunchMixinDecisions::parse(&[
                "patch.Probe\t1\tdemo.Target".into(),
                "patch.Other\t1\tdemo.Helper".into(),
            ])
            .unwrap(),
        );
        let selected = session.enter().selected_game_mixins();
        for missing in ["", TARGET, MID, "demo/Added"] {
            let mut fresh = Selection::build(&selected, vec![], &lookup);
            let seen = std::cell::RefCell::new(std::collections::BTreeSet::new());
            fresh.resolve_graph_classes(&lookup, &|name| {
                assert!(seen.borrow_mut().insert(name.to_owned()));
                if name == missing {
                    return Some(Supplied::Unknown("ambiguous".into()));
                }
                files.get(name).cloned().map(Supplied::Mod)
            });
            assert!(!seen.borrow().contains("demo/Old"));
            let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
            for selection in [fresh, decoded] {
                session
                    .host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
                let mut ctx = session.enter();
                let rt = &mut ctx.runtime;
                assert!(rt.interface_extends(TARGET, "demo/Old"));
                assert!(rt.class(MID).is_none());
                let held = Value::Host(HostRef::new(HostKind::JarObject, "demo/Impl#1"));
                for (parent, expected) in [("demo/Old", false), ("demo/Added", true)] {
                    let answer = missing.is_empty().then_some(expected);
                    assert_eq!(
                        rt.known_instance_of(&held, parent),
                        answer,
                        "{missing} {parent}"
                    );
                    assert_eq!(rt.class_known_instance_of(TARGET, parent), answer);
                }
                assert_eq!(
                    rt.declared_interfaces(TARGET),
                    (missing != TARGET).then(|| vec![MID.into()])
                );
                assert_eq!(
                    rt.class_known_instance_of("demo/Helper", "demo/Direct"),
                    Some(true)
                );
                assert_eq!(
                    rt.class_known_instance_of("demo/Helper", "demo/Base"),
                    Some(true)
                );
                assert_eq!(rt.class_is_interface("patch/Probe"), Some(true));
                for (name, expected) in [
                    (TARGET, true),
                    ("demo/Helper", false),
                    ("patch/Other", false),
                ] {
                    for method in ["kind", "root"] {
                        let before = rt.host.unknown_host_call_count();
                        let result = rt.invoke(
                            "demo/Helper",
                            method,
                            "(Ljava/lang/Class;)Z",
                            None,
                            &[crate::runtime::host_class::class_value(name)],
                        );
                        assert_eq!(
                            rt.host.unknown_host_call_count() - before,
                            usize::from(name == missing),
                            "{name} {method} {missing}: {result:?}"
                        );
                        if name != missing {
                            assert_eq!(result.unwrap(), Value::Int(i32::from(expected)));
                        }
                    }
                }
                if missing.is_empty() {
                    let before = rt.host.unknown_host_call_count();
                    assert_eq!(
                        rt.invoke("demo/Helper", "inherited", "()Z", None, &[])
                            .unwrap(),
                        Value::Int(1)
                    );
                    assert_eq!(rt.host.unknown_host_call_count(), before);
                }
            }
        }
    }

    #[test]
    fn loader_superclass_chain_replaces_base_interfaces_for_type_checks_only() {
        use crate::runtime::host_ref::ClassHierarchy;
        use crate::runtime::{GameMixins, HostKind, HostRef, LaunchMixinDecisions, Selection, Supplied};
        let compile = |interface: &str| {
            let source = format!(
                "package demo;
                 interface Old {{}}
                 interface Added {{}}
                 class Base implements {interface} {{}}
                 class Middle extends Base {{}}
                 public class Leaf extends Middle {{}}"
            );
            javac_release(
                "21",
                "loader-superclass",
                &[
                    ("demo/Leaf.java", &source),
                    (
                        "patch/Probe.java",
                        "package patch; @org.spongepowered.asm.mixin.Mixin(demo.Leaf.class) abstract class Probe {}",
                    ),
                ],
            )
        };
        let Some(mut base) = compile("Old") else {
            return;
        };
        base.retain(|name, _| name.starts_with("demo/") || name == "patch/Probe");
        let jar = classes_jar(&base, r#"{"package":"patch","mixins":["Probe"]}"#);
        let mut session = session_linking(&jar, StdHost::with_counted_history());
        session.follow_launch_mixin_decisions(
            LaunchMixinDecisions::parse(&["patch.Probe\t1\tdemo.Leaf".into()]).unwrap(),
        );
        let selected = session.enter().selected_game_mixins();
        let files = compile("Added").unwrap();
        let probe = ClassFile::parse(&files["patch/Probe"]).unwrap();
        let lookup = |name: &str| (name == "patch/Probe").then_some(&probe);
        let held = Value::Host(HostRef::new(HostKind::JarObject, "demo/Leaf#1"));
        for missing in ["", "demo/Middle", "demo/Base", "demo/Added"] {
            let mut fresh = Selection::build(&selected, vec![], &lookup);
            fresh.resolve_graph_classes(&lookup, &|name| {
                if name == missing {
                    return None;
                }
                files.get(name).cloned().map(Supplied::Parent)
            });
            let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
            for selection in [fresh, decoded] {
                session
                    .host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
                let ctx = session.enter();
                let rt = &ctx.runtime;
                assert!(rt.class_is_instance("demo/Leaf", "demo/Old"));
                for (name, member) in [("demo/Old", false), ("demo/Added", true)] {
                    let answer = missing.is_empty().then_some(member);
                    assert_eq!(
                        rt.known_instance_of(&held, name),
                        answer,
                        "{name} {missing}"
                    );
                    assert_eq!(rt.class_known_instance_of("demo/Leaf", name), answer);
                }
                if missing.is_empty() {
                    assert_eq!(
                        rt.declared_interfaces("demo/Base"),
                        Some(vec!["demo/Added".into()])
                    );
                }
            }
        }
    }

    #[test]
    fn loader_type_proofs_survive_selection_round_trip() {
        use crate::runtime::{
            Assignable, GameMixins, HostKind, HostRef, LaunchMixinDecisions, Selection, Supplied,
        };
        const TARGET: &str = "demo/Helper";
        const CHILD: &str = "demo/Child";
        const PARENT: &str = "demo/Parent";
        let compile = |parent: &str, annotation: &str, implements: &str| {
            let child = format!("package demo; public interface Child {parent} {{}}");
            let mixin = format!("package patch; import org.spongepowered.asm.mixin.*;
                @Mixin(demo.Helper.class) {annotation} public abstract class Probe {implements} {{}}");
            let mut sources = GAME.to_vec();
            sources.extend_from_slice(MOD);
            sources.extend_from_slice(ANSWER_STUBS);
            sources.extend_from_slice(&[
                (
                    "demo/Parent.java",
                    "package demo; public interface Parent {}",
                ),
                ("demo/Child.java", &child),
                ("patch/Probe.java", &mixin),
            ]);
            javac_release("21", "loader-types", &sources)
        };
        let Some(mut base) = compile("extends Parent", "", "implements demo.Child") else {
            return;
        };
        base.retain(|n, _| n.starts_with("demo/") || n == "patch/Probe");
        let jar = classes_jar(&base, r#"{"package":"patch","mixins":["Probe"]}"#);
        let soft = compile(
            "",
            r#"@Implements(@Interface(iface=demo.Child.class, prefix="child$"))"#,
            "",
        )
        .unwrap();
        let mut session = session_linking(&jar, StdHost::with_counted_history());
        session.follow_launch_mixin_decisions(
            LaunchMixinDecisions::parse(&["patch.Probe\t1\tdemo.Helper".into()]).unwrap(),
        );
        let selected = session.enter().selected_game_mixins();
        for (files, missing, expected) in [
            (&soft, "", Some(false)),
            (&base, "", Some(true)),
            (&base, CHILD, None),
            (&base, PARENT, None),
            (&base, "patch/Probe", None),
        ] {
            let probe = ClassFile::parse(&files["patch/Probe"]).unwrap();
            let lookup = |name: &str| (name == "patch/Probe").then_some(&probe);
            let mut fresh = Selection::build(&selected, vec![], &lookup);
            fresh.resolve_graph_classes(&lookup, &|name| {
                if name == missing {
                    return Some(Supplied::Unknown("ambiguous".into()));
                }
                files.get(name).cloned().map(Supplied::Mod)
            });
            let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
            for selection in [fresh, decoded] {
                session
                    .host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
                let mut ctx = session.enter();
                let rt = &mut ctx.runtime;
                // Dispatch and its memoized ancestry still use the base classes.
                assert!(rt.interface_extends(CHILD, PARENT));
                let object = Value::Host(HostRef::new(HostKind::JarObject, "demo/Helper#1"));
                assert_eq!(rt.known_instance_of(&object, PARENT), expected);
                for source in [TARGET, CHILD] {
                    if source == CHILD && missing == "patch/Probe" {
                        continue;
                    }
                    let result = match rt.class_assignable(PARENT, source, 0) {
                        Assignable::Known(answer) => Some(answer),
                        Assignable::Counted => None,
                        Assignable::Host => panic!("delegated held class"),
                    };
                    assert_eq!(result, expected, "{source} {missing}");
                }
                let before = rt.host.unknown_host_call_count();
                assert_eq!(
                    rt.checkcast(&object, PARENT).is_ok(),
                    expected != Some(false)
                );
                assert_eq!(
                    rt.host.unknown_host_call_count() - before,
                    usize::from(expected.is_none())
                );
                assert_eq!(
                    rt.mixin_added_interfaces(TARGET),
                    (expected.is_some() || missing == PARENT).then(|| vec![CHILD.into()])
                );
                let get_interfaces = MethodRef {
                    owner: "java/lang/Class".into(),
                    name: "getInterfaces".into(),
                    descriptor: "()[Ljava/lang/Class;".into(),
                };
                let source = crate::runtime::host_class::class_value(CHILD);
                assert_eq!(
                    rt.invoke_class_interfaces(&get_interfaces, Some(&source))
                        .is_some(),
                    !matches!(missing, PARENT | CHILD)
                );
            }
        }

        // An incomplete target can have a real, loader-selected definition.
        // The persisted ancestry is still useful for other classes, but it
        // cannot make the incomplete target's reflected interfaces exact.
        let decisions = LaunchMixinDecisions::parse(&[
            "patch.Probe\t1\tdemo.Helper".into(),
            "?\tdemo.Helper".into(),
        ])
        .unwrap();
        let probe = ClassFile::parse(&soft["patch/Probe"]).unwrap();
        let lookup = |name: &str| (name == "patch/Probe").then_some(&probe);
        let mut fresh = Selection::build(&selected, vec![], &lookup);
        fresh.mark_incomplete(decisions.uncertain_targets());
        fresh.resolve_graph_classes(&lookup, &|name| soft.get(name).cloned().map(Supplied::Mod));
        let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
        session.follow_launch_mixin_decisions(decisions);
        for selection in [fresh, decoded] {
            assert!(!selection.complete(TARGET));
            assert!(selection.complete(CHILD));
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(selection.into()));
            let ctx = session.enter();
            let rt = &ctx.runtime;
            assert_eq!(rt.mixin_added_interfaces(TARGET), None);
            assert_eq!(rt.class_known_instance_of(TARGET, CHILD), None);
            // The base Child extends Parent. This launch's version does not.
            assert_eq!(rt.class_known_instance_of(CHILD, PARENT), Some(false));
        }
    }

    #[test]
    fn platform_interface_proofs_follow_the_launch_without_interpreter_dispatch() {
        use crate::runtime::{Assignable, GameMixins, HostKind, HostRef, LaunchMixinDecisions};
        const MIXIN: &str = "net/fabricmc/fabric/mixin/Probe";
        const TARGET: &str = "demo/Helper";
        const DUCK: &str = "demo/Resettable";
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.push((
            "net/fabricmc/fabric/mixin/Probe.java",
            "package net.fabricmc.fabric.mixin;
             @org.spongepowered.asm.mixin.Mixin(demo.Helper.class)
             public abstract class Probe implements demo.Resettable { public void reset() {} }",
        ));
        let Some(mut classes) = javac_release("21", "platform-interface", &sources) else {
            return;
        };
        classes.retain(|n, _| matches!(n.as_str(), MIXIN | TARGET | DUCK));
        let jar = classes_jar(
            &classes,
            r#"{"package":"net.fabricmc.fabric.mixin","mixins":["Probe"]}"#,
        );
        for (row, answer) in [
            (Some("1\tdemo.Helper"), Some(true)),
            (Some("0\t-"), None),
            (Some("1\t"), Some(false)),
            (None, None),
        ] {
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            if let Some(row) = row {
                session.follow_launch_mixin_decisions(
                    LaunchMixinDecisions::parse(&[format!(
                        "net.fabricmc.fabric.mixin.Probe\t{row}"
                    )])
                    .unwrap(),
                );
            } else {
                session.host_mut().install_game_mixins(GameMixins::Pending);
            }
            let ctx = session.enter();
            let rt = &ctx.runtime;
            assert!(rt.class(MIXIN).is_none());
            assert!(!rt.has_mixin_for_target(TARGET));
            assert_eq!(rt.mixed_for_proof(TARGET), answer != Some(false));
            assert_eq!(
                rt.mixin_added_interfaces(TARGET),
                answer.map(|yes| {
                    if yes {
                        vec![DUCK.to_owned()]
                    } else {
                        Vec::new()
                    }
                })
            );
            let object = Value::Host(HostRef::new(HostKind::JarObject, "demo/Helper#1"));
            // The class Mixin contributes its interfaces, never its own type.
            assert_eq!(rt.known_instance_of(&object, MIXIN), Some(false), "{row:?}");
            assert!(matches!(
                rt.class_assignable(MIXIN, TARGET, 0),
                Assignable::Known(false)
            ));
            assert_eq!(rt.known_instance_of(&object, DUCK), answer, "{row:?}");
            match rt.class_assignable(DUCK, TARGET, 0) {
                Assignable::Known(yes) => assert_eq!(Some(yes), answer),
                Assignable::Counted => assert_eq!(None, answer),
                Assignable::Host => panic!("held target delegated to host"),
            }
        }
    }

    #[test]
    fn soft_interface_types_follow_selection_and_include_ancestors() {
        use crate::runtime::{Assignable, GameMixins, HostKind, HostRef, LaunchMixinDecisions};
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.extend_from_slice(ANSWER_STUBS);
        sources.extend_from_slice(&[
            (
                "demo/Remapped.java",
                "package demo; public class Remapped {}",
            ),
            (
                "demo/Parent.java",
                "package demo; public interface Parent {}",
            ),
            (
                "demo/Child.java",
                "package demo; public interface Child extends Parent {}",
            ),
            (
                "patch/Soft.java",
                r#"package patch;
                import org.spongepowered.asm.mixin.*;
                @Mixin(demo.Helper.class)
                @Implements(@Interface(iface=demo.Child.class, prefix="child$"))
                public abstract class Soft {}"#,
            ),
            (
                "net/fabricmc/fabric/mixin/Soft.java",
                r#"package net.fabricmc.fabric.mixin;
                import org.spongepowered.asm.mixin.*;
                @Mixin(demo.Helper.class)
                @Implements(@Interface(iface=demo.Child.class, prefix="child$"))
                public abstract class Soft {}"#,
            ),
        ]);
        let Some(mut classes) = javac_release("21", "soft-interface-types", &sources) else {
            return;
        };
        classes.retain(|n, _| n.ends_with("/Soft") || n.starts_with("demo/"));
        for package in ["patch", "net.fabricmc.fabric.mixin"] {
            let config = serde_json::json!({"package":package, "mixins":["Soft"]});
            let jar = classes_jar(&classes, &config.to_string());
            // The class file names Helper. Only the handover knows that
            // the effective target of this soft edge is Remapped.
            for (decision, extra, expected) in [
                ("1\tdemo.Remapped", None, Some(true)),
                ("early\tdemo.Remapped\tdemo.Remapped", None, None),
                ("1\t", None, Some(false)),
                ("1\t", Some("?\tdemo.Remapped"), None),
                ("1\tdemo.Remapped", Some("*\tglobal"), None),
            ] {
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let mut session = session_linking(&jar, host);
                let mut rows = vec![format!("{package}.Soft\t{decision}")];
                rows.extend(extra.map(str::to_owned));
                session.follow_launch_mixin_decisions(LaunchMixinDecisions::parse(&rows).unwrap());
                let ctx = session.enter();
                let whole = ctx.launch_mixin_selection().unwrap();
                for name in ["demo/Helper", "demo/Remapped"] {
                    assert_eq!(whole.for_class(name), ctx.mixin_selection(name).unwrap());
                }
                assert!(whole.for_class("demo/Helper").mixins.is_empty());
                let object = Value::Host(HostRef::new(HostKind::JarObject, "demo/Remapped#1"));
                assert_eq!(
                    ctx.runtime.known_instance_of(&object, "demo/Parent"),
                    expected,
                    "{rows:?}"
                );
                assert_eq!(
                    ctx.runtime.mixin_added_interfaces("demo/Remapped"),
                    expected.map(|yes| if yes {
                        vec!["demo/Child".into()]
                    } else {
                        Vec::new()
                    }),
                    "{rows:?}"
                );
            }
            for (row, expected) in [
                (Some("1\tdemo.Helper"), Some(true)),
                (Some("0\t-"), None),
                (Some("1\t"), Some(false)),
                (None, None),
            ] {
                let host = StdHost::with_counted_history().with_environment_type("SERVER");
                let mut session = session_linking(&jar, host);
                if let Some(row) = row {
                    session.follow_launch_mixin_decisions(
                        LaunchMixinDecisions::parse(&[format!("{package}.Soft\t{row}")]).unwrap(),
                    );
                } else {
                    session.host_mut().install_game_mixins(GameMixins::Pending);
                }
                let mut ctx = session.enter();
                let rt = &mut ctx.runtime;
                let object = Value::Host(HostRef::new(HostKind::JarObject, "demo/Helper#1"));
                for target in ["demo/Child", "demo/Parent"] {
                    let case = format!("{package} {row:?} {target}");
                    assert_eq!(rt.known_instance_of(&object, target), expected, "{case}");
                    let assignable = match rt.class_assignable(target, "demo/Helper", 0) {
                        Assignable::Known(yes) => Some(yes),
                        Assignable::Counted => None,
                        Assignable::Host => panic!("held target delegated to host"),
                    };
                    assert_eq!(assignable, expected, "{case}");
                    let before = rt.host.unknown_host_call_count();
                    let cast = rt.checkcast(&object, target);
                    assert_eq!(cast.is_ok(), expected != Some(false), "{case}: {cast:?}");
                    assert_eq!(
                        rt.host.unknown_host_call_count() - before,
                        usize::from(expected.is_none()),
                        "{case}"
                    );
                }
                // Class.getInterfaces reports the direct interface only.
                assert_eq!(
                    rt.mixin_added_interfaces("demo/Helper"),
                    expected.map(|yes| if yes {
                        vec!["demo/Child".into()]
                    } else {
                        vec![]
                    }),
                    "{package} {row:?}"
                );
            }
        }
    }

    #[test]
    fn only_accessor_mixins_add_their_own_interface() {
        use crate::runtime::{
            GameMixins, LaunchMixinDecisions, Selection, Supplied, host_ref::ClassHierarchy,
        };
        // Override the common CLASS-retained stubs with the pinned annotations'
        // runtime visibility. A lambda initializer also emits a synthetic method.
        let sources = [
            (
                "demo/Face.java",
                "package demo; public interface Face { default int number() { return 0; } }",
            ),
            (
                "demo/Parent.java",
                "package demo; public interface Parent {}",
            ),
            (
                "org/spongepowered/asm/mixin/gen/Accessor.java",
                "package org.spongepowered.asm.mixin.gen; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface Accessor {}",
            ),
            (
                "org/spongepowered/asm/mixin/gen/Invoker.java",
                "package org.spongepowered.asm.mixin.gen; @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME) public @interface Invoker {}",
            ),
            (
                "patch/Mixins.java",
                r#"package patch;
                import org.spongepowered.asm.mixin.Mixin;
                import org.spongepowered.asm.mixin.gen.*;
                import demo.Face;
                @Mixin(Face.class) interface Plain { default int extra() { return 1; } }
                @Mixin(Face.class) interface WithParent extends demo.Parent { default int extra() { return 1; } }
                @Mixin(Face.class) interface Mixed { @Invoker int callNumber(); default int extra() { return 1; } }
                @Mixin(Face.class) interface Helper { private static int helper() { return 1; } }
                @Mixin(Face.class) interface Empty {}
                @Mixin(Face.class) interface Init { Runnable VALUE = () -> {}; }
                @Mixin(Face.class) interface Invoke { @Invoker int callNumber(); }
                @Mixin(Face.class) interface Get { @Accessor int getNumber(); }
            "#,
            ),
        ];
        let Some(mut classes) = javac_release("21", "accessor-types", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("patch/") || n.starts_with("demo/"));
        let files: std::collections::BTreeMap<_, _> = classes
            .iter()
            .map(|(n, bytes)| (n.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        // Classify the initializer without assuming it can be woven or run.
        let init = &files["patch/Init"];
        assert!(
            crate::runtime::hotspot_api::blocks::selected::MixinInterfaces::read(init)
                .unwrap()
                .accessor
        );
        let lookup = |name: &str| files.get(name);
        for (mixin, adds_self) in [
            ("Plain", false),
            ("WithParent", false),
            ("Mixed", false),
            ("Helper", false),
            ("Empty", true),
            ("Invoke", true),
            ("Get", true),
        ] {
            let config = serde_json::json!({"package":"patch", "mixins":[mixin]});
            let jar = classes_jar(&classes, &config.to_string());
            let mut session = session_linking(&jar, StdHost::with_counted_history());
            session.follow_launch_mixin_decisions(
                LaunchMixinDecisions::parse(&[format!("patch.{mixin}\t1\tdemo.Face")]).unwrap(),
            );
            let selected = session.enter().selected_game_mixins();
            let mut fresh = Selection::build(&selected, vec![], &lookup);
            fresh.resolve_graph_classes(&lookup, &|name| {
                classes.get(name).cloned().map(Supplied::Mod)
            });
            let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
            let name = format!("patch/{mixin}");
            let direct = if adds_self {
                vec![name.clone()]
            } else if mixin == "WithParent" {
                vec!["demo/Parent".into()]
            } else {
                vec![]
            };
            for selection in [fresh, decoded] {
                session
                    .host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
                let ctx = session.enter();
                let rt = &ctx.runtime;
                assert_eq!(rt.is_interface(&name), Some(true), "{mixin}");
                assert_eq!(
                    rt.mixin_adds_interface("demo/Face", &name),
                    adds_self,
                    "{mixin}"
                );
                assert_eq!(
                    rt.mixin_added_interfaces("demo/Face").unwrap(),
                    direct,
                    "{mixin}"
                );
            }
        }
    }

    #[test]
    fn reflected_interfaces_require_known_order_across_mixins() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, Selection, Supplied};
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(ANSWER_STUBS);
        sources.extend_from_slice(&[
            (
                "demo/Helper.java",
                r#"package demo;
                public class Helper implements Base {
                    public interface IA {}
                    public interface IB {}
                    public static Class<?>[] direct() { return Helper.class.getInterfaces(); }
                }"#,
            ),
            ("demo/Base.java", "package demo; public interface Base {}"),
            (
                "patch/Mixins.java",
                r#"package patch;
                import org.spongepowered.asm.mixin.*;
                import demo.Helper;
                @Mixin(Helper.class) @Implements(@Interface(iface=Helper.IA.class, prefix="a$"))
                abstract class A {}
                @Mixin(Helper.class) @Implements(@Interface(iface=Helper.IB.class, prefix="b$"))
                abstract class B {}
                @Mixin(Helper.class) @Implements(@Interface(iface=Helper.IA.class, prefix="c$"))
                abstract class Same {}
                @Mixin(Helper.class) abstract class Empty {}
                @Mixin(Helper.class) abstract class Existing implements demo.Base {}
                @Mixin(Helper.class) abstract class Both implements Helper.IB, Helper.IA {}"#,
            ),
        ]);
        let Some(mut classes) = javac_release("21", "reflected-interface-order", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("patch/") || n.starts_with("demo/"));
        let files: std::collections::BTreeMap<_, _> = classes
            .iter()
            .map(|(n, bytes)| (n.clone(), ClassFile::parse(bytes).unwrap()))
            .collect();
        let lookup = |name: &str| files.get(name);
        let ia = "demo/Helper$IA";
        let ib = "demo/Helper$IB";
        for (mixins, optional, certain, reflected) in [
            (["A", "B"], "", &[ia, ib][..], None),
            (["B", "A"], "", &[ia, ib], None),
            (["A", "Same"], "", &[ia], Some(vec![ia])),
            (["A", "Empty"], "", &[ia], Some(vec![ia])),
            (["Both", "Empty"], "", &[ia, ib], None),
            (["Existing", "A"], "", &[ia], Some(vec![ia])),
            (["Existing", "Empty"], "Existing", &[], Some(vec![])),
            (["A", "Same"], "A", &[ia], Some(vec![ia])),
            (["A", "Same"], "Same", &[ia], Some(vec![ia])),
            (["A", "Empty"], "A", &[], None),
            (["A", "B"], "B", &[ia], None),
        ] {
            let config = serde_json::json!({"package":"patch", "mixins":mixins});
            let jar = classes_jar(&classes, &config.to_string());
            let mut session = session_linking(&jar, StdHost::with_counted_history());
            let decisions = if optional.is_empty() {
                LaunchMixinDecisions::default()
            } else {
                LaunchMixinDecisions::parse(&[format!("patch.{optional}\t0\t-")]).unwrap()
            };
            session.follow_launch_mixin_decisions(decisions);
            let selected = session.enter().selected_game_mixins();
            let mut fresh = Selection::build(&selected, vec![], &lookup);
            fresh.resolve_graph_classes(&lookup, &|name| {
                classes.get(name).cloned().map(Supplied::Mod)
            });
            let decoded = Selection::from_bytes(&fresh.to_bytes()).unwrap();
            for evidence in [None, Some(fresh), Some(decoded)] {
                if let Some(selection) = evidence {
                    session
                        .host_mut()
                        .install_game_mixins(GameMixins::Selected(selection.into()));
                }
                let mut ctx = session.enter();
                let rt = &mut ctx.runtime;
                // Membership does not depend on the order observed by reflection.
                for interface in [ia, ib] {
                    assert_eq!(
                        rt.mixin_adds_interface("demo/Helper", interface),
                        certain.contains(&interface),
                        "{mixins:?} {optional} {interface}",
                    );
                }
                let before = rt.host.unknown_host_call_count();
                let result = rt.invoke("demo/Helper", "direct", "()[Ljava/lang/Class;", None, &[]);
                assert_eq!(
                    rt.host.unknown_host_call_count() - before,
                    usize::from(reflected.is_none()),
                    "{mixins:?} {optional}: {result:?}"
                );
                assert_eq!(
                    rt.mixin_added_interfaces("demo/Helper"),
                    reflected
                        .as_ref()
                        .map(|names| names.iter().map(|s| s.to_string()).collect()),
                    "{mixins:?} {optional}"
                );
            }
        }
    }

    #[test]
    fn platform_class_mixins_contribute_interfaces_but_not_their_own_type() {
        use crate::runtime::{HostKind, HostRef, LaunchMixinDecisions};
        let mut sources = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.push((
            "net/fabricmc/fabric/mixin/Probes.java",
            r#"package net.fabricmc.fabric.mixin;
            import org.spongepowered.asm.mixin.Mixin;
            import net.minecraft.world.level.block.*;
            @Mixin(Block.class) class BlockMixin implements demo.Resettable {
                public void reset() {}
            }
            @Mixin(Block.class) interface Accessor {}
            @Mixin(FenceBlock.class) abstract class Disjoint {
                @org.spongepowered.asm.mixin.injection.Inject(
                    method="connectsTo", at=@org.spongepowered.asm.mixin.injection.At("HEAD"))
                private void hook(org.spongepowered.asm.mixin.injection.callback.CallbackInfo ci) {}
            }
            @Mixin(FenceBlock.class) interface FenceAccessor {}"#,
        ));
        let Some(mut classes) = javac_release("21", "platform-block-types", &sources) else {
            return;
        };
        classes.retain(|n, _| n.starts_with("net/fabricmc/") || n == "demo/Resettable");
        let launch = |mixins: &[&str]| {
            let config = serde_json::json!({
                "package": "net.fabricmc.fabric.mixin", "mixins": mixins,
            });
            let jar = classes_jar(&classes, &config.to_string());
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
            session
        };
        let mut session = launch(&["BlockMixin", "Accessor"]);
        let mut ctx = session.enter();
        let block = Value::Host(HostRef::new(
            HostKind::GameRegistryObject,
            "game/block/minecraft:stone",
        ));
        for (target, fits) in [
            ("demo/Resettable", true),
            ("net/fabricmc/fabric/mixin/Accessor", true),
            ("net/fabricmc/fabric/mixin/BlockMixin", false),
        ] {
            let before = ctx.host().unknown_host_call_count();
            let inst = ctx.carrier_instance_of(&block, target).unwrap();
            let cast = ctx.carrier_check_cast(&block, target).unwrap();
            let counts = ctx.host().unknown_host_call_count() - before;
            assert_eq!(
                (inst, cast.is_none(), counts),
                (fits, fits, if fits { 0 } else { 2 }),
                "{target}"
            );
        }

        // Only a class handler on connectsTo can be ignored. Even an empty
        // interface Mixin changes the target's type.
        for (mixins, fence_kept) in [
            (&["Disjoint"][..], true),
            (&["Disjoint", "FenceAccessor"][..], false),
        ] {
            let mut session = launch(mixins);
            let ctx = session.enter();
            assert!(!ctx.runtime.has_mixin_for_target(FENCE));
            assert!(ctx.runtime.mixed_for_proof(FENCE));
            assert_eq!(ctx.state_mixins_verified(FENCE), fence_kept, "{mixins:?}");
        }
    }

    /// Platform-package `@Mixin` classes (e.g. Fabric API's `net/fabricmc/fabric/mixin/*`)
    /// stay absent from `LinkedClassTable::get` / `contains_key` and interpreter weaving
    /// (`mixins_targeting`), yet enter `selected_game_mixins` / `mixin_selection` /
    /// `judged_mixins` so `game_mixin_gate` never rejects Fabric API launches as unlisted
    /// and P3's block rules judge them (allowing `BlockStateBase.isRandomlyTicking:Z`
    /// while refusing writes to other `BlockStateBase` / `StateHolder` fields).
    #[test]
    fn platform_fabric_api_mixins_are_selected_and_judged() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, SelectedRow, Selection};
        use std::io::Write;

        let build_jar = |field: &str, desc_java: &str, rhs: &str| -> Option<NativeJar> {
            let mixin_src = format!(
                "package net.fabricmc.fabric.mixin.content.registry;\n\
                 import org.spongepowered.asm.mixin.Mixin;\n\
                 import org.spongepowered.asm.mixin.Shadow;\n\
                 import net.minecraft.world.level.block.state.BlockBehaviour;\n\
                 @Mixin(BlockBehaviour.BlockStateBase.class)\n\
                 public abstract class BlockBehaviourBlockStateBaseMixin {{\n\
                   @Shadow private {desc_java} {field};\n\
                   public void fabric_api$refresh() {{ this.{field} = {rhs}; }}\n\
                 }}"
            );
            let classes = javac_release(
                "21",
                "block-hooks",
                &[
                    (
                        "org/spongepowered/asm/mixin/Mixin.java",
                        "package org.spongepowered.asm.mixin;\n\
                         public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
                    ),
                    (
                        "org/spongepowered/asm/mixin/Shadow.java",
                        "package org.spongepowered.asm.mixin;\n\
                         public @interface Shadow {}",
                    ),
                    (
                        "net/minecraft/world/level/block/state/BlockBehaviour.java",
                        "package net.minecraft.world.level.block.state;\n\
                         public class BlockBehaviour {\n\
                           public static abstract class BlockStateBase {}\n\
                         }",
                    ),
                    (
                        "net/fabricmc/fabric/mixin/content/registry/BlockBehaviourBlockStateBaseMixin.java",
                        &mixin_src,
                    ),
                ],
            )?;
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let opts = zip::write::SimpleFileOptions::default();
            for (name, bytes) in [
                (
                    "net/fabricmc/fabric/mixin/content/registry/BlockBehaviourBlockStateBaseMixin.class",
                    classes["net/fabricmc/fabric/mixin/content/registry/BlockBehaviourBlockStateBaseMixin"]
                        .as_slice(),
                ),
                (
                    "fabric-content-registries-v0.mixins.json",
                    br#"{"package":"net.fabricmc.fabric.mixin.content.registry","mixins":["BlockBehaviourBlockStateBaseMixin"]}"#,
                ),
                (
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"fabric-content-registries-v0","version":"1.0","mixins":["fabric-content-registries-v0.mixins.json"]}"#,
                ),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            Some(NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap())
        };

        const MIXIN: &str =
            "net/fabricmc/fabric/mixin/content/registry/BlockBehaviourBlockStateBaseMixin";
        let Some(tick_jar) = build_jar("isRandomlyTicking", "boolean", "true") else {
            return;
        };
        let Some(air_jar) = build_jar("isAir", "boolean", "true") else {
            return;
        };
        let ctor = MethodRef {
            owner: BLOCK_CLASS.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        };

        // 1. Fabric API's `isRandomlyTicking:Z` cache refresh: hidden from interpreter
        //    `LinkedClassTable::get`/`contains_key`/`mixins_targeting`, visible in
        //    `selected_game_mixins`/`mixin_selection` (0 unlisted rows), survives
        //    `make_dormant` + `rehome_after_resolve`, and keeps `hooks.graph == false`.
        let mut host = StdHost::with_counted_history().with_environment_type("SERVER");
        host.link_jar("fabric-content-registries-v0", &tick_jar)
            .unwrap();
        assert!(!host.linked_classes().contains_key(MIXIN));
        assert!(host.linked_classes().get(MIXIN).is_none());
        assert_eq!(host.make_linked_classes_dormant(), 1);
        let mut empty = NativeJar::from_classes(std::iter::empty::<ClassFile>());
        crate::runtime::rehome_after_resolve(&mut empty, &mut host);
        assert!(!host.linked_classes().contains_key(MIXIN));
        assert_eq!(host.make_linked_classes_dormant(), 1);

        let mut session = HostSession::new(empty, host, std::sync::Arc::new(Routes::default()));
        // With no HotSpot launch the static proofs still see the linked config.
        assert_eq!(session.enter().judged_mixins(STATE_BASE).unwrap(), [MIXIN]);
        let install = |session: &mut HostSession, jar: &NativeJar, judge: bool| {
            session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
            let selected_map = session.enter().selected_game_mixins();
            assert!(
                selected_map
                    .get(MIXIN)
                    .is_some_and(|targets| targets.contains(STATE_BASE)),
                "Fabric API mixin must be in selected_game_mixins: {selected_map:?}"
            );
            let table = session.host_mut().linked_classes();
            let mut selection = Selection::build(
                &selected_map,
                vec![SelectedRow {
                    mod_id: "fabric-content-registries-v0".into(),
                    mixin: MIXIN.into(),
                    targets: vec![STATE_BASE.into()],
                }],
                &|name| table.platform_mixin(name),
            );
            assert!(
                selection.unlisted().is_empty(),
                "Fabric API mixin must not be unlisted: {:?}",
                selection.unlisted()
            );
            // A selected row alone cannot rule out a plugin rewriting its target.
            // Exercise both fixtures with the same config evidence as the launch.
            if judge {
                selection.judge_graph(
                    &crate::runtime::GraphPins::default(),
                    &crate::runtime::GraphEvidence {
                        configs: &jar
                            .mixin_configs()
                            .into_iter()
                            .map(Some)
                            .collect::<Vec<_>>(),
                        refmaps: &Default::default(),
                        bytes: &|_| None,
                        certain: &|_, _| true,
                        names: None,
                    },
                );
            }
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(std::sync::Arc::new(selection)));
        };
        install(&mut session, &tick_jar, false);
        assert!(session.enter().block_hooks(&ctor, &[]).unwrap().graph);
        install(&mut session, &tick_jar, true);
        {
            let mut ctx = session.enter();
            assert!(
                ctx.runtime.mixins_targeting(STATE_BASE).is_empty(),
                "platform mixin must stay out of interpreter mixins_targeting"
            );
            assert!(
                ctx.runtime.selected_mixins_targeting(STATE_BASE).is_empty(),
                "platform mixin must stay out of non-platform selected_mixins_targeting"
            );
            assert!(
                !ctx.runtime.mixin_woven_into(STATE_BASE),
                "platform mixin must not trip blanket mixin_woven_into guards"
            );
            assert!(
                ctx.mixin_selection(STATE_BASE)
                    .unwrap()
                    .mixins
                    .iter()
                    .any(|row| row.name == MIXIN && row.certain)
            );
            assert!(!ctx.block_hooks(&ctor, &[]).unwrap().graph);
            assert_eq!(answers_hooked(&ctx), [false, false, false]);
        }

        // 2. Writing any other `BlockStateBase` field (e.g. `isAir`) still counts the graph
        //    and `isAir`!
        let mut bad_host = StdHost::with_counted_history().with_environment_type("SERVER");
        bad_host
            .link_jar("fabric-content-registries-v0", &air_jar)
            .unwrap();
        let mut bad_session = HostSession::new(
            NativeJar::from_classes(std::iter::empty::<ClassFile>()),
            bad_host,
            std::sync::Arc::new(Routes::default()),
        );
        install(&mut bad_session, &air_jar, true);
        let mut bad_ctx = bad_session.enter();
        assert!(bad_ctx.block_hooks(&ctor, &[]).unwrap().graph);
        assert_eq!(answers_hooked(&bad_ctx), [false, true, false]);
    }

    fn block_ctor(owner: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: BLOCK_INIT.descriptor.into(),
        }
    }

    fn chain_of(classes: &[&str]) -> Vec<String> {
        classes.iter().map(|&class| class.to_owned()).collect()
    }

    /// The verdict proved now, whatever the memo holds.
    fn proved_now(ctx: &HostContext<'_, '_>, ctor: &MethodRef, bases: &[String]) -> BlockHooks {
        ctx.judge_block_hooks(&ctx.judged_chain(ctor, bases)).0
    }

    fn kept(ctx: &HostContext<'_, '_>) -> usize {
        ctx.runtime.mixin_index.block_hooks.verdicts.len()
    }

    /// Mark every kept verdict, so an answer shows whether it came from the memo.
    fn mark_kept(ctx: &mut HostContext<'_, '_>) {
        for hooks in ctx.runtime.mixin_index.block_hooks.verdicts.values_mut() {
            hooks.conditional_property = Some("kept".into());
        }
    }

    fn from_memo(hooks: &BlockHooks) -> bool {
        hooks.conditional_property.as_deref() == Some("kept")
    }

    /// A kept verdict counts each constructor as often as a proved one, and
    /// marks the modelled files the same.
    #[test]
    fn a_kept_block_verdict_still_counts_every_constructor() {
        for (method, graph) in [
            ("registerDefaultState", false),
            ("createBlockStateDefinition", true),
        ] {
            let body = format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ }}"
            );
            let Some(mut session) = probe_session("Block", &body) else {
                return;
            };
            let mut ctx = session.enter();
            let bases = chain_of(&[BLOCK_CLASS, BEHAVIOUR]);
            for (i, owner) in [BLOCK_CLASS, FENCE].into_iter().enumerate() {
                let ctor = block_ctor(owner);
                let mut seen = Vec::new();
                for call in 0..3 {
                    ctx.reset_file_marks_for_test();
                    let before = ctx.host().unknown_host_call_count();
                    let hooks = ctx.block_hooks(&ctor, &bases).unwrap();
                    assert_eq!((hooks.graph, hooks.register), (graph, !graph), "{method}");
                    assert_eq!(from_memo(&hooks), call > 0, "{method} {owner} {call}");
                    seen.push((
                        ctx.host().unknown_host_call_count() - before,
                        format!("{:?}", ctx.file_epoch()),
                    ));
                    assert_eq!(kept(&ctx), i + 1);
                    mark_kept(&mut ctx);
                }
                let expected = if !graph && owner == FENCE { 2 } else { 1 };
                assert_eq!(seen[0].0, expected, "{method} {owner}");
                assert!(seen.iter().all(|s| *s == seen[0]), "{method}: {seen:?}");
            }
        }
    }

    /// A verdict belongs to the exact chain: another base, or a class in it
    /// that registers a default later, is judged on its own.
    #[test]
    fn a_kept_block_verdict_belongs_to_its_chain() {
        let opaque = "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { ((Resettable) (Object) this).reset(); }";
        let fence = "@Inject(method = \"createBlockStateDefinition\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { }";
        let vanilla = chain_of(&[BLOCK_CLASS, BEHAVIOUR]);
        let plain = chain_of(&["demo/ModBlock", BLOCK_CLASS, BEHAVIOUR]);
        let resets = chain_of(&["demo/ResetBlock", BLOCK_CLASS, BEHAVIOUR]);
        let unknown = chain_of(&[
            "net/minecraft/world/level/block/TallFlowerBlock",
            BLOCK_CLASS,
            BEHAVIOUR,
        ]);
        let fences = chain_of(&[FENCE, BLOCK_CLASS, BEHAVIOUR]);
        for (target, body, changed) in [
            ("Block", opaque, &resets),
            ("net.minecraft.world.level.block.FenceBlock", fence, &fences),
        ] {
            let Some(mut session) = probe_session(target, body) else {
                return;
            };
            let mut ctx = session.enter();
            let ctor = block_ctor(BLOCK_CLASS);
            for round in 0..2 {
                for bases in [&vanilla, &plain, &resets, &fences, &unknown] {
                    let hooks = ctx.block_hooks(&ctor, bases).unwrap();
                    assert_eq!(hooks, proved_now(&ctx, &ctor, bases), "{bases:?} {round}");
                    // Neither class has a host table row. Only FenceBlock is
                    // covered by the separate 26.3 constructor scan.
                    if bases == &fences || bases == &unknown {
                        let owner = bases[0].as_str();
                        assert!(ctx.runtime.class(owner).is_none());
                        assert!(crate::runtime::interface_mixins::vanilla_supertypes(owner).is_none());
                        assert_eq!(ctx.chain_registers_later(&ctor, bases), bases == &unknown);
                    }
                    assert_eq!(
                        hooks.graph || hooks.register,
                        bases == changed || (target == "Block" && bases == &unknown),
                        "{target} {bases:?}"
                    );
                }
                assert_eq!(kept(&ctx), 5, "{target}");
            }
            // The order of the chain and the constructor's owner are part of it.
            let mut turned = fences.clone();
            turned.reverse();
            ctx.block_hooks(&ctor, &turned).unwrap();
            assert_eq!(kept(&ctx), 6);
            ctx.block_hooks(&block_ctor(FENCE), &fences).unwrap();
            assert_eq!(kept(&ctx), 7);
        }
    }

    /// Farmer's Delight's WildRiceBlock chain. A handler with an unknown call
    /// keeps the default only while no class of the chain may register one
    /// later. The host table has neither vanilla class between the mod's and
    /// Block, so the pinned facts decide, for exactly those two.
    #[test]
    fn verified_block_double_plant_chain_registers_only_in_constructors() {
        use super::super::bases;
        const VEGETATION: &str = "net/minecraft/world/level/block/VegetationBlock";
        const TALL_FLOWER: &str = "net/minecraft/world/level/block/TallFlowerBlock";
        let opaque = "@Inject(method = \"playerDestroy\", at = @At(\"HEAD\"))\n\
             private void h(CallbackInfo ci) { ((Resettable) (Object) this).reset(); }";
        let Some(mut session) = probe_session("Block", opaque) else {
            return;
        };
        for class in [
            bases::DOUBLE_PLANT,
            VEGETATION,
            bases::LANTERN,
            bases::MULTIFACE,
            bases::MULTIFACE_SPREADEABLE,
            TURTLE_EGG,
            super::super::ENTITY_BASE,
            "net/minecraft/world/level/block/HorizontalDirectionalBlock",
        ] {
            assert!(session.enter().pinned_constructor_registers(class));
        }
        for class in [
            TALL_FLOWER,
            "net/minecraft/world/level/block/WeatheringLanternBlock",
        ] {
            assert!(!session.enter().pinned_constructor_registers(class));
        }
        for class in [bases::DOUBLE_PLANT, VEGETATION] {
            assert!(crate::runtime::interface_mixins::vanilla_supertypes(class).is_none());
        }
        let ctor = block_ctor(bases::DOUBLE_PLANT);
        let vanilla = [bases::DOUBLE_PLANT, VEGETATION, BLOCK_CLASS, BEHAVIOUR];
        let below = |class: &str| chain_of(&[&[class][..], &vanilla[..]].concat());
        let plant = chain_of(&vanilla);
        for (chain, later) in [
            (&plant, false),
            (&below("demo/ModBlock"), false),
            (&below("demo/ResetBlock"), true),
            // Not pinned, whatever its superclasses are.
            (&below(TALL_FLOWER), true),
        ] {
            let mut ctx = session.enter();
            assert_eq!(ctx.chain_registers_later(&ctor, chain), later, "{chain:?}");
            let hooks = ctx.block_hooks(&ctor, chain).unwrap();
            assert_eq!(hooks.register, later, "{chain:?}");
        }
        // The facts are about Fabric's game classes.
        session.host_mut().neoforge_game_classes = Some(true);
        assert!(session.enter().chain_registers_later(&ctor, &plant));
    }

    /// Everything a verdict was proved from makes it unusable when replaced,
    /// even by something equal.
    #[test]
    fn a_kept_block_verdict_ends_with_what_it_was_proved_from() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, RunLoader};
        use std::sync::Arc;
        type Change = fn(&mut HostSession);
        let changes: [(&str, Change); 9] = [
            ("selection", |s| {
                s.host_mut().install_game_mixins(GameMixins::Absent);
            }),
            ("first empty decisions", |s| {
                s.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
            }),
            ("decisions cleared", |s| s.clear_launch_mixin_decisions()),
            ("pack targets", |s| {
                let host = s.host_mut();
                host.pack_mixin_targets = Arc::new((*host.pack_mixin_targets).clone());
            }),
            ("linked classes", |s| {
                Arc::make_mut(&mut s.host_mut().linked_classes).bump_cache_id();
            }),
            ("mixin index", |s| {
                s.enter().runtime.mixin_index.cache = Arc::default();
            }),
            ("loader", |s| s.host_mut().run_loader = RunLoader::Fabric),
            ("own loader classes", |s| {
                let own = &mut s.host_mut().own_loader_classes;
                own.insert("net/neoforged/demo/Own".into());
            }),
            ("game classes", |s| {
                s.host_mut().neoforge_game_classes = Some(true);
            }),
        ];
        let Some(mut session) = probe_session("StateHolder", "") else {
            return;
        };
        let ctor = block_ctor(BLOCK_CLASS);
        let bases = chain_of(&[BEHAVIOUR]);
        session.enter().block_hooks(&ctor, &bases).unwrap();
        for (name, change) in changes {
            mark_kept(&mut session.enter());
            let hooks = session.enter().block_hooks(&ctor, &bases).unwrap();
            assert!(from_memo(&hooks), "{name}: kept until then");
            change(&mut session);
            let mut ctx = session.enter();
            let hooks = ctx.block_hooks(&ctor, &bases).unwrap();
            assert!(!from_memo(&hooks), "{name}");
            assert_eq!(hooks, proved_now(&ctx, &ctor, &bases), "{name}");
            assert_eq!(kept(&ctx), 1, "{name}");
        }
    }

    /// A block that counts because the selection is not known is asked about
    /// again, and never answers for the selection that follows.
    #[test]
    fn a_block_verdict_without_a_selection_is_not_kept() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, Selection};
        let ctor = block_ctor(BLOCK_CLASS);
        let ask = |session: &mut HostSession| {
            let mut ctx = session.enter();
            let before = ctx.host().unknown_host_call_count();
            let graph = ctx.block_hooks(&ctor, &[]).unwrap().graph;
            let counted = ctx.host().unknown_host_call_count() - before;
            assert_eq!(counted, usize::from(graph));
            (graph, kept(&ctx))
        };
        let Some(mut session) = probe_session("StateHolder", "") else {
            return;
        };
        for _ in 0..2 {
            session.host_mut().install_game_mixins(GameMixins::Pending);
            session.enter().runtime.mixin_index.block_hooks = Default::default();
            assert_eq!(ask(&mut session), (true, 0));
            assert_eq!(ask(&mut session), (true, 0));
            session.host_mut().install_game_mixins(GameMixins::Absent);
            assert_eq!(ask(&mut session), (false, 1));
        }
        // A selection without the launch's decisions is not known either.
        let mut session = probe_session("StateHolder", "").unwrap();
        session
            .host_mut()
            .install_game_mixins(GameMixins::Selected(std::sync::Arc::new(
                Selection::default(),
            )));
        assert_eq!(ask(&mut session), (true, 0));
        assert_eq!(ask(&mut session), (true, 0));
        session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
        assert_eq!(ask(&mut session).1, 1);
    }

    /// What `Blocks.VINE.defaultBlockState().setValue(BlockStateProperties.WEST, true)` answers,
    /// and that asking counted nothing.
    fn vine_west(session: &mut HostSession) -> Option<Value> {
        let mut ctx = session.enter();
        let before = ctx.host().unknown_host_call_count();
        let answer = ctx.vanilla_state_set(
            &MethodRef {
                owner: STATE.into(),
                name: "setValue".into(),
                descriptor: SET.into(),
            },
            &crate::runtime::game_object::server_value("game/default-block-state/minecraft:vine".into()),
            &[
                Value::Host(HostRef::new(HostKind::BlockStateProperty, "WEST")),
                Value::Boxed(crate::runtime::Boxed::Boolean(true)),
            ],
        );
        assert_eq!(ctx.host().unknown_host_call_count(), before);
        answer
    }

    /// A Mixin that may change the vine's states, its default, or where its properties come
    /// from leaves `setValue` to the counted path. One that changes none of them does not.
    #[test]
    fn a_vanilla_state_change_needs_unhooked_states() {
        let inject = |method: &str, body: &str| {
            format!(
                "@Inject(method = \"{method}\", at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ {body} }}"
            )
        };
        let on_register = |body: &str| {
            format!(
                "@Inject(method = \"registerDefaultState\", at = @At(\"RETURN\"))\n\
                 private void h(BlockState state, CallbackInfo ci) throws Exception {{ {body} }}"
            )
        };
        let clinit = "@Inject(method = \"<clinit>\", at = @At(\"TAIL\"))\n\
             private static void h(CallbackInfo ci) { }";
        for (target, body, answered) in [
            (
                "net.minecraft.world.level.block.VineBlock",
                inject("canSurvive", ""),
                true,
            ),
            ("Block", inject("playerDestroy", ""), true),
            // Snow! Real Magic!'s shape: it returns at once without "layers".
            (
                "Block",
                on_register("if (state.hasProperty(Layers.LAYERS)) { Counter.bump(); }"),
                true,
            ),
            (
                "Block",
                on_register("if (state.hasProperty(Layers.LAYERS)) { Helper.poke(this); }"),
                true,
            ),
            ("Block", on_register("Counter.bump();"), false),
            ("Block", inject("createBlockStateDefinition", ""), false),
            (
                "net.minecraft.world.level.block.VineBlock",
                inject("createBlockStateDefinition", ""),
                false,
            ),
            (
                "net.minecraft.world.level.block.VineBlock",
                inject("<init>", ""),
                false,
            ),
            (
                "net.minecraft.world.level.block.VineBlock",
                clinit.to_owned(),
                false,
            ),
            (
                "net.minecraft.world.level.block.PipeBlock",
                clinit.to_owned(),
                false,
            ),
            (
                "net.minecraft.world.level.block.state.properties.BlockStateProperties",
                clinit.to_owned(),
                false,
            ),
            ("StateHolder", inject("setValue", ""), false),
            ("BlockState", inject("setValue", ""), false),
        ] {
            let Some(mut session) = probe_session(target, &body) else {
                return;
            };
            let expected = answered.then(|| {
                crate::runtime::game_object::server_value(
                    "game/block-state/minecraft:vine\
                     [east=false,north=false,south=false,up=false,west=true]"
                        .into(),
                )
            });
            // The second answer is the memo's.
            for _ in 0..2 {
                assert_eq!(vine_west(&mut session), expected, "{target}: {body}");
            }
            session
                .host_mut()
                .install_game_mixins(crate::runtime::GameMixins::Pending);
            assert_eq!(vine_west(&mut session), None, "{target}: {body}");
        }
    }
}
