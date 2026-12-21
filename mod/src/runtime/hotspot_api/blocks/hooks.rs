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
        let (_, annotations) = member_annotation_values(file).ok()?;
        for m in &file.methods {
            if m.name == "<init>" {
                // A plain super call contributes no field initializer.
                let code = m.code.as_deref()?;
                let (loads, call) = code.split_at_checked(code.len().checked_sub(4)?)?;
                let [0xb7, hi, lo, 0xb1] = call else {
                    return None;
                };
                let site = file.method_site(u16::from_be_bytes([*hi, *lo])).ok()?;
                if loads.first() != Some(&0x2a)
                    || !loads.iter().all(|b| matches!(b, 0x2a..=0x2d))
                    || site.method.owner != file.super_name
                    || site.method.name != "<init>"
                {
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
                // Covers @Overwrite and unannotated methods merged by name.
                self.selector(&m.name);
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
        let lookup = |name: &str| ctx.runtime.class(name);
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
                && !effects.reflective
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
/// the Mixin is part of the closure, not past it). The field is
/// private, so without reflection only merged code or an accessor stores it.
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
                || member.effects.reflective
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
///   getter that hands out an array or a `java.util` object: mod code
///   could store through it into `propertyValues` or `neighbors`.
/// * On a property class nothing else: any handler, overwrite or merged
///   method may replace one of the methods the graph calls (Mixin merges
///   an unannotated method with a target method's signature as an
///   overwrite, and the target's method list is not known here).
/// * On a graph class every other member (the Mixin's own constructor
///   too) is non-reflective where it is read, stores no field of the target
///   (other than one the Mixin adds) or of another graph class, and reads
///   no array field of them: an array it reads it could store into or hand
///   to code that does. Calls into the game's own methods (`setValue`,
///   `trySetValue`) keep the game's rules.
/// * A class nested in the Mixin has the merged code's access as a nestmate.
///   When the member creates one, the summary's effects include all of its
///   methods, so the rules above read those too.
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
    let lookup = |name: &str| ctx.runtime.class(name);
    let summary = mixin_handlers::summarize(mixin, &lookup);
    if summary.opaque.is_some() || !summary.mutable.is_empty() {
        return false;
    }
    // The body rule (see above): non-reflective where read, storing no field
    // of the target (other than one the Mixin adds), of another target or of
    // a graph class, and reading no array field of them.
    let game_field = |field: &mixin_handlers::FieldKey| match &field.owner {
        // A field the Mixin adds itself is not the game's.
        mixin_handlers::Owner::Target => !summary
            .added_fields
            .iter()
            .any(|(name, desc)| *name == field.name && *desc == field.descriptor),
        mixin_handlers::Owner::Class(owner) => {
            summary.targets.contains(owner) || GRAPH_CLASSES.contains(&owner.as_str())
        }
    };
    let body_kept = |effects: &mixin_handlers::Effects| {
        !effects.reflective
            && !effects.writes.iter().any(game_field)
            && !effects
                .reads
                .iter()
                .any(|field| field.descriptor.starts_with('[') && game_field(field))
    };
    summary.members.iter().all(|member| match member.role {
        Role::Shadow => true,
        Role::Accessor => {
            let returns = member.descriptor.rsplit(')').next().unwrap_or_default();
            returns != "V" && !returns.starts_with('[') && !returns.starts_with("Ljava/util/")
        }
        // The Mixin's own constructor, a plain super call (`inspect`), adds
        // nothing to the target's; its body is still read.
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
            for name in &self.runtime.selected_mixins_targeting(target) {
                if self
                    .runtime
                    .class(name)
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
    use crate::runtime::mixin_handlers::testing::javac;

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
            "package net.minecraft.world.level.block.state; public class BlockState { public boolean hasProperty(net.minecraft.world.level.block.state.properties.Property<?> p) { return false; } }",
        ),
        (
            "net/minecraft/world/level/block/state/BlockBehaviour.java",
            "package net.minecraft.world.level.block.state; public abstract class BlockBehaviour { public static class Properties {} }",
        ),
        (
            "net/minecraft/world/level/block/HorizontalDirectionalBlock.java",
            "package net.minecraft.world.level.block; public abstract class HorizontalDirectionalBlock extends Block {}",
        ),
        (
            "net/minecraft/world/level/block/DirectionalBlock.java",
            "package net.minecraft.world.level.block; public abstract class DirectionalBlock extends Block {}",
        ),
        (
            "net/minecraft/world/level/block/Block.java",
            "package net.minecraft.world.level.block; public class Block extends net.minecraft.world.level.block.state.BlockBehaviour { protected final net.minecraft.world.level.block.state.StateDefinition<Block, net.minecraft.world.level.block.state.BlockState> stateDefinition = null; protected final void registerDefaultState(net.minecraft.world.level.block.state.BlockState s) {} public void playerDestroy() {} }",
        ),
    ];

    const RETURNABLE: (&str, &str) = (
        "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
        "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R r) {} }",
    );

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

    /// The jar of [`probe_session`]: one Mixin `Probe{head}` on `target`.
    fn probe_jar(target: &str, head: &str, body: &str) -> Option<NativeJar> {
        let source = format!(
            "{HEADER}@Mixin({target}.class)\npublic abstract class Probe{head} {{\n{body}\n}}\n"
        );
        let mut sources: Vec<(&str, &str)> = GAME.to_vec();
        sources.extend_from_slice(MOD);
        sources.push(RETURNABLE);
        sources.push(("demo/Probe.java", &source));
        let classes = javac("block-hooks", &sources)?;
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
                &br#"{"package":"demo","mixins":["Probe"]}"#[..],
            ),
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
        let linked = probe_jar(target, head, body)?;
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"primary","version":"1.0"}"#)
            .unwrap();
        let primary = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
        let mut host = StdHost::with_counted_history();
        host.link_jar("probe", &linked).unwrap();
        Some(HostSession::new(
            primary,
            host,
            std::sync::Arc::new(Routes::default()),
        ))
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
