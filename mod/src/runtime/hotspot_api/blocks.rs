//! A JVM-created Block runs its vanilla super constructor through the bridge.
//! That constructor uses the most specific createBlockStateDefinition. Only
//! read a complete, side-effect-free declaration from already initialized
//! classes. No mod bytecode runs in the interpreter on this path.

use super::*;

mod bases;
mod client_graph;
pub(crate) mod created;
mod cross_collision;
pub(crate) mod doors;
mod entity_blocks;
mod equivalent;
mod fieldless;
mod hook_memo;
mod hooks;
mod initializers;
mod mixins;
pub(crate) mod pillars;
mod plain_copies;
pub(crate) mod poi_states;
pub(crate) mod selected;
pub(crate) mod slabs;
pub(crate) mod stairs;
mod super_definition;
mod vanilla_states;
pub(crate) mod walls;
// For the pinned class hashes `crate::runtime::graph_mixins` checks.
pub(crate) mod sha256;
pub use created::{EnumPlan, factory};
pub(crate) use hook_memo::HookMemo;
pub use hooks::{BlockHooks, block_state_answer};

pub const DEFINITION: &str = "net/minecraft/world/level/block/state/StateDefinition";
pub const STATE: &str = "net/minecraft/world/level/block/state/BlockState";
const HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
const BUILDER: &str = "net/minecraft/world/level/block/state/StateDefinition$Builder";
const PROPERTY: &str = "net/minecraft/world/level/block/state/properties/Property";
const PROPERTIES: &str = "net/minecraft/world/level/block/state/properties/BlockStateProperties";
const OVERRIDE: &str = "(Lnet/minecraft/world/level/block/state/StateDefinition$Builder;)V";
const ADD: &str = "([Lnet/minecraft/world/level/block/state/properties/Property;)Lnet/minecraft/world/level/block/state/StateDefinition$Builder;";
const ANY: &str = "()Lnet/minecraft/world/level/block/state/StateHolder;";
const POSSIBLE_STATES: &str = "()Lcom/google/common/collect/ImmutableList;";
const STATE_DESC: &str = "Lnet/minecraft/world/level/block/state/BlockState;";
const SET: &str = "(Lnet/minecraft/world/level/block/state/properties/Property;Ljava/lang/Comparable;)Ljava/lang/Object;";
const ENTITY_BASE: &str = "net/minecraft/world/level/block/BaseEntityBlock";
const GET_DEFINITION: &str = "()Lnet/minecraft/world/level/block/state/StateDefinition;";
const MAX_STATES: usize = 128;
// Only full, side-effect-free declarations containing a verified live
// DyeColor domain may use 16 colors x at most 32 other combinations.
const MAX_DYED_STATES: usize = 512;
// A verified definition above its eager bound is not expanded up front. Only
// the states a call names get a row and a Java object, one at a time, until
// getPossibleStates names them all. The whole product stays bounded, so no
// caller can walk further than this.
const MAX_LAZY_STATES: usize = 10_240;
/// Slots of one `builder.add(P0, ..., Pn)`.
const MAX_ADDED_PROPERTIES: usize = 11;

/// Each reference names the actual field to read, including the declared
/// type. A mod field is read at its declaring depth in the receiver's own
/// superclass chain. A captured static needs no new JVM field access.
pub enum PropertySource {
    Static {
        depth: usize,
        field: MethodRef,
    },
    /// A `public static final` field declared on a mod class outside the
    /// receiver's chain. Read only from an already initialized class.
    Foreign {
        field: MethodRef,
    },
    /// `getstatic F; <constant>; aaload` on a `static final` property array.
    /// `array` is the `Static` or `Foreign` source of `F`. The array is
    /// mutable, so its initializer proves nothing about an element: the
    /// bridge reads the element from the live array.
    Element {
        array: Box<PropertySource>,
        index: usize,
    },
    Captured(Value),
}

