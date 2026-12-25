//! Check the session's side-, config- and plugin-selected mixins, including
//! inherited vanilla targets. A hook on a gameplay method such as playerDestroy
//! does not intercept state construction. An unresolved selector may do so.
use super::*;
use crate::runtime::mixin_handlers::{self, Order, Point, Role, StoreFact};
use crate::runtime::{AnnotationValue, game_hooks::member_annotation_values};

const STATE_BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";
const DEFINITION_FIELD: &str = "stateDefinition";
const DEFINITION_DESC: &str = "Lnet/minecraft/world/level/block/state/StateDefinition;";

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
            // at 91, 42, 35, 22, 90, 30 and 29 respectively.
            1 + usize::from(matches!(
                ctor.owner.as_str(),
                FENCE
                    | TURTLE_EGG
                    | "net/minecraft/world/level/block/SlabBlock"
                    | "net/minecraft/world/level/block/RotatedPillarBlock"
                    | "net/minecraft/world/level/block/WallBlock"
                    | "net/minecraft/world/level/block/CropBlock"
                    | "net/minecraft/world/level/block/SnowLayerBlock"
            ))
        } else {
            0
        }
    }

    fn selector(&mut self, raw: &str) {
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
            _ => {}
        }
    }

    fn inspect(&mut self, ctx: &HostContext<'_, '_>, target: &str, file: &ClassFile) -> Option<()> {
        if !file.meta.reparsable {
            return None;
        }
        let (field_annotations, annotations) = member_annotation_values(file).ok()?;
        let soft = mixin_handlers::SoftImplements::of(file);
        for m in &file.methods {
            if m.name == "<init>" {
                // A plain super call, plus optional constant initializers of the
                // Mixin's own added non-static fields (Mixin merges those into the
                // target's `<init>`, e.g. lithium's `BlockStateBaseMixin` cache fields).
                if !file
                    .exception_handlers(&m.name, &m.descriptor)
                    .ok()?
                    .is_empty()
                {
                    return None;
                }
                let code = m.code.as_deref()?;
                let mut pc = 0;
                if code.get(pc) != Some(&0x2a) {
                    return None;
                }
                while code.get(pc).is_some_and(|b| matches!(b, 0x2a..=0x2d)) {
                    pc += 1;
                }
                let [0xb7, hi, lo] = *code.get(pc..pc + 3)? else {
                    return None;
                };
                let site = file.method_site(u16::from_be_bytes([hi, lo])).ok()?;
                if site.method.owner != file.super_name || site.method.name != "<init>" {
                    return None;
                }
                pc += 3;
                while pc + 1 < code.len() {
                    if code.get(pc) != Some(&0x2a) {
                        return None;
                    }
                    pc += 1;
                    pc += match *code.get(pc)? {
                        0x01..=0x0f => 1,
                        0x10 => 2,
                        0x11 => 3,
                        _ => return None,
                    };
                    let [0xb5, fhi, flo] = *code.get(pc..pc + 3)? else {
                        return None;
                    };
                    let field = file.field_ref(u16::from_be_bytes([fhi, flo])).ok()?;
                    let own_instance = field.owner == file.name
                        && file.fields.iter().any(|f| {
                            f.access & 0x0008 == 0
                                && f.name == field.name
                                && f.descriptor == field.descriptor
                        });
                    let shadow = field_annotations
                        .get(&format!("{}|{}", field.name, field.descriptor))
                        .is_some_and(|tags| {
                            tags.iter()
                                .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Shadow;")
                        });
                    if !own_instance || shadow {
                        return None;
                    }
                    pc += 3;
                }
                if code.get(pc..) != Some(&[0xb1]) {
                    return None;
                }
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
                    self.selector(&m.name);
                }
                for replaced in soft.selectors(&m.name, &m.descriptor) {
                    match replaced {
                        mixin_handlers::Selector::Exact { name, .. } => self.selector(&name),
                        mixin_handlers::Selector::Unresolved(_) => self.graph = true,
                    }
                }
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
                        self.selector(name);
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
    fn bodies(&mut self, ctx: &HostContext<'_, '_>, mixin: &str, chain_registers: bool) -> bool {
        let lookup = |name: &str| ctx.runtime.mixin_class(name);
        let summary = mixin_handlers::summarize(mixin, &lookup);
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
            if !guarded_member && replaces_default(member, chain_registers) {
                self.register = true;
                self.conditional_property = None;
                self.guarded = None;
            }
            if member.role == Role::Shadow || member.role == Role::Accessor {
                continue;
            }
            if member.role == Role::StaticInitializer {
                // A Mixin's own `<clinit>` (admitted by `inspect` only on non-graph,
                // non-property targets) must be non-reflective, store no vanilla target
                // or graph/property field, and never build a state definition.
                let writes_game = effects.writes.iter().any(|field| match &field.owner {
                    mixin_handlers::Owner::Target => !summary
                        .added_fields
                        .iter()
                        .any(|(n, d)| *n == field.name && *d == field.descriptor),
                    mixin_handlers::Owner::Class(owner) => {
                        summary.targets.contains(owner)
                            || GRAPH_CLASSES.contains(&owner.as_str())
                            || PROPERTY_CLASSES.contains(&owner.as_str())
                    }
                });
                if effects.reflective()
                    || writes_game
                    || effects.may_call("createBlockStateDefinition")
                    || effects.calls.iter().any(|call| {
                        call.name == "<init>"
                            && matches!(&call.owner, mixin_handlers::Owner::Class(o) if o == BUILDER || o == DEFINITION)
                    })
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
/// whose closure stores the field, names the method or is reflective.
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
fn replaces_default(member: &mixin_handlers::MemberSummary, chain_registers: bool) -> bool {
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
                || member.effects.reflective()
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
    ///   setter too) or is reflective, or merged code left unread;
    /// * an injector in a state's constructor that can replace a value it
    ///   stores: any but `@Inject`, unless every point is an `INVOKE` other
    ///   than the super constructor's (its result reaches neither field). A
    ///   `@ModifyVariable`, or any handler with a [`LOCAL_REF`], can replace
    ///   the local the properties are read from at every point;
    /// * for `isAir`, a member that may make a `Properties` air ([`calls_air`]).
    ///   One in `StateHolder.<init>` runs before `isAir` is copied.
    fn changed_by(
        &self,
        target: &str,
        summary: &mixin_handlers::MixinSummary,
        file: Option<&ClassFile>,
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
                Role::Shadow | Role::Invoker => return false,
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
                || member.effects.reflective()
                || (self.kind == Decided::Air && calls_air(target, &member.effects))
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
fn graph_inputs_kept(ctx: &HostContext<'_, '_>, target: &str, mixin: &str) -> bool {
    let property = PROPERTY_CLASSES.contains(&target);
    if !property && !GRAPH_CLASSES.contains(&target) {
        return true;
    }
    let lookup = |name: &str| ctx.runtime.mixin_class(name);
    let summary = mixin_handlers::summarize(mixin, &lookup);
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
    let non_graph_cache = |owner: &str, field: &mixin_handlers::FieldKey| {
        owner == STATE_BASE && field.name == "isRandomlyTicking" && field.descriptor == "Z"
    };
    let game_field = |field: &mixin_handlers::FieldKey| match &field.owner {
        // A field the Mixin adds itself is not the game's.
        mixin_handlers::Owner::Target => {
            !non_graph_cache(target, field)
                && !summary
                    .added_fields
                    .iter()
                    .any(|(name, desc)| *name == field.name && *desc == field.descriptor)
        }
        mixin_handlers::Owner::Class(owner) => {
            !non_graph_cache(owner, field)
                && (summary.targets.contains(owner) || GRAPH_CLASSES.contains(&owner.as_str()))
        }
    };
    let body_kept = |effects: &mixin_handlers::Effects| {
        !effects.reflective()
            && !effects.writes.iter().any(game_field)
            && !effects
                .reads
                .iter()
                .any(|field| field.descriptor.starts_with('[') && game_field(field))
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
            || self.runtime.mixin_woven_into(&field.owner)
            || self.runtime.mixin_woven_into(INTEGER)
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
    /// call it only in constructors (javap 26.3: every caller in the jar).
    /// Only these classes can reach the protected method on this block
    /// without reflection ([`replaces_default`]).
    fn chain_registers_later(&self, ctor: &MethodRef, bases: &[String]) -> bool {
        const REGISTER: &str = "registerDefaultState";
        std::iter::once(ctor.owner.as_str())
            .chain(bases.iter().map(String::as_str))
            .any(|class| {
                let Some(file) = self.runtime.class(class) else {
                    return crate::runtime::interface_mixins::vanilla_supertypes(class).is_none();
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

    /// Whether a selected Mixin may change the answer `events.rs` gives for
    /// `r` on `receiver` from the block id alone ([`StateAnswer`]). Real Mixin
    /// weaves these classes and the host runs none of it, so the embedder
    /// counts such a call instead. This asks the selection
    /// [`Self::block_hooks`] does ([`Self::judged_mixins`]): an in-game session
    /// settles no Mixin hooks (`game_mixin_hooks.rs`) and would hook every
    /// state. The selection, once handed over, and its classes are fixed for
    /// the cache's life, so each answer is worked out once.
    pub fn block_state_answer_hooked(&self, r: &MethodRef, receiver: &Value) -> bool {
        state_answer(r, receiver).is_some_and(|answer| {
            let known = &self.runtime.mixin_index.cache.state_answers[answer.kind as usize];
            if let Some(&changed) = known.get() {
                return changed;
            }
            match self.state_answer_changed(answer) {
                Some(changed) => *known.get_or_init(|| changed),
                None => true,
            }
        })
    }

    /// `None` while the launch's selection is not known.
    fn state_answer_changed(&self, answer: &StateAnswer) -> Option<bool> {
        let lookup = |name: &str| self.runtime.mixin_class(name);
        let judge =
            |target: &str, changes: &dyn Fn(&mixin_handlers::MixinSummary, &str) -> bool| {
                Some(self.judged_mixins(target)?.iter().any(|mixin| {
                    // `proven` is about the graph, not these answers.
                    (GRAPH_CLASSES.contains(&target)
                        && !self.graph_proofs(target, mixin).plugin_harmless)
                        || changes(&mixin_handlers::summarize(mixin, &lookup), mixin)
                }))
            };
        let mut changed = false;
        for (target, _) in answer.methods {
            changed |= judge(target, &|summary, mixin| {
                answer.changed_by(target, summary, lookup(mixin))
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
        let mut hooks = BlockHooks::default();
        let chain_registers = self.chain_registers_later(ctor, bases);
        for target in std::iter::once(ctor.owner.as_str())
            .chain(
                bases
                    .iter()
                    .map(String::as_str)
                    .filter(|&b| b != ctor.owner),
            )
            .chain(GRAPH_CLASSES)
            .chain(PROPERTY_CLASSES)
            .chain([TYPED_INSTANCE])
        {
            // Every Mixin real Mixin weaves here, including one Decaf could
            // not run itself: the proof is about what the game runs.
            let Some(mixins) = self.judged_mixins(target) else {
                hooks.graph = true;
                break;
            };
            let graph_class = GRAPH_CLASSES.contains(&target) || PROPERTY_CLASSES.contains(&target);
            for name in &mixins {
                if graph_class {
                    let proofs = self.graph_proofs(target, name);
                    hooks.graph |= !proofs.plugin_harmless;
                    if proofs.proven {
                        continue;
                    }
                }
                if self
                    .runtime
                    .mixin_class(name)
                    .and_then(|file| hooks.inspect(self, target, file))
                    .is_none()
                    || !hooks.bodies(self, name, chain_registers)
                    || !graph_inputs_kept(self, target, name)
                {
                    hooks.graph = true;
                }
            }
        }
        if hooks.graph {
            self.record_unknown_host_call(ctor)?;
        } else {
            for _ in 0..hooks.intercepted_calls(ctor) {
                self.record_unknown_host_call(&MethodRef {
                    owner: BLOCK_CLASS.into(),
                    name: "registerDefaultState".into(),
                    descriptor: format!("({STATE_DESC})V"),
                })?;
            }
        }
        Ok(hooks)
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
            "net/minecraft/core/Direction.java",
            "package net.minecraft.core; public enum Direction { UP, DOWN; public Direction getOpposite() { return this; } public enum Plane { HORIZONTAL; public boolean test(Direction d) { return true; } } }",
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
            "net/minecraft/world/level/block/FenceBlock.java",
            "package net.minecraft.world.level.block; public class FenceBlock extends Block { public boolean connectsTo() { return false; } }",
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
        let classes = javac_release("21", "block-hooks", &sources)?;
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in &classes {
            if name.starts_with("demo/") && !name.ends_with("$Gone") {
                zip.start_file(format!("{name}.class"), opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
        }
        let config = format!(r#"{{"package":"demo","{list}":["Probe"]}}"#);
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
        Some(NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap())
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
            (
                super::super::bases::STAINED_GLASS,
                super::super::bases::DYED_CTOR,
                1,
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
                "{} copies its FACING from {source}, whose <clinit> a selected handler runs in",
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
                "private int seen;\n\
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
            assert_eq!(kept[Decided::Air as usize].get(), Some(&on_air));
            // Another receiver is not one of these answers.
            let block = crate::runtime::game_object::server_value("game/block/minecraft:stone".into());
            assert!(!block_state_answer(&air, &block));
            assert!(!ctx.block_state_answer_hooked(&air, &block));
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
        let judged = |methods: &str, launch: &GameMixins, decisions: Option<&str>| {
            let body = format!(
                "@Inject(method = {{ {methods} }}, at = @At(\"HEAD\"))\n\
                 private void h(CallbackInfo ci) {{ }}"
            );
            let jar = probe_jar_listed("client", "StateHolder", "", &body)?;
            let host = StdHost::with_counted_history().with_environment_type("SERVER");
            let mut session = session_linking(&jar, host);
            session.host_mut().install_game_mixins(launch.clone());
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
        let selected = {
            let mut selection = Selection::build(
                &std::collections::BTreeMap::from([(
                    "demo/Probe".to_owned(),
                    std::collections::BTreeSet::from([TARGET.replace('.', "/")]),
                )]),
                Vec::new(),
                &|_| None,
            );
            selection.judge_graph(
                &crate::runtime::GraphPins::default(),
                &crate::runtime::GraphEvidence {
                    configs: &[crate::runtime::MixinConfig::read(
                        "demo.mixins.json",
                        br#"{"package":"demo"}"#,
                    )],
                    bytes: &|_| None,
                    certain: &|_, _| true,
                    names: None,
                },
            );
            GameMixins::Selected(std::sync::Arc::new(selection))
        };
        let state = "\"getBlock\", \"isAir\"";
        // No launch: the runtime's own index, which does not list it.
        let Some(alone) = judged(state, &GameMixins::Absent, None) else {
            return;
        };
        let clear = (false, [false; 3], false);
        assert_eq!(alone, clear);
        // Not handed over yet: everything counts.
        let unknown = Some((true, [true; 3], true));
        assert_eq!(judged(state, &GameMixins::Pending, None), unknown);
        assert_eq!(judged(state, &GameMixins::Pending, Some(&known)), unknown);
        assert_eq!(judged(state, &selected, None), unknown);
        // Applied, or not known to be: judged by what it does.
        let hooked = Some((true, [true, true, false], true));
        assert_eq!(judged(state, &selected, Some(&known)), hooked);
        assert_eq!(judged(state, &selected, Some(uncertain)), hooked);
        // Harmless whether or not it applies, and declined, for the first two
        // rules. The third accepts only the handlers it lists.
        let harmless = Some((false, [false; 3], true));
        assert_eq!(judged("\"getValues\"", &selected, Some(&known)), harmless);
        assert_eq!(
            judged("\"getValues\"", &selected, Some(uncertain)),
            harmless
        );
        assert_eq!(judged(state, &selected, Some("1\t")), Some(clear));
        // No plugin decided anything: the index is the selection.
        assert_eq!(judged(state, &selected, Some("")), Some(clear));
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
}