impl PropertySource {
    /// The declared descriptor of what this source reads. `None` for a
    /// captured value, which reads no field. An element has its array's
    /// component type, and an empty one (matching no class) if its source
    /// is not a declared array.
    pub fn declared(&self) -> Option<&str> {
        match self {
            Self::Static { field, .. } | Self::Foreign { field } => Some(&field.descriptor),
            Self::Element { array, .. } => Some(
                array
                    .declared()
                    .and_then(|descriptor| descriptor.strip_prefix('['))
                    .unwrap_or_default(),
            ),
            Self::Captured(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct JvmBlockOwner {
    block: HostRef,
    vanilla_base: String,
    inherits_getter: bool,
    /// A selected handler may replace whatever registerDefaultState stores.
    register_hook: bool,
    /// The default the vanilla constructor chain registered is known exactly
    /// (pinned per base) and no unanswered write has replaced it since.
    known_initial: bool,
    /// The last registerDefaultState was answered exactly; its state is in
    /// `block_default_states`.
    written: bool,
    /// The product is above the eager bound: no caller may expand it.
    lazy: bool,
}

impl JvmBlockOwner {
    /// Whether `defaultBlockState()` and the registered default are known:
    /// never under a live hook, otherwise the pinned constructor default or
    /// the last exactly answered explicit write.
    pub(crate) fn default_known(&self) -> bool {
        !self.register_hook && (self.known_initial || self.written)
    }
}

pub struct BlockDeclaration {
    owner: HostRef,
    vanilla_base: String,
    inherits_getter: bool,
    register_hook: bool,
    conditional_property: Option<String>,
    guarded_unknown: bool,
    fields: Vec<PropertySource>,
}

impl BlockDeclaration {
    #[cfg(test)]
    pub(crate) fn for_graph_test(owner: HostRef, property: Value) -> Self {
        Self {
            owner,
            vanilla_base: ENTITY_BASE.to_owned(),
            inherits_getter: false,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: vec![PropertySource::Captured(property)],
        }
    }

    pub fn fields(&self) -> &[PropertySource] {
        &self.fields
    }

    /// Commit only after the bridge has checked *every* static. A failed
    /// declaration must never turn into an empty or partially known one.
    pub fn finish(self, host: &mut StdHost, properties: &[Value]) -> bool {
        let Some(owner) = java_block(&self.owner) else {
            return false;
        };
        if (properties.is_empty()
            && !bases::base(&self.vanilla_base).is_some_and(|b| b.properties.is_empty()))
            || properties.len() != self.fields.len()
            || host.jvm_block_owners.contains_key(owner)
            || host.block_state_properties.contains_key(owner)
            || host.unknown_block_state_definitions.contains(owner)
            || host.block_default_states.contains_key(owner)
        {
            return false;
        }
        let mut rows = BTreeMap::new();
        let mut size = 1usize;
        let mut dyed = false;
        for (source, value) in self.fields.iter().zip(properties) {
            let Value::Host(property) = value else {
                return false;
            };
            if source.declared().is_some_and(|descriptor| {
                descriptor != format!("L{PROPERTY};")
                    && property
                        .class()
                        .is_none_or(|class| descriptor != format!("L{class};"))
            }) || matches!(source, PropertySource::Captured(expected) if value != expected)
            {
                return false;
            }
            let Some((name, info)) = created::property_row(property) else {
                return false;
            };
            dyed |= property.created_property().is_some_and(|c| c.dye);
            size = size.saturating_mul(info.values.len());
            if info.values.len() < 2
                || size > MAX_LAZY_STATES
                || rows.insert(name.to_owned(), info).is_some()
            {
                return false;
            }
        }
        let lazy = size > if dyed { MAX_DYED_STATES } else { MAX_STATES };
        // The guarded registerDefaultState handler returns at once for a
        // state without its property, and no state of this owner has a
        // property of that name: every write stores exactly its argument.
        let noop = self
            .conditional_property
            .as_ref()
            .is_some_and(|name| !rows.contains_key(name));
        if self.guarded_unknown && !noop {
            return false;
        }
        let register_hook = self.register_hook && !noop;
        // The state the vanilla constructor chain registers, as overrides of
        // any(). A base constructor sets these properties on any(); a
        // definition without one of them throws in the real game.
        let mut initial = BTreeMap::new();
        // TurtleEggBlock.<init> applies HATCH=0 and EGGS=1 to any().
        // Both are the first values. Preserve any subclass properties.
        if self.vanilla_base == TURTLE_EGG {
            for (field, first) in [("HATCH", "0"), ("EGGS", "1")] {
                let Some((name, _)) = rows.iter().find(|(_, info)| {
                    info.field == field && info.kind == "integer" && info.values[0] == first
                }) else {
                    return false;
                };
                initial.insert(name.clone(), first.to_owned());
            }
        }
        if self.vanilla_base == FENCE {
            if rows.len() != FENCE_FIELDS.len()
                || FENCE_FIELDS.iter().any(|field| {
                    !rows.values().any(|info| {
                        info.field == *field
                            && info.kind == "boolean"
                            && info.values == ["true", "false"]
                    })
                })
            {
                return false;
            }
            initial = rows
                .keys()
                .map(|name| (name.clone(), "false".to_owned()))
                .collect();
        }
        // PipeBlock.<init> 8 maps every state to its shape at once, and
        // StateHolder.getValue throws for a missing direction property.
        if self.vanilla_base == bases::PIPE
            && bases::PIPE_FIELDS
                .iter()
                .any(|field| !rows.values().any(|info| info.field == *field))
        {
            return false;
        }
        if self.vanilla_base == cross_collision::CLASS && !cross_collision::complete(&rows) {
            return false;
        }
        let base = bases::base(&self.vanilla_base);
        for &(field, value) in base.map_or(&[][..], |b| b.default) {
            let Some((name, _)) = rows
                .iter()
                .find(|(_, info)| info.field == field && info.values.iter().any(|v| v == value))
            else {
                return false;
            };
            initial.insert(name.clone(), value.to_owned());
        }
        let known_initial = !register_hook
            && (base.is_some() || matches!(self.vanilla_base.as_str(), TURTLE_EGG | FENCE));
        if known_initial && !initial.is_empty() {
            host.block_default_states.insert(owner.to_owned(), initial);
        }
        host.block_state_properties.insert(owner.to_owned(), rows);
        host.jvm_block_owners.insert(
            owner.to_owned(),
            JvmBlockOwner {
                block: self.owner,
                vanilla_base: self.vanilla_base,
                inherits_getter: self.inherits_getter,
                register_hook,
                known_initial,
                written: false,
                lazy,
            },
        );
        true
    }
}

fn index(code: &mut &[u8], op: u8) -> Option<u16> {
    let [first, a, b, rest @ ..] = *code else {
        return None;
    };
    *code = rest;
    (*first == op).then_some(u16::from_be_bytes([*a, *b]))
}

fn small_int(code: &mut &[u8]) -> Option<usize> {
    let (&op, rest) = code.split_first()?;
    *code = rest;
    match op {
        0x03..=0x08 => Some(usize::from(op - 3)),
        0x10 => {
            let (&value, rest) = code.split_first()?;
            *code = rest;
            Some(usize::from(value))
        }
        _ => None,
    }
}

/// Whether a selected Mixin targets a class: the pack map
/// ([`StdHost::pack_mixin_configs`]) or the runtime's own selection
/// (`Runtime::mixed_for_proof`, which counts a selected Mixin Decaf
/// cannot run), which every launch path fills. A property
/// source on such a class may have a different initializer, a `@Mutable`
/// shadow or an injected interface, so it is never read as declared.
pub(super) type Mixed<'a> = &'a dyn Fn(&str) -> bool;

/// Exact javac varargs form of builder.add(P0, ..., Pn). Reject calls
/// through helpers, missing/duplicate array slots, branches and handlers.
fn declaration_fields(
    host: &StdHost,
    mixed: Mixed<'_>,
    classes: &[&ClassFile],
    depth: usize,
    method: &Method,
) -> Option<Vec<PropertySource>> {
    let class = *classes.get(depth)?;
    let mut fields = Vec::new();
    if !matches!(method.access, 0x01 | 0x04 | 0x11 | 0x14)
        || !class
            .exception_handlers("createBlockStateDefinition", OVERRIDE)
            .ok()?
            .is_empty()
    {
        return None;
    }
    let mut code = method.code.as_deref()?;
    // javac may emit an explicit super.createBlockStateDefinition(builder).
    // It may come before or after this class's own add, once.
    let leading = code.strip_prefix(&[0x2a, 0x2b]);
    if let Some(rest) = leading {
        code = rest;
        fields = super_definition::read(host, mixed, classes, depth, &mut code)?;
    }
    code = code.strip_prefix(&[0x2b])?;
    let size = small_int(&mut code)?;
    if !(1..=MAX_ADDED_PROPERTIES).contains(&size)
        || class_name(&class.pool, index(&mut code, 0xbd)?).ok()? != PROPERTY
    {
        return None;
    }
    fields.reserve(size);
    for slot in 0..size {
        code = code.strip_prefix(&[0x59])?;
        if small_int(&mut code)? != slot {
            return None;
        }
        let field = class.field_ref_cached(index(&mut code, 0xb2)?).ok()?;
        // javac's `F[constant]` in a slot: the index push, then aaload.
        let source = if field.descriptor.starts_with('[') {
            // bipush is signed: 128 and up is a negative index.
            let index = small_int(&mut code).filter(|&index| index < 128)?;
            code = code.strip_prefix(&[0x32])?;
            array_source(host, mixed, classes, class, field, index)?
        } else {
            property_source(host, mixed, classes, class, field)?
        };
        fields.push(source);
        code = code.strip_prefix(&[0x53])?;
    }
    let add = &class.method_site(index(&mut code, 0xb6)?).ok()?.method;
    if add.owner != BUILDER || add.name != "add" || add.descriptor != ADD {
        return None;
    }
    code = code.strip_prefix(&[0x57])?;
    if leading.is_none()
        && let Some(rest) = code.strip_prefix(&[0x2a, 0x2b])
    {
        code = rest;
        fields.extend(super_definition::read(
            host, mixed, classes, depth, &mut code,
        )?);
    }
    (code == [0xb1]).then_some(fields)
}

fn property_source(
    host: &StdHost,
    mixed: Mixed<'_>,
    classes: &[&ClassFile],
    class: &ClassFile,
    field: &MethodRef,
) -> Option<PropertySource> {
    if field.owner == PROPERTIES {
        if host.is_neoforge_game_classes()
            || host.linked_classes.contains_key(PROPERTIES)
            || mixed(PROPERTIES)
        {
            return None;
        }
        let ty = StdHost::typed_property_class(&field.name)?;
        return (field.descriptor == format!("L{ty};")).then(|| {
            PropertySource::Captured(Value::Host(HostRef::new(
                HostKind::BlockStateProperty,
                field.name.clone(),
            )))
        });
    }
    if !property_type(&field.descriptor) {
        return None;
    }
    declared_source(host, mixed, classes, class, field)
}

fn property_type(descriptor: &str) -> bool {
    matches!(
        descriptor,
        "Lnet/minecraft/world/level/block/state/properties/Property;"
            | "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;"
            | "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;"
            | "Lnet/minecraft/world/level/block/state/properties/EnumProperty;"
    )
}

/// One element of a one-dimensional property array. The array field passes
/// every check a scalar static does (final, visible, unshadowed, unmixed
/// owner), and must be a mod's own: no game array is captured.
fn array_source(
    host: &StdHost,
    mixed: Mixed<'_>,
    classes: &[&ClassFile],
    class: &ClassFile,
    field: &MethodRef,
    index: usize,
) -> Option<PropertySource> {
    if !property_type(field.descriptor.strip_prefix('[')?) {
        return None;
    }
    let array = declared_source(host, mixed, classes, class, field)?;
    matches!(
        array,
        PropertySource::Static { .. } | PropertySource::Foreign { .. }
    )
    .then(|| PropertySource::Element {
        array: Box::new(array),
        index,
    })
}

/// The field a getstatic resolves to, whatever its checked type.
fn declared_source(
    host: &StdHost,
    mixed: Mixed<'_>,
    classes: &[&ClassFile],
    class: &ClassFile,
    field: &MethodRef,
) -> Option<PropertySource> {
    // An explicit vanilla owner uses exactly the same descriptor, identity
    // and shadow checks as get_static. No additional alias table.
    if let Some(value) = bases::alias(host, mixed, field) {
        return Some(PropertySource::Captured(value));
    }
    if !classes.iter().any(|c| c.name == field.owner) {
        return foreign_source(host, mixed, field);
    }
    // A field found on an interface could shadow one on the superclass.
    // Do not treat such a lookup as an inherited class field.
    let start = classes.iter().position(|c| c.name == field.owner)?;
    for (depth, current) in classes.iter().enumerate().skip(start) {
        if let Some(found) = current
            .fields
            .iter()
            .find(|f| f.name == field.name && f.descriptor == field.descriptor)
        {
            let own = current.name == class.name;
            let fixed = match found.access & 0x18 {
                0x18 => true,
                0x08 => {
                    property_type(&field.descriptor)
                        && stored_once(current, field)
                        && (own || classes[..depth].iter().all(|c| never_stored(c, field)))
                }
                _ => false,
            };
            if !fixed || (found.access & 1 == 0 && !own) {
                return None;
            }
            return Some(PropertySource::Static {
                depth,
                field: MethodRef {
                    owner: current.name.clone(),
                    name: field.name.clone(),
                    descriptor: field.descriptor.clone(),
                },
            });
        }
        if current.meta.interfaces.iter().any(|name| {
            // The pinned vanilla ones cannot shadow a superclass property.
            if let Some(passes) = fieldless::passes(host, mixed, name) {
                return !passes;
            }
            // A linked leaf interface declaring no fields cannot
            // intercept getstatic. Reject unresolved or injected sources.
            mixed(name)
                || host.linked_classes.get(name).is_none_or(|iface| {
                    !iface.meta.reparsable
                        || iface.name != *name
                        || iface
                            .meta
                            .access_flags
                            .is_none_or(|access| access & 0x0200 == 0)
                        || !iface.meta.interfaces.is_empty()
                        || !iface.fields.is_empty()
                        || iface.methods.iter().any(|m| m.name == "<clinit>")
                })
        }) {
            return None;
        }
    }
    // A getstatic reference can name the subclass instead of the field's
    // declaring class. Only reach its immediate vanilla base after ruling
    // out every intervening field and interface in JVM lookup order.
    let inherited = MethodRef {
        owner: classes.last()?.super_name.clone(),
        ..field.clone()
    };
    bases::alias(host, mixed, &inherited).map(PropertySource::Captured)
}

/// Whether `class` stores its non-final static `field` exactly once, in its
/// own `<clinit>`: a property whose author left out `final` (Farmer's
/// Delight's `OrganicCompostBlock.COMPOSTING`). Only asked for a field that a
/// createBlockStateDefinition of the receiver's chain reads from its own class
/// or inherits from a superclass (Better Archeology's `FossilBaseHeadBlock
/// .FACING`), and in a superclass the field must be public. The JVM initializes
/// a superclass before any instance of the subclass exists, so an inherited
/// field is read at the same moment and holds the same object as an own one.
/// No class of the receiver's chain below that superclass may store it either
/// ([`never_stored`]).
///
/// Another class can still store a field it can see. This does not claim
/// otherwise and assumes no value: the bridge reads the object the field
/// holds during the constructor call that reads it in the real game (at
/// `Block.<init>` 29), as it reads an element of a mutable array. A selected
/// Mixin injecting into a constructor of the chain is a graph hook, and then
/// nothing is published. A later store leaves a built definition with the object it was built from,
/// in the game too. A null field names no property.
///
/// A store anywhere else in the class, a second one, a method handle that
/// stores it, or code this cannot read is refused.
fn stored_once(class: &ClassFile, field: &MethodRef) -> bool {
    static_stores(class, field) == Some((1, 0))
}

/// Whether no code of `class`, a subclass of the one that declares `field`,
/// stores a static of that name and type.
fn never_stored(class: &ClassFile, field: &MethodRef) -> bool {
    static_stores(class, field) == Some((0, 0))
}

/// How often `class` stores the static `field`: as its own in its `<clinit>`,
/// and in any other way. `None` for a method handle that stores it, or code
/// this cannot read.
fn static_stores(class: &ClassFile, field: &MethodRef) -> Option<(usize, usize)> {
    const PUT_STATIC: u8 = 4;
    let same = |r: &MethodRef| r.name == field.name && r.descriptor == field.descriptor;
    let by_handle = class.pool.iter().any(|entry| {
        matches!(entry, crate::runtime::Cp::MethodHandle { reference_kind, reference_index }
            if *reference_kind == PUT_STATIC
                && !class.field_ref_cached(*reference_index).is_ok_and(|r| !same(r)))
    });
    if !class.meta.reparsable || by_handle {
        return None;
    }
    let (mut own, mut other) = (0, 0);
    for method in &class.methods {
        let Some(code) = method.code.as_deref() else {
            continue;
        };
        let mut pc = 0;
        while pc < code.len() {
            if code[pc] == 0xb3 {
                let &[hi, lo] = code.get(pc + 1..pc + 3)? else {
                    return None;
                };
                let stored = class.field_ref_cached(u16::from_be_bytes([hi, lo])).ok()?;
                if same(stored) {
                    if method.name == "<clinit>" && stored.owner == class.name {
                        own += 1;
                    } else {
                        other += 1;
                    }
                }
            }
            pc += crate::runtime::reference_identity::instruction_length(code, pc)?;
        }
    }
    Some((own, other))
}

/// A shared holder class: `getstatic Holder.P` where `Holder` is a mod class
/// outside the receiver's chain that declares `P` itself, `public static
/// final` (JVMS 5.4.3.2 finds it there first). Being final, the value the
/// mod's createBlockStateDefinition read at Block.<init> 29 is the one the
/// bridge reads, provided the class was already initialized: in the real
/// game that read would run the holder's initializer, and Decaf runs no mod
/// code on this path, so the bridge declines an uninitialized holder.
fn foreign_source(host: &StdHost, mixed: Mixed<'_>, field: &MethodRef) -> Option<PropertySource> {
    if [
        "net/minecraft/",
        "com/mojang/",
        "java/",
        "javax/",
        "jdk/",
        "sun/",
    ]
    .iter()
    .any(|prefix| field.owner.starts_with(prefix))
    {
        return None;
    }
    let class = host.linked_classes.get(&field.owner)?;
    if !class.meta.reparsable
        || class.name != field.owner
        || mixed(&field.owner)
        || !class.fields.iter().any(|f| {
            f.name == field.name && f.descriptor == field.descriptor && f.access & 0x19 == 0x19
        })
    {
        return None;
    }
    Some(PropertySource::Foreign {
        field: field.clone(),
    })
}

const TURTLE_EGG: &str = "net/minecraft/world/level/block/TurtleEggBlock";

/// TurtleEggBlock's two fields, read the way a mod's getstatic is
/// ([`bases::alias`]): neither the class nor BlockStateProperties mixed.
fn inherited_eggs(host: &StdHost, mixed: Mixed<'_>) -> Option<Vec<PropertySource>> {
    ["HATCH", "EGGS"]
        .into_iter()
        .map(|name| {
            bases::alias(
                host,
                mixed,
                &MethodRef {
                    owner: TURTLE_EGG.into(),
                    name: name.into(),
                    descriptor:
                        "Lnet/minecraft/world/level/block/state/properties/IntegerProperty;".into(),
                },
            )
            .map(PropertySource::Captured)
        })
        .collect()
}

const FENCE: &str = "net/minecraft/world/level/block/FenceBlock";
// 26.3 FenceBlock.createBlockStateDefinition 0..39. The constructor
// sets these same five fields false before registering its default.
const FENCE_FIELDS: [&str; 5] = ["NORTH", "EAST", "WEST", "SOUTH", "WATERLOGGED"];

/// FenceBlock's five fields, read the way a mod's getstatic is
/// ([`bases::alias`]): FenceBlock, CrossCollisionBlock, PipeBlock (for the
/// cardinal four) and BlockStateProperties all unmixed.
fn inherited_fence(host: &StdHost, mixed: Mixed<'_>) -> Option<Vec<PropertySource>> {
    FENCE_FIELDS
        .into_iter()
        .map(|name| {
            let field = MethodRef {
                owner: FENCE.into(),
                name: name.into(),
                descriptor: "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;"
                    .into(),
            };
            bases::alias(host, mixed, &field).map(PropertySource::Captured)
        })
        .collect()
}

const CHEST: &str = "net/minecraft/world/level/block/AbstractChestBlock";
const PROPS_CTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;)V";
const CHEST_CTOR: &str = "(Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;Ljava/util/function/Supplier;)V";

/// Both ChestBlock (offsets 4..22) and EnderChestBlock in 26.3 read
/// stateDefinition after this superclass call. The captured declaring
/// class table confirms that AbstractChestBlock adds no properties.
/// This grants only the block state projection, never a Supplier call,
/// constructor result, inferred registration or initial default state.
///
/// DoorBlock(BlockSetType, Properties), StairBlock(BlockState, Properties),
/// ShulkerBoxBlock(DyeColor, Properties),
/// StainedGlassBlock(DyeColor, Properties), BedBlock(DyeColor, Properties) and
/// PipeBlock(float, Properties) take the Properties second,
/// and CrossCollisionBlock takes them after five floats; their whole constructor chains are pinned
/// in [`bases`].
pub fn declaration_constructor(ctor: &MethodRef, args: &[Value]) -> bool {
    if ctor.name != "<init>" {
        return false;
    }
    match (ctor.owner.as_str(), ctor.descriptor.as_str(), args) {
        (CHEST, CHEST_CTOR, [_, Value::Host(h)]) => {
            matches!(h.kind(), HostKind::Callback | HostKind::JarObject)
        }
        (bases::DOOR, bases::DOOR_CTOR, [_, _])
        | (bases::STAIR, bases::STAIR_CTOR, [_, _])
        | (bases::PIPE, bases::PIPE_CTOR, [_, _])
        | (bases::SHULKER | bases::STAINED_GLASS | bases::BED, bases::DYED_CTOR, [_, _]) => true,
        (cross_collision::CLASS, cross_collision::CTOR, [_, _, _, _, _, _]) => true,
        (owner, PROPS_CTOR, [_]) => owner != CHEST,
        _ => false,
    }
}

/// Whether this declaration constructor is AbstractChestBlock's, whose second
/// argument the bridge must check is a live Supplier.
pub fn chest_constructor(ctor: &MethodRef) -> bool {
    ctor.owner == CHEST && ctor.descriptor == CHEST_CTOR
}

/// The argument holding the Properties of a [`declaration_constructor`].
fn properties_argument(ctor: &MethodRef) -> usize {
    match ctor.descriptor.as_str() {
        cross_collision::CTOR => 5,
        bases::DOOR_CTOR | bases::STAIR_CTOR | bases::DYED_CTOR | bases::PIPE_CTOR => 1,
        _ => 0,
    }
}

/// w1220-p1b: a mod's `getstatic` of a base's static alias ([`bases`]' `ALIASES`, pinned from
/// javap: `ChainBlock.WATERLOGGED`, `DoorBlock.FACING`, `ShulkerBoxBlock.FACING`, ...), the
/// captured `BlockStateProperties` value it holds. The alias, every class it copies and
/// `BlockStateProperties` must be unmixed: no pack-map Mixin, and no selected Mixin that may
/// change their statics ([`StdHost::game_class_statics_exact`], the HotSpot launch's
/// selection, P3's `keeps_declared_statics`).
///
/// The class that is read may be mixed when it declares the field itself and its `<clinit>`
/// copies the `BlockStateProperties` value into it ([`bases::copies_property`]), under
/// [`StdHost::game_copied_static_kept`]: Subtle Effects' hook in `BeehiveBlock.useItemOn`, too
/// long to be read to its end, leaves `HONEY_LEVEL` alone.
pub(crate) fn vanilla_static_alias(host: &StdHost, field: &MethodRef) -> Option<Value> {
    let mixed = |class: &str| {
        (!host.pack_mixin_configs(class).is_empty() || !host.game_class_statics_exact(class))
            && !(class == field.owner
                && bases::copies_property(field)
                && host.game_copied_static_kept(field))
    };
    bases::alias(host, &mixed, field)
}

/// Store the instruction-level result before Selection releases its class
/// lookup. The Vec3i and plugin decisions depend on the *whole* selection.
pub(crate) fn property_code_kept(
    targets: &std::collections::BTreeSet<&str>,
    summary: &crate::runtime::mixin_handlers::MixinSummary,
    file: Option<&ClassFile>,
) -> bool {
    targets
        .iter()
        .any(|target| bases::PROPERTY_VALUE_CLASSES.contains(target))
        && file.is_some_and(|f| bases::property_code_kept(summary, f))
}

/// Whether `member` of `file` is known to the last instruction to cache the components of the new
/// `Vec3i` that `Direction.<clinit>` passes to its constructor in fields of the Mixin's own
/// ([`initializers::direction_cache`]). It is judged by those instructions, not by the walk.
pub(crate) fn direction_cache(
    file: Option<&ClassFile>,
    member: &crate::runtime::mixin_handlers::MemberSummary,
) -> bool {
    file.is_some_and(|file| {
        file.method(&member.name, &member.descriptor)
            .is_some_and(|m| initializers::direction_cache(file, m).is_some())
    })
}

/// The registry id of the vanilla block `value` names, and the class 26.3 gives it where that is
/// known ([`crate::runtime::vanilla_blocks::block_class`]; [`StdHost::game_block_class_exact`] says whether
/// the launch's Mixins keep it). `None` for any other value: a jar's own block is its
/// Java object, whose class the JVM knows.
pub fn named_vanilla_block(value: &Value) -> Option<(&str, Option<&'static str>)> {
    let id = crate::runtime::game_object::text(value)?.strip_prefix("game/block/")?;
    crate::runtime::vanilla_blocks::is_vanilla_id(id).then(|| (id, crate::runtime::vanilla_blocks::block_class(id)))
}

impl HostContext<'_, '_> {
    /// Whether the vanilla block `value` is proven not to be an instance of `wanted`, a class of
    /// the launch's jars (`getBlock() instanceof RoofBlock` on air).
    ///
    /// An object is an instance of a class that is no interface only if that class is on its
    /// superclass chain. So this needs the block's exact class, that class's whole chain in 26.3,
    /// and that this launch left the chain alone. A Mixin can add an interface but not change a
    /// superclass; only a config plugin that edits the class itself could, or a jar that replaces
    /// it. An interface, a Mixin class (never a loaded type), a class no jar holds, and a launch
    /// without a settled selection prove nothing.
    pub(crate) fn vanilla_block_lacks_class(&self, value: &Value, wanted: &str) -> bool {
        use crate::runtime::host_ref::ClassHierarchy as _;
        const ROOT: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
        const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
        let host = &*self.runtime.host;
        let Some(exact) =
            named_vanilla_block(value).and_then(|(id, _)| host.vanilla_block_class(id))
        else {
            return false;
        };
        if !matches!(host.game_mixins(), crate::runtime::GameMixins::Selected(_))
            || host.is_neoforge_game_classes()
        {
            return false;
        }
        let Some(file) = self.runtime.class(wanted) else {
            return false;
        };
        if self.runtime.is_interface(wanted) != Some(false)
            || file.annotations.iter().any(|a| a.descriptor == MIXIN)
        {
            return false;
        }
        let mut class = exact;
        loop {
            if class == wanted
                || self.runtime.class(class).is_some()
                || host.linked_classes.contains_key(class)
                // `None` while some Mixin of the launch on `class` may be unseen.
                || host.possible_mixins(class).is_none()
                || !host.target_unedited(class)
            {
                return false;
            }
            match crate::runtime::vanilla_block_use_methods::superclass(class) {
                Some(superclass) => class = superclass,
                // The table's root extends `Object`. A class the table lacks proves nothing.
                None => return class == ROOT,
            }
        }
    }

    /// Whether the vanilla block `value` is an instance of `wanted`, when that is known.
    ///
    /// The block's class and every type above it are known from 26.3's class files
    /// (`vanilla_block_types.rs`). The answer needs each of them to be the game's own file in this
    /// launch. A Mixin or a class tweak can still add an interface. The caller knows that no
    /// selected Mixin adds `wanted` to one of the types. `injected` names the classes to which a
    /// tweak does (`;a.b.C;`).
    ///
    /// The game's files name only the game's and the JDK's types, so a jar's own type is not among
    /// them. A type that is not there has to exist, or the test would throw. `in_game` says that
    /// for a type of the game. A Mixin class is no loaded type, and proves nothing.
    pub(crate) fn vanilla_block_instance(
        &self,
        value: &Value,
        wanted: &str,
        injected: Option<&str>,
        in_game: bool,
    ) -> Option<bool> {
        use crate::runtime::host_ref::ClassHierarchy as _;
        const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
        let host = &*self.runtime.host;
        let (id, _) = named_vanilla_block(value)?;
        let types = crate::runtime::vanilla_block_types::above(host.vanilla_block_class(id)?)?;
        if !matches!(host.game_mixins(), crate::runtime::GameMixins::Selected(_))
            || host.is_neoforge_game_classes()
            || injected.is_some_and(|injected| {
                types
                    .iter()
                    .any(|name| injected.contains(&format!(";{};", name.replace('/', "."))))
            })
            || !types.iter().all(|name| {
                self.runtime.class(name).is_none()
                    && !host.linked_classes.contains_key(name)
                    // `None` while some Mixin of the launch on it may be unseen.
                    && host.possible_mixins(name).is_some()
                    && host.target_unedited(name)
            })
        {
            return None;
        }
        if types.contains(wanted) {
            return Some(true);
        }
        let exists = match self.runtime.class(wanted) {
            // An unknown kind of type is one the runtime could not read.
            Some(file) => {
                self.runtime.is_interface(wanted).is_some()
                    && !file.annotations.iter().any(|a| a.descriptor == MIXIN)
            }
            None => {
                in_game
                    || crate::runtime::vanilla_block_types::known(wanted)
                    || crate::runtime::jdk_closure::class(wanted).is_some()
            }
        };
        exists.then_some(false)
    }
}

impl StdHost {
    /// The launch also indexes interface injections which the runtime class
    /// Mixin list alone would miss.
    fn block_plugins_harmless(&self, target: &str) -> bool {
        match self.game_mixins() {
            crate::runtime::GameMixins::Absent => true,
            crate::runtime::GameMixins::Pending => false,
            crate::runtime::GameMixins::Selected(s) => {
                s.complete(target)
                    && s.on(target).iter().all(|m| {
                        (m.summary.opaque.is_none() || m.empty_mixin_chain)
                            && self.mixin_plugin_edits_harmless(&m.summary.mixin)
                    })
            }
        }
    }

    fn property_getter_exact(&self, owner: &str, name: &str, desc: &str) -> bool {
        self.block_plugins_harmless(owner)
            && !self.linked_classes.contains_key(owner)
            && self.game_method_exact(owner, name, desc)
            // Even a plain inject can throw. These getters must still be
            // the game's three bare field loads.
            && match self.game_mixins() {
                crate::runtime::GameMixins::Selected(s) => s.on(owner).iter().all(|m|
                    m.summary.members.iter().all(|member|
                        !member.selectors.iter().any(|sel| sel.may_select(name)))),
                crate::runtime::GameMixins::Absent => self.pack_mixin_configs(owner).is_empty(),
                crate::runtime::GameMixins::Pending => false,
            }
    }

    /// Direct BlockStateProperties reads and vanilla aliases need the same
    /// property-value proof as a declaration built from a runtime session.
    pub(crate) fn block_statics_kept(&self, class: &str) -> bool {
        self.block_plugins_harmless(class)
            && (class != PROPERTIES || self.game_property_values_exact())
    }

    /// Host-dependent evidence (linked classes, selection and config plugins) must
    /// be checked together, even when the bytecode proofs came from disk.
    pub(crate) fn game_property_values_exact(&self) -> bool {
        let selection = match self.game_mixins() {
            crate::runtime::GameMixins::Absent => return true,
            crate::runtime::GameMixins::Pending => return false,
            crate::runtime::GameMixins::Selected(s) => s,
        };
        ["getX", "getY", "getZ"]
            .iter()
            .all(|name| self.property_getter_exact(bases::VEC3I, name, "()I"))
            && bases::PROPERTY_VALUE_CLASSES.iter().all(|&target| {
                self.pack_mixin_configs(target).is_empty()
                    && self.block_plugins_harmless(target)
                    && selection.on(target).iter().all(|m| {
                        bases::keeps_property_values(
                            &m.summary,
                            m.property_code_kept,
                            &|owner, name, desc| self.property_getter_exact(owner, name, desc),
                        )
                    })
            })
    }
}

pub(crate) fn feed_cache_schema(sink: &mut dyn FnMut(&[u8])) {
    for &(class, methods) in bases::CLINIT_REACH {
        sink(class.as_bytes());
        for &(name, desc) in methods {
            sink(name.as_bytes());
            sink(desc.as_bytes());
        }
    }
    for class in bases::PROPERTY_VALUE_CLASSES {
        sink(class.as_bytes());
    }
    for method in bases::PROPERTY_VALUE_METHODS {
        sink(method.as_bytes());
    }
    sink(bases::VEC3I.as_bytes());
}

/// w1220-p1b: [`bases`]' javap-pinned `ClinitReach` for a game class, for the host's
/// selected-Mixin gate (`game_mixin_gate`).
pub(crate) fn game_clinit_reach(class: &str) -> Option<crate::runtime::mixin_handlers::ClinitReach> {
    bases::clinit_reach(class)
}

impl HostContext<'_, '_> {
    /// Called after the original constructor route. This never replaces
    /// it, nor on its own promotes a counted vanilla subclass constructor
    /// into an inferred content declaration.
    /// [`Mixed`] for this session. A class named by the pack map is mixed.
    /// Otherwise (the configured CLI launch fills only the runtime's
    /// selection) it is mixed when any Mixin real Mixin weaves into it may
    /// change its declared statics or `getstatic` resolution through it
    /// ([`mixin_handlers::MixinSummary::keeps_declared_statics`]). A duck
    /// Mixin adding a fieldless interface and methods keeps them.
    ///
    /// BlockStateProperties is also mixed when a Mixin on a class its
    /// `<clinit>` builds values from may change them
    /// ([`bases::keeps_property_values`]).
    pub(super) fn mixed_sources(&self) -> impl Fn(&str) -> bool + '_ {
        move |class| {
            if !self.runtime.host.pack_mixin_configs(class).is_empty()
                || !self.runtime.host.block_plugins_harmless(class)
            {
                return true;
            }
            if class == PROPERTIES && self.property_values_mixed() {
                return true;
            }
            let Some(selected) = self.judged_mixins(class) else {
                return true;
            };
            if selected.is_empty() {
                return self.runtime.mixed_for_proof(class);
            }
            let lookup = |name: &str| self.runtime.mixin_class(name);
            // What the class's <clinit> runs of itself: pinned for the game
            // classes property sources name, every declared method for a
            // class Decaf holds, and no fact (any Mixin mixes) otherwise.
            let reach = match bases::clinit_reach(class) {
                Some(reach) => reach,
                None => match self.runtime.linked.get(class) {
                    Some(file) if !class.starts_with("net/minecraft/") => {
                        crate::runtime::mixin_handlers::ClinitReach::of_class(file)
                    }
                    _ => return true,
                },
            };
            selected.iter().any(|mixin| {
                !self.graph_proofs(class, mixin).plugin_harmless
                    || !(self.wall_shape_cache(class, mixin)
                        || self
                            .handler_summary(class, mixin)
                            .keeps_declared_statics(&lookup, &reach))
            })
        }
    }

    /// What the members of `mixin`, one of those real Mixin weaves into `target`, do. A mod class
    /// some Mixin edits is not read, and neither is code another Mixin on `target` may change.
    pub(super) fn handler_summary(
        &self,
        target: &str,
        mixin: &str,
    ) -> std::sync::Arc<crate::runtime::mixin_handlers::MixinSummary> {
        use crate::runtime::mixin_handlers::{beside_edits, summarize};
        let lookup = |name: &str| self.runtime.mixin_class(name);
        let edited = |name: &str| self.runtime.mixed_for_proof(name);
        let read = |mixin: &str| summarize(mixin, &beside_edits(mixin, &lookup, &edited));
        let mut summary = read(mixin);
        let why = match self.judged_mixins(target) {
            None => Some(format!("the Mixins on {target} are not all known")),
            Some(all) => all
                .iter()
                .filter(|other| *other != mixin)
                .find_map(|other| crate::runtime::game_mixin_gate::disturbs(&read(other), &summary, target)),
        };
        if let Some(why) = why {
            let summary = std::sync::Arc::make_mut(&mut summary);
            summary.refuse_members(&why);
            summary.opaque.get_or_insert(why);
        }
        summary
    }

    /// Whether a Mixin on a single [`bases::PROPERTY_VALUE_CLASSES`] class may
    /// change the values BlockStateProperties or `EnumProperty` builds from it.
    pub(super) fn property_value_class_mixed(&self, class: &str) -> bool {
        if !self.runtime.host.pack_mixin_configs(class).is_empty()
            || !self.runtime.host.block_plugins_harmless(class)
        {
            return true;
        }
        let Some(selected) = self.judged_mixins(class) else {
            return true;
        };
        let lookup = |name: &str| self.runtime.mixin_class(name);
        let method_exact = |owner: &str, name: &str, desc: &str| {
            self.runtime.host.property_getter_exact(owner, name, desc)
                && (!matches!(self.runtime.host.game_mixins(), crate::runtime::GameMixins::Absent)
                    || !self.runtime.mixed_for_proof(owner))
        };
        // An index entry with no class Mixin behind it is not readable here.
        (selected.is_empty() && self.runtime.mixed_for_proof(class))
            || selected.iter().any(|mixin| {
                let summary = self.handler_summary(class, mixin);
                !self.graph_proofs(class, mixin).plugin_harmless
                    || !bases::keeps_property_values(
                        &summary,
                        lookup(mixin).is_some_and(|file| bases::property_code_kept(&summary, file)),
                        &method_exact,
                    )
            })
    }

    /// Whether a Mixin on a class BlockStateProperties builds its values from
    /// ([`bases::PROPERTY_VALUE_CLASSES`]) may change those values.
    fn property_values_mixed(&self) -> bool {
        let host = &self.runtime.host;
        (matches!(host.game_mixins(), crate::runtime::GameMixins::Absent)
            && self.runtime.mixin_woven_into(bases::VEC3I))
            || !host.game_property_values_exact()
            || bases::PROPERTY_VALUE_CLASSES
                .iter()
                .any(|&class| self.property_value_class_mixed(class))
    }

    /// Keep the settings of a plain `new Block(properties)` whose state graph is not known
    /// (`hooks.graph`): its registration then has a typed declaration, and a `BlockItem` built
    /// with it a block to name. `true` when they were kept.
    ///
    /// Only for an object of exactly `Block`, whose constructor the selection provably leaves
    /// alone ([`StdHost::plain_block_settings_kept`]), built from a tracked builder with an id.
    /// Nothing is answered or uncounted: [`Self::block_hooks`] has counted the constructor, and
    /// the definition is recorded as unknown, so no state, default or `asItem()` follows.
    pub fn retain_plain_block(
        &mut self,
        hooks: &BlockHooks,
        ctor: &MethodRef,
        block: &Value,
        args: &[Value],
    ) -> bool {
        let Value::Host(handle) = block else {
            return false;
        };
        let Some(marker) = java_block(handle) else {
            return false;
        };
        if !hooks.graph
            || ctor.owner != BLOCK_CLASS
            || ctor.descriptor != PROPS_CTOR
            || !declaration_constructor(ctor, args)
            || jar_object::key_class(marker) != Some(BLOCK_CLASS)
            || !self.runtime.host.plain_block_settings_kept()
        {
            return false;
        }
        let host = &mut self.runtime.host;
        let Some(settings) = args
            .first()
            .and_then(expect_ref)
            .and_then(|builder| host.block_property_builders.get(builder))
            .filter(|row| row.id().is_some())
            .cloned()
        else {
            return false;
        };
        if host.block_property_builders.contains_key(marker)
            || !has_builder_row_room(&host.block_property_builders, marker)
        {
            return false;
        }
        host.unknown_block_state_definitions
            .insert(marker.to_owned());
        host.block_property_builders
            .insert(marker.to_owned(), settings);
        true
    }

    pub fn block_declaration(
        &self,
        hooks: BlockHooks,
        ctor: &MethodRef,
        block: &Value,
        args: &[Value],
    ) -> Option<BlockDeclaration> {
        if hooks.graph {
            return None;
        }
        let Value::Host(block) = block else {
            return None;
        };
        let (mut class, number) = jar_object::parse_key(block.key())?;
        let builder = args.get(properties_argument(ctor))?;
        if block.kind() != HostKind::JarObject
            || number.len() < 2
            || !number.starts_with('0')
            || !declaration_constructor(ctor, args)
            || !vanilla_block_state_definers::is_block_class(&ctor.owner)
            || self
                .runtime
                .host
                .block_property_builders
                .get(expect_ref(builder)?)?
                .id()
                .is_none()
        {
            return None;
        }
        let mut classes = Vec::new();
        let mut selected = None;
        while class != ctor.owner {
            if classes.len() >= 32
                || class.starts_with("net/minecraft/")
                || self.runtime.mixed_for_proof(class)
            {
                return None;
            }
            let file = self.runtime.linked.get(class)?;
            if !file.meta.reparsable
                || file.name != class
                || file
                    .meta
                    .interfaces
                    .iter()
                    .any(|iface| self.runtime.mixed_for_proof(iface))
            {
                return None;
            }
            if selected.is_none()
                && let Some(method) = file
                    .methods
                    .iter()
                    .find(|m| m.name == "createBlockStateDefinition" && m.descriptor == OVERRIDE)
            {
                selected = Some((classes.len(), method));
            }
            classes.push(file);
            class = &file.super_name;
        }
        if matches!(ctor.owner.as_str(), TURTLE_EGG | FENCE)
            && !self.state_mixins_verified(&ctor.owner)
        {
            return None;
        }
        if ctor.owner == cross_collision::CLASS && !cross_collision::shapes_inherited(&classes) {
            return None;
        }
        if matches!(
            ctor.owner.as_str(),
            bases::MULTIFACE | bases::MULTIFACE_SPREADEABLE
        ) && !bases::multiface_calls_inherited(&classes)
        {
            return None;
        }
        let sources = self.mixed_sources();
        // Subtle Effects' and BCLib's hooks in BeehiveBlock.useItemOn store neither static. What
        // a Mixin does to the definition or a constructor is the graph's question, asked above.
        let hive_kept =
            ctor.owner == bases::BEEHIVE && bases::beehive_statics_kept(self.runtime.host);
        let mixed = &|class: &str| !(hive_kept && class == bases::BEEHIVE) && sources(class);
        // AbstractBedBlock.<init> 16..35 sets its own PART and OCCUPIED. The
        // default in [`bases`] is that only while they are the game's, whatever
        // statics a subclass's own definition names.
        if ctor.owner == bases::BED {
            bases::fields(self.runtime.host, mixed, bases::base(bases::BED)?)?;
        }
        // A mod may construct DoorBlock, SlabBlock, StairBlock, WallBlock, RotatedPillarBlock,
        // FenceBlock, BeehiveBlock or Block itself. Such a receiver has no mod classes to walk,
        // but the base's own definition is what an inheriting subclass gets: a door's five proven properties
        // (retain_door needs them), a slab's two, a stair's four, a wall's six, a fence's
        // five, a pillar's axis, a beehive's two and none for Block, whose
        // createBlockStateDefinition is empty (0) and whose constructor
        // registers any(), its only state (50..61). Keep other direct game
        // constructors outside the declaration path.
        let direct = match ctor.owner.as_str() {
            BLOCK_CLASS | bases::SLAB | bases::STAIR | bases::WALL | bases::ROTATED_PILLAR => {
                self.loads_game_block_graph()
            }
            FENCE => {
                self.loads_game_block_graph()
                    && !self.runtime.host.linked_classes.contains_key(FENCE)
                    && self.runtime.linked.get(FENCE).is_none()
            }
            bases::BEEHIVE => {
                // Also check a mod subclass, which inherits the same two game constructors.
                if !self.loads_game_block_graph()
                    || [bases::BEEHIVE, ENTITY_BASE].into_iter().any(|class| {
                        self.runtime.host.linked_classes.contains_key(class)
                            || self.runtime.linked.get(class).is_some()
                    })
                {
                    return None;
                }
                true
            }
            bases::DOOR => true,
            _ => false,
        };
        let fields = if selected.is_none()
            && (!classes.is_empty() || direct)
            && let Some(base) = bases::base(&ctor.owner)
        {
            // The entire linked superclass chain inherits the base's own
            // definition. Selected handlers on Block and the graph classes
            // were proved unable to replace it ([`BlockHooks`]).
            bases::fields(self.runtime.host, mixed, base)?
        } else if ctor.owner == FENCE {
            if classes.is_empty() && !direct || selected.is_some() {
                return None;
            }
            inherited_fence(self.runtime.host, mixed)?
        } else {
            let (depth, method) = selected?;
            declaration_fields(self.runtime.host, mixed, &classes, depth, method)?
        };
        Some(BlockDeclaration {
            register_hook: hooks.register,
            conditional_property: hooks.conditional_property,
            guarded_unknown: hooks.guarded_unknown,
            owner: block.clone(),
            vanilla_base: ctor.owner.clone(),
            // Of the 297 vanilla 26.3 block classes only Block declares
            // getStateDefinition (javap -p of every class in the definer
            // table); its overridable getter reads stateDefinition (0..4). A
            // selected handler naming it is a graph hook.
            inherits_getter: classes.iter().all(|class| {
                !class
                    .methods
                    .iter()
                    .any(|m| m.name == "getStateDefinition" && m.descriptor == GET_DEFINITION)
            }),
            fields,
        })
    }
}

fn java_block(handle: &HostRef) -> Option<&str> {
    let (_, serial) = jar_object::parse_key(handle.key())?;
    (handle.kind() == HostKind::JarObject && serial.starts_with('0') && serial.len() > 1)
        .then_some(handle.key())
}

impl StdHost {
    /// Once a JVM definition has committed, no legacy textual route may
    /// answer a getter or accept a setter, even after a failed typed lookup.
    pub fn owns_jvm_definition(&self, receiver: &Value) -> bool {
        matches!(receiver, Value::Host(h) if h.kind() == HostKind::JarObject
            && self.jvm_block_owners.contains_key(h.key()))
    }

    pub fn intercept_default_write(&mut self, receiver: &Value) -> bool {
        let Value::Host(handle) = receiver else {
            return false;
        };
        let Some(entry) = java_block(handle).and_then(|key| self.jvm_block_owners.get_mut(key))
        else {
            return false;
        };
        if !entry.register_hook || entry.block.origin() != handle.origin() {
            return false;
        }
        entry.known_initial = false;
        entry.written = false;
        true
    }

    /// A registerDefaultState on a committed owner that was not answered
    /// exactly (a foreign or unverified state, a counted route) replaced the
    /// default with something unknown: until the next exact write, neither
    /// `defaultBlockState()` nor the registered default may be answered.
    pub fn forget_default(&mut self, receiver: &Value) {
        let Value::Host(handle) = receiver else {
            return;
        };
        let Some(key) = java_block(handle) else {
            return;
        };
        if let Some(entry) = self.jvm_block_owners.get_mut(key)
            && entry.block.origin() == handle.origin()
        {
            entry.known_initial = false;
            entry.written = false;
            self.block_default_states.remove(key);
        }
    }

    /// Whether the `registerDefaultState` calls of `receiver`'s constructors did what the game's
    /// do, under any selected handler: its definition was committed, the one handler returns at
    /// once for a block without its property ([`BlockDeclaration::finish`]), and the state the
    /// constructors registered last is known. Asked right after the constructor, before mod code
    /// can write another default.
    pub fn constructor_default_kept(&self, receiver: &Value) -> bool {
        let Value::Host(handle) = receiver else {
            return false;
        };
        java_block(handle)
            .and_then(|key| self.jvm_block_owners.get(key))
            .is_some_and(|entry| {
                entry.block.origin() == handle.origin()
                    && !entry.register_hook
                    && entry.known_initial
            })
    }

    /// Integer bounds coming from arbitrary JVM calculations have no
    /// provenance once a counted primitive was returned.
    pub fn can_capture_property_bounds(&self) -> bool {
        !self.counted_numeric_answered
    }

    /// Whether setter `r` of a tracked block builder would record its numbers only with a proof
    /// that none of them comes from a counted call (`Self::counted_primitive_args`).
    pub fn wants_block_number_proof(&self, r: &MethodRef, receiver: &Value) -> bool {
        let parameters = descriptor_arguments(&r.descriptor);
        r.owner == BLOCK_PROPERTIES_CLASS
            && !parameters.is_empty()
            && parameters.iter().all(|parameter| parameter == "F")
            && self.wants_clean_primitive_args(Some(receiver))
    }

    /// The bridge proved every number of the call of `r` it dispatches next to be a literal
    /// (`decaf.rt.BlockNumbers`). It must call [`Self::clear_block_number_proof`] when that call
    /// has returned, whatever it answered.
    pub fn prove_block_numbers(&mut self, r: &MethodRef) {
        let mask = descriptor_arguments(&r.descriptor)
            .iter()
            .enumerate()
            .take(64)
            .fold(0, |mask, (index, _)| mask | 1u64 << index);
        self.set_clean_primitive_args(Some((r.clone(), mask)));
    }

    /// Ends [`Self::prove_block_numbers`]: no later call may take an unused proof.
    pub fn clear_block_number_proof(&mut self) {
        self.set_clean_primitive_args(None);
    }

    fn known_jvm_definition(&self, owner: &str) -> bool {
        self.block_state_properties.contains_key(owner)
            && !self.unknown_block_state_definitions.contains(owner)
    }

    /// The owner travels in the handle's private payload. Matching marker
    /// text, whether obtained from a String or a roundtrip through a key,
    /// never grants a live block or a canonical state.
    pub fn jvm_block_owner(&self, handle: &HostRef) -> Option<Value> {
        let owner = handle.block_owner()?;
        let actual = &self.jvm_block_owners.get(owner)?.block;
        if !self.known_jvm_definition(owner) || handle.block_origin() != Some(actual.origin()) {
            return None;
        }
        match handle.kind() {
            HostKind::JvmBlockDefinition if owner == handle.key() => {}
            HostKind::JvmBlockState if self.block_states.get(handle.key())?.0 == owner => {}
            _ => return None,
        }
        Some(Value::Host(actual.clone()))
    }

    fn jvm_state(&mut self, owner: &str, values: BTreeMap<String, String>) -> Option<Value> {
        let Value::Ref(Some(key)) = self.canonical_block_state(owner, values)? else {
            unreachable!("canonical block state marker")
        };
        Some(Value::Host(HostRef::for_block(
            HostKind::JvmBlockState,
            key,
            &self.jvm_block_owners[owner].block,
        )))
    }

    /// The `BlockState` the live world names by its block's registry id and all its property
    /// values. `None` when this host cannot say which Java object that is.
    ///
    /// * A vanilla block's state is named by the block and its properties. One without
    ///   properties is its block's only state, so its default (`BlockStateParser.serialize`
    ///   lists every property a state has).
    /// * A block a jar registered, whose definition the JVM committed, answers its own state
    ///   object, only when the live state has exactly the definition's properties, each with a
    ///   value of its domain. Filling one in from a default would name another state.
    /// * A block a jar registered without any known definition is named the same way as a
    ///   vanilla one: `getBlock()` is the object the jar registered. Nothing else hands out a
    ///   state of such a block. A definition known only as text would, so it is refused.
    pub fn live_block_state(
        &mut self,
        block: &str,
        values: &BTreeMap<String, String>,
    ) -> Option<Value> {
        if !crate::runtime::vanilla_blocks::is_vanilla_id(block) {
            let registered = self.registered_block(block)?;
            let Value::Host(handle) = &registered else {
                return None;
            };
            if handle.kind() != HostKind::JarObject {
                return None;
            }
            if let Some(actual) = self.jvm_block_owners.get(handle.key()) {
                let owner = handle.key().to_owned();
                let properties = self.block_state_properties.get(&owner)?;
                let exact = self.known_jvm_definition(&owner)
                    && actual.block.origin() == handle.origin()
                    && properties.len() == values.len()
                    && properties.iter().all(|(name, info)| {
                        values
                            .get(name)
                            .is_some_and(|value| info.values.contains(value))
                    });
                if !exact {
                    return None;
                }
                return self.jvm_state(&owner, values.clone());
            }
            if self.block_state_properties.contains_key(handle.key()) {
                return None;
            }
        }
        if values.is_empty() {
            return Some(crate::runtime::game_object::server_value(format!(
                "{}{block}",
                crate::runtime::server_values::DEFAULT_BLOCK_STATE
            )));
        }
        let listed: Vec<String> = values
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Some(crate::runtime::game_object::server_value(format!(
            "{}{block}[{}]",
            crate::runtime::server_values::BLOCK_STATE,
            listed.join(",")
        )))
    }

    /// Whether this is exactly `StateDefinition.getPossibleStates()` on a
    /// verified definition, and how many states its list has. 26.3 javap: the
    /// method returns the `states` field and nothing else. The bridge owns
    /// that Java list, so the host only says which states it has, in order
    /// ([`Self::jvm_possible_state`]). `None` for every other call.
    pub fn jvm_possible_states_call(
        &self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<usize> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        if (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str())
            != (DEFINITION, "getPossibleStates", POSSIBLE_STATES)
            || !args.is_empty()
            || handle.kind() != HostKind::JvmBlockDefinition
        {
            return None;
        }
        self.jvm_state_count(handle)
    }

    /// The size of a verified definition's product, eager or lazy.
    pub fn jvm_state_count(&self, handle: &HostRef) -> Option<usize> {
        self.jvm_block_owner(handle)?;
        let properties = self.block_state_properties.get(handle.block_owner()?)?;
        properties
            .values()
            .try_fold(1usize, |size, info| size.checked_mul(info.values.len()))
            .filter(|size| (1..=MAX_LAZY_STATES).contains(size))
    }

    /// State `index` of a verified definition's `getPossibleStates()`. 26.3
    /// javap: `propertiesByName` is an ImmutableSortedMap, and
    /// createMultiPropertyStates walks `Lists.cartesianProduct` of its
    /// values' getPossibleValues, whose last list varies fastest. One and no
    /// property are the same order. Mints the row of this state alone.
    pub fn jvm_possible_state(&mut self, handle: &HostRef, index: usize) -> Option<Value> {
        if index >= self.jvm_state_count(handle)? {
            return None;
        }
        let owner = handle.block_owner()?;
        let mut rest = index;
        let mut values = BTreeMap::new();
        for (name, info) in self.block_state_properties.get(owner)?.iter().rev() {
            let size = info.values.len();
            values.insert(name.clone(), info.values[rest % size].clone());
            rest /= size;
        }
        self.jvm_state(owner, values)
    }

    /// Whether this is exactly `hashCode()` on a verified block state. 26.3
    /// javap: `StateHolder.hashCode` only calls `Object.hashCode`, and neither
    /// `BlockStateBase` nor `BlockState` overrides it. The host has no such
    /// number: the bridge reads it from the Java object. A selected Mixin on
    /// the method leaves the block without verified states (`hooks.rs`).
    pub fn jvm_state_hash_call(&self, r: &MethodRef, receiver: &Value, args: &[Value]) -> bool {
        matches!(r.owner.as_str(), HOLDER | hooks::STATE_BASE | STATE)
            && r.name == "hashCode"
            && r.descriptor == "()I"
            && args.is_empty()
            && self.jvm_verified_state(receiver)
    }

    /// Whether `value` is a state of a verified definition: the graph then has
    /// exactly one Java object for it.
    pub fn jvm_verified_state(&self, value: &Value) -> bool {
        matches!(value, Value::Host(handle)
            if handle.kind() == HostKind::JvmBlockState
                && self.jvm_block_owner(handle).is_some())
    }

    /// Whether this is exactly `equals(Object)` on a verified block state, with
    /// `null` or another verified state. 26.3 `StateHolder.equals` is final and
    /// only calls `Object.equals`. As for [`Self::jvm_state_hash_call`], the
    /// bridge compares the Java objects and a selected Mixin on the method
    /// leaves the block without verified states.
    pub fn jvm_state_equals_call(&self, r: &MethodRef, receiver: &Value, args: &[Value]) -> bool {
        matches!(r.owner.as_str(), HOLDER | hooks::STATE_BASE | STATE)
            && r.name == "equals"
            && r.descriptor == "(Ljava/lang/Object;)Z"
            && self.jvm_verified_state(receiver)
            && matches!(args, [other]
                if matches!(other, Value::Ref(None)) || self.jvm_verified_state(other))
    }

    /// Only a bounded, complete definition can be materialized. Keep every
    /// state of the Cartesian product alive with the Java owner, in the order
    /// of getPossibleStates ([`Self::jvm_possible_state`]).
    /// `None` for a lazy definition ([`Self::jvm_lazy_block`]).
    pub fn jvm_block_graph(&mut self, handle: &HostRef) -> Option<(Value, Value, Vec<Value>)> {
        let block = self.jvm_block_owner(handle)?;
        let owner = handle.block_owner()?;
        if self.jvm_block_owners[owner].lazy {
            return None;
        }
        let (_, values) = self.enumerate_block_state_combinations(owner, MAX_DYED_STATES)?;
        let states = values
            .into_iter()
            .map(|row| self.jvm_state(owner, row))
            .collect::<Option<Vec<_>>>()?;
        Some((
            block,
            Value::Host(HostRef::for_block(
                HostKind::JvmBlockDefinition,
                owner,
                &self.jvm_block_owners[owner].block,
            )),
            states,
        ))
    }

    /// The block and definition of a verified handle whose definition is too
    /// large to expand. A state must name every property of the definition
    /// with a value of its domain, which is membership in the product.
    /// `None` for an eager definition and for anything unverified.
    pub fn jvm_lazy_block(&self, handle: &HostRef) -> Option<(Value, Value)> {
        let block = self.jvm_block_owner(handle)?;
        let owner = handle.block_owner()?;
        let entry = &self.jvm_block_owners[owner];
        if !entry.lazy {
            return None;
        }
        if handle.kind() == HostKind::JvmBlockState {
            let (_, values) = self.block_states.get(handle.key())?;
            let properties = self.block_state_properties.get(owner)?;
            if values.len() != properties.len()
                || !properties.iter().all(|(name, info)| {
                    values
                        .get(name)
                        .is_some_and(|value| info.values.contains(value))
                })
            {
                return None;
            }
        }
        let definition = Value::Host(HostRef::for_block(
            HostKind::JvmBlockDefinition,
            owner,
            &entry.block,
        ));
        Some((block, definition))
    }

    /// Only called by the bridge after ordinary receiver and argument
    /// validation. Unknown shapes on a verified receiver still count.
    pub fn jvm_block_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Value::Host(handle) = receiver else {
            return Ok(None);
        };
        let call = (
            r.owner.as_str(),
            r.name.as_str(),
            r.descriptor.as_str(),
            args,
        );
        if let Some(owner) = java_block(handle) {
            let Some(actual) = self.jvm_block_owners.get(owner) else {
                return Ok(None);
            };
            if !self.known_jvm_definition(owner) || actual.block.origin() != handle.origin() {
                return Ok(None);
            }
            // A selected injection can replace the state after the store.
            // Only an independently proved initial value survives, and
            // only until the first intercepted explicit write.
            if (r.name == "registerDefaultState" && actual.register_hook)
                || (r.name == "defaultBlockState" && !actual.default_known())
            {
                return Ok(None);
            }
            // SymbolicCall may carry the immediate vanilla superclass,
            // already verified at construction. Only these methods are
            // final in 26.3. Resolve the non-final getter only on a
            // construction path that established its inheritance.
            let call = if r.owner == actual.vanilla_base
                && ((actual.inherits_getter
                    && call.1 == "getStateDefinition"
                    && call.2 == GET_DEFINITION)
                    || matches!(
                        (call.1, call.2),
                        (
                            "registerDefaultState",
                            "(Lnet/minecraft/world/level/block/state/BlockState;)V"
                        ) | (
                            "defaultBlockState",
                            "()Lnet/minecraft/world/level/block/state/BlockState;"
                        )
                    )) {
                (BLOCK_CLASS, call.1, call.2, args)
            } else {
                call
            };
            return Ok(match call {
                (
                    BLOCK_CLASS,
                    "stateDefinition",
                    "Lnet/minecraft/world/level/block/state/StateDefinition;",
                    [],
                )
                | (
                    BLOCK_CLASS,
                    "getStateDefinition",
                    "()Lnet/minecraft/world/level/block/state/StateDefinition;",
                    [],
                ) => Some(Value::Host(HostRef::for_block(
                    HostKind::JvmBlockDefinition,
                    owner,
                    handle,
                ))),
                (
                    BLOCK_CLASS,
                    "defaultBlockState",
                    "()Lnet/minecraft/world/level/block/state/BlockState;",
                    [],
                )
                | (BLOCK_CLASS, "defaultBlockState", STATE_DESC, []) => {
                    // default_known (checked above): the base's pinned
                    // constructor default over any(), or the last exact write.
                    self.jvm_state(owner, BTreeMap::new())
                }
                (
                    BLOCK_CLASS,
                    "registerDefaultState",
                    "(Lnet/minecraft/world/level/block/state/BlockState;)V",
                    [Value::Host(state)],
                ) if state.kind() == HostKind::JvmBlockState
                    && state.block_owner() == Some(owner)
                    && self.jvm_block_owner(state).is_some() =>
                {
                    let (_, values) = &self.block_states[state.key()];
                    self.block_default_states
                        .insert(owner.to_owned(), values.clone());
                    if let Some(entry) = self.jvm_block_owners.get_mut(owner) {
                        entry.written = true;
                    }
                    Some(Value::Void)
                }
                _ => None,
            });
        }
        let Some(block) = self.jvm_block_owner(handle) else {
            return Ok(None);
        };
        let owner = handle.block_owner().expect("verified owner");
        if handle.kind() == HostKind::JvmBlockDefinition {
            return Ok(match call {
                (DEFINITION, "getOwner", "()Ljava/lang/Object;", []) => Some(block),
                (DEFINITION, "any", ANY, []) => {
                    // any() is invariant under registerDefaultState. Populate
                    // every value so canonical_block_state never uses a later
                    // default to fill a missing property.
                    let values = self.block_state_properties[owner]
                        .iter()
                        .map(|(name, info)| (name.clone(), info.values[0].clone()))
                        .collect();
                    self.jvm_state(owner, values)
                }
                _ => None,
            });
        }
        match call {
            (
                "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase" | STATE,
                "getBlock",
                "()Lnet/minecraft/world/level/block/Block;",
                [],
            ) => Ok(Some(block)),
            (
                HOLDER | STATE,
                "hasProperty",
                "(Lnet/minecraft/world/level/block/state/properties/Property;)Z",
                [Value::Host(p)],
            ) if (p.kind() == HostKind::BlockStateProperty && p.canonical())
                || p.created_property().is_some() =>
            {
                let props = &self.block_state_properties[owner];
                if props.values().any(|info| info.field == p.key()) {
                    return Ok(Some(Value::Int(1)));
                }
                if p.created_property().is_some()
                    || props.values().any(|info| info.field.contains(':'))
                {
                    return Ok(None);
                }
                Ok(Some(Value::Int(0)))
            }
            (HOLDER | STATE, "getValue", created::GET, [Value::Host(p)]) => {
                Ok(self.state_value(owner, handle, p))
            }
            (HOLDER | STATE, "setValue" | "trySetValue", SET, [Value::Host(p), arg])
                if p.created_property().is_some() =>
            {
                Ok(self.set_created_value(owner, handle, p, arg))
            }
            (HOLDER | STATE, "setValue" | "trySetValue", SET, [Value::Host(p), arg])
                if p.kind() == HostKind::BlockStateProperty && p.canonical() =>
            {
                let Some(info) = self.block_state_properties[owner]
                    .values()
                    .find(|info| info.field == p.key())
                else {
                    if self.block_state_properties[owner]
                        .values()
                        .any(|info| info.field.contains(':'))
                    {
                        return Ok(None);
                    }
                    return Ok((r.name == "trySetValue").then(|| receiver.clone()));
                };
                // A String can spell an enum marker. The bridge must verify
                // actual enum provenance before accepting a Ref operand.
                if !matches!(
                    (info.kind.as_str(), arg),
                    ("boolean", Value::Boxed(Boxed::Boolean(_)))
                        | ("enum", Value::Ref(Some(_)))
                        | ("integer", Value::Boxed(Boxed::Integer(_)))
                ) {
                    return Ok(None);
                }
                let marker = Value::Ref(Some(handle.key().to_owned()));
                // The invalid-value exception formats the actual Java block.
                // Its toString may be overridden, so leave it counted.
                let next = match self.property_builder_call(r, &marker, args) {
                    Ok(Some(Value::Ref(Some(next)))) => next,
                    Err(NativeError::UncaughtException { .. }) | Ok(_) => return Ok(None),
                    Err(error) => return Err(error),
                };
                Ok(Some(Value::Host(HostRef::for_block(
                    HostKind::JvmBlockState,
                    next,
                    &self.jvm_block_owners[owner].block,
                ))))
            }
            _ => Ok(None),
        }
    }
}

// Blocks.<clinit> 29121: registerBlocks returns a pair of ByState records.
// These are not eight public Blocks fields. In the JDK 25 bootstrap the
// registry lookup at each of these keys returned the identical component.
const COPPER_CHESTS: [&str; 8] = [
    "minecraft:copper_chest",
    "minecraft:exposed_copper_chest",
    "minecraft:weathered_copper_chest",
    "minecraft:oxidized_copper_chest",
    "minecraft:waxed_copper_chest",
    "minecraft:waxed_exposed_copper_chest",
    "minecraft:waxed_weathered_copper_chest",
    "minecraft:waxed_oxidized_copper_chest",
];

impl StdHost {
    pub(crate) fn copper_chest(&self, id: &str) -> Option<Value> {
        (!self.is_neoforge_game_classes()
            && COPPER_CHESTS.contains(&id)
            && self
                .observed_registry_entry("minecraft:block", id)
                .is_none())
        .then(|| game_object::server_value(format!("game/block/{id}")))
    }

    pub fn copper_chest_components(&self) -> Option<Vec<Value>> {
        COPPER_CHESTS
            .iter()
            .map(|id| self.copper_chest(id))
            .collect()
    }
}

impl HostRef {
    pub fn copper_chest_class(&self) -> Option<&'static str> {
        if self.kind() != HostKind::GameRegistryObject || !self.canonical() {
            return None;
        }
        let id = self.key().strip_prefix("game/block/")?;
        let i = COPPER_CHESTS.iter().position(|&key| key == id)?;
        Some(if i < 4 {
            "net/minecraft/world/level/block/WeatheringCopperChestBlock"
        } else {
            "net/minecraft/world/level/block/CopperChestBlock"
        })
    }
}

#[test]
fn verified_block_copper_chests_use_registry_identity() {
    let mut host = StdHost::with_counted_history();
    let blocks = host.copper_chest_components().unwrap();
    let registry = host_registry::registry("minecraft:block");
    let get = MethodRef {
        owner: "net/minecraft/core/Registry".into(),
        name: "getValue".into(),
        descriptor: "(Lnet/minecraft/resources/Identifier;)Ljava/lang/Object;".into(),
    };
    for (i, value) in blocks.iter().enumerate() {
        let id = host_ids::identifier_of_text(COPPER_CHESTS[i]);
        assert_eq!(
            &host.invoke_instance(&get, &registry, &[id]).unwrap(),
            value
        );
        assert!(!blocks[..i].contains(value));
        let Value::Host(h) = value else { panic!() };
        assert_eq!(
            h.copper_chest_class()
                .unwrap()
                .ends_with("/CopperChestBlock"),
            i >= 4
        );
    }
    assert_eq!(host.unknown_host_call_count(), 0);
    assert!(host.copper_chest("minecraft:not_a_copper_chest").is_none());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pack-map half of [`Mixed`], for tests without a runtime.
    fn pack(host: &StdHost) -> impl Fn(&str) -> bool + '_ {
        |class| !host.pack_mixin_configs(class).is_empty()
    }

    fn property(field: &str) -> Value {
        Value::Host(HostRef::new(HostKind::BlockStateProperty, field))
    }

    fn plan(owner: &str, fields: &[&str]) -> BlockDeclaration {
        BlockDeclaration {
            owner: HostRef::new(HostKind::JarObject, owner),
            vanilla_base: ENTITY_BASE.to_owned(),
            inherits_getter: false,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: fields
                .iter()
                .map(|field| PropertySource::Captured(property(field)))
                .collect(),
        }
    }

    fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    #[test]
    fn verified_block_aliases_respect_field_and_interface_shadowing() {
        let parent = "net/minecraft/world/level/block/HorizontalDirectionalBlock";
        let prop = "Lnet/minecraft/world/level/block/state/properties/EnumProperty;";
        let mut class = ClassFile::from(ClassBody {
            name: "sample/Rotated".into(),
            super_name: parent.into(),
            pool: vec![],
            bootstrap_methods: vec![],
            fields: vec![],
            methods: vec![],
            annotations: vec![],
            raw: Arc::new(JarBytes::plain(Vec::new())),
            meta: ClassParsedMeta::default(),
        });
        let host = StdHost::new();
        let alias = member(parent, "FACING", prop);
        let inherited = member(&class.name, "FACING", prop);
        let lookup = |host: &StdHost, class: &ClassFile, field: &MethodRef| {
            property_source(host, &pack(host), &[class], class, field)
        };
        for source in [&alias, &inherited] {
            assert!(
                matches!(lookup(&host,&class,source), Some(PropertySource::Captured(value)) if value==property("HORIZONTAL_FACING"))
            );
            let mixed = StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
                parent.into(),
                vec![("sample.mixins.json".into(), true)],
            )]));
            assert!(lookup(&mixed, &class, source).is_none());
        }
        assert!(
            lookup(
                &host,
                &class,
                &member(&class.name, "FACING", &format!("L{PROPERTY};"))
            )
            .is_none()
        );
        class
            .meta
            .interfaces
            .push("net/minecraft/world/level/block/EntityBlock".into());
        assert!(
            matches!(lookup(&host,&class,&inherited), Some(PropertySource::Captured(value)) if value==property("HORIZONTAL_FACING"))
        );
        class.meta.interfaces.push("sample/Interface".into());
        assert!(lookup(&host, &class, &inherited).is_none());
        class.fields.push(Field {
            name: "FACING".into(),
            descriptor: prop.into(),
            access: 0x19,
        });
        assert!(
            matches!(lookup(&host,&class,&inherited), Some(PropertySource::Static {depth:0, field}) if field==inherited)
        );
        class.fields[0].access = 0x09;
        assert!(lookup(&host, &class, &inherited).is_none());
        assert!(
            matches!(lookup(&host,&class,&alias), Some(PropertySource::Captured(value)) if value==property("HORIZONTAL_FACING"))
        );
    }

    #[test]
    fn verified_block_factories_require_real_domains_and_fresh_origins() {
        let package = "net/minecraft/world/level/block/state/properties";
        let make = |class: &str, params: &str, name: &str, values: &[Value]| {
            let owner = format!("{package}/{class}");
            let method = member(
                &owner,
                "create",
                &format!("(Ljava/lang/String;{params})L{owner};"),
            );
            let mut args = vec![Value::Ref(Some(name.into()))];
            args.extend_from_slice(values);
            factory(17, &method, &args)
        };
        let boolean = |name: &str| make("BooleanProperty", "", name, &[]);
        let integer = |min, max| {
            make(
                "IntegerProperty",
                "II",
                "phase",
                &[Value::Int(min), Value::Int(max)],
            )
        };
        for invalid in ["", "A", "a-b", "a:b", "1/2", "ſ"] {
            assert!(boolean(invalid).is_none());
        }
        for (min, max) in [(-1, 0), (0, 0), (2, 1), (0, i32::MAX), (3, 26)] {
            assert!(integer(min, max).is_none());
        }
        assert!(
            make(
                "IntegerProperty",
                "II",
                "x",
                &[Value::Boxed(Boxed::Integer(0)), Value::Int(2)]
            )
            .is_none()
        );
        assert!(make("OtherProperty", "", "x", &[]).is_none());
        assert!(integer(0, 6).is_some());
        assert!(integer(1, 3).is_some());
        for (min, max, values) in [
            (2, 4, &["2", "3", "4"][..]),
            (0, 1, &["0", "1"][..]),
            (3, 11, &["3", "4", "5", "6", "7", "8", "9", "10", "11"][..]),
        ] {
            let Value::Host(property) = integer(min, max).unwrap() else {
                panic!()
            };
            assert_eq!(property.created_property().unwrap().values, values);
        }
        let a = boolean("lit").unwrap();
        let b = boolean("lit").unwrap();
        assert_ne!(a, b);
        assert_ne!(a, property("LIT"));
        let Value::Host(handle) = &a else { panic!() };
        assert!(handle.property_created_in(17));
        assert!(!handle.property_created_in(18));
        assert!(!handle.canonical());
        let fake = HostRef::new(handle.kind(), handle.key());
        assert!(!fake.property_created_in(17));
        assert!(created::property_row(&fake).is_none());
        let mut host = StdHost::new();
        let owner = "demo/Panel#02";
        let plan = || {
            let mut plan = plan(owner, &[]);
            plan.fields = ["BooleanProperty", "IntegerProperty"]
                .map(|kind| PropertySource::Static {
                    depth: 0,
                    field: member("demo/Panel", "property", &format!("L{package}/{kind};")),
                })
                .into();
            plan
        };
        let n = integer(0, 2).unwrap();
        assert!(!plan().finish(&mut host, &[a.clone(), b.clone()]));
        assert!(!plan().finish(&mut host, &[Value::Host(fake), n.clone()]));
        assert!(plan().finish(&mut host, &[a.clone(), n.clone()]));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let field = member(
            BLOCK_CLASS,
            "stateDefinition",
            "Lnet/minecraft/world/level/block/state/StateDefinition;",
        );
        let def = host.jvm_block_call(&field, &block, &[]).unwrap().unwrap();
        let first = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
            .unwrap()
            .unwrap();
        let set = member(STATE, "setValue", SET);
        let flag = Value::Boxed(Boxed::Boolean(false));
        assert!(
            host.jvm_block_call(&set, &first, &[b.clone(), flag.clone()])
                .unwrap()
                .is_none()
        );
        assert!(
            host.jvm_block_call(&set, &first, &[property("LIT"), flag.clone()])
                .unwrap()
                .is_none()
        );
        let off = host
            .jvm_block_call(&set, &first, &[a.clone(), flag])
            .unwrap()
            .unwrap();
        assert_ne!(off, first);
        let high = host
            .jvm_block_call(&set, &off, &[n.clone(), Value::Boxed(Boxed::Integer(2))])
            .unwrap()
            .unwrap();
        assert_ne!(high, off);
        // Each state reads its own values, through either declaring class. Only the
        // definition's own property objects do: `b` and `LIT` have the same name.
        let boolean = |value| Some(Value::Boxed(Boxed::Boolean(value)));
        let number = |value| Some(Value::Boxed(Boxed::Integer(value)));
        for (state, property, expected) in [
            (&first, &a, boolean(true)),
            (&off, &a, boolean(false)),
            (&high, &a, boolean(false)),
            (&first, &n, number(0)),
            (&off, &n, number(0)),
            (&high, &n, number(2)),
            (&high, &b, None),
            (&high, &property("LIT"), None),
            (&high, &integer(0, 2).unwrap(), None),
            (&high, &Value::Ref(None), None),
        ] {
            for class in [HOLDER, STATE] {
                let get = member(class, "getValue", created::GET);
                let read = host.jvm_block_call(&get, state, std::slice::from_ref(property));
                assert_eq!(read.unwrap(), expected, "{state:?} {property:?}");
            }
        }
        assert!(
            host.jvm_block_call(&set, &off, &[n, Value::Boxed(Boxed::Integer(3))])
                .unwrap()
                .is_none()
        );
        let Value::Host(state) = high else { panic!() };
        let (_, _, graph) = host.jvm_block_graph(&state).unwrap();
        assert_eq!(graph.len(), 6);
        assert_eq!(host.block_states[state.key()].1["lit"], "false");
        assert_eq!(host.block_states[state.key()].1["phase"], "2");
    }

    /// `getValue` reads every state of an eager and a lazy definition, mints none, and
    /// answers no other receiver, member or incomplete row.
    #[test]
    fn verified_block_get_value_reads_the_states_own_row() {
        let get = member(STATE, "getValue", created::GET);
        for (fields, lazy) in [
            (&["HORIZONTAL_FACING", "LIT"][..], false),
            (&["FACING_HOPPER", "LIT", "ROTATION_16"][..], true),
        ] {
            let mut host = StdHost::new();
            let owner = "demo/Table#01";
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            assert!(plan(owner, fields).finish(&mut host, &values));
            let (def, first) = definition_and_any(&mut host, owner);
            let Value::Host(handle) = &def else { panic!() };
            assert_eq!(host.jvm_lazy_block(handle).is_some(), lazy);
            let (_, rows) = host.enumerate_block_state_combinations(owner, 160).unwrap();
            for row in rows {
                let state = host.jvm_state(owner, row.clone()).unwrap();
                let minted = host.block_states.len();
                let facing = row["facing"].to_uppercase();
                assert_eq!(
                    host.jvm_block_call(&get, &state, &values[..1]).unwrap(),
                    Some(Value::Ref(Some(format!(
                        "enum/net/minecraft/core/Direction/{facing}"
                    ))))
                );
                assert_eq!(
                    host.jvm_block_call(&get, &state, &values[1..2]).unwrap(),
                    Some(Value::Boxed(Boxed::Boolean(row["lit"] == "true")))
                );
                assert_eq!(host.block_states.len(), minted);
            }

            let Value::Host(state) = &first else { panic!() };
            let lit = &values[1..2];
            // Another facing with the same name, and a property the block lacks.
            for absent in ["FACING", "WATERLOGGED"] {
                let absent = [property(absent)];
                assert_eq!(host.jvm_block_call(&get, &first, &absent).unwrap(), None);
            }
            // Matching text is no state, and a definition has no values.
            let fake = Value::Host(HostRef::new(state.kind(), state.key()));
            for receiver in [&fake, &def] {
                assert_eq!(host.jvm_block_call(&get, receiver, lit).unwrap(), None);
            }
            for wrong in [
                member(STATE, "getNullableValue", created::GET),
                member(STATE, "getValue", SET),
                member(DEFINITION, "getValue", created::GET),
            ] {
                assert_eq!(host.jvm_block_call(&wrong, &first, lit).unwrap(), None);
            }
            assert_eq!(host.jvm_block_call(&get, &first, &[]).unwrap(), None);
            // A value outside the domain, then none at all: never the first one.
            let row = &mut host.block_states.get_mut(state.key()).unwrap().1;
            row.insert("lit".into(), "maybe".into());
            assert_eq!(host.jvm_block_call(&get, &first, lit).unwrap(), None);
            let row = &mut host.block_states.get_mut(state.key()).unwrap().1;
            row.remove("lit");
            assert_eq!(host.jvm_block_call(&get, &first, lit).unwrap(), None);
            host.unknown_block_state_definitions.insert(owner.into());
            assert_eq!(
                host.jvm_block_call(&get, &first, &values[..1]).unwrap(),
                None
            );
        }
    }

    /// The live world's state of a jar's block is that block's own state object, or nothing.
    #[test]
    fn a_live_state_of_a_jar_block_is_its_exact_java_state() {
        let mut host = StdHost::new();
        let owner = "demo/Egg#02";
        let fields = ["HATCH", "EGGS"];
        assert!(plan(owner, &fields).finish(&mut host, &fields.map(property)));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let values = |list: &[(&str, &str)]| -> BTreeMap<String, String> {
            list.iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        let whole = values(&[("eggs", "2"), ("hatch", "1")]);
        // Nothing registered the block yet.
        assert!(host.live_block_state("demo:egg", &whole).is_none());
        host.record_observed_registry("minecraft:block", "demo:egg".into(), block.clone());

        let state = host.live_block_state("demo:egg", &whole).unwrap();
        let Value::Host(handle) = &state else {
            panic!("{state:?}")
        };
        assert_eq!(handle.kind(), HostKind::JvmBlockState);
        assert_eq!(host.block_states[handle.key()].1, whole);
        let get = member(
            STATE,
            "getBlock",
            "()Lnet/minecraft/world/level/block/Block;",
        );
        assert_eq!(
            host.jvm_block_call(&get, &state, &[]).unwrap(),
            Some(block.clone())
        );
        assert_eq!(host.live_block_state("demo:egg", &whole), Some(state));

        for wrong in [
            values(&[]),
            values(&[("eggs", "2")]),
            values(&[("eggs", "2"), ("hatch", "9")]),
            values(&[("eggs", "2"), ("hatch", "1"), ("lit", "true")]),
            values(&[("eggs", "2"), ("lit", "true")]),
        ] {
            assert_eq!(host.live_block_state("demo:egg", &wrong), None, "{wrong:?}");
        }
        // An equal key of another origin is not the block whose definition was read.
        host.record_observed_registry(
            "minecraft:block",
            "demo:copy".into(),
            Value::Host(HostRef::new(HostKind::JarObject, owner)),
        );
        assert_eq!(host.live_block_state("demo:copy", &whole), None);
        host.unknown_block_state_definitions.insert(owner.into());
        assert_eq!(host.live_block_state("demo:egg", &whole), None);
    }

    /// Without a definition only the block is known: the state is named by the live world, and
    /// its block is the object the jar registered.
    #[test]
    fn a_live_state_of_an_undefined_jar_block_names_the_registered_block() {
        let mut host = StdHost::with_counted_history();
        let block = Value::Host(HostRef::new(HostKind::JarObject, "demo/Plain#03"));
        host.record_observed_registry("minecraft:block", "demo:plain".into(), block.clone());
        let lit = BTreeMap::from([("lit".to_owned(), "true".to_owned())]);
        let get = member(
            STATE,
            "getBlock",
            "()Lnet/minecraft/world/level/block/Block;",
        );
        for (values, key) in [
            (BTreeMap::new(), "game/default-block-state/demo:plain"),
            (lit.clone(), "game/block-state/demo:plain[lit=true]"),
        ] {
            let state = host.live_block_state("demo:plain", &values).unwrap();
            assert_eq!(crate::runtime::game_object::text(&state).unwrap(), key);
            let answer = host.game_event_call(&get, &state, &[]).unwrap().unwrap();
            assert_eq!(answer, block);
        }
        assert_eq!(host.unknown_host_call_count(), 0);
        // A definition held only as text has states of its own.
        host.block_state_properties
            .insert("demo/Plain#03".into(), BTreeMap::new());
        assert_eq!(host.live_block_state("demo:plain", &lit), None);
    }

    #[test]
    fn verified_block_integer_values_keep_the_captured_domain() {
        let mut host = StdHost::new();
        let owner = "demo/Egg#02";
        let fields = ["HATCH", "EGGS"];
        assert!(plan(owner, &fields).finish(&mut host, &fields.map(property)));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let field = member(
            BLOCK_CLASS,
            "stateDefinition",
            "Lnet/minecraft/world/level/block/state/StateDefinition;",
        );
        let def = host.jvm_block_call(&field, &block, &[]).unwrap().unwrap();
        let first = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
            .unwrap()
            .unwrap();
        let set = member(HOLDER, "setValue", SET);
        let eggs = property("EGGS");
        let apply = |host: &mut StdHost, value: Value| {
            host.jvm_block_call(&set, &first, &[eggs.clone(), value])
        };
        assert_eq!(
            apply(&mut host, Value::Boxed(Boxed::Integer(1))).unwrap(),
            Some(first.clone())
        );
        let changed = apply(&mut host, Value::Boxed(Boxed::Integer(4)))
            .unwrap()
            .unwrap();
        assert_ne!(first, changed);
        assert!(apply(&mut host, Value::Int(4)).unwrap().is_none());
        assert!(
            apply(&mut host, Value::Boxed(Boxed::Boolean(true)))
                .unwrap()
                .is_none()
        );
        assert!(
            apply(&mut host, Value::Boxed(Boxed::Integer(0)))
                .unwrap()
                .is_none()
        );
        let Value::Host(state) = changed else {
            panic!()
        };
        assert_eq!(host.jvm_block_graph(&state).unwrap().2.len(), 12);
    }

    #[test]
    fn verified_block_initial_read_requires_a_disjoint_return_guard() {
        for (guard, known) in [(None, false), (Some("lit"), false), (Some("layers"), true)] {
            let mut host = StdHost::new();
            let owner = "demo/Panel#01";
            let mut declaration = plan(owner, &["LIT"]);
            declaration.vanilla_base = BLOCK_CLASS.to_owned();
            declaration.register_hook = true;
            declaration.conditional_property = guard.map(str::to_string);
            assert!(declaration.finish(&mut host, &[property("LIT")]));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
            let default = host.jvm_block_call(&get, &block, &[]).unwrap();
            assert_eq!(default.is_some(), known, "{guard:?}");
            if let Some(Value::Host(state)) = default {
                assert_eq!(host.block_states[state.key()].1["lit"], "true");
            }
            // A live hook intercepts the explicit write; a guard that returns
            // for every state of this owner leaves it an exact write.
            assert_eq!(host.intercept_default_write(&block), !known);
            if !known {
                assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), None);
            }
        }
    }

    /// Answer `registerDefaultState(any().setValue(...))` for `owner`.
    fn write_default(host: &mut StdHost, owner: &str, values: &[(&str, Value)]) -> Value {
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let get = member(BLOCK_CLASS, "stateDefinition", &format!("L{DEFINITION};"));
        let def = host.jvm_block_call(&get, &block, &[]).unwrap().unwrap();
        let mut state = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
            .unwrap()
            .unwrap();
        for (name, value) in values {
            state = host
                .jvm_block_call(
                    &member(STATE, "setValue", SET),
                    &state,
                    &[property(name), value.clone()],
                )
                .unwrap()
                .unwrap();
        }
        let write = member(
            BLOCK_CLASS,
            "registerDefaultState",
            &format!("({STATE_DESC})V"),
        );
        assert_eq!(
            host.jvm_block_call(&write, &block, std::slice::from_ref(&state))
                .unwrap(),
            Some(Value::Void)
        );
        state
    }

    #[test]
    fn verified_block_noop_guard_answers_explicit_writes() {
        let mut host = StdHost::new();
        let owner = "demo/Panel#01";
        let mut declaration = plan(owner, &["LIT"]);
        declaration.vanilla_base = BLOCK_CLASS.to_owned();
        declaration.register_hook = true;
        declaration.conditional_property = Some("layers".into());
        assert!(declaration.finish(&mut host, &[property("LIT")]));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let written = write_default(
            &mut host,
            owner,
            &[("LIT", Value::Boxed(Boxed::Boolean(false)))],
        );
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        assert_eq!(
            host.jvm_block_call(&get, &block, &[]).unwrap(),
            Some(written)
        );
        host.block_property_builders
            .entry(owner.into())
            .or_default();
        let Some(RegistryDeclaration::Block { properties, .. }) =
            host.inferred_declaration("minecraft:block", &block)
        else {
            panic!("missing declaration")
        };
        assert_eq!(properties["default_state:lit"], "false");
    }

    /// The constructor's own writes are the game's only for a committed owner the handler leaves
    /// alone and whose registered state is known.
    #[test]
    fn verified_block_constructor_default_is_kept_only_when_proved() {
        let owner = "demo/Panel#01";
        for (what, hook, guard, field, base, kept) in [
            ("no handler", false, None, "LIT", BLOCK_CLASS, true),
            (
                "no-op guard",
                true,
                Some("layers"),
                "LIT",
                BLOCK_CLASS,
                true,
            ),
            ("live handler", true, None, "LIT", BLOCK_CLASS, false),
            (
                "its property",
                true,
                Some("layers"),
                "LAYERS",
                BLOCK_CLASS,
                false,
            ),
            (
                "unknown base",
                true,
                Some("layers"),
                "LIT",
                "demo/Base",
                false,
            ),
        ] {
            let mut host = StdHost::new();
            let mut declaration = plan(owner, &[field]);
            declaration.vanilla_base = base.to_owned();
            declaration.register_hook = hook;
            declaration.conditional_property = guard.map(str::to_string);
            declaration.finish(&mut host, &[property(field)]);
            let Some(entry) = host.jvm_block_owners.get(owner) else {
                assert!(!kept, "{what}");
                continue;
            };
            let block = Value::Host(entry.block.clone());
            assert_eq!(host.constructor_default_kept(&block), kept, "{what}");
        }
        // A block no declaration was committed for, and a value that is not a block.
        let mut host = StdHost::new();
        let mut declaration = plan(owner, &["LIT"]);
        declaration.vanilla_base = BLOCK_CLASS.to_owned();
        assert!(declaration.finish(&mut host, &[property("LIT")]));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        assert!(!StdHost::new().constructor_default_kept(&block));
        assert!(!host.constructor_default_kept(&Value::Void));
    }

    #[test]
    fn verified_block_guarded_unknown_body_refuses_owners_with_its_property() {
        for (name, ok) in [("LIT", true), ("LAYERS", false)] {
            let mut host = StdHost::new();
            let owner = "demo/Panel#01";
            let mut declaration = plan(owner, &[name]);
            declaration.vanilla_base = BLOCK_CLASS.to_owned();
            declaration.register_hook = true;
            declaration.conditional_property = Some("layers".into());
            declaration.guarded_unknown = true;
            assert_eq!(
                declaration.finish(&mut host, &[property(name)]),
                ok,
                "{name}"
            );
        }
    }

    #[test]
    fn verified_block_unanswered_write_forgets_the_default() {
        let mut host = StdHost::new();
        let owner = "demo/Panel#01";
        let mut declaration = plan(owner, &["LIT"]);
        declaration.vanilla_base = BLOCK_CLASS.to_owned();
        assert!(declaration.finish(&mut host, &[property("LIT")]));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        write_default(
            &mut host,
            owner,
            &[("LIT", Value::Boxed(Boxed::Boolean(false)))],
        );
        assert!(host.jvm_block_call(&get, &block, &[]).unwrap().is_some());
        host.forget_default(&block);
        assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), None);
        host.block_property_builders
            .entry(owner.into())
            .or_default();
        let Some(RegistryDeclaration::Block { properties, .. }) =
            host.inferred_declaration("minecraft:block", &block)
        else {
            panic!("missing declaration")
        };
        assert!(!properties.contains_key("default_state:lit"));
        // The next exact write is known again.
        let again = write_default(&mut host, owner, &[]);
        assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), Some(again));
    }

    /// What MultifaceBlock's constructor registers.
    const MULTIFACE_OFF: [(&str, &str); 7] = [
        ("down", "false"),
        ("up", "false"),
        ("north", "false"),
        ("south", "false"),
        ("west", "false"),
        ("east", "false"),
        ("waterlogged", "false"),
    ];

    /// A mod's own definition on MultifaceBlock: an added property keeps its first value, and
    /// one without a face or WATERLOGGED is not answered.
    #[test]
    fn verified_block_multiface_default_needs_every_face() {
        let owner = "demo/Star#01";
        let base = bases::base(bases::MULTIFACE_SPREADEABLE).unwrap();
        let finish = |host: &mut StdHost, fields: &[&str]| {
            let mut declaration = plan(owner, fields);
            declaration.vanilla_base = base.class.into();
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            declaration.finish(host, &values)
        };
        for missing in base.properties {
            let partial: Vec<_> = base
                .properties
                .iter()
                .copied()
                .filter(|field| field != missing)
                .collect();
            assert!(!finish(&mut StdHost::new(), &partial), "{missing}");
        }
        let mut fields = base.properties.to_vec();
        fields.push("LIT");
        let mut host = StdHost::new();
        assert!(finish(&mut host, &fields));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let get = member(base.class, "defaultBlockState", &format!("(){STATE_DESC}"));
        let Some(Value::Host(initial)) = host.jvm_block_call(&get, &block, &[]).unwrap() else {
            panic!("no vanilla default")
        };
        let row = &host.block_states[initial.key()].1;
        assert_eq!(row.len(), 8);
        for (name, value) in MULTIFACE_OFF.into_iter().chain([("lit", "true")]) {
            assert_eq!(row[name], value, "{name}");
        }
        // An unanswered write ends what is known.
        host.forget_default(&block);
        assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), None);
    }

    #[test]
    fn verified_block_vanilla_bases_pin_definitions_and_defaults() {
        let get = |base: &str| {
            member(
                base,
                "defaultBlockState",
                "()Lnet/minecraft/world/level/block/state/BlockState;",
            )
        };
        for (base, count, default) in [
            (
                bases::CHAIN,
                6,
                &[("waterlogged", "false"), ("axis", "y")][..],
            ),
            (
                bases::DOOR,
                64,
                &[
                    ("facing", "north"),
                    ("open", "false"),
                    ("hinge", "left"),
                    ("powered", "false"),
                    ("half", "lower"),
                ][..],
            ),
            (
                bases::SLAB,
                6,
                &[("type", "bottom"), ("waterlogged", "false")][..],
            ),
            (
                bases::STAIR,
                80,
                &[
                    ("facing", "north"),
                    ("half", "bottom"),
                    ("shape", "straight"),
                    ("waterlogged", "false"),
                ][..],
            ),
            (bases::ROTATED_PILLAR, 3, &[("axis", "y")][..]),
            (bases::SHULKER, 6, &[("facing", "up")][..]),
            (bases::DOUBLE_PLANT, 2, &[("half", "lower")][..]),
            (
                bases::LANTERN,
                4,
                &[("hanging", "false"), ("waterlogged", "false")][..],
            ),
            (
                bases::BED,
                16,
                &[("facing", "north"), ("part", "foot"), ("occupied", "false")][..],
            ),
            (bases::MULTIFACE, 128, &MULTIFACE_OFF[..]),
            (bases::MULTIFACE_SPREADEABLE, 128, &MULTIFACE_OFF[..]),
        ] {
            for hooked in [false, true] {
                let owner = "sample/Base#01";
                let mut host = StdHost::new();
                let mut declaration = plan(owner, &[]);
                declaration.vanilla_base = base.into();
                declaration.register_hook = hooked;
                let pinned = bases::base(base).unwrap();
                declaration.fields = bases::fields(&host, &pack(&host), pinned).unwrap();
                let values: Vec<_> = pinned.properties.iter().map(|p| property(p)).collect();
                assert!(declaration.finish(&mut host, &values), "{base}");
                let block = Value::Host(host.jvm_block_owners[owner].block.clone());
                let answer = host.jvm_block_call(&get(base), &block, &[]).unwrap();
                assert_eq!(answer.is_some(), !hooked, "{base} hooked={hooked}");
                host.block_property_builders
                    .entry(owner.into())
                    .or_default();
                let Some(RegistryDeclaration::Block { properties, .. }) =
                    host.inferred_declaration("minecraft:block", &block)
                else {
                    panic!("missing declaration")
                };
                for (name, value) in default {
                    assert_eq!(
                        properties
                            .get(&format!("default_state:{name}"))
                            .map(String::as_str),
                        (!hooked).then_some(*value),
                        "{base} {name}"
                    );
                }
                let Some(Value::Host(state)) = answer else {
                    continue;
                };
                let row = &host.block_states[state.key()].1;
                for (name, value) in default {
                    assert_eq!(row[*name], *value, "{base} {name}");
                }
                let (_, def, states) = host.jvm_block_graph(&state).unwrap();
                assert_eq!(states.len(), count, "{base}");
                let any = host
                    .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
                    .unwrap()
                    .unwrap();
                assert_ne!(any, Value::Host(state), "{base}");
            }
        }
        // A definition missing a property the base constructor sets throws in
        // the real game: never a declaration.
        let mut host = StdHost::new();
        let mut declaration = plan("sample/Base#01", &["HORIZONTAL_FACING"]);
        declaration.vanilla_base = bases::DOOR.into();
        assert!(!declaration.finish(&mut host, &[property("HORIZONTAL_FACING")]));
        // An empty definition is complete only on a base that adds nothing.
        for (base, ok) in [
            (bases::STAINED_GLASS, true),
            (bases::VEGETATION, true),
            (bases::CHAIN, false),
        ] {
            let mut host = StdHost::new();
            let mut declaration = plan("sample/Base#01", &[]);
            declaration.vanilla_base = base.into();
            assert_eq!(declaration.finish(&mut host, &[]), ok, "{base}");
        }
    }

    /// Farmer's Delight's RiceBlock: its constructor reads the default that
    /// VegetationBlock's registered, sets both properties and registers that.
    #[test]
    fn verified_block_vegetation_constructor_registers_the_first_state() {
        const LEAF: &str = "net/minecraft/world/level/block/LeafLitterBlock";
        let owner = "demo/Rice#01";
        // (base, live register hook, its guard, whether the default is known).
        for (base, hooked, guard, known) in [
            (bases::VEGETATION, false, None, true),
            (bases::VEGETATION, true, Some("layers"), true),
            (bases::VEGETATION, true, Some("lit"), false),
            (bases::VEGETATION, true, None, false),
            // A subclass is not pinned through it.
            (LEAF, false, None, false),
        ] {
            let case = format!("{base} {hooked} {guard:?}");
            let mut host = StdHost::new();
            let mut declaration = plan(owner, &["AGE_3", "LIT"]);
            declaration.vanilla_base = base.into();
            declaration.register_hook = hooked;
            declaration.conditional_property = guard.map(Into::into);
            assert!(
                declaration.finish(&mut host, &[property("AGE_3"), property("LIT")]),
                "{case}"
            );
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            let get = member(base, "defaultBlockState", &format!("(){STATE_DESC}"));
            let initial = host.jvm_block_call(&get, &block, &[]).unwrap();
            assert_eq!(initial.is_some(), known, "{case}");
            let Some(initial) = initial else {
                continue;
            };
            let Value::Host(state) = &initial else {
                panic!("{case}")
            };
            let row = &host.block_states[state.key()].1;
            assert_eq!((&*row["age"], &*row["lit"]), ("0", "true"), "{case}");
            let written = write_default(
                &mut host,
                owner,
                &[("LIT", Value::Boxed(Boxed::Boolean(false)))],
            );
            assert_ne!(initial, written, "{case}");
            assert_eq!(
                host.jvm_block_call(&get, &block, &[]).unwrap(),
                Some(written),
                "{case}"
            );
            // An unanswered write still ends what is known.
            host.forget_default(&block);
            assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), None);
        }
    }

    /// Beautify's lamps and hanging pot: LanternBlock's constructor registers
    /// HANGING=false and WATERLOGGED=false, and theirs reads that default, sets
    /// their own properties and registers it.
    #[test]
    fn verified_block_lantern_subclass_starts_at_the_lantern_default() {
        const WEATHERING: &str = "net/minecraft/world/level/block/WeatheringLanternBlock";
        let owner = "demo/Lamp#01";
        let all = ["HANGING", "WATERLOGGED", "LIT"];
        let finish = |host: &mut StdHost, base: &str, fields: &[&str], guard: Option<&str>| {
            let mut declaration = plan(owner, fields);
            declaration.vanilla_base = base.into();
            declaration.register_hook = guard.is_some();
            declaration.conditional_property =
                guard.filter(|name| !name.is_empty()).map(Into::into);
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            declaration.finish(host, &values)
        };
        // Without either property the vanilla constructor's setValue throws.
        for partial in [["HANGING", "LIT"], ["WATERLOGGED", "LIT"]] {
            assert!(!finish(&mut StdHost::new(), bases::LANTERN, &partial, None));
        }
        // (base, live register hook's guard, whether the default is known).
        for (base, hook, known) in [
            (bases::LANTERN, None, true),
            (bases::LANTERN, Some("layers"), true),
            (bases::LANTERN, Some("lit"), false),
            (bases::LANTERN, Some(""), false),
            // A subclass is not pinned through it.
            (WEATHERING, None, false),
        ] {
            let case = format!("{base} {hook:?}");
            let mut host = StdHost::new();
            assert!(finish(&mut host, base, &all, hook), "{case}");
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            let get = member(base, "defaultBlockState", &format!("(){STATE_DESC}"));
            let initial = host.jvm_block_call(&get, &block, &[]).unwrap();
            assert_eq!(initial.is_some(), known, "{case}");
            let Some(Value::Host(state)) = initial else {
                continue;
            };
            let row = &host.block_states[state.key()].1;
            assert_eq!(
                (&*row["hanging"], &*row["waterlogged"], &*row["lit"]),
                ("false", "false", "true"),
                "{case}"
            );
            // An unanswered write still ends what is known.
            host.forget_default(&block);
            assert_eq!(host.jvm_block_call(&get, &block, &[]).unwrap(), None);
        }
    }

    #[test]
    fn verified_block_vanilla_base_aliases_follow_the_static_copies() {
        let host = StdHost::new();
        for (owner, name, desc, field) in [
            (
                bases::CHAIN,
                "WATERLOGGED",
                "BooleanProperty",
                "WATERLOGGED",
            ),
            (
                "net/minecraft/world/level/block/RotatedPillarBlock",
                "AXIS",
                "EnumProperty",
                "AXIS",
            ),
            (bases::LANTERN, "HANGING", "BooleanProperty", "HANGING"),
            (
                bases::LANTERN,
                "WATERLOGGED",
                "BooleanProperty",
                "WATERLOGGED",
            ),
            (bases::DOOR, "FACING", "EnumProperty", "HORIZONTAL_FACING"),
            (bases::DOOR, "HALF", "EnumProperty", "DOUBLE_BLOCK_HALF"),
            (bases::DOOR, "HINGE", "EnumProperty", "DOOR_HINGE"),
            (bases::DOOR, "OPEN", "BooleanProperty", "OPEN"),
            (bases::DOOR, "POWERED", "BooleanProperty", "POWERED"),
            (bases::SLAB, "TYPE", "EnumProperty", "SLAB_TYPE"),
            (bases::SLAB, "WATERLOGGED", "BooleanProperty", "WATERLOGGED"),
            (bases::WALL, "UP", "BooleanProperty", "UP"),
            (bases::WALL, "NORTH", "EnumProperty", "NORTH_WALL"),
            (bases::WALL, "EAST", "EnumProperty", "EAST_WALL"),
            (bases::WALL, "WEST", "EnumProperty", "WEST_WALL"),
            (bases::WALL, "SOUTH", "EnumProperty", "SOUTH_WALL"),
            (bases::WALL, "WATERLOGGED", "BooleanProperty", "WATERLOGGED"),
            (bases::STAIR, "FACING", "EnumProperty", "HORIZONTAL_FACING"),
            (bases::STAIR, "HALF", "EnumProperty", "HALF"),
            (bases::STAIR, "SHAPE", "EnumProperty", "STAIRS_SHAPE"),
            (
                bases::STAIR,
                "WATERLOGGED",
                "BooleanProperty",
                "WATERLOGGED",
            ),
            (bases::SHULKER, "FACING", "EnumProperty", "FACING"),
            (bases::BED, "FACING", "EnumProperty", "HORIZONTAL_FACING"),
            (bases::BED, "PART", "EnumProperty", "BED_PART"),
            (bases::BED, "OCCUPIED", "BooleanProperty", "OCCUPIED"),
            (
                bases::ABSTRACT_BED,
                "FACING",
                "EnumProperty",
                "HORIZONTAL_FACING",
            ),
            (bases::ABSTRACT_BED, "PART", "EnumProperty", "BED_PART"),
            (
                bases::ABSTRACT_BED,
                "OCCUPIED",
                "BooleanProperty",
                "OCCUPIED",
            ),
            (
                bases::DOUBLE_PLANT,
                "HALF",
                "EnumProperty",
                "DOUBLE_BLOCK_HALF",
            ),
            (bases::PIPE, "NORTH", "BooleanProperty", "NORTH"),
            (bases::PIPE, "EAST", "BooleanProperty", "EAST"),
            (bases::PIPE, "SOUTH", "BooleanProperty", "SOUTH"),
            (bases::PIPE, "WEST", "BooleanProperty", "WEST"),
            (bases::PIPE, "UP", "BooleanProperty", "UP"),
            (bases::PIPE, "DOWN", "BooleanProperty", "DOWN"),
            (
                bases::MULTIFACE,
                "WATERLOGGED",
                "BooleanProperty",
                "WATERLOGGED",
            ),
            (
                bases::MULTIFACE_SPREADEABLE,
                "WATERLOGGED",
                "BooleanProperty",
                "WATERLOGGED",
            ),
            (bases::VINE, "UP", "BooleanProperty", "UP"),
            (bases::VINE, "NORTH", "BooleanProperty", "NORTH"),
            (bases::VINE, "EAST", "BooleanProperty", "EAST"),
            (bases::VINE, "SOUTH", "BooleanProperty", "SOUTH"),
            (bases::VINE, "WEST", "BooleanProperty", "WEST"),
            (
                bases::BEEHIVE,
                "HONEY_LEVEL",
                "IntegerProperty",
                "LEVEL_HONEY",
            ),
            (
                bases::BEEHIVE,
                "FACING",
                "EnumProperty",
                "HORIZONTAL_FACING",
            ),
        ] {
            let field_ref = member(
                owner,
                name,
                &format!("Lnet/minecraft/world/level/block/state/properties/{desc};"),
            );
            assert_eq!(
                bases::alias(&host, &pack(&host), &field_ref),
                Some(property(field)),
                "{owner}.{name}"
            );
            let wrong = member(
                owner,
                name,
                "Lnet/minecraft/world/level/block/state/properties/Property;",
            );
            assert_eq!(bases::alias(&host, &pack(&host), &wrong), None);
            let mixed = StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
                owner.into(),
                vec![("test".into(), true)],
            )]));
            assert_eq!(
                bases::alias(&mixed, &pack(&mixed), &field_ref),
                None,
                "{owner}.{name}"
            );
            // The runtime's own selection, which the CLI launch fills while
            // the pack map stays empty, refuses the same alias: the class
            // itself, its vanilla source or BlockStateProperties.
            for class in [owner, PROPERTIES] {
                let live = |c: &str| c == class;
                assert_eq!(bases::alias(&host, &live, &field_ref), None, "{class}");
            }
        }
    }

    #[test]
    fn verified_block_foreign_holder_needs_its_own_public_static_final() {
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "foreign-holder",
            &[
                (
                    "net/minecraft/world/level/block/state/properties/EnumProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class EnumProperty<T> {}",
                ),
                (
                    "demo/Holder.java",
                    "package demo; import net.minecraft.world.level.block.state.properties.EnumProperty;\n\
                     public class Holder extends Base {\n\
                       public static final EnumProperty<String> SHAPE = new EnumProperty<>();\n\
                       public static EnumProperty<String> OPEN = new EnumProperty<>();\n\
                       static final EnumProperty<String> HIDDEN = new EnumProperty<>();\n\
                     }\n",
                ),
                (
                    "demo/Base.java",
                    "package demo; public class Base { public static final net.minecraft.world.level.block.state.properties.EnumProperty<String> INHERITED = null; }",
                ),
            ],
        ) else {
            return;
        };
        let prop = "Lnet/minecraft/world/level/block/state/properties/EnumProperty;";
        let parse = |name: &str| ClassFile::parse(&classes[name]).unwrap();
        let mut host = StdHost::new();
        host.link_classes("fixture", [parse("demo/Holder"), parse("demo/Base")])
            .unwrap();
        let block = ClassFile::from(ClassBody {
            name: "sample/Block".into(),
            super_name: BLOCK_CLASS.into(),
            pool: vec![],
            bootstrap_methods: vec![],
            fields: vec![],
            methods: vec![],
            annotations: vec![],
            raw: Arc::new(JarBytes::plain(Vec::new())),
            meta: ClassParsedMeta::default(),
        });
        let lookup = |host: &StdHost, owner: &str, name: &str, desc: &str| {
            property_source(
                host,
                &pack(host),
                &[&block],
                &block,
                &member(owner, name, desc),
            )
        };
        let shape = member("demo/Holder", "SHAPE", prop);
        assert!(
            matches!(lookup(&host, "demo/Holder", "SHAPE", prop), Some(PropertySource::Foreign { field }) if field == shape)
        );
        // Not final, not public, inherited from a superclass, another type,
        // an unlinked owner, or a game owner: no source.
        for (owner, name, desc) in [
            ("demo/Holder", "OPEN", prop),
            ("demo/Holder", "HIDDEN", prop),
            ("demo/Holder", "INHERITED", prop),
            (
                "demo/Holder",
                "SHAPE",
                "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;",
            ),
            ("demo/Missing", "SHAPE", prop),
            ("net/minecraft/world/level/block/Blocks", "SHAPE", prop),
        ] {
            assert!(lookup(&host, owner, name, desc).is_none(), "{owner}.{name}");
        }
        // A Mixin configuration naming the holder can change its statics.
        let mut mixed = StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
            "demo/Holder".into(),
            vec![("test".into(), true)],
        )]));
        mixed
            .link_classes("fixture", [parse("demo/Holder")])
            .unwrap();
        assert!(lookup(&mixed, "demo/Holder", "SHAPE", prop).is_none());
    }

    /// Farmer's Delight's OrganicCompostBlock declares its property `public
    /// static` without `final`, and the forms next to it, from javac's own
    /// bytecode. A subclass may read it too (Better Archeology's fossil heads).
    #[test]
    fn verified_block_property_may_lack_final_when_stored_once() {
        const PACKAGE: &str = "net/minecraft/world/level/block/state/properties";
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "stored-once",
            &[
                (
                    "net/minecraft/world/level/block/state/properties/Property.java",
                    "package net.minecraft.world.level.block.state.properties; public class Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/IntegerProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class IntegerProperty extends Property {\n\
                     public static IntegerProperty create(String name, int min, int max) { return new IntegerProperty(); } }",
                ),
                (
                    "net/minecraft/world/level/block/state/StateDefinition.java",
                    "package net.minecraft.world.level.block.state; import net.minecraft.world.level.block.state.properties.Property;\n\
                     public class StateDefinition { public static class Builder { public Builder add(Property... p) { return this; } } }",
                ),
                (
                    "net/minecraft/world/level/block/Block.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     public class Block { protected void createBlockStateDefinition(StateDefinition.Builder b) {} }",
                ),
                (
                    "demo/Holder.java",
                    "package demo; import net.minecraft.world.level.block.state.properties.IntegerProperty;\n\
                     public class Holder { public static IntegerProperty OPEN = IntegerProperty.create(\"open\", 0, 7); }",
                ),
                (
                    "demo/Cases.java",
                    "package demo; import net.minecraft.world.level.block.Block;\n\
                     import net.minecraft.world.level.block.state.StateDefinition;\n\
                     import net.minecraft.world.level.block.state.properties.IntegerProperty;\n\
                     public class Cases {\n\
                       public static class Compost extends Block {\n\
                         public static IntegerProperty P = IntegerProperty.create(\"composting\", 0, 7);\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); super.createBlockStateDefinition(b); } }\n\
                       public static class Hidden extends Block {\n\
                         private static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7);\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Extends extends Compost {\n\
                         public static final IntegerProperty Q = IntegerProperty.create(\"q\", 0, 7);\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Q); super.createBlockStateDefinition(b); } }\n\
                       public static class Inherits extends Compost {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Middle extends Compost {}\n\
                       public static class Deep extends Middle {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Stores extends Compost {\n\
                         static { P = IntegerProperty.create(\"p\", 0, 3); }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class StoresAsBase extends Compost {\n\
                         static void reset() { Compost.P = null; }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Below extends Inherits {\n\
                         static void reset() { P = null; } }\n\
                       public static class Reads extends Middle {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Compost.P); } }\n\
                       public static class Narrow extends Block {\n\
                         protected static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7); }\n\
                       public static class ReadsNarrow extends Narrow {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class ReadsUnset extends Unset {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class ReadsTwice extends Twice {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class ReadsReset extends Resets {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Foreign extends Block {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Holder.OPEN); } }\n\
                       public static class Unset extends Block {\n\
                         public static IntegerProperty P;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Twice extends Block {\n\
                         public static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7);\n\
                         static { P = IntegerProperty.create(\"p\", 0, 3); }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Resets extends Block {\n\
                         public static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7);\n\
                         static void reset() { P = null; }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Constructed extends Block {\n\
                         public static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7);\n\
                         public Constructed() { P = IntegerProperty.create(\"p\", 0, 3); }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Lambda extends Block {\n\
                         public static IntegerProperty P = IntegerProperty.create(\"p\", 0, 7);\n\
                         public static Runnable LATER = () -> P = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P); } }\n\
                       public static class Array extends Block {\n\
                         public static IntegerProperty[] P = new IntegerProperty[1];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(P[0]); } }\n\
                     }",
                ),
            ],
        ) else {
            return;
        };
        let parse = |name: &str| ClassFile::parse(&classes[name]).unwrap();
        let mut host = StdHost::new();
        host.link_classes("fixture", [parse("demo/Holder")])
            .unwrap();
        let discover = |chain: &[&str]| {
            let files: Vec<_> = chain
                .iter()
                .map(|name| parse(&format!("demo/Cases${name}")))
                .collect();
            let files: Vec<_> = files.iter().collect();
            // The one the receiver runs, which may be a superclass's.
            let (at, method) = files
                .iter()
                .enumerate()
                .find_map(|(at, file)| {
                    let own = |m: &&_| {
                        let m: &crate::runtime::Method = m;
                        m.name == "createBlockStateDefinition" && m.descriptor == OVERRIDE
                    };
                    file.methods.iter().find(own).map(|m| (at, m))
                })
                .unwrap();
            declaration_fields(&host, &pack(&host), &files, at, method)
        };
        for (chain, expected) in [
            (&["Compost"][..], &[(0, "P")][..]),
            (&["Hidden"][..], &[(0, "P")][..]),
            // The superclass's own definition reads the superclass's own field.
            (&["Extends", "Compost"][..], &[(0, "Q"), (1, "P")][..]),
            // A subclass reads the public field it inherits.
            (&["Inherits", "Compost"][..], &[(1, "P")][..]),
            (&["Deep", "Middle", "Compost"][..], &[(2, "P")][..]),
            (&["Reads", "Middle", "Compost"][..], &[(2, "P")][..]),
        ] {
            let found = discover(chain).unwrap_or_else(|| panic!("{chain:?}"));
            assert_eq!(found.len(), expected.len(), "{chain:?}");
            for (source, &(depth, name)) in found.iter().zip(expected) {
                let owner = format!("demo/Cases${}", chain[depth]);
                assert!(
                    matches!(source, PropertySource::Static { depth: at, field }
                        if *at == depth && field.owner == owner && field.name == name),
                    "{chain:?} {name}"
                );
                assert_eq!(
                    source.declared(),
                    Some(format!("L{PACKAGE}/IntegerProperty;").as_str())
                );
            }
        }
        // Read by an unrelated class, never stored, stored twice, stored outside
        // `<clinit>` (a method, the constructor, a lambda), or an array. The same for a field a
        // subclass inherits, and one it or a class below it stores, or that is not public.
        for chain in [
            &["Stores", "Compost"][..],
            &["StoresAsBase", "Compost"][..],
            &["Below", "Inherits", "Compost"][..],
            &["ReadsNarrow", "Narrow"][..],
            &["ReadsUnset", "Unset"][..],
            &["ReadsTwice", "Twice"][..],
            &["ReadsReset", "Resets"][..],
            &["Foreign"][..],
            &["Unset"][..],
            &["Twice"][..],
            &["Resets"][..],
            &["Constructed"][..],
            &["Lambda"][..],
            &["Array"][..],
        ] {
            assert!(discover(chain).is_none(), "{chain:?}");
        }
    }

    /// OrganicCompostBlock.<init> 5..23: `registerDefaultState(super
    /// .defaultBlockState().setValue(COMPOSTING, 0))`. The definition alone
    /// does not answer the read: a live default hook still refuses it.
    #[test]
    fn verified_block_constructor_reads_its_default_only_past_a_noop_hook() {
        let int = "net/minecraft/world/level/block/state/properties/IntegerProperty";
        let create = member(int, "create", &format!("(Ljava/lang/String;II)L{int};"));
        let args = [
            Value::Ref(Some("composting".into())),
            Value::Int(0),
            Value::Int(7),
        ];
        let owner = "demo/Compost#01";
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        for (guard, answered) in [
            (Some("layers"), true),
            (Some("composting"), false),
            (None, false),
        ] {
            let mut host = StdHost::new();
            let composting = factory(17, &create, &args).unwrap();
            let declaration = || {
                let mut declaration = plan(owner, &[]);
                declaration.vanilla_base = BLOCK_CLASS.into();
                declaration.register_hook = true;
                declaration.conditional_property = guard.map(str::to_string);
                declaration.fields = vec![PropertySource::Static {
                    depth: 0,
                    field: member("demo/Compost", "COMPOSTING", &format!("L{int};")),
                }];
                declaration
            };
            // A field still null at the constructor call names no property.
            assert!(!declaration().finish(&mut host, &[Value::Ref(None)]));
            assert!(!host.block_state_properties.contains_key(owner));
            assert!(declaration().finish(&mut host, std::slice::from_ref(&composting)));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            let default = host.jvm_block_call(&get, &block, &[]).unwrap();
            assert_eq!(default.is_some(), answered, "{guard:?}");
            let Some(default) = default else { continue };
            let zero = Value::Boxed(Boxed::Integer(0));
            let state = host
                .jvm_block_call(
                    &member(STATE, "setValue", SET),
                    &default,
                    &[composting, zero],
                )
                .unwrap()
                .unwrap();
            // Block.<init> registered any(), whose first value is 0 already.
            assert_eq!(state, default);
            let put = member(
                BLOCK_CLASS,
                "registerDefaultState",
                &format!("({STATE_DESC})V"),
            );
            assert_eq!(
                host.jvm_block_call(&put, &block, &[state]).unwrap(),
                Some(Value::Void)
            );
            let Value::Host(state) = &default else {
                panic!()
            };
            assert_eq!(host.block_states[state.key()].1["composting"], "0");
            assert_eq!(host.jvm_block_graph(state).unwrap().2.len(), 8);
        }
    }

    /// VillagersPlus's AlchemistTableBlock.createBlockStateDefinition 0..61
    /// and the forms next to it, from javac's own bytecode.
    #[test]
    fn verified_block_array_elements_need_a_final_array_and_a_constant_index() {
        const PACKAGE: &str = "net/minecraft/world/level/block/state/properties";
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "array-elements",
            &[
                (
                    "net/minecraft/world/level/block/state/properties/Property.java",
                    "package net.minecraft.world.level.block.state.properties; public class Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/BooleanProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class BooleanProperty extends Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/properties/EnumProperty.java",
                    "package net.minecraft.world.level.block.state.properties; public class EnumProperty extends Property {}",
                ),
                (
                    "net/minecraft/world/level/block/state/StateDefinition.java",
                    "package net.minecraft.world.level.block.state; import net.minecraft.world.level.block.state.properties.Property;\n\
                     public class StateDefinition { public static class Builder { public Builder add(Property... p) { return this; } } }",
                ),
                (
                    "net/minecraft/world/level/block/Block.java",
                    "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.StateDefinition;\n\
                     public class Block { protected void createBlockStateDefinition(StateDefinition.Builder b) {} }",
                ),
                (
                    "demo/Holder.java",
                    "package demo; import net.minecraft.world.level.block.state.properties.*;\n\
                     public class Holder {\n\
                       public static final BooleanProperty[] SHARED = new BooleanProperty[2];\n\
                       public static BooleanProperty[] OPEN = new BooleanProperty[2];\n\
                       static final BooleanProperty[] HIDDEN = new BooleanProperty[2];\n\
                     }",
                ),
                (
                    "demo/Cases.java",
                    "package demo; import net.minecraft.world.level.block.Block;\n\
                     import net.minecraft.world.level.block.state.StateDefinition;\n\
                     import net.minecraft.world.level.block.state.properties.*;\n\
                     public class Cases {\n\
                       public interface Leaf {}\n\
                       public interface Fields { Object OTHER = new Object(); }\n\
                       public static class Alchemist extends Block {\n\
                         public static final BooleanProperty[] BOTTLES = new BooleanProperty[4];\n\
                         public static final BooleanProperty FUEL = null, BREWING = null;\n\
                         public static final EnumProperty FACING = null;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) {\n\
                           b.add(BOTTLES[0], BOTTLES[1], BOTTLES[2], BOTTLES[3], FUEL, BREWING, FACING); } }\n\
                       public static class Far extends Block {\n\
                         private static final Property[] A = new Property[128];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[127]); } }\n\
                       public static class Shared extends Block {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Holder.SHARED[1]); } }\n\
                       public static class Open extends Block {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Holder.OPEN[1]); } }\n\
                       public static class Hidden extends Block {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(Holder.HIDDEN[1]); } }\n\
                       public static class Inherits extends Alchemist implements Leaf {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(BOTTLES[2]); } }\n\
                       public static class Interfaced extends Alchemist implements Fields {\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(BOTTLES[2]); } }\n\
                       public static class Shadows extends Alchemist {\n\
                         public static BooleanProperty[] BOTTLES = new BooleanProperty[4];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(BOTTLES[2]); } }\n\
                       public static class Mutable extends Block {\n\
                         static BooleanProperty[] A = new BooleanProperty[1];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[0]); } }\n\
                       public static class Computed extends Block {\n\
                         static final BooleanProperty[] A = new BooleanProperty[1]; static int at;\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[at]); } }\n\
                       public static class Negative extends Block {\n\
                         static final BooleanProperty[] A = new BooleanProperty[200];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[-128]); } }\n\
                       public static class Wide extends Block {\n\
                         static final BooleanProperty[] A = new BooleanProperty[200];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[128]); } }\n\
                       public static class Nested extends Block {\n\
                         static final BooleanProperty[][] A = new BooleanProperty[1][1];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A[0][0]); } }\n\
                       public static class Untyped extends Block {\n\
                         static final Object[] A = new Object[1];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add((BooleanProperty) A[0]); } }\n\
                       public static class Helper extends Block {\n\
                         static final BooleanProperty[] A = new BooleanProperty[1];\n\
                         static BooleanProperty pick() { return A[0]; }\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(pick()); } }\n\
                       public static class Spread extends Block {\n\
                         static final BooleanProperty[] A = new BooleanProperty[1];\n\
                         protected void createBlockStateDefinition(StateDefinition.Builder b) { b.add(A); } }\n\
                     }",
                ),
            ],
        ) else {
            return;
        };
        let parse = |name: &str| ClassFile::parse(&classes[name]).unwrap();
        let case = |name: &str| parse(&format!("demo/Cases${name}"));
        let link = |mut host: StdHost| {
            let names = ["demo/Holder", "demo/Cases$Leaf", "demo/Cases$Fields"];
            host.link_classes("fixture", names.map(parse)).unwrap();
            host
        };
        let discover = |host: &StdHost, chain: &[&str]| {
            let files: Vec<_> = chain.iter().map(|name| case(name)).collect();
            let files: Vec<_> = files.iter().collect();
            let method = files[0]
                .methods
                .iter()
                .find(|m| m.name == "createBlockStateDefinition" && m.descriptor == OVERRIDE)
                .unwrap();
            declaration_fields(host, &pack(host), &files, 0, method)
        };
        // (declaring depth or None for a foreign holder, owner, name, index)
        let element = |source: &PropertySource| match source {
            PropertySource::Element { array, index } => match &**array {
                PropertySource::Static { depth, field } => (
                    Some(*depth),
                    field.owner.clone(),
                    field.name.clone(),
                    *index,
                ),
                PropertySource::Foreign { field } => {
                    (None, field.owner.clone(), field.name.clone(), *index)
                }
                _ => panic!("array source"),
            },
            _ => panic!("not an element"),
        };
        let host = link(StdHost::new());
        let table = discover(&host, &["Alchemist"]).unwrap();
        assert_eq!(table.len(), 7);
        for (slot, source) in table[..4].iter().enumerate() {
            assert_eq!(
                element(source),
                (
                    Some(0),
                    "demo/Cases$Alchemist".into(),
                    "BOTTLES".into(),
                    slot
                )
            );
            assert_eq!(
                source.declared(),
                Some(format!("L{PACKAGE}/BooleanProperty;").as_str())
            );
        }
        for (source, name) in table[4..].iter().zip(["FUEL", "BREWING", "FACING"]) {
            assert!(
                matches!(source, PropertySource::Static { depth: 0, field } if field.name == name)
            );
        }
        for (chain, owner, name, depth, index) in [
            (&["Far"][..], "demo/Cases$Far", "A", Some(0), 127),
            (&["Shared"][..], "demo/Holder", "SHARED", None, 1),
            (
                &["Inherits", "Alchemist"][..],
                "demo/Cases$Alchemist",
                "BOTTLES",
                Some(1),
                2,
            ),
        ] {
            let found = discover(&host, chain).unwrap();
            assert_eq!(found.len(), 1, "{chain:?}");
            assert_eq!(
                element(&found[0]),
                (depth, owner.into(), name.into(), index),
                "{chain:?}"
            );
        }
        for chain in [
            &["Open"][..],
            &["Hidden"][..],
            &["Interfaced", "Alchemist"][..],
            &["Shadows", "Alchemist"][..],
            &["Mutable"][..],
            &["Computed"][..],
            &["Negative"][..],
            &["Wide"][..],
            &["Nested"][..],
            &["Untyped"][..],
            &["Helper"][..],
            &["Spread"][..],
        ] {
            assert!(discover(&host, chain).is_none(), "{chain:?}");
        }
        // An unlinked interface could shadow the array; so could a Mixin.
        assert!(discover(&StdHost::new(), &["Inherits", "Alchemist"]).is_none());
        assert!(discover(&StdHost::new(), &["Shared"]).is_none());
        let mixed = link(StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
            "demo/Holder".into(),
            vec![("test".into(), true)],
        )])));
        assert!(discover(&mixed, &["Shared"]).is_none());
        // A whole array is no property: only aaload makes an element of it.
        let class = case("Alchemist");
        let array = member(
            "demo/Cases$Alchemist",
            "BOTTLES",
            &format!("[L{PACKAGE}/BooleanProperty;"),
        );
        assert!(property_source(&host, &pack(&host), &[&class], &class, &array).is_none());
    }

    #[test]
    fn verified_block_array_elements_match_the_component_type() {
        let package = "net/minecraft/world/level/block/state/properties";
        let owner = "demo/Panel#03";
        let element = |prefix: &str, class: &str, index| PropertySource::Element {
            array: Box::new(PropertySource::Static {
                depth: 0,
                field: member(
                    "demo/Panel",
                    "PARTS",
                    &format!("{prefix}{package}/{class};"),
                ),
            }),
            index,
        };
        let finish = |prefix: &str, class: &str, values: [&str; 2]| {
            let mut host = StdHost::new();
            let mut declaration = plan(owner, &[]);
            declaration.fields = vec![element(prefix, class, 0), element(prefix, class, 1)];
            let done = declaration.finish(&mut host, &values.map(property));
            assert_eq!(done, host.block_state_properties.contains_key(owner));
            done
        };
        assert!(finish("[L", "BooleanProperty", ["LIT", "OPEN"]));
        assert!(finish("[L", "Property", ["LIT", "HORIZONTAL_FACING"]));
        // Another component type, one element twice, and a field that is no
        // array or an array of arrays.
        assert!(!finish(
            "[L",
            "BooleanProperty",
            ["LIT", "HORIZONTAL_FACING"]
        ));
        assert!(!finish("[L", "IntegerProperty", ["LIT", "OPEN"]));
        assert!(!finish("[L", "BooleanProperty", ["LIT", "LIT"]));
        assert!(!finish("L", "BooleanProperty", ["LIT", "OPEN"]));
        assert!(!finish("[[L", "BooleanProperty", ["LIT", "OPEN"]));
    }

    #[test]
    fn verified_block_second_argument_properties_constructors() {
        let props = Value::Ref(Some("block/properties/0".into()));
        let other = Value::Ref(Some("other/0".into()));
        for (owner, descriptor) in [
            (bases::DOOR, bases::DOOR_CTOR),
            (bases::STAIR, bases::STAIR_CTOR),
            (bases::SHULKER, bases::DYED_CTOR),
            (bases::STAINED_GLASS, bases::DYED_CTOR),
            (bases::BED, bases::DYED_CTOR),
            (bases::PIPE, bases::PIPE_CTOR),
        ] {
            let ctor = member(owner, "<init>", descriptor);
            assert!(declaration_constructor(
                &ctor,
                &[other.clone(), props.clone()]
            ));
            assert!(!declaration_constructor(
                &ctor,
                std::slice::from_ref(&props)
            ));
            assert_eq!(properties_argument(&ctor), 1);
            assert!(!chest_constructor(&ctor));
            assert!(!declaration_constructor(
                &member(bases::CHAIN, "<init>", descriptor),
                &[other.clone(), props.clone()]
            ));
        }
        assert_eq!(
            properties_argument(&member(bases::CHAIN, "<init>", PROPS_CTOR)),
            0
        );
        assert!(chest_constructor(&member(CHEST, "<init>", CHEST_CTOR)));
    }

    /// Traveler's Backpack's SleepingBagBlock (javap): its definition names
    /// FACING through its own class, past BedBlock and AbstractBedBlock, and its
    /// constructor registers any() with PART=foot, OCCUPIED=false, CONDITIONAL=true.
    #[test]
    fn verified_block_bed_subclass_reads_facing_and_starts_at_the_bed_default() {
        let class = ClassFile::from(ClassBody {
            name: "sample/SleepingBag".into(),
            super_name: bases::BED.into(),
            pool: vec![],
            bootstrap_methods: vec![],
            fields: vec![],
            methods: vec![],
            annotations: vec![],
            raw: Arc::new(JarBytes::plain(Vec::new())),
            meta: ClassParsedMeta::default(),
        });
        let host = StdHost::new();
        let facing = member(
            &class.name,
            "FACING",
            "Lnet/minecraft/world/level/block/state/properties/EnumProperty;",
        );
        let read = |mixed: Mixed<'_>| property_source(&host, mixed, &[&class], &class, &facing);
        assert!(matches!(
            read(&|_: &str| false),
            Some(PropertySource::Captured(value)) if value == property("HORIZONTAL_FACING")
        ));
        for passed in [
            bases::BED,
            bases::ABSTRACT_BED,
            "net/minecraft/world/level/block/HorizontalDirectionalBlock",
            PROPERTIES,
        ] {
            assert!(read(&|c: &str| c == passed).is_none(), "{passed}");
        }

        let owner = "sample/SleepingBag#01";
        let all = ["HORIZONTAL_FACING", "BED_PART", "OCCUPIED", "CONDITIONAL"];
        let finish = |host: &mut StdHost, fields: &[&str]| {
            let mut declaration = plan(owner, fields);
            declaration.vanilla_base = bases::BED.into();
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            declaration.finish(host, &values)
        };
        // Without either property the vanilla constructor's setValue throws.
        for missing in ["BED_PART", "OCCUPIED"] {
            let partial: Vec<_> = all.into_iter().filter(|f| *f != missing).collect();
            assert!(!finish(&mut StdHost::new(), &partial), "{missing}");
        }
        let mut host = StdHost::new();
        assert!(finish(&mut host, &all));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let get = member(bases::BED, "defaultBlockState", &format!("(){STATE_DESC}"));
        let Some(Value::Host(initial)) = host.jvm_block_call(&get, &block, &[]).unwrap() else {
            panic!("no vanilla default")
        };
        let row = &host.block_states[initial.key()].1;
        for (name, value) in [
            ("facing", "north"),
            ("part", "foot"),
            ("occupied", "false"),
            ("conditional", "true"),
        ] {
            assert_eq!(row[name], value, "{name}");
        }
        let foot = "enum/net/minecraft/world/level/block/state/properties/BedPart/FOOT";
        let written = write_default(
            &mut host,
            owner,
            &[
                ("BED_PART", Value::Ref(Some(foot.into()))),
                ("OCCUPIED", Value::Boxed(Boxed::Boolean(false))),
                ("CONDITIONAL", Value::Boxed(Boxed::Boolean(true))),
            ],
        );
        assert_eq!(written, Value::Host(initial.clone()));
        assert_eq!(host.jvm_block_graph(&initial).unwrap().2.len(), 32);
    }

    /// Tom's Storage's InventoryCableBlock: PipeBlock's six directions and WATERLOGGED.
    #[test]
    fn verified_block_pipe_needs_every_direction_and_starts_at_any() {
        let mut fields = bases::PIPE_FIELDS.to_vec();
        fields.push("WATERLOGGED");
        let finish = |host: &mut StdHost, fields: &[&str]| {
            let mut declaration = plan("sample/Cable#01", fields);
            declaration.vanilla_base = bases::PIPE.into();
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            declaration.finish(host, &values)
        };
        for missing in 0..bases::PIPE_FIELDS.len() {
            let mut partial = fields.clone();
            partial.remove(missing);
            assert!(!finish(&mut StdHost::new(), &partial), "{missing}");
        }
        let mut host = StdHost::new();
        assert!(finish(&mut host, &fields));
        let block = Value::Host(host.jvm_block_owners["sample/Cable#01"].block.clone());
        let get = member(
            bases::PIPE,
            "defaultBlockState",
            "()Lnet/minecraft/world/level/block/state/BlockState;",
        );
        let default = host.jvm_block_call(&get, &block, &[]).unwrap().unwrap();
        let Value::Host(state) = &default else {
            panic!()
        };
        let (_, definition, states) = host.jvm_block_graph(state).unwrap();
        assert_eq!(states.len(), 128);
        // Block.<init> registers any(); PipeBlock.<init> registers nothing further.
        let any = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &definition, &[])
            .unwrap();
        assert_eq!(any, Some(default));
    }

    #[test]
    fn verified_block_declaration_rejects_partial_or_ambiguous_rows() {
        let mut host = StdHost::new();
        let owner = "demo/Panel#01";
        let pair = || plan(owner, &["HORIZONTAL_FACING", "LIT"]);
        let lit = property("LIT");
        let facing = property("HORIZONTAL_FACING");
        assert!(!pair().finish(&mut host, std::slice::from_ref(&facing)));
        for invalid in [
            Value::Ref(None),
            Value::Ref(Some("property/BlockStateProperties.LIT".into())),
            property("NOT_A_PROPERTY"),
            property("POWERED"),
            Value::Host(HostRef::new(HostKind::UnknownValue, "lost")),
        ] {
            assert!(!pair().finish(&mut host, &[facing.clone(), invalid]));
        }
        assert!(!plan(owner, &["LIT", "LIT"]).finish(&mut host, &[lit.clone(), lit.clone()]));
        // 16 * 4 * 4 * 2^6 = 16384 states. Every slot is independently known.
        let too_many = [
            "HORIZONTAL_FACING",
            "EGGS",
            "ROTATION_16",
            "ATTACHED",
            "BOTTOM",
            "LIT",
            "POWERED",
            "OPEN",
            "WATERLOGGED",
        ];
        let mut control = StdHost::new();
        assert!(plan(owner, &too_many[1..]).finish(&mut control, &too_many.map(property)[1..]));
        assert!(!plan(owner, &too_many).finish(&mut host, &too_many.map(property)));
        assert!(!host.block_state_properties.contains_key(owner));
        host.unknown_block_state_definitions
            .insert(owner.to_owned());
        assert!(!pair().finish(&mut host, &[facing, lit]));
        assert!(!host.block_state_properties.contains_key(owner));
    }

    #[test]
    fn verified_block_fence_fields_read_every_class_they_copy_through() {
        // 26.3 javap: FenceBlock's fields resolve to CrossCollisionBlock's,
        // whose <clinit> copies the cardinal four from PipeBlock, which
        // copies them from BlockStateProperties. A selected Mixin on any of
        // them, seen only by the runtime's selection, refuses.
        let host = StdHost::new();
        assert_eq!(inherited_fence(&host, &|_: &str| false).unwrap().len(), 5);
        for class in [
            FENCE,
            "net/minecraft/world/level/block/CrossCollisionBlock",
            "net/minecraft/world/level/block/PipeBlock",
            PROPERTIES,
        ] {
            assert!(
                inherited_fence(&host, &|c: &str| c == class).is_none(),
                "{class}"
            );
        }
        // WATERLOGGED does not pass through PipeBlock.
        let waterlogged = MethodRef {
            owner: FENCE.into(),
            name: "WATERLOGGED".into(),
            descriptor: "Lnet/minecraft/world/level/block/state/properties/BooleanProperty;".into(),
        };
        let pipe = |c: &str| c == "net/minecraft/world/level/block/PipeBlock";
        assert!(bases::alias(&host, &pipe, &waterlogged).is_some());
    }

    #[test]
    fn verified_block_turtle_eggs_and_plain_block_defaults() {
        for (base, fields, count) in [
            (TURTLE_EGG, &["HATCH", "EGGS", "LIT"][..], 24),
            (BLOCK_CLASS, &[][..], 1),
        ] {
            let owner = "sample/Egg#01";
            let mut host = StdHost::new();
            let mut declaration = plan(owner, fields);
            declaration.vanilla_base = base.into();
            if base == TURTLE_EGG {
                declaration.fields = inherited_eggs(&host, &pack(&host)).unwrap();
                declaration
                    .fields
                    .push(PropertySource::Captured(property("LIT")));
                let mixed = StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
                    TURTLE_EGG.into(),
                    vec![("test".into(), true)],
                )]));
                assert!(inherited_eggs(&mixed, &pack(&mixed)).is_none());
                // The runtime's selection alone (the CLI launch) refuses too.
                assert!(inherited_eggs(&host, &|c: &str| c == TURTLE_EGG).is_none());
                assert!(inherited_eggs(&host, &|c: &str| c == PROPERTIES).is_none());
            }
            assert!(declaration.finish(
                &mut host,
                &fields.iter().map(|n| property(n)).collect::<Vec<_>>()
            ));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            let default = member(
                base,
                "defaultBlockState",
                "()Lnet/minecraft/world/level/block/state/BlockState;",
            );
            let default = host.jvm_block_call(&default, &block, &[]).unwrap();
            assert!(
                default.is_some(),
                "verified constructor did not publish its default"
            );
            let default = default.unwrap();
            let Value::Host(h) = &default else { panic!() };
            let (_, def, states) = host.jvm_block_graph(h).unwrap();
            assert_eq!(states.len(), count);
            assert_eq!(
                host.jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
                    .unwrap()
                    .unwrap(),
                default
            );
        }
    }

    /// Stoneworks' `stone_tiles` is a `new Block(properties)`, and its stairs are built from
    /// that block's default state. Only the game's own `Block` is known without a mod class.
    #[test]
    fn verified_block_direct_block_starts_at_its_only_state() {
        const BUILDER: &str = "block/properties/3";
        const CROP: &str = "net/minecraft/world/level/block/CropBlock";
        let session = |host: StdHost| {
            HostSession::new(
                NativeJar::default(),
                host,
                std::sync::Arc::new(Routes::default()),
            )
        };
        let declare = |ctx: &mut HostContext<'_, '_>, class: &str, serial: &str, id: bool| {
            let mut row = BuilderSettings::default();
            row.set_id(id.then(|| Value::Ref(Some("demo:tiles".into()))));
            ctx.runtime
                .host
                .block_property_builders
                .insert(BUILDER.into(), row.into());
            ctx.block_declaration(
                BlockHooks::default(),
                &member(class, "<init>", PROPS_CTOR),
                &Value::Host(HostRef::new(
                    HostKind::JarObject,
                    format!("{class}#{serial}"),
                )),
                &[Value::Ref(Some(BUILDER.into()))],
            )
        };
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));

        let mut plain = session(StdHost::with_counted_history());
        let mut ctx = plain.enter();
        let mut defaults = Vec::new();
        for serial in ["07", "08"] {
            let plan = declare(&mut ctx, BLOCK_CLASS, serial, true).unwrap();
            assert!(plan.fields().is_empty());
            let host = &mut ctx.runtime.host;
            assert!(plan.finish(host, &[]));
            let owner = format!("{BLOCK_CLASS}#{serial}");
            let block = Value::Host(host.jvm_block_owners[&owner].block.clone());
            let state = host.jvm_block_call(&get, &block, &[]).unwrap().unwrap();
            let Value::Host(handle) = &state else {
                panic!("typed state")
            };
            assert_eq!(handle.kind(), HostKind::JvmBlockState);
            assert_eq!(
                host.jvm_block_graph(handle).unwrap().2,
                std::slice::from_ref(&state)
            );
            let (_, any) = definition_and_any(host, &owner);
            assert_eq!(any, state);
            let owner_of = member(
                STATE,
                "getBlock",
                "()Lnet/minecraft/world/level/block/Block;",
            );
            assert_eq!(
                host.jvm_block_call(&owner_of, &state, &[]).unwrap(),
                Some(block)
            );
            defaults.push(state);
        }
        assert_ne!(defaults[0], defaults[1]);
        // Better Archeology's rotten fence is a `new FenceBlock(properties)`: the game's own five
        // properties, and a default of its constructor's (all false).
        let plan = declare(&mut ctx, FENCE, "07", true).unwrap();
        assert_eq!(plan.fields().len(), FENCE_FIELDS.len());
        let host = &mut ctx.runtime.host;
        assert!(plan.finish(host, &FENCE_FIELDS.map(property)));
        let owner = format!("{FENCE}#07");
        let block = Value::Host(host.jvm_block_owners[&owner].block.clone());
        let state = host.jvm_block_call(&get, &block, &[]).unwrap().unwrap();
        let Value::Host(handle) = &state else {
            panic!("typed state")
        };
        assert_eq!(host.jvm_block_graph(handle).unwrap().2.len(), 32);
        assert!(
            FENCE_FIELDS
                .iter()
                .all(
                    |field| host.block_default_states[&owner][&field.to_ascii_lowercase()]
                        == "false"
                )
        );
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        // Block.<init> throws without an id, "Block#7" is no JVM object, and
        // a crop has a property nobody read here.
        for (class, serial, id) in [
            (BLOCK_CLASS, "09", false),
            (BLOCK_CLASS, "7", true),
            (FENCE, "09", false),
            (FENCE, "7", true),
            (CROP, "09", true),
        ] {
            assert!(
                declare(&mut ctx, class, serial, id).is_none(),
                "{class}#{serial} {id}"
            );
        }

        // NeoForge patches Block, and a jar may bring another class.
        let mut neoforge = StdHost::new();
        neoforge.neoforge_game_classes = Some(true);
        let mut neoforge = session(neoforge);
        for class in [BLOCK_CLASS, FENCE] {
            assert!(declare(&mut neoforge.enter(), class, "07", true).is_none());
        }
        let sources = [
            (
                "net/minecraft/world/level/block/Block.java",
                "package net.minecraft.world.level.block; public class Block {}",
            ),
            (
                "net/minecraft/world/level/block/state/BlockState.java",
                "package net.minecraft.world.level.block.state; public class BlockState {}",
            ),
            (
                "net/minecraft/world/level/block/FenceBlock.java",
                "package net.minecraft.world.level.block; public class FenceBlock extends Block {}",
            ),
        ];
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac("direct-block", &sources) else {
            return;
        };
        for (class, made) in [
            (BLOCK_CLASS, BLOCK_CLASS),
            (STATE, BLOCK_CLASS),
            (BLOCK_CLASS, FENCE),
            (STATE, FENCE),
            (FENCE, FENCE),
        ] {
            let mut host = StdHost::new();
            host.link_classes("fixture", [ClassFile::parse(&classes[class]).unwrap()])
                .unwrap();
            assert!(
                declare(&mut session(host).enter(), made, "07", true).is_none(),
                "{class} {made}"
            );
        }
    }

    /// Friends and Foes' beehives are each a `new BeehiveBlock(properties)`, whose states it hands
    /// to `new PoiType` through `PoiTypes.getBlockStates`.
    #[test]
    fn verified_block_direct_beehive_has_its_own_states() {
        const BUILDER: &str = "block/properties/3";
        const POI: &str = "net/minecraft/world/entity/ai/village/poi/PoiTypes";
        let session = |host: StdHost| {
            HostSession::new(
                NativeJar::default(),
                host,
                std::sync::Arc::new(Routes::default()),
            )
        };
        let construct = |ctx: &mut HostContext<'_, '_>,
                         hooks: BlockHooks,
                         owner: &str,
                         serial: &str,
                         id: bool| {
            let mut row = BuilderSettings::default();
            row.set_id(id.then(|| Value::Ref(Some("demo:hive".into()))));
            ctx.runtime
                .host
                .block_property_builders
                .insert(BUILDER.into(), row.into());
            ctx.block_declaration(
                hooks,
                &member(bases::BEEHIVE, "<init>", PROPS_CTOR),
                &Value::Host(HostRef::new(
                    HostKind::JarObject,
                    format!("{owner}#{serial}"),
                )),
                &[Value::Ref(Some(BUILDER.into()))],
            )
        };
        let declare = |ctx: &mut HostContext<'_, '_>, hooks, serial: &str, id| {
            construct(ctx, hooks, bases::BEEHIVE, serial, id)
        };
        let fields = ["LEVEL_HONEY", "HORIZONTAL_FACING"].map(property);
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        let states = member(
            POI,
            "getBlockStates",
            "(Lnet/minecraft/world/level/block/Block;)Ljava/util/Set;",
        );
        for register in [false, true] {
            let mut live = session(StdHost::with_counted_history());
            let mut ctx = live.enter();
            let hooks = BlockHooks {
                register,
                ..Default::default()
            };
            let plan = declare(&mut ctx, hooks, "07", true).unwrap();
            let host = &mut ctx.runtime.host;
            assert!(plan.finish(host, &fields));
            let owner = format!("{}#07", bases::BEEHIVE);
            let block = Value::Host(host.jvm_block_owners[&owner].block.clone());
            // The states do not depend on the default, which an open hook may replace.
            let Some(Value::Host(definition)) =
                host.jvm_poi_block_states(&states, std::slice::from_ref(&block))
            else {
                panic!("typed definition")
            };
            assert_eq!(host.jvm_state_count(&definition), Some(24));
            // `facing` sorts first, so `honey_level` varies fastest.
            for (index, facing, honey) in [
                (0, "north", "0"),
                (5, "north", "5"),
                (6, "south", "0"),
                (23, "east", "5"),
            ] {
                let Some(Value::Host(state)) = host.jvm_possible_state(&definition, index) else {
                    panic!("typed state")
                };
                let row = &host.block_states[state.key()].1;
                assert_eq!(row.len(), 2);
                assert_eq!((&*row["facing"], &*row["honey_level"]), (facing, honey));
            }
            let default = host.jvm_block_call(&get, &block, &[]).unwrap();
            assert_eq!(default.is_some(), !register);
            if let Some(default) = default {
                assert_eq!(host.jvm_possible_state(&definition, 0), Some(default));
            }
            // It keeps no settings, so its registration declares no block that lacks its bees.
            assert!(
                host.inferred_declaration("minecraft:block", &block)
                    .is_none()
            );
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
        }
        let mut live = session(StdHost::new());
        let graph = BlockHooks {
            graph: true,
            ..Default::default()
        };
        for (hooks, serial, id) in [
            (graph, "07", true),
            (BlockHooks::default(), "07", false),
            (BlockHooks::default(), "7", true),
        ] {
            assert!(declare(&mut live.enter(), hooks, serial, id).is_none());
        }
        let mut neoforge = StdHost::new();
        neoforge.neoforge_game_classes = Some(true);
        let mut neoforge = session(neoforge);
        assert!(declare(&mut neoforge.enter(), BlockHooks::default(), "07", true).is_none());
        // A jar's own copy of a class the constructor runs.
        let Some(classes) = crate::runtime::mixin_handlers::testing::javac(
            "direct-beehive",
            &[
                (
                    "net/minecraft/world/level/block/BaseEntityBlock.java",
                    "package net.minecraft.world.level.block; public class BaseEntityBlock {}",
                ),
                (
                    "net/minecraft/world/level/block/BeehiveBlock.java",
                    "package net.minecraft.world.level.block; public class BeehiveBlock extends BaseEntityBlock {}",
                ),
                (
                    "demo/Hive.java",
                    "package demo; public class Hive extends net.minecraft.world.level.block.BeehiveBlock {}",
                ),
            ],
        ) else {
            return;
        };
        for shadow in [None, Some(ENTITY_BASE), Some(bases::BEEHIVE)] {
            let mut host = StdHost::new();
            host.link_classes(
                "fixture",
                std::iter::once("demo/Hive")
                    .chain(shadow)
                    .map(|class| ClassFile::parse(&classes[class]).unwrap()),
            )
            .unwrap();
            let mut live = session(host);
            let plan = construct(
                &mut live.enter(),
                BlockHooks::default(),
                "demo/Hive",
                "07",
                true,
            );
            assert_eq!(plan.is_some(), shadow.is_none(), "{shadow:?}");
        }
        for class in [ENTITY_BASE, bases::BEEHIVE] {
            let mut host = StdHost::new();
            host.link_classes("fixture", [ClassFile::parse(&classes[class]).unwrap()])
                .unwrap();
            assert!(
                declare(
                    &mut session(host).enter(),
                    BlockHooks::default(),
                    "07",
                    true
                )
                .is_none(),
                "{class}"
            );
        }
    }

    #[test]
    fn verified_block_counts_intercepted_constructor_defaults() {
        let hooks = BlockHooks {
            register: true,
            ..Default::default()
        };
        for name in [
            "Block",
            "SlabBlock",
            "RotatedPillarBlock",
            "WallBlock",
            "CropBlock",
            "SnowLayerBlock",
        ] {
            let owner = format!("net/minecraft/world/level/block/{name}");
            let ctor = member(&owner, "<init>", PROPS_CTOR);
            assert_eq!(
                hooks.intercepted_calls(&ctor),
                if name == "Block" { 1 } else { 2 },
                "{name}"
            );
            assert_eq!(BlockHooks::default().intercepted_calls(&ctor), 0);
        }
    }

    #[test]
    fn verified_block_fence_declaration_respects_the_default_hook() {
        let owner = "sample/Fence#01";
        for hooked in [false, true] {
            let mut host = StdHost::new();
            let mut declaration = plan(owner, &[]);
            declaration.vanilla_base = FENCE.into();
            declaration.fields = inherited_fence(&host, &pack(&host)).unwrap();
            declaration.register_hook = hooked;
            assert!(declaration.finish(&mut host, &FENCE_FIELDS.map(property)));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            host.block_property_builders
                .entry(owner.into())
                .or_default();
            let Some(RegistryDeclaration::Block { properties, .. }) =
                host.inferred_declaration("minecraft:block", &block)
            else {
                panic!("missing fence declaration")
            };
            for field in FENCE_FIELDS {
                let name = field.to_ascii_lowercase();
                assert_eq!(
                    properties[&format!("state_property:{name}")],
                    "boolean|true,false"
                );
                assert_eq!(
                    properties
                        .get(&format!("default_state:{name}"))
                        .map(String::as_str),
                    (!hooked).then_some("false"),
                    "hooked={hooked}, {name}"
                );
            }
        }
    }

    #[test]
    fn verified_block_fence_inherits_five_fields_and_an_all_false_default() {
        let owner = "sample/Fence#01";
        let mut host = StdHost::new();
        let mut declaration = plan(owner, &[]);
        declaration.vanilla_base = FENCE.into();
        let inherited = inherited_fence(&host, &pack(&host));
        assert_eq!(inherited.as_ref().map(Vec::len), Some(5));
        declaration.fields = inherited.unwrap();
        assert!(declaration.finish(&mut host, &FENCE_FIELDS.map(property)));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let default = member(
            FENCE,
            "defaultBlockState",
            "()Lnet/minecraft/world/level/block/state/BlockState;",
        );
        let default = host.jvm_block_call(&default, &block, &[]).unwrap();
        assert!(
            default.is_some(),
            "verified constructor did not publish its default"
        );
        let default = default.unwrap();
        let Value::Host(h) = &default else { panic!() };
        let (_, def, states) = host.jvm_block_graph(h).unwrap();
        assert_eq!(states.len(), 32);
        let first = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
            .unwrap()
            .unwrap();
        assert_ne!(first, default);
        let mut changed = first;
        for name in FENCE_FIELDS {
            changed = host
                .jvm_block_call(
                    &member(STATE, "setValue", SET),
                    &changed,
                    &[property(name), Value::Boxed(Boxed::Boolean(false))],
                )
                .unwrap()
                .unwrap();
        }
        assert_eq!(changed, default);
        let mixed = StdHost::new().with_pack_mixin_targets(BTreeMap::from([(
            FENCE.into(),
            vec![("test".into(), true)],
        )]));
        assert!(inherited_fence(&mixed, &pack(&mixed)).is_none());
    }

    /// `any()` of a committed owner, and its definition.
    fn definition_and_any(host: &mut StdHost, owner: &str) -> (Value, Value) {
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let field = member(
            BLOCK_CLASS,
            "stateDefinition",
            "Lnet/minecraft/world/level/block/state/StateDefinition;",
        );
        let def = host.jvm_block_call(&field, &block, &[]).unwrap().unwrap();
        let first = host
            .jvm_block_call(&member(DEFINITION, "any", ANY), &def, &[])
            .unwrap()
            .unwrap();
        (def, first)
    }

    #[test]
    fn verified_block_eager_bound_is_where_lazy_states_begin() {
        // 128 stays one complete graph; 160 and 256 (VillagersPlus' shapes) do not.
        for (fields, size, lazy) in [
            (&["ROTATION_16", "HORIZONTAL_FACING", "LIT"][..], 128, false),
            (&["ROTATION_16", "FACING_HOPPER", "LIT"][..], 160, true),
            (
                &[
                    "HORIZONTAL_FACING",
                    "LIT",
                    "POWERED",
                    "OPEN",
                    "WATERLOGGED",
                    "ATTACHED",
                    "BOTTOM",
                ][..],
                256,
                true,
            ),
        ] {
            let mut host = StdHost::new();
            let owner = "demo/Table#01";
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            assert!(plan(owner, fields).finish(&mut host, &values));
            let (def, first) = definition_and_any(&mut host, owner);
            let (Value::Host(d), Value::Host(f)) = (&def, &first) else {
                panic!()
            };
            assert_eq!(host.jvm_lazy_block(d).is_some(), lazy, "{size}");
            assert_eq!(host.jvm_lazy_block(f).is_some(), lazy, "{size}");
            let (_, rows) = host
                .enumerate_block_state_combinations(owner, size)
                .unwrap();
            assert_eq!(rows.len(), size);
            // any() is the first row of the same ordered product either way.
            assert_eq!(host.block_states[f.key()].1, rows[0]);
            let graph = host.jvm_block_graph(f);
            assert_eq!(graph.is_none(), lazy);
            assert_eq!(host.block_states.len(), if lazy { 1 } else { size });
            if let Some((_, _, states)) = graph {
                assert_eq!(states.len(), size);
            }
        }
    }

    #[test]
    fn verified_block_possible_states_follow_the_games_order() {
        let call = member(DEFINITION, "getPossibleStates", POSSIBLE_STATES);
        for (fields, size, lazy) in [
            // Declared out of name order: facing, lit, rotation is the game's.
            (&["ROTATION_16", "LIT", "HORIZONTAL_FACING"][..], 128, false),
            (&["ROTATION_16", "LIT", "FACING_HOPPER"][..], 160, true),
            (&["LIT"][..], 2, false),
        ] {
            let mut host = StdHost::new();
            let owner = "demo/Table#01";
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            assert!(plan(owner, fields).finish(&mut host, &values));
            let (def, first) = definition_and_any(&mut host, owner);
            let Value::Host(handle) = &def else { panic!() };
            assert_eq!(host.jvm_lazy_block(handle).is_some(), lazy);
            // Recognising the call mints nothing.
            let minted = host.block_states.len();
            assert_eq!(host.jvm_possible_states_call(&call, &def, &[]), Some(size));
            assert_eq!(host.block_states.len(), minted);
            let states: Vec<_> = (0..size)
                .map(|index| host.jvm_possible_state(handle, index).unwrap())
                .collect();
            assert!(host.jvm_possible_state(handle, size).is_none());
            assert_eq!(states[0], first);
            assert_eq!(host.block_states.len(), size);
            let (_, rows) = host
                .enumerate_block_state_combinations(owner, size)
                .unwrap();
            for (state, row) in states.iter().zip(&rows) {
                let Value::Host(state) = state else { panic!() };
                assert_eq!(&host.block_states[state.key()].1, row);
            }
            if !lazy {
                assert_eq!(host.jvm_block_graph(handle).unwrap().2, states);
            }
            if size > 2 {
                // The last name varies fastest, the first slowest.
                let row = |index: usize| {
                    let row = &rows[index];
                    [&row["facing"], &row["lit"], &row["rotation"]].map(String::as_str)
                };
                let start = row(0);
                assert_eq!(row(1), [start[0], "true", "1"]);
                assert_eq!(row(16), [start[0], "false", "0"]);
                assert_eq!(row(31), [start[0], "false", "15"]);
                assert_eq!(row(32)[1..], ["true", "0"]);
                assert_ne!(row(32)[0], start[0]);
            } else {
                assert_eq!(rows[0]["lit"], "true");
                assert_eq!(rows[1]["lit"], "false");
            }
            // A later default changes neither the list nor its states.
            host.block_default_states
                .insert(owner.into(), rows[size - 1].clone());
            assert_eq!(host.jvm_possible_state(handle, 0), Some(first.clone()));

            // Any other call, receiver or operand is not this one, and the
            // ordinary model still leaves the call itself unanswered.
            assert_eq!(host.jvm_block_call(&call, &def, &[]).unwrap(), None);
            for wrong in [
                member(STATE, "getPossibleStates", POSSIBLE_STATES),
                member(DEFINITION, "getProperties", POSSIBLE_STATES),
                member(DEFINITION, "getPossibleStates", "()Ljava/util/List;"),
            ] {
                assert!(host.jvm_possible_states_call(&wrong, &def, &[]).is_none());
            }
            assert!(
                host.jvm_possible_states_call(&call, &def, std::slice::from_ref(&first))
                    .is_none()
            );
            let fake = Value::Host(HostRef::new(handle.kind(), handle.key()));
            let text = Value::Ref(Some(owner.into()));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            for receiver in [&first, &fake, &text, &block] {
                assert!(
                    host.jvm_possible_states_call(&call, receiver, &[])
                        .is_none()
                );
            }
            host.unknown_block_state_definitions.insert(owner.into());
            assert!(host.jvm_possible_states_call(&call, &def, &[]).is_none());
            assert!(host.jvm_possible_state(handle, 0).is_none());
        }
    }

    #[test]
    fn verified_block_equals_calls_need_two_verified_states() {
        let mut host = StdHost::new();
        let owner = "demo/Table#01";
        assert!(plan(owner, &["LIT"]).finish(&mut host, &[property("LIT")]));
        let (def, first) = definition_and_any(&mut host, owner);
        let desc = "(Ljava/lang/Object;)Z";
        let null = Value::Ref(None);
        for class in [HOLDER, hooks::STATE_BASE, STATE] {
            let call = member(class, "equals", desc);
            for other in [&first, &null] {
                assert!(host.jvm_state_equals_call(&call, &first, std::slice::from_ref(other)));
            }
            // The host itself never compares.
            assert_eq!(
                host.jvm_block_call(&call, &first, std::slice::from_ref(&first))
                    .unwrap(),
                None
            );
        }
        let call = member(HOLDER, "equals", desc);
        let one = std::slice::from_ref(&first);
        for wrong in [
            member("java/lang/Object", "equals", desc),
            member(DEFINITION, "equals", desc),
            member(HOLDER, "equals", "(Ljava/lang/Object;)I"),
            member(HOLDER, "hashCode", "()I"),
        ] {
            assert!(
                !host.jvm_state_equals_call(&wrong, &first, one),
                "{wrong:?}"
            );
        }
        assert!(!host.jvm_state_equals_call(&call, &first, &[]));
        assert!(!host.jvm_state_equals_call(&call, &first, &[first.clone(), first.clone()]));
        let Value::Host(state) = &first else { panic!() };
        let fake = Value::Host(HostRef::new(state.kind(), state.key()));
        let text = Value::Ref(Some(state.key().to_owned()));
        for other in [&def, &fake, &text] {
            assert!(!host.jvm_verified_state(other));
            assert!(!host.jvm_state_equals_call(&call, other, one));
            assert!(!host.jvm_state_equals_call(&call, &first, std::slice::from_ref(other)));
        }
        host.unknown_block_state_definitions.insert(owner.into());
        assert!(!host.jvm_state_equals_call(&call, &first, one));
    }

    #[test]
    fn verified_block_hash_calls_need_a_verified_state() {
        for fields in [
            &["LIT"][..],
            // 160 states, so lazy.
            &["ROTATION_16", "LIT", "FACING_HOPPER"][..],
        ] {
            let mut host = StdHost::new();
            let owner = "demo/Table#01";
            let values: Vec<_> = fields.iter().map(|field| property(field)).collect();
            assert!(plan(owner, fields).finish(&mut host, &values));
            let (def, first) = definition_and_any(&mut host, owner);
            let minted = host.block_states.len();
            for class in [HOLDER, hooks::STATE_BASE, STATE] {
                let call = member(class, "hashCode", "()I");
                assert!(host.jvm_state_hash_call(&call, &first, &[]), "{class}");
                // The host itself never makes up a number.
                assert_eq!(host.jvm_block_call(&call, &first, &[]).unwrap(), None);
            }
            assert_eq!(host.block_states.len(), minted);

            let call = member(HOLDER, "hashCode", "()I");
            for wrong in [
                member("java/lang/Object", "hashCode", "()I"),
                member(DEFINITION, "hashCode", "()I"),
                member(HOLDER, "hashCode", "()J"),
                member(HOLDER, "equals", "(Ljava/lang/Object;)Z"),
                member(HOLDER, "toString", "()Ljava/lang/String;"),
            ] {
                assert!(!host.jvm_state_hash_call(&wrong, &first, &[]), "{wrong:?}");
            }
            assert!(!host.jvm_state_hash_call(&call, &first, std::slice::from_ref(&first)));
            let Value::Host(state) = &first else { panic!() };
            let fake = Value::Host(HostRef::new(state.kind(), state.key()));
            let text = Value::Ref(Some(state.key().to_owned()));
            let block = Value::Host(host.jvm_block_owners[owner].block.clone());
            for receiver in [&def, &fake, &text, &block] {
                assert!(!host.jvm_state_hash_call(&call, receiver, &[]));
            }
            host.unknown_block_state_definitions.insert(owner.into());
            assert!(!host.jvm_state_hash_call(&call, &first, &[]));
        }
    }

    #[test]
    fn verified_block_lazy_states_mint_only_what_is_named() {
        let package = "net/minecraft/world/level/block/state/properties";
        let make = |class: &str, params: &str, name: &str, bounds: &[Value]| {
            let owner = format!("{package}/{class}");
            let create = member(
                &owner,
                "create",
                &format!("(Ljava/lang/String;{params})L{owner};"),
            );
            let mut args = vec![Value::Ref(Some(name.into()))];
            args.extend_from_slice(bounds);
            factory(17, &create, &args).unwrap()
        };
        let integer = |name: &str, max| {
            make(
                "IntegerProperty",
                "II",
                name,
                &[Value::Int(0), Value::Int(max)],
            )
        };
        // Declared in reverse: the definition orders by name, not by slot.
        let table = |corals| {
            let mut fields: Vec<_> = (0..9)
                .rev()
                .map(|i| make("BooleanProperty", "", &format!("side_{i}"), &[]))
                .collect();
            fields.push(integer("facing", 3));
            fields.push(integer("corals", corals));
            fields
        };
        let declare = |host: &mut StdHost, owner: &str, fields: &[Value]| {
            let mut declaration = plan(owner, &[]);
            declaration.fields = fields
                .iter()
                .cloned()
                .map(PropertySource::Captured)
                .collect();
            declaration.finish(host, fields)
        };
        let owner = "demo/Table#01";
        let mut host = StdHost::new();
        // 6 * 4 * 2^9 = 12288 is over the bound and commits nothing.
        assert!(!declare(&mut host, owner, &table(5)));
        assert!(!host.block_state_properties.contains_key(owner));
        assert!(!host.jvm_block_owners.contains_key(owner));
        // 5 * 4 * 2^9 = 10240 is the bound.
        let fields = table(4);
        assert_eq!(fields.len(), MAX_ADDED_PROPERTIES);
        assert!(declare(&mut host, owner, &fields));
        assert!(host.block_states.is_empty());

        let (def, first) = definition_and_any(&mut host, owner);
        let Value::Host(first_handle) = &first else {
            panic!()
        };
        let names: Vec<_> = host.block_state_properties[owner].keys().cloned().collect();
        assert_eq!(names[..3], ["corals", "facing", "side_0"]);
        let row = &host.block_states[first_handle.key()].1;
        assert_eq!(row["corals"], "0");
        assert_eq!(row["facing"], "0");
        assert!((0..9).all(|i| row[&format!("side_{i}")] == "true"));

        let set = member(STATE, "setValue", SET);
        let put = |host: &mut StdHost, state: &Value, slot: usize, value: Boxed| {
            host.jvm_block_call(&set, state, &[fields[slot].clone(), Value::Boxed(value)])
                .unwrap()
        };
        // Two orders of the same writes reach one state.
        let coral = put(&mut host, &first, 10, Boxed::Integer(4)).unwrap();
        let both = put(&mut host, &coral, 0, Boxed::Boolean(false)).unwrap();
        let side = put(&mut host, &first, 0, Boxed::Boolean(false)).unwrap();
        assert_eq!(
            put(&mut host, &side, 10, Boxed::Integer(4)),
            Some(both.clone())
        );
        assert_eq!(
            put(&mut host, &first, 10, Boxed::Integer(0)),
            Some(first.clone())
        );
        // Out of domain, or a value of another type: counted, and no row.
        assert!(put(&mut host, &first, 10, Boxed::Integer(5)).is_none());
        assert!(put(&mut host, &first, 0, Boxed::Integer(1)).is_none());
        assert_eq!(host.block_states.len(), 4);

        let Value::Host(state) = &both else { panic!() };
        let (block, definition) = host.jvm_lazy_block(state).unwrap();
        assert_eq!(definition, def);
        assert_eq!(
            block,
            Value::Host(host.jvm_block_owners[owner].block.clone())
        );
        assert!(host.jvm_block_graph(state).is_none());
        assert_eq!(host.block_states.len(), 4);
        // Matching text without the owner's payload is no member.
        let fake = HostRef::new(state.kind(), state.key());
        assert!(host.jvm_lazy_block(&fake).is_none());
        // Nor is a row outside the product, or one missing a property.
        let good = host.block_states[state.key()].1.clone();
        for (name, value) in [
            ("corals", Some("5")),
            ("extra", Some("0")),
            ("facing", None),
        ] {
            let mut bad = good.clone();
            match value {
                Some(value) => bad.insert(name.into(), value.into()),
                None => bad.remove(name),
            };
            host.block_states.get_mut(state.key()).unwrap().1 = bad;
            assert!(host.jvm_lazy_block(state).is_none(), "{name}");
        }
        host.block_states.get_mut(state.key()).unwrap().1 = good;
        assert!(host.jvm_lazy_block(state).is_some());
        host.unknown_block_state_definitions.insert(owner.into());
        assert!(host.jvm_lazy_block(state).is_none());
    }

    #[test]
    fn verified_block_chest_declaration_needs_the_real_super_call() {
        let chest = member(CHEST, "<init>", CHEST_CTOR);
        let arg = Value::Ref(Some("block/properties/0".into()));
        let inputs = [arg.clone(), crate::runtime::callback_test_token("fixture")];
        assert!(declaration_constructor(&chest, &inputs));
        assert!(!declaration_constructor(&chest, &inputs[..1]));
        assert!(!declaration_constructor(
            &member(BLOCK_CLASS, "<init>", CHEST_CTOR),
            &inputs
        ));
        assert!(!declaration_constructor(
            &member(CHEST, "<init>", PROPS_CTOR),
            &inputs[..1]
        ));
        assert!(!declaration_constructor(&chest, &[arg, Value::Ref(None)]));
    }

    #[test]
    fn verified_block_any_ignores_later_defaults_and_keeps_owner_identity() {
        let mut host = StdHost::new().with_strict_unknown_host_calls();
        let owner = "demo/Panel#01";

        let lit = property("LIT");
        let facing = property("HORIZONTAL_FACING");
        let fields = ["HORIZONTAL_FACING", "LIT"];
        assert!(plan(owner, &fields).finish(&mut host, &[facing.clone(), lit.clone()]));
        assert!(!plan(owner, &["LIT"]).finish(&mut host, std::slice::from_ref(&lit)));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        let field = member(
            BLOCK_CLASS,
            "stateDefinition",
            "Lnet/minecraft/world/level/block/state/StateDefinition;",
        );
        let any = member(DEFINITION, "any", ANY);
        let set = member(HOLDER, "setValue", SET);
        let register = member(
            BLOCK_CLASS,
            "registerDefaultState",
            "(Lnet/minecraft/world/level/block/state/BlockState;)V",
        );
        let default = member(
            BLOCK_CLASS,
            "defaultBlockState",
            "()Lnet/minecraft/world/level/block/state/BlockState;",
        );
        let def = host.jvm_block_call(&field, &block, &[]).unwrap().unwrap();
        let first = host.jvm_block_call(&any, &def, &[]).unwrap().unwrap();
        let args = [lit, Value::Boxed(Boxed::Boolean(false))];
        let changed = host.jvm_block_call(&set, &first, &args).unwrap().unwrap();
        assert_ne!(first, changed);
        let Value::Host(state) = &changed else {
            panic!("typed canonical state")
        };
        assert!(state.canonical());
        let (actual, definition, states) = host.jvm_block_graph(state).unwrap();
        assert_eq!(actual, block);
        assert_eq!(definition, def);
        assert_eq!(states.len(), 8);
        assert_eq!(states[0], first);
        assert!(states.contains(&changed));
        assert!(
            host.jvm_block_call(&field, &Value::Ref(Some(owner.to_owned())), &[])
                .unwrap()
                .is_none()
        );
        let fake = HostRef::new(state.kind(), state.key());
        assert!(!fake.canonical());
        assert_eq!(fake.same_object(state), None);
        assert!(host.jvm_block_graph(&fake).is_none());
        // Another host starts numbering from the same key. Even a real
        // state from that host must not enter this object's graph.
        let mut later = StdHost::new();
        assert!(plan(owner, &fields).finish(&mut later, &fields.map(property)));
        let replacement = Value::Host(later.jvm_block_owners[owner].block.clone());
        assert!(later.jvm_block_call(&field, &block, &[]).unwrap().is_none());
        let new_def = later
            .jvm_block_call(&field, &replacement, &[])
            .unwrap()
            .unwrap();
        let new_first = later.jvm_block_call(&any, &new_def, &[]).unwrap().unwrap();
        let new_changed = later
            .jvm_block_call(&set, &new_first, &args)
            .unwrap()
            .unwrap();
        let Value::Host(new_state) = &new_changed else {
            panic!("typed replacement")
        };
        assert_eq!(new_state.key(), state.key());
        assert_eq!(new_state.same_object(state), None);
        assert!(later.jvm_block_graph(state).is_none());
        assert!(host.jvm_block_graph(new_state).is_none());
        let other = "demo/Panel#02";
        assert!(plan(other, &fields).finish(&mut host, &fields.map(property)));
        let different = Value::Host(host.jvm_block_owners[other].block.clone());
        assert!(
            host.jvm_block_call(&register, &different, std::slice::from_ref(&changed))
                .unwrap()
                .is_none()
        );
        let wrong = member(
            "net/minecraft/world/level/block/FenceBlock",
            &register.name,
            &register.descriptor,
        );
        assert!(
            host.jvm_block_call(&wrong, &block, std::slice::from_ref(&changed))
                .unwrap()
                .is_none()
        );
        assert!(host.block_default_states.is_empty());
        let base = "net/minecraft/world/level/block/BaseEntityBlock";
        assert_eq!(
            host.jvm_block_call(&default, &block, &[]).unwrap(),
            Some(first.clone())
        );
        // A vanilla base without a pinned constructor may choose a different
        // default: finish() leaves its initial default unknown.
        {
            let mut fresh = StdHost::new();
            let mut unaudited = plan(other, &fields);
            // Slabs now have a verified constructor. Its two fields cannot be omitted.
            let mut slab = plan(other, &fields);
            slab.vanilla_base = "net/minecraft/world/level/block/SlabBlock".into();
            assert!(!slab.finish(&mut fresh, &fields.map(property)));
            unaudited.vanilla_base = "net/minecraft/world/level/block/FarmBlock".into();
            assert!(bases::base(&unaudited.vanilla_base).is_none());
            assert!(unaudited.finish(&mut fresh, &fields.map(property)));
            assert!(!fresh.jvm_block_owners[other].default_known());
        }
        host.jvm_block_owners.get_mut(other).unwrap().known_initial = false;
        for _ in 0..2 {
            assert!(host.owns_jvm_definition(&different));
            assert_eq!(
                host.jvm_block_call(&default, &different, &[]).unwrap(),
                None
            );
            assert_eq!(
                host.jvm_block_call(&register, &different, std::slice::from_ref(&changed))
                    .unwrap(),
                None
            );
            assert!(host.block_default_states.is_empty());
        }
        let inherited = member(base, &register.name, &register.descriptor);
        assert_eq!(
            host.jvm_block_call(&inherited, &block, std::slice::from_ref(&first))
                .unwrap(),
            Some(Value::Void)
        );
        let inherited_default = member(base, &default.name, &default.descriptor);
        assert_eq!(
            host.jvm_block_call(&inherited_default, &block, &[])
                .unwrap(),
            Some(first.clone())
        );
        assert!(
            host.jvm_block_call(
                &member(
                    base,
                    "getStateDefinition",
                    "()Lnet/minecraft/world/level/block/state/StateDefinition;"
                ),
                &block,
                &[]
            )
            .unwrap()
            .is_none()
        );
        host.jvm_block_owners
            .get_mut(owner)
            .unwrap()
            .inherits_getter = true;
        assert_eq!(
            host.jvm_block_call(
                &member(ENTITY_BASE, "getStateDefinition", GET_DEFINITION),
                &block,
                &[]
            )
            .unwrap(),
            Some(def.clone())
        );
        assert_eq!(
            host.jvm_block_call(&register, &block, std::slice::from_ref(&changed))
                .unwrap(),
            Some(Value::Void)
        );
        assert_eq!(
            host.jvm_block_call(&default, &block, &[]).unwrap(),
            Some(changed.clone())
        );
        assert_eq!(
            host.jvm_block_call(&any, &def, &[]).unwrap(),
            Some(first.clone())
        );
        assert_eq!(
            host.jvm_block_call(&set, &changed, &args).unwrap(),
            Some(changed.clone())
        );
        assert_eq!(host.block_default_states[owner]["lit"], "false");
        host.jvm_block_owners.get_mut(owner).unwrap().register_hook = true;
        assert!(host.intercept_default_write(&block));
        assert_eq!(
            host.jvm_block_call(&register, &block, std::slice::from_ref(&first))
                .unwrap(),
            None
        );
        assert_eq!(host.jvm_block_call(&default, &block, &[]).unwrap(), None);
        assert_eq!(
            host.jvm_block_call(&any, &def, &[]).unwrap(),
            Some(first.clone())
        );
        host.unknown_block_state_definitions.insert(owner.into());
        assert!(host.jvm_block_graph(state).is_none());
        assert!(host.jvm_block_call(&any, &def, &[]).unwrap().is_none());
    }

    fn values(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// A committed and registered block under a live registerDefaultState hook: its default is
    /// unknown from construction on.
    fn hooked_block(host: &mut StdHost, owner: &str, fields: &[&str]) -> Value {
        let mut declaration = plan(owner, fields);
        declaration.vanilla_base = BLOCK_CLASS.to_owned();
        declaration.register_hook = true;
        let properties: Vec<_> = fields.iter().map(|field| property(field)).collect();
        assert!(declaration.finish(host, &properties));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        host.record_observed_registry("minecraft:block", "demo:hooked".into(), block.clone());
        block
    }

    #[test]
    fn unknown_default_never_fills_a_missing_property() {
        let mut host = StdHost::new();
        let owner = "demo/Egg#02";
        let block = hooked_block(&mut host, owner, &["HATCH", "EGGS"]);
        for partial in [
            values(&[]),
            values(&[("eggs", "2")]),
            values(&[("hatch", "1")]),
            values(&[("eggs", "2"), ("hatch", "9")]),
            values(&[("eggs", "2"), ("lit", "true")]),
            values(&[("eggs", "2"), ("hatch", "1"), ("lit", "true")]),
        ] {
            assert_eq!(
                host.block_state_for_use("demo:hooked", &partial),
                None,
                "{partial:?}"
            );
            assert_eq!(
                host.canonical_block_state(owner, partial.clone()),
                None,
                "{partial:?}"
            );
        }
        let get = member(BLOCK_CLASS, "defaultBlockState", &format!("(){STATE_DESC}"));
        assert_eq!(host.property_builder_call(&get, &block, &[]).unwrap(), None);
        // A refused state leaves no row behind, and refusing counts nothing by itself.
        assert!(host.block_states.is_empty());
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn unknown_default_keeps_a_complete_snapshot_exact() {
        let mut host = StdHost::new();
        let owner = "demo/Egg#02";
        let block = hooked_block(&mut host, owner, &["HATCH", "EGGS"]);
        let whole = values(&[("eggs", "2"), ("hatch", "1")]);
        let (used, state) = host.block_state_for_use("demo:hooked", &whole).unwrap();
        assert_eq!(used, block);
        let Value::Ref(Some(key)) = &state else {
            panic!("{state:?}")
        };
        assert_eq!(host.block_states[key].1, whole);
        // The live world's state of the same values is the same row.
        let Some(Value::Host(live)) = host.live_block_state("demo:hooked", &whole) else {
            panic!("missing live state")
        };
        assert_eq!(live.key(), key);
        // any() and the whole graph do not depend on the default.
        let (_, first) = definition_and_any(&mut host, owner);
        let Value::Host(first) = first else { panic!() };
        assert_eq!(
            host.block_states[first.key()].1,
            values(&[("eggs", "1"), ("hatch", "0")])
        );
        assert_eq!(host.jvm_block_graph(&first).unwrap().2.len(), 12);
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn a_state_for_use_follows_what_is_known_of_the_default() {
        let mut host = StdHost::new();
        let owner = "demo/Panel#01";
        let mut declaration = plan(owner, &["LIT"]);
        declaration.vanilla_base = BLOCK_CLASS.to_owned();
        // A guard this block can never pass leaves the default known.
        declaration.register_hook = true;
        declaration.conditional_property = Some("layers".into());
        assert!(declaration.finish(&mut host, &[property("LIT")]));
        let block = Value::Host(host.jvm_block_owners[owner].block.clone());
        host.record_observed_registry("minecraft:block", "demo:panel".into(), block.clone());
        let lit = |host: &mut StdHost, overrides: &[(&str, &str)]| -> Option<String> {
            let (_, state) = host.block_state_for_use("demo:panel", &values(overrides))?;
            let Value::Ref(Some(key)) = state else {
                panic!("{state:?}")
            };
            Some(host.block_states[&key].1["lit"].clone())
        };
        assert_eq!(lit(&mut host, &[]).as_deref(), Some("true"));
        let off = [("LIT", Value::Boxed(Boxed::Boolean(false)))];
        write_default(&mut host, owner, &off);
        assert_eq!(lit(&mut host, &[]).as_deref(), Some("false"));
        host.forget_default(&block);
        assert_eq!(lit(&mut host, &[]), None);
        assert_eq!(lit(&mut host, &[("lit", "true")]).as_deref(), Some("true"));
        write_default(&mut host, owner, &off);
        assert_eq!(lit(&mut host, &[]).as_deref(), Some("false"));
        // An intercepted write leaves the older exact row in place: it is stale.
        host.jvm_block_owners.get_mut(owner).unwrap().register_hook = true;
        assert!(host.intercept_default_write(&block));
        assert_eq!(host.block_default_states[owner]["lit"], "false");
        assert_eq!(lit(&mut host, &[]), None);
        assert_eq!(
            lit(&mut host, &[("lit", "false")]).as_deref(),
            Some("false")
        );
    }

    #[test]
    fn a_partial_state_row_reads_no_unknown_default() {
        for hooked in [false, true] {
            let mut host = StdHost::new();
            let owner = "demo/Panel#01";
            let mut declaration = plan(owner, &["LIT"]);
            declaration.vanilla_base = BLOCK_CLASS.to_owned();
            declaration.register_hook = hooked;
            assert!(declaration.finish(&mut host, &[property("LIT")]));
            let row = "blockstate/demo/Panel#01[]";
            host.block_states
                .insert(row.into(), (owner.into(), BTreeMap::new()));
            let state = Value::Ref(Some(row.into()));
            let single = format!("(L{PROPERTY};)");
            for (name, descriptor, extra) in [
                ("getValue", format!("{single}Ljava/lang/Comparable;"), None),
                (
                    "getOptionalValue",
                    format!("{single}Ljava/util/Optional;"),
                    None,
                ),
                (
                    "getValueOrElse",
                    format!("(L{PROPERTY};Ljava/lang/Comparable;)Ljava/lang/Comparable;"),
                    Some(Value::Boxed(Boxed::Boolean(false))),
                ),
            ] {
                let mut args = vec![property("LIT")];
                args.extend(extra);
                let answer = host
                    .property_builder_call(&member(HOLDER, name, &descriptor), &state, &args)
                    .unwrap();
                assert_eq!(answer.is_some(), !hooked, "{name}, hooked: {hooked}");
            }
        }
    }

    /// Java never runs on a state Decaf made up, and the refusal says why.
    #[test]
    fn a_block_use_of_an_unprovable_state_is_refused() {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"demo","version":"1.0"}"#)
            .unwrap();
        let jar = crate::runtime::NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
        let mut host = StdHost::new();
        hooked_block(&mut host, "demo/Egg#02", &["HATCH", "EGGS"]);
        for (id, reason) in [
            ("demo:hooked", "is not known exactly"),
            ("demo:absent", "is not registered in this jar"),
        ] {
            let context = crate::runtime::BlockUseContext {
                side: crate::runtime::BlockUseSide::Server,
                dimension: "minecraft:overworld".into(),
                block_id: id.into(),
                state_properties: values(&[("eggs", "2")]),
                pos: [0; 3],
                hit: crate::runtime::BlockHitData::block([0; 3], "UP", [0.5, 1.0, 0.5], false),
                player: crate::runtime::BlockUsePlayerData::default(),
                hand: "MAIN_HAND".into(),
                stack: None,
            };
            let error = jar.block_use_without_item(&mut host, &context).unwrap_err();
            assert!(error.to_string().contains(reason), "{id}: {error}");
        }
        assert_eq!(host.unknown_host_call_count(), 0);
    }
}
