//! Wave 1220 P9: whether the host's `VoxelShape` answers ([`crate::runtime::voxel_shape`]) are what this
//! pack's real game would give.
//!
//! The models are exact ports of 26.3's shape bytecode (pinned by
//! `tests/voxel_shape_oracle.rs` against the real classes). They stand for that bytecode only:
//! a selected Mixin that rewrites a shape class changes what real Fabric answers. lithium 0.26.5,
//! for one, `@Overwrite`s `Shapes.create` (so `Block.box` returns lithium's own shape classes),
//! injects into `Shapes.createIndexMerger` and overwrites `CubeVoxelShape.getCoords` and
//! `CubePointRange.getDouble`. Every shape answer the HotSpot host gives therefore asks
//! [`Runtime::shape_answer_blocked`] first and counts the call when it says so.
//!
//! What is checked, over [`Runtime::selected_mixins_targeting`] (everything real Mixin weaves):
//!
//! * the geometry rule ([`Runtime::shape_geometry_blocked`]): any selected Mixin on a geometry
//!   class of `net/minecraft/world/phys/shapes`, on `AABB` (which `bounds` / `toAabbs` construct)
//!   or on `Direction$Axis` blocks every shape answer, unless it only adds accessor/invoker
//!   members ([`only_adds_accessors`]); so does a Mixin on `Util` that may touch `pauseInIde` or
//!   `make`. `AABB`'s own members ask only about Mixins on `AABB` and `Direction$Axis`;
//! * for `Block`'s static helpers (`box`, `cube`, `column`, reached through `Block` or any vanilla
//!   subclass as the symbolic owner), a selected Mixin on any class from the owner up to `Block`
//!   that may touch any of the three ([`may_touch`]: declares the name, or an annotation string
//!   names it or is a `*` / `/regex/` pattern). `cube` calls `column`, which calls `box`, so one
//!   Mixin on `box` changes all three;
//! * for the host's older `getShape` / `getCollisionShape` answers (review P1-3,
//!   [`Runtime::block_shape_query_blocked`]): the geometry rule, or a selected Mixin on the block's
//!   class chain up to `BlockBehaviour` or on `BlockStateBase` / `BlockState` that may touch
//!   either query;
//! * and a backstop in `HostSession::dispatch`: any host `VoxelShape` an answer hands out while
//!   the geometry rule is closed is counted instead, whichever producer made it.
//!
//! The classes outside the package come from `javap -c` over 26.3's shape classes, following
//! only the operations the host answers (the wave 1220 P9 review, P2-1): `Direction$Axis.choose`
//! (`III` through `bounds`/`min`/`max` → `BitSetDiscreteVoxelShape.firstFull`/`lastFull` and
//! `DiscreteVoxelShape.getSize`; `DDD` through `AABB.min`/`max(Axis)`), `Util.pauseInIde` (the
//! `join`/`joinUnoptimized` `IllegalArgumentException` path, `ArrayVoxelShape`'s constructor
//! throw) and `Util.make` (`Shapes.<clinit>`). `AxisCycle`, `Mth` and `Direction` appear only in
//! `collide`, `findIndex`, `faces`/`edges` and `rotate`, which the host counts.
//!
//! The collision contexts in the same package are not geometry and are not checked.

use crate::runtime::{AnnotationValue, ClassFile, Host, MethodRef, Runtime, Value};

/// The geometry classes of 26.3's `net/minecraft/world/phys/shapes` package (every class of the
/// package in the 26.3 server jar but the collision contexts, their nested classes and
/// `package-info`), plus `AABB`.
pub(crate) const SHAPE_GEOMETRY_CLASSES: &[&str] = &[
    "net/minecraft/world/phys/shapes/ArrayVoxelShape",
    "net/minecraft/world/phys/shapes/ArrayVoxelShape$1",
    "net/minecraft/world/phys/shapes/BitSetDiscreteVoxelShape",
    "net/minecraft/world/phys/shapes/BooleanOp",
    "net/minecraft/world/phys/shapes/CubePointRange",
    "net/minecraft/world/phys/shapes/CubeVoxelShape",
    "net/minecraft/world/phys/shapes/DiscreteCubeMerger",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape$IntFaceConsumer",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape$IntLineConsumer",
    "net/minecraft/world/phys/shapes/IdenticalMerger",
    "net/minecraft/world/phys/shapes/IndexMerger",
    "net/minecraft/world/phys/shapes/IndexMerger$IndexConsumer",
    "net/minecraft/world/phys/shapes/IndirectMerger",
    "net/minecraft/world/phys/shapes/NonOverlappingMerger",
    "net/minecraft/world/phys/shapes/OffsetDoubleList",
    "net/minecraft/world/phys/shapes/Shapes",
    "net/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer",
    "net/minecraft/world/phys/shapes/SliceShape",
    "net/minecraft/world/phys/shapes/SubShape",
    "net/minecraft/world/phys/shapes/VoxelShape",
    "net/minecraft/world/phys/AABB",
];

const BLOCK: &str = "net/minecraft/world/level/block/Block";
const AABB: &str = "net/minecraft/world/phys/AABB";
const SHAPE_RETURN: &str = ")Lnet/minecraft/world/phys/shapes/VoxelShape;";
/// `Block`'s static shape helpers the host models (26.3 declares them on `Block` only: a scan of
/// every `net/minecraft` class of the server jar found no other declaration of these names
/// returning `VoxelShape`, so `X.box(...)` resolves to `Block.box` for every subclass `X`).
const BLOCK_HELPERS: &[&str] = &["box", "cube", "column"];
/// `Direction$Axis`: `choose(III)` is called by `bounds`/`min`/`max` (through
/// `BitSetDiscreteVoxelShape.firstFull`/`lastFull` and `DiscreteVoxelShape.getSize`), and
/// `choose(DDD)` by `AABB.min`/`max(Axis)`.
const DIRECTION_AXIS: &str = "net/minecraft/core/Direction$Axis";
/// `Util`: `pauseInIde` (the `join`/`joinUnoptimized` `IllegalArgumentException` path and
/// `ArrayVoxelShape`'s constructor throw) and `make` (`Shapes.<clinit>`). Only Mixins that may
/// touch those two are asked: `Util` itself never comes into the shape models. (26.3 has it in
/// `util`; `tests/pinned_class_names.rs` checks every class name here against the game's own.)
const UTIL: &str = "net/minecraft/util/Util";
const UTIL_CALLEES: &[&str] = &["pauseInIde", "make"];
const BLOCK_BEHAVIOUR: &str = "net/minecraft/world/level/block/state/BlockBehaviour";
const BLOCK_STATE_CLASSES: &[&str] = &[
    "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase",
    "net/minecraft/world/level/block/state/BlockState",
];
/// The queries the host's older block-shape answers stand for (`getCollisionShape`'s inherited
/// body calls `state.getShape`, so both names are asked for either).
const BLOCK_SHAPE_QUERIES: &[&str] = &["getShape", "getCollisionShape"];

/// Whether `m` is a call the shape models answer: a member of a shape geometry class, or one of
/// `Block`'s static shape helpers through `Block` or a vanilla subclass of it.
pub(crate) fn is_shape_call(m: &MethodRef) -> bool {
    SHAPE_GEOMETRY_CLASSES.contains(&m.owner.as_str()) || block_helper_owner(m)
}

/// `m` is `box`/`cube`/`column` returning `VoxelShape` on `Block` or a vanilla subclass (by
/// 26.3's block hierarchy table, `vanilla_block_use_methods`; a class it lacks is not one).
pub(crate) fn block_helper_owner(m: &MethodRef) -> bool {
    BLOCK_HELPERS.contains(&m.name.as_str())
        && m.descriptor.starts_with("(D")
        && m.descriptor.ends_with(SHAPE_RETURN)
        && crate::runtime::vanilla_block_use_methods::extends(&m.owner, BLOCK)
}

/// `owner` and its superclasses up to `Block` (static method resolution walks exactly those
/// before it finds `Block`'s helper); `owner` extends `Block` by [`block_helper_owner`].
fn chain_to_block(owner: &str) -> Vec<&str> {
    let mut chain = vec![owner];
    let mut current = owner;
    while current != BLOCK {
        let Some(superclass) = crate::runtime::vanilla_block_use_methods::superclass(current) else {
            break;
        };
        chain.push(superclass);
        current = superclass;
    }
    chain
}

/// A Mixin class that is an interface of `@Accessor` / `@Invoker` members only (abstract or
/// static; no superinterface, no field, no class initializer), or an empty interface. Woven, it
/// adds members to its target and changes none the target already has. A setter accessor (one
/// returning `void`), `@Mutable` or not, does not qualify: it writes state the real game's later
/// answers read (a `@Mutable` one even `Shapes.BLOCK`), while HotSpot leaves it unapplied (as
/// `Configs.onlyAddsAccessors` after the P4 review, P3-2).
pub(crate) fn only_adds_accessors(class: &ClassFile) -> bool {
    const ACC_INTERFACE: u16 = 0x0200;
    const ACC_STATIC: u16 = 0x0008;
    const ACC_ABSTRACT: u16 = 0x0400;
    if class
        .access_flags()
        .is_none_or(|flags| flags & ACC_INTERFACE == 0)
        || !class.interfaces().is_empty()
        || !class.fields.is_empty()
    {
        return false;
    }
    class.methods.iter().all(|method| {
        if method.access & (ACC_STATIC | ACC_ABSTRACT) == 0 || method.name.as_str() == "<clinit>" {
            return false;
        }
        let mut generated = false;
        for annotation in &method.annotations {
            match annotation.descriptor.as_str() {
                "Lorg/spongepowered/asm/mixin/gen/Accessor;" => {
                    if method.descriptor.as_str().ends_with(")V") {
                        return false;
                    }
                    generated = true;
                }
                "Lorg/spongepowered/asm/mixin/gen/Invoker;" => generated = true,
                other
                    if other.starts_with("Lorg/spongepowered/")
                        || other.starts_with("Lcom/llamalad7/") =>
                {
                    return false;
                }
                _ => {}
            }
        }
        generated
    })
}

/// Whether any annotation value (recursively) is a string that may select a member named in
/// `names`: one containing such a name, or a pattern (Mixin selects by `*` wildcards and by
/// `/regex/`; a pattern need not contain the literal name, so any pattern fails closed).
fn selects_any(value: &AnnotationValue, names: &[&str]) -> bool {
    match value {
        AnnotationValue::String(text) => {
            let text = text.as_str();
            text.contains('*') || text.starts_with('/') || names.iter().any(|n| text.contains(n))
        }
        AnnotationValue::Array(items) => items.iter().any(|item| selects_any(item, names)),
        AnnotationValue::Annotation(nested) => nested
            .values
            .iter()
            .any(|(_, value)| selects_any(value, names)),
        _ => false,
    }
}

/// Whether woven Mixin `class` may change a member of its target named in `names`: it declares a
/// method of such a name (any descriptor: an `@Overwrite`, or a static that would take over
/// resolution), or one of its methods carries an annotation whose strings may select one
/// ([`selects_any`]). Accessor interfaces are not exempt here: over-broad, it fails closed.
fn may_touch(class: &ClassFile, names: &[&str]) -> bool {
    class.methods.iter().any(|method| {
        names.contains(&method.name.as_str())
            || method.annotations.iter().any(|annotation| {
                annotation
                    .values
                    .iter()
                    .any(|(_, value)| selects_any(value, names))
            })
    })
}

impl<H: Host> Runtime<'_, H> {
    fn selected_mixin_class(&self, mixin: &str) -> Option<&ClassFile> {
        let internal = mixin.replace('.', "/");
        self.class(&internal)
    }

    /// Whether any selected Mixin on one of `classes` is more than an accessor interface
    /// ([`only_adds_accessors`]). An unreadable Mixin class counts as more.
    fn any_rewriting_mixin(&self, classes: &[&str]) -> bool {
        classes.iter().any(|class| {
            self.selected_mixins_targeting(class).iter().any(|mixin| {
                !self
                    .selected_mixin_class(mixin)
                    .is_some_and(only_adds_accessors)
            })
        })
    }

    /// Whether any selected Mixin on one of `classes` may change a member named in `names`
    /// ([`may_touch`]). An unreadable Mixin class counts as one that may.
    fn any_mixin_touching(&self, classes: &[&str], names: &[&str]) -> bool {
        classes.iter().any(|class| {
            self.selected_mixins_targeting(class).iter().any(|mixin| {
                self.selected_mixin_class(mixin)
                    .is_none_or(|file| may_touch(file, names))
            })
        })
    }

    /// The geometry rule (module docs): a selected Mixin may rewrite the shape package, `AABB`,
    /// `Direction$Axis` or the `Util` members the modelled bodies call. Every shape value the host
    /// holds came out of this package, so this also decides whether such a value may be handed
    /// out at all ([`crate::runtime::hotspot_api`]'s `dispatch` backstop).
    pub(crate) fn shape_geometry_blocked(&self) -> bool {
        self.any_rewriting_mixin(SHAPE_GEOMETRY_CLASSES)
            || self.any_rewriting_mixin(&[DIRECTION_AXIS])
            || self.any_mixin_touching(&[UTIL], UTIL_CALLEES)
    }

    /// Whether a selected Mixin may make the host's answer for shape call `m` differ from the
    /// real game's (module docs). An unreadable Mixin class counts as one that may.
    pub(crate) fn shape_answer_blocked(&self, m: &MethodRef) -> bool {
        // `AABB`'s own members read and build only `AABB`s (and call `Direction$Axis.choose`):
        // a Mixin on a shape class does not reach them, so only those two classes are asked.
        let geometry = if m.owner == AABB {
            self.any_rewriting_mixin(&[AABB, DIRECTION_AXIS])
        } else {
            self.shape_geometry_blocked()
        };
        if geometry {
            return true;
        }
        // `cube` calls `column`, which calls `box` (all `invokestatic Block`): a Mixin on any
        // of the three may change every helper's answer.
        block_helper_owner(m) && self.any_mixin_touching(&chain_to_block(&m.owner), BLOCK_HELPERS)
    }

    /// The gate for a host call the runtime makes for bytecode it runs itself (a jar block's
    /// `getShape` that `BlockStateBase.getShape` invokes, say), which never passes
    /// `HostSession::dispatch`: a shape call by [`Self::shape_answer_blocked`], and an inherited
    /// `BlockBehaviour.getShape` on a jar block (the host answers `Shapes.block()`) by
    /// [`Self::block_shape_query_blocked`]. A runtime with no Mixin class at all answers at
    /// once, so the interpreter's own runs (which refuse Mixin packs) pay one flag read.
    ///
    /// I2: a shape call asks [`Self::shape_route`], and anything but [`ShapeRoute::Model`] is
    /// blocked here: this runtime has no island to call, so [`ShapeRoute::Island`] counts. An
    /// island object among the operands of any call blocks it too.
    pub(crate) fn host_shape_call_blocked(
        &self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> bool {
        if receiver.into_iter().chain(args).any(is_island_object) {
            return true;
        }
        if !r.owner.starts_with("net/minecraft/") || !self.has_game_member_mixins() {
            return false;
        }
        if is_shape_call(r) {
            return self.shape_route(r, receiver, args) != ShapeRoute::Model;
        }
        r.name == "getShape"
            && r.descriptor == crate::runtime::voxel_shape::GET_SHAPE_DESC
            && crate::runtime::vanilla_block_shapes::inherits_block_behaviour_get_shape(&r.owner)
            && receiver
                .and_then(crate::runtime::jar_object::object_class)
                .is_some_and(|class| self.block_shape_query_blocked(&[class, r.owner.as_str()]))
    }

    /// Wave 1220 P9 review P1-3: whether the host's older answers to `getShape` /
    /// `getCollisionShape` (`BlockBehaviour`'s inherited bodies, `BlockStateBase.getShape`) may
    /// differ from the real game's for a block whose class chains are `starts`: the geometry rule
    /// is closed (they hand out `Shapes.block()` / `Shapes.empty()`, which lithium replaces), or a
    /// selected Mixin on a class from a start up to `BlockBehaviour`, or on
    /// `BlockStateBase`/`BlockState`, may touch either query (Kiwi 26.3.2's
    /// `customization.BlockStateMixin` wraps `Block.getShape` inside `BlockStateBase.getShape`).
    pub(crate) fn block_shape_query_blocked(&self, starts: &[&str]) -> bool {
        if self.shape_geometry_blocked() {
            return true;
        }
        let mut classes: Vec<String> = BLOCK_STATE_CLASSES
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        for start in starts {
            let mut current = (*start).to_owned();
            // Bounded like the host's own super walks; a chain that leaves the known classes
            // before `BlockBehaviour` simply ends there.
            for _ in 0..64 {
                let next = self
                    .class(&current)
                    .map(|file| file.super_name.to_string())
                    .filter(|name| !name.is_empty())
                    .or_else(|| {
                        crate::runtime::vanilla_block_use_methods::superclass(&current).map(str::to_owned)
                    });
                let done = current == BLOCK_BEHAVIOUR;
                if !classes.contains(&current) {
                    classes.push(current);
                }
                match next {
                    Some(next) if !done => current = next,
                    _ => break,
                }
            }
        }
        let classes: Vec<&str> = classes.iter().map(String::as_str).collect();
        self.any_mixin_touching(&classes, BLOCK_SHAPE_QUERIES)
    }
}

/// Wave 1220 I2: where a shape call's answer comes from ([`Runtime::shape_route`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeRoute {
    /// The host's models: no selected Mixin may change this call's answer.
    Model,
    /// The game-class island (`decaf.rt.island`, run by the HotSpot bridge): a selected Mixin
    /// changes the answer, and the island, which weaves the same Mixins into the real classes,
    /// may answer it. Only the bridge can take this route; anywhere else it is [`Self::Count`].
    Island,
    /// Counted (`unknown_host_call`): neither the models nor the island may answer.
    Count,
}

/// The island's status, as `decaf.rt.island.Island.Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandStatus {
    Open,
    Partial,
    Closed,
}

/// What the launch's island reported, once, before any entrypoint (`Island.build`, through the
/// bridge's `Boundary.islandReport`). Until it arrives the route is never [`ShapeRoute::Island`].
#[derive(Clone, Debug)]
pub struct IslandReport {
    pub status: IslandStatus,
    /// The island key (it joins the launch's cache key).
    pub key: String,
    /// The island's classes (internal names): those defined from the game jar.
    pub classes: std::collections::BTreeSet<String>,
    /// The entries the per-entry rule (`EntryReach`) opened, as `owner.name descriptor` with
    /// internal names (`net/minecraft/world/level/block/Block.box(DDDDDD)L…;`); a static field
    /// entry's descriptor is its type.
    pub open_entries: std::collections::BTreeSet<String>,
}

impl IslandReport {
    /// Whether the island may answer anything at all.
    pub fn answers(&self) -> bool {
        matches!(self.status, IslandStatus::Open | IslandStatus::Partial)
    }
}

/// The classes of the plain values an island call converts in and out (`decaf.rt.island
/// .IslandCalls`): `AABB` by its six doubles, the `Direction` enums and `BooleanOp`'s constants
/// by name. Everything else an island call returns stays an island object.
const DIRECTION: &str = "net/minecraft/core/Direction";
const AXIS_DIRECTION: &str = "net/minecraft/core/Direction$AxisDirection";
const BOOLEAN_OP: &str = "net/minecraft/world/phys/shapes/BooleanOp";

/// Whether host value `v` may be handed to an island call: a primitive, `null`, an island object,
/// or a plain value the island converts exactly (an exact host `AABB`, a vanilla `Direction`,
/// `Direction$Axis` or `Direction$AxisDirection` constant, a vanilla `BooleanOp` constant). A host
/// `VoxelShape`, a jar object, a string or anything else is not (I1 review P2-9: only exact
/// classes convert; a mod's object never enters the island).
pub(crate) fn island_operand(v: &Value) -> bool {
    match v {
        Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Ref(None) => true,
        Value::Host(h) => matches!(
            h.kind(),
            crate::runtime::host_ref::HostKind::IslandObject
                | crate::runtime::host_ref::HostKind::Aabb
                | crate::runtime::host_ref::HostKind::BooleanOp
        ),
        Value::Ref(Some(marker)) => {
            [DIRECTION, DIRECTION_AXIS, AXIS_DIRECTION]
                .iter()
                .any(|class| {
                    marker
                        .strip_prefix("enum/")
                        .and_then(|rest| rest.strip_prefix(class))
                        .and_then(|rest| rest.strip_prefix('/'))
                        .is_some_and(|name| !name.contains('/'))
                })
        }
        _ => false,
    }
}

/// Whether `v` is an island object (it can only be used by an island call).
pub(crate) fn is_island_object(v: &Value) -> bool {
    matches!(v, Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::IslandObject)
}

/// I2: one operand of an island call as the bridge hands it to `decaf.rt.island.IslandCalls.call`
/// (one Java object each: a box, `null`, an `Integer` slot, a `double[6]`, an `"owner|NAME"`
/// constant, or an `Object[]` of such objects for an array).
#[derive(Clone, Debug, PartialEq)]
pub enum IslandArg {
    Int(i32),
    Long(i64),
    /// A `float` or `double` (the island narrows to the parameter's type, as the JVM would).
    Double(f64),
    Null,
    /// An island object, by its slot in `IslandCalls`' table.
    Slot(i32),
    /// An exact host `AABB`: the island makes its own from these six doubles.
    Aabb([f64; 6]),
    /// A vanilla `Direction`, `Direction$Axis`, `Direction$AxisDirection` or `BooleanOp` constant,
    /// as `owner|NAME` (internal owner).
    Constant(String),
    /// A reference array (the varargs `Shapes.or`), element by element: the island makes its own
    /// array. Only the bridge can read a mod's array, so [`island_arg`] never answers this.
    Array(Vec<IslandArg>),
}

/// The island form of operand `v`, or `None` when it has none (the call then counts). Exactly the
/// values [`island_operand`] accepts.
pub fn island_arg(v: &Value) -> Option<IslandArg> {
    use crate::runtime::host_ref::HostKind;
    Some(match v {
        Value::Int(i) => IslandArg::Int(*i),
        Value::Long(l) => IslandArg::Long(*l),
        Value::Float(f) => IslandArg::Double(*f),
        Value::Ref(None) => IslandArg::Null,
        Value::Host(h) if h.kind() == HostKind::IslandObject => IslandArg::Slot(island_slot(v)?),
        Value::Host(h) if h.kind() == HostKind::Aabb => {
            IslandArg::Aabb(crate::runtime::voxel_shape::aabb_bounds(h.key())?)
        }
        Value::Host(h) if h.kind() == HostKind::BooleanOp => {
            crate::runtime::voxel_shape::BooleanOpKind::from_name(h.key())?;
            IslandArg::Constant(format!("{BOOLEAN_OP}|{}", h.key()))
        }
        Value::Ref(Some(marker)) if island_operand(v) => {
            let rest = marker.strip_prefix("enum/")?;
            let (owner, name) = rest.rsplit_once('/')?;
            IslandArg::Constant(format!("{owner}|{name}"))
        }
        _ => return None,
    })
}

/// The slot of island object `v`.
pub fn island_slot(v: &Value) -> Option<i32> {
    match v {
        Value::Host(h) if h.kind() == crate::runtime::host_ref::HostKind::IslandObject => h
            .key()
            .rsplit_once('|')?
            .1
            .parse()
            .ok()
            .filter(|slot: &i32| *slot >= 0),
        _ => None,
    }
}

/// The host handle for the island object in `slot`, of host family `family` (`vs`, `v3`, `dvs`,
/// `op`, `dl`, `list` or `obj`: `IslandCalls.family`, which decides what `instanceof` may answer;
/// [`island_declared_types`]).
pub fn island_object(family: &str, slot: i32) -> Value {
    Value::Host(crate::runtime::host_ref::HostRef::new(
        crate::runtime::host_ref::HostKind::IslandObject,
        format!("{family}|{slot}"),
    ))
}

/// A host `AABB` with exactly the six fields an island `AABB` (of the exact class) holds. The
/// fields are kept bit for bit, not re-normalised: they are what the island's own constructor
/// left (with any Mixin on `AABB` applied), and the host's `AABB` answers read them as they are.
pub fn island_aabb(fields: [f64; 6]) -> Value {
    let key = fields.map(|d| format!("{:016x}", d.to_bits())).join(",");
    Value::Host(crate::runtime::host_ref::HostRef::new(
        crate::runtime::host_ref::HostKind::Aabb,
        key,
    ))
}

/// The host value of vanilla constant `owner.NAME` an island call returned (`IslandCalls`
/// returns only the names it checked by identity against the island's own constants), or `None`
/// for anything else (the call then counts).
pub fn island_constant(owner: &str, name: &str) -> Option<Value> {
    if owner == BOOLEAN_OP {
        crate::runtime::voxel_shape::BooleanOpKind::from_name(name)?;
        return Some(Value::Host(crate::runtime::host_ref::HostRef::new(
            crate::runtime::host_ref::HostKind::BooleanOp,
            name.to_owned(),
        )));
    }
    let marker = Value::Ref(Some(format!("enum/{owner}/{name}")));
    (name.chars().all(|c| c.is_ascii_uppercase() || c == '_') && island_operand(&marker))
        .then_some(marker)
}

/// The owner an island call names for shape call `m` (`Block`'s helpers through a vanilla
/// subclass are `Block`'s: [`island_entry`]).
pub fn island_call_owner(m: &MethodRef) -> &str {
    if block_helper_owner(m) {
        BLOCK
    } else {
        m.owner.as_str()
    }
}

/// The island entry a shape call names: `Block`'s helpers through a vanilla subclass resolve to
/// `Block` (the island's slice declares them there); every other call names its own owner.
pub(crate) fn island_entry(m: &MethodRef) -> String {
    format!("{}.{}{}", island_call_owner(m), m.name, m.descriptor)
}

impl<H: Host> Runtime<'_, H> {
    /// I2: the one decision for a shape call `m` with `receiver` and `args`, taken at every site
    /// that answers one (`HostSession::dispatch`, the bridge's `shape_answer_open` /
    /// `shape_boxes`, the runtime's `invoke_host_static` / `host_static_field` /
    /// `invoke_host_instance` through [`Self::host_shape_call_blocked`]):
    ///
    /// * a call with an island object among its operands is [`ShapeRoute::Island`] when the
    ///   island may answer it (below), else [`ShapeRoute::Count`]: an island object never meets a
    ///   host model;
    /// * a shape call P9's gate leaves open is [`ShapeRoute::Model`];
    /// * a blocked shape call is [`ShapeRoute::Island`] only when the island reported `OPEN` (or
    ///   `PARTIAL`), the call's entry ([`island_entry`]) is one the per-entry rule opened, no
    ///   selected Mixin on a class between a `Block` helper's symbolic owner and `Block` may touch
    ///   the helpers (the island holds only `Block`'s slice), and every operand is an
    ///   [`island_operand`]; otherwise [`ShapeRoute::Count`]. The per-entry rule has already
    ///   checked every Mixin the island weaves into what the entry can reach (which is how "every
    ///   class the gate consults is an island class" is decided, member by member).
    ///
    /// The varargs `Shapes.or`'s array is no operand by itself. The bridge, which can read it,
    /// asks with the array's elements in its place (`island::State::island_union`), so one
    /// element the island cannot take counts the call.
    ///
    /// Island failures (an edge, a slice stub, a link error) count at the bridge; nothing here
    /// ever falls back to the model for a blocked call. Callers without the bridge treat
    /// [`ShapeRoute::Island`] as [`ShapeRoute::Count`].
    pub(crate) fn shape_route(
        &self,
        m: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> ShapeRoute {
        let operands = || receiver.into_iter().chain(args);
        let island_operands = operands().any(is_island_object);
        let shape = is_shape_call(m);
        if !shape {
            return if island_operands {
                ShapeRoute::Count
            } else {
                ShapeRoute::Model
            };
        }
        if !island_operands && !self.shape_answer_blocked(m) {
            return ShapeRoute::Model;
        }
        let Some(island) = self.host.island_report() else {
            return ShapeRoute::Count;
        };
        let chain_touched = block_helper_owner(m) && {
            let chain = chain_to_block(&m.owner);
            let below_block: Vec<&str> = chain.iter().copied().filter(|c| *c != BLOCK).collect();
            self.any_mixin_touching(&below_block, BLOCK_HELPERS)
        };
        if island.answers()
            && !chain_touched
            && island.open_entries.contains(&island_entry(m))
            && operands().all(island_operand)
        {
            ShapeRoute::Island
        } else {
            ShapeRoute::Count
        }
    }
}

/// The declared types of an island object ([`crate::runtime::host_ref::ClassRule::Unknown`]): its key is
/// `<family>|<slot>`, the family the type the bridge proved it is when it took it out of the
/// island (the island class's nearest vanilla type a mod can name). `getClass()` on one is
/// counted (its real class may be a mod's, lithium's `VoxelShapeSimpleCube`); `instanceof` is
/// answered for the declared type's supertypes and counted where it cannot be proven.
pub(crate) fn island_declared_types(key: &str) -> &'static [&'static str] {
    match key.split('|').next().unwrap_or("") {
        "vs" => &[
            "net/minecraft/world/phys/shapes/VoxelShape",
            "java/lang/Object",
        ],
        "v3" => &["net/minecraft/world/phys/Vec3", "java/lang/Object"],
        "dvs" => &[
            "net/minecraft/world/phys/shapes/DiscreteVoxelShape",
            "java/lang/Object",
        ],
        "dl" => &[
            "it/unimi/dsi/fastutil/doubles/DoubleList",
            "java/util/List",
            "java/lang/Object",
        ],
        "list" => &["java/util/List", "java/lang/Object"],
        "op" => &[
            "net/minecraft/world/phys/shapes/BooleanOp",
            "java/lang/Object",
        ],
        _ => &["java/lang/Object"],
    }
}

/// An island object's methods: no host model answers for one. `equals` is answered only for the
/// same object (an island class may override it); `toString` and `hashCode` are counted.
pub(crate) const ISLAND_OBJECT_METHODS: crate::runtime::host_ref::Methods = crate::runtime::host_ref::Methods {
    to_string: |_, _| Ok(None),
    hash_code: |_, _| Ok(None),
    equals: |handle, other, _| {
        Ok(match other {
            Value::Host(other) if other == handle => Some(true),
            _ => None,
        })
    },
    instance_of: crate::runtime::host_ref::instance_of_class,
    crosses_jars: |_, _| true,
    compare_to: None,
};

#[cfg(test)]
mod tests {
    //! The gate through `HostSession::dispatch` (what the HotSpot bridge calls): a pack jar whose
    //! config selects one Mixin, compiled with javac against annotation stubs. The stubs keep
    //! sponge-mixin 0.8.7's retention (`@Mixin` CLASS, member annotations RUNTIME): the parser
    //! reads member annotations from `RuntimeVisibleAnnotations` only. Skipped without a JDK,
    //! like the crate's other javac fixtures.
    use crate::runtime::hotspot_api::{Access, HostSession, Routes};
    use crate::runtime::{MethodRef, NativeJar, StdHost, Value, voxel_shape_view};
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::Arc;

    const STUBS: &[(&str, &str)] = &[
        (
            "net/minecraft/world/phys/shapes/VoxelShape.java",
            "package net.minecraft.world.phys.shapes; public abstract class VoxelShape { }",
        ),
        (
            "net/minecraft/world/phys/shapes/Shapes.java",
            "package net.minecraft.world.phys.shapes; public final class Shapes { public static VoxelShape box(double a, double b, double c, double d, double e, double f) { return null; } }",
        ),
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Overwrite { }",
        ),
        (
            "org/spongepowered/asm/mixin/Mutable.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Mutable { }",
        ),
        (
            "org/spongepowered/asm/mixin/gen/Accessor.java",
            "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Accessor { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Inject { String[] method(); At[] at(); }",
        ),
    ];

    fn javac() -> Option<PathBuf> {
        let javac = std::env::var_os("JAVA_HOME")
            .map(|home| PathBuf::from(home).join("bin/javac"))
            .filter(|path| path.exists())
            .unwrap_or_else(|| PathBuf::from("javac"));
        std::process::Command::new(&javac)
            .arg("-version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|_| javac)
    }

    /// A jar holding mixin `demo.mx.<name>` (from `source`) and a config naming it; the config is
    /// selected (listed in `fabric.mod.json`) when `selected`.
    fn mixin_jar_with(tag: &str, name: &str, source: &str, selected: bool) -> Option<NativeJar> {
        let config = format!(r#"{{"package":"demo.mx","mixins":["{name}"]}}"#);
        mixin_jar_config(tag, name, source, selected.then_some(config.as_str()))
    }

    /// [`mixin_jar_with`] with this config document, or no config when `None`.
    fn mixin_jar_config(
        tag: &str,
        name: &str,
        source: &str,
        config: Option<&str>,
    ) -> Option<NativeJar> {
        let selected = config.is_some();
        let javac = javac()?;
        let root =
            std::env::temp_dir().join(format!("hnj-shape-gate-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut paths = Vec::new();
        for (relative, body) in STUBS
            .iter()
            .copied()
            .chain([(format!("demo/mx/{name}.java").as_str(), source)])
        {
            let path = root.join("src").join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, body).unwrap();
            paths.push(path);
        }
        let classes = root.join("classes");
        let status = std::process::Command::new(javac)
            .args(["--release", "17", "-nowarn", "-d"])
            .arg(&classes)
            .args(&paths)
            .status()
            .unwrap();
        assert!(status.success(), "javac failed for {tag}");
        // Every class the source declares (a helper class beside the Mixin, say).
        let mut compiled: Vec<(String, Vec<u8>)> = std::fs::read_dir(classes.join("demo/mx"))
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let file = path.file_name().unwrap().to_str().unwrap().to_owned();
                (format!("demo/mx/{file}"), std::fs::read(&path).unwrap())
            })
            .collect();
        compiled.sort();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let config = config.unwrap_or_default().to_owned();
        let fabric_mod: &[u8] = if selected {
            br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#
        } else {
            br#"{"schemaVersion":1,"id":"demo","version":"1.0"}"#
        };
        for (entry, body) in compiled.into_iter().chain([
            ("demo.mixins.json".to_owned(), config.into_bytes()),
            ("fabric.mod.json".to_owned(), fabric_mod.to_vec()),
        ]) {
            zip.start_file(entry, opts).unwrap();
            zip.write_all(&body).unwrap();
        }
        let jar = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        Some(jar)
    }

    fn mixin_jar(tag: &str, name: &str, source: &str) -> Option<NativeJar> {
        mixin_jar_with(tag, name, source, true)
    }

    fn shape_call(owner: &str, name: &str, descriptor: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        }
    }

    const SHAPES: &str = "net/minecraft/world/phys/shapes/Shapes";
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    const BASE_ENTITY: &str = "net/minecraft/world/level/block/BaseEntityBlock";
    const BOX: &str = "(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;";
    const PIXEL_BOX: [f64; 6] = [0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375];

    /// What one session gives under `jar`: for each of `Shapes.box`, `Block.box`,
    /// `BaseEntityBlock.box`, `Block.cube(D)` and `Block.column(DDD)` (each a pixel box), whether
    /// it was answered with a host shape (`true`) or counted (`false`); and whether the host's
    /// older block-shape answers are blocked for a plain `Block` ([`Runtime::block_shape_query_blocked`]).
    ///
    /// It also checks, on every jar, the two answers outside the call list that follow the
    /// geometry rule (`Shapes.box`'s answer): the bridge's varargs `Shapes.or` hook
    /// (`HostContext::shape_answer_open`, review P1-2) and the `dispatch` backstop (review
    /// P1-3: `Objects.requireNonNull` handing back a host `Shapes.block()` is counted while the
    /// rule is closed, and answered unchanged while it is open).
    fn answered(jar: NativeJar) -> ([bool; 5], bool) {
        answered_in(jar, StdHost::new())
    }

    fn answered_in(jar: NativeJar, host: StdHost) -> ([bool; 5], bool) {
        let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let calls: [(&str, &str, &str, Vec<f64>, [f64; 6]); 5] = [
            (
                SHAPES,
                "box",
                BOX,
                vec![1.0, 0.0, 1.0, 15.0, 14.0, 15.0]
                    .into_iter()
                    .map(|v| v / 16.0)
                    .collect(),
                PIXEL_BOX,
            ),
            (
                BLOCK,
                "box",
                BOX,
                vec![1.0, 0.0, 1.0, 15.0, 14.0, 15.0],
                PIXEL_BOX,
            ),
            (
                BASE_ENTITY,
                "box",
                BOX,
                vec![1.0, 0.0, 1.0, 15.0, 14.0, 15.0],
                PIXEL_BOX,
            ),
            // 26.3: `cube(14)` → `cube(14, 14, 14)` → `column(14, 14, 1, 15)` → `box(1, 1, 1, 15, 15, 15)`.
            (
                BLOCK,
                "cube",
                "(D)Lnet/minecraft/world/phys/shapes/VoxelShape;",
                vec![14.0],
                [0.0625, 0.0625, 0.0625, 0.9375, 0.9375, 0.9375],
            ),
            // `column(14, 0, 14)` → `column(14, 14, 0, 14)` → `box(1, 0, 1, 15, 14, 15)`.
            (
                BLOCK,
                "column",
                "(DDD)Lnet/minecraft/world/phys/shapes/VoxelShape;",
                vec![14.0, 0.0, 14.0],
                PIXEL_BOX,
            ),
        ];
        let answers = calls.map(|(owner, name, descriptor, args, want)| {
            let args: Vec<Value> = args.into_iter().map(Value::Float).collect();
            let before = ctx.host_for_test().unknown_host_call_count();
            let answer = ctx.call_member(
                Access::Static,
                shape_call(owner, name, descriptor),
                None,
                &args,
            );
            let counted = ctx.host_for_test().unknown_host_call_count() > before;
            match answer {
                Ok(value) if !counted => {
                    let (class, boxes, _) =
                        voxel_shape_view(ctx.host_for_test(), &value).expect("a host shape");
                    assert_eq!(class, "ArrayVoxelShape", "{owner}.{name}");
                    assert_eq!(boxes, vec![want], "{owner}.{name}");
                    true
                }
                _ => {
                    assert!(counted, "{owner}.{name}: not answered and not counted");
                    false
                }
            }
        });
        let geometry_open = answers[0];
        let or_array = shape_call(
            SHAPES,
            "or",
            "(Lnet/minecraft/world/phys/shapes/VoxelShape;[Lnet/minecraft/world/phys/shapes/VoxelShape;)Lnet/minecraft/world/phys/shapes/VoxelShape;",
        );
        assert_eq!(
            ctx.shape_answer_open(&or_array),
            geometry_open,
            "varargs or"
        );
        let block = crate::runtime::voxel_shape::block_shape();
        let before = ctx.host_for_test().unknown_host_call_count();
        let passed = ctx.call_member(
            Access::Static,
            shape_call(
                "java/util/Objects",
                "requireNonNull",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
            ),
            None,
            std::slice::from_ref(&block),
        );
        let counted = ctx.host_for_test().unknown_host_call_count() > before;
        if geometry_open {
            assert!(!counted, "backstop counted while the geometry rule is open");
            assert_eq!(
                passed.unwrap(),
                block,
                "requireNonNull hands the shape back"
            );
        } else {
            assert!(
                counted,
                "backstop let a host shape out while the rule is closed"
            );
        }
        let query = ctx.runtime_for_test().block_shape_query_blocked(&[BLOCK]);
        (answers, query)
    }

    fn empty_jar() -> NativeJar {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"demo","version":"1.0"}"#)
            .unwrap();
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    const T: bool = true;
    const F: bool = false;

    /// Every case but the first needs javac. Without one the test prints the marker below and
    /// returns after the no-Mixin case; the gates grep for it, because such a run proves nothing
    /// about Mixins.
    #[test]
    fn w1220_shape_answers_follow_the_selected_mixins() {
        // No Mixin: everything answered, `BaseEntityBlock.box` resolving to `Block.box`.
        assert_eq!(answered(empty_jar()), ([T, T, T, T, T], F));
        let cases: &[(&str, &str, &str, ([bool; 5], bool))] = &[
            // lithium's shape: a handler on `Shapes.create` counts every shape answer.
            (
                "shapes-inject",
                "ShapesHook",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([F, F, F, F, F], T),
            ),
            // An accessor-only interface on VoxelShape changes no member: still answered.
            (
                "voxel-accessor",
                "VoxelAccess",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.VoxelShape\") public interface VoxelAccess {
  @Accessor(\"shape\") Object getShape(); }",
                ([T, T, T, T, T], F),
            ),
            // A setter accessor on Shapes (no `@Mutable` needed to fail: that alone would) writes
            // what later answers read: every answer counted.
            (
                "shapes-setter",
                "ShapesSetter",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public interface ShapesSetter {
  @Accessor(\"BLOCK\") static void setBlock(net.minecraft.world.phys.shapes.VoxelShape shape) { throw new AssertionError(); } }",
                ([F, F, F, F, F], T),
            ),
            // A handler on `Direction$Axis` (`choose`, review P2-1) closes the geometry rule.
            (
                "axis-inject",
                "AxisHook",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.core.Direction$Axis\") public abstract class AxisHook {
  @Inject(method = \"choose(III)I\", at = @At(\"HEAD\")) private void head(Object ci) {} }",
                ([F, F, F, F, F], T),
            ),
            // A handler on `Util.pauseInIde` (review P2-1) closes it too.
            (
                "util-pause",
                "UtilHook",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilHook {
  @Inject(method = \"pauseInIde\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([F, F, F, F, F], T),
            ),
            // So does one on `Util.make`, which `Shapes.<clinit>` builds `BLOCK` with.
            (
                "util-make",
                "UtilMake",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilMake {
  @Inject(method = \"make(Ljava/util/function/Supplier;)Ljava/lang/Object;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([F, F, F, F, F], T),
            ),
            // One on another `Util` member does not.
            (
                "util-other",
                "UtilOther",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilOther {
  @Inject(method = \"getMillis\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([T, T, T, T, T], F),
            ),
            // A handler on another Block method cannot change the static helpers.
            (
                "block-other",
                "BlockUse",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockUse {
  @Inject(method = \"playerWillDestroy\", at = @At(\"HEAD\")) private void head(Object ci) {} }",
                ([T, T, T, T, T], F),
            ),
            // A handler selecting `box` on Block counts Block's helpers, not `Shapes.box`: `cube`
            // and `column` call `box` (review P1-1).
            (
                "block-box",
                "BlockBox",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockBox {
  @Inject(method = \"box\", at = @At(\"RETURN\")) private static void ret(Object ci) {} }",
                ([T, F, F, F, F], F),
            ),
            // A wildcard selector may select anything (review P2-2): helpers and queries counted.
            (
                "block-wildcard",
                "BlockAll",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockAll {
  @Inject(method = \"*\", at = @At(\"RETURN\")) private static void ret(Object ci) {} }",
                ([T, F, F, F, F], T),
            ),
            // So may a regex selector, whose text need not contain the name.
            (
                "block-regex",
                "BlockRegex",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockRegex {
  @Inject(method = \"/^b.x$/\", at = @At(\"RETURN\")) private static void ret(Object ci) {} }",
                ([T, F, F, F, F], T),
            ),
            // A static `box` added to BaseEntityBlock takes over `BaseEntityBlock.box` resolution.
            (
                "subclass-static",
                "BaseBox",
                "package demo.mx; import org.spongepowered.asm.mixin.*;
@Mixin(targets = \"net.minecraft.world.level.block.BaseEntityBlock\") public abstract class BaseBox {
  public static net.minecraft.world.phys.shapes.VoxelShape box(double a, double b, double c, double d, double e, double f) { return null; } }",
                ([T, T, F, T, T], F),
            ),
            // A wrapper around `getShape` in `BlockStateBase` (Kiwi's `customization.BlockStateMixin`
            // shape, review P1-3) blocks the older block-shape answers, not the geometry.
            (
                "state-wrap",
                "StateWrap",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$BlockStateBase\") public abstract class StateWrap {
  @Inject(method = \"getShape(Lnet/minecraft/world/level/BlockGetter;Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"RETURN\")) private void ret(Object ci) {} }",
                ([T, T, T, T, T], T),
            ),
            // One on `BlockBehaviour.getCollisionShape` (on the chain from `Block`) does as well.
            (
                "behaviour-collision",
                "BehaviourHook",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour\") public abstract class BehaviourHook {
  @Inject(method = \"getCollisionShape\", at = @At(\"RETURN\")) private void ret(Object ci) {} }",
                ([T, T, T, T, T], T),
            ),
        ];
        for (tag, name, source, want) in cases {
            let Some(jar) = mixin_jar(tag, name, source) else {
                // Gates grep for this line: a run without javac proves nothing.
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            assert_eq!(answered(jar), *want, "{tag}");
        }
    }

    /// The real launch links every mod (review P2-3): the primary jar is a stub, and linked
    /// Mixins are kept only when their config is selected and their initializer runs, the rest
    /// of the selected ones going to the unrunnable list. A selected linked Mixin with an
    /// initializer Decaf cannot run (a superclass other than `Object` and an instance field its
    /// constructor writes) still closes the gate; an unselected config leaves it open.
    #[test]
    fn w1220_linked_shape_mixins_follow_the_selection() {
        const UNRUNNABLE: &str = "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
class HookBase { }
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook extends HookBase {
  private int seen = 1;
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }";
        for (selected, want) in [(true, ([F, F, F, F, F], T)), (false, ([T, T, T, T, T], F))] {
            let tag = if selected { "linked-on" } else { "linked-off" };
            let Some(linked) = mixin_jar_with(tag, "ShapesHook", UNRUNNABLE, selected) else {
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            let mut host = StdHost::new();
            host.link_jar("demo", &linked).unwrap();
            let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));
            if selected {
                // The case is the one the review asked for: left out of `mixins_targeting`
                // and kept only on the unrunnable list.
                let ctx = session.enter();
                let rt = ctx.runtime_for_test();
                assert!(rt.mixins_targeting(SHAPES).is_empty(), "{tag}: runnable");
                assert_eq!(rt.selected_mixins_targeting(SHAPES).len(), 1, "{tag}");
            }
            drop(session);
            let mut host = StdHost::new();
            host.link_jar("demo", &linked).unwrap();
            assert_eq!(answered_in(empty_jar(), host), want, "{tag}");
        }
    }

    /// Bytecode the runtime runs itself (a jar method the host invokes) reaches the shape models
    /// through the host-call funnels, never through `HostSession::dispatch`: they ask the same
    /// gate. `Caller.call()` is `Shapes.box` of a pixel box, run by the interpreter.
    #[test]
    fn w1220_interpreted_shape_calls_ask_the_gate() {
        const CALLER: &str = "class Caller { static Object call() { return net.minecraft.world.phys.shapes.Shapes.box(0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375); } }";
        let hook = format!(
            "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {{
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {{}} }}
{CALLER}"
        );
        let plain = format!("package demo.mx; public final class Plain {{ }}\n{CALLER}");
        for (tag, name, source, open) in [
            ("funnel-closed", "ShapesHook", hook.as_str(), false),
            ("funnel-open", "Plain", plain.as_str(), true),
        ] {
            // The open jar lists no config at all.
            let Some(jar) = mixin_jar_with(tag, name, source, !open) else {
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            let mut host = StdHost::new();
            let before = host.unknown_host_call_count();
            let answer = jar.invoke_method(
                "demo/mx/Caller",
                "call",
                "()Ljava/lang/Object;",
                None,
                &mut host,
            );
            let counted = host.unknown_host_call_count() > before;
            assert_eq!(counted, !open, "{tag}: {answer:?}");
            if open {
                let (_, boxes, _) =
                    voxel_shape_view(&host, &answer.unwrap()).expect("a host shape");
                assert_eq!(boxes, vec![PIXEL_BOX], "{tag}");
            }
        }
    }
    const SHAPES_HOOK: &str = "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }";

    fn island_report(status: crate::runtime::IslandStatus, entries: &[&str]) -> crate::runtime::IslandReport {
        crate::runtime::IslandReport {
            status,
            key: "test-key".into(),
            classes: [SHAPES.to_owned()].into_iter().collect(),
            open_entries: entries.iter().map(|e| (*e).to_owned()).collect(),
        }
    }

    /// I2: `shape_route` takes the island only when the island reported OPEN or PARTIAL, the
    /// call's entry is open and every operand converts; everything else that P9's gate blocks
    /// counts, never falls back to the model. An island object never meets a host model, and
    /// outside the bridge (the interpreter, `dispatch`) an Island route counts.
    #[test]
    fn i2_shape_route_takes_the_island_only_when_open() {
        use crate::runtime::ShapeRoute::{Count, Island, Model};
        use crate::runtime::{IslandStatus, island_object};
        let box_call = shape_call(SHAPES, "box", BOX);
        let box_entry = format!("{SHAPES}.box{BOX}");
        let args: Vec<Value> = PIXEL_BOX.iter().copied().map(Value::Float).collect();
        let move_call = shape_call(
            "net/minecraft/world/phys/shapes/VoxelShape",
            "move",
            "(DDD)Lnet/minecraft/world/phys/shapes/VoxelShape;",
        );
        let pass = shape_call(
            "java/util/Objects",
            "requireNonNull",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
        );
        let island_shape = island_object("vs", 0);
        let zeros = [Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)];

        // No Mixin: the model answers, report or not; an island object counts anywhere.
        for report in [None, Some(island_report(IslandStatus::Open, &[&box_entry]))] {
            let mut host = StdHost::new();
            if let Some(report) = report {
                assert!(host.set_island_report(report.clone()));
                assert!(
                    !host.set_island_report(report),
                    "a second report is refused"
                );
            }
            let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));
            let ctx = session.enter();
            assert_eq!(ctx.shape_route(&box_call, None, &args), Model);
            assert_eq!(
                ctx.shape_route(&pass, None, std::slice::from_ref(&island_shape)),
                Count,
                "an island object on a non-shape call"
            );
        }

        let cases = [
            ("none", None, Count),
            (
                "closed",
                Some(island_report(IslandStatus::Closed, &[&box_entry])),
                Count,
            ),
            (
                "entry-shut",
                Some(island_report(IslandStatus::Open, &[])),
                Count,
            ),
            (
                "open",
                Some(island_report(IslandStatus::Open, &[&box_entry])),
                Island,
            ),
            (
                "partial",
                Some(island_report(IslandStatus::Partial, &[&box_entry])),
                Island,
            ),
        ];
        for (tag, report, want) in cases {
            let Some(jar) = mixin_jar(&format!("route-{tag}"), "ShapesHook", SHAPES_HOOK) else {
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            let mut host = StdHost::new();
            if let Some(report) = report {
                assert!(host.set_island_report(report));
            }
            let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
            let mut ctx = session.enter();
            assert_eq!(ctx.shape_route(&box_call, None, &args), want, "{tag}");
            // A host shape is no island operand: the call counts even where the entry is open.
            let host_shape = crate::runtime::voxel_shape::block_shape();
            assert_eq!(
                ctx.shape_route(&move_call, Some(&host_shape), &zeros),
                Count,
                "{tag}: host shape"
            );
            // An island receiver needs its own entry to be open.
            assert_eq!(
                ctx.shape_route(&move_call, Some(&island_shape), &zeros),
                Count,
                "{tag}: island receiver, entry shut"
            );
            // Through `dispatch` (any caller but the bridge's island door) every route but
            // Model counts: nothing falls back to the model.
            let before = ctx.host_for_test().unknown_host_call_count();
            let answer = ctx.call_member(Access::Static, box_call.clone(), None, &args);
            assert!(
                ctx.host_for_test().unknown_host_call_count() > before,
                "{tag}: dispatch answered {answer:?}"
            );
        }

        // OPEN with `VoxelShape.move` open: the island receiver goes to the island, a string
        // operand or a host shape operand does not.
        let move_entry = format!(
            "{}.{}{}",
            move_call.owner, move_call.name, move_call.descriptor
        );
        let Some(jar) = mixin_jar("route-move", "ShapesHook", SHAPES_HOOK) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new();
        assert!(host.set_island_report(island_report(IslandStatus::Open, &[&move_entry])));
        let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
        let ctx = session.enter();
        assert_eq!(
            ctx.shape_route(&move_call, Some(&island_shape), &zeros),
            Island
        );
        let text = [
            Value::Ref(Some("text".into())),
            Value::Float(0.0),
            Value::Float(0.0),
        ];
        assert_eq!(
            ctx.shape_route(&move_call, Some(&island_shape), &text),
            Count
        );
        // A host shape is no island operand: with the entry open it still counts (the island
        // cannot take a host `VoxelShape`, and the model must not answer a blocked call).
        let host_shape = crate::runtime::voxel_shape::block_shape();
        assert_eq!(
            ctx.shape_route(&move_call, Some(&host_shape), &zeros),
            Count,
            "host shape receiver, entry open"
        );
        drop(session);

        // The varargs join, asked with its array's elements in the array's place: an island
        // route for island shapes and nulls, counted for one element of any other kind (a host
        // shape, a mod's object) or for the array itself.
        let union = shape_call(
            "net/minecraft/world/phys/shapes/Shapes",
            "or",
            crate::runtime::voxel_shape::OR_ARRAY_DESC,
        );
        let union_entry = format!("{}.{}{}", union.owner, union.name, union.descriptor);
        for open in [true, false] {
            let Some(jar) = mixin_jar("route-union", "ShapesHook", SHAPES_HOOK) else {
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            let entries: &[&str] = if open {
                &[&union_entry]
            } else {
                &[&move_entry]
            };
            let mut host = StdHost::new();
            assert!(host.set_island_report(island_report(IslandStatus::Open, entries)));
            let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
            let ctx = session.enter();
            let null = Value::Ref(None);
            let mod_shape = Value::Ref(Some("jar/demo/MyShape#1".into()));
            let shape = &island_shape;
            for (operands, want) in [
                (vec![shape.clone()], Island),
                (vec![shape.clone(), shape.clone(), null.clone()], Island),
                (
                    vec![shape.clone(), shape.clone(), host_shape.clone()],
                    Count,
                ),
                (vec![shape.clone(), mod_shape.clone(), shape.clone()], Count),
                (vec![host_shape.clone(), shape.clone()], Count),
            ] {
                assert_eq!(
                    ctx.shape_route(&union, None, &operands),
                    if open { want } else { Count },
                    "open {open}: {operands:?}"
                );
            }
        }

        // An Island route that reaches `dispatch` (any caller but the bridge's door) counts even
        // where the model's answer is no shape, which the P9 backstop on host `VoxelShape`
        // answers would not catch: `BooleanOp.apply` on a host constant, its entry open.
        const BOOLEAN_OP: &str = super::BOOLEAN_OP;
        let apply = shape_call(BOOLEAN_OP, "apply", "(ZZ)Z");
        let apply_entry = format!("{BOOLEAN_OP}.apply(ZZ)Z");
        let Some(jar) = mixin_jar("route-apply", "ShapesHook", SHAPES_HOOK) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new();
        assert!(host.set_island_report(island_report(IslandStatus::Open, &[&apply_entry])));
        let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
        let mut ctx = session.enter();
        let or = Value::Host(crate::runtime::host_ref::HostRef::new(
            crate::runtime::host_ref::HostKind::BooleanOp,
            "OR".to_owned(),
        ));
        let bits = [Value::Int(1), Value::Int(0)];
        assert_eq!(ctx.shape_route(&apply, Some(&or), &bits), Island);
        let before = ctx.host_for_test().unknown_host_call_count();
        let answer = ctx.call_member(Access::Interface, apply.clone(), Some(&or), &bits);
        assert!(
            ctx.host_for_test().unknown_host_call_count() > before,
            "apply through dispatch answered {answer:?}"
        );
        drop(session);

        // `BaseEntityBlock.box` resolves to `Block.box`: its entry is `Block`'s
        // (`island_call_owner`), so an open `Block.box` entry takes it.
        let block_entry = format!("{BLOCK}.box{BOX}");
        let inherited = shape_call(BASE_ENTITY, "box", BOX);
        let Some(jar) = mixin_jar("route-inherited", "ShapesHook", SHAPES_HOOK) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new();
        assert!(host.set_island_report(island_report(IslandStatus::Open, &[&block_entry])));
        let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
        let ctx = session.enter();
        assert_eq!(
            ctx.shape_route(&inherited, None, &args),
            Island,
            "inherited box"
        );
        drop(session);

        // A Mixin on the block chain below `Block` (a static `box` added to `BaseEntityBlock`)
        // changes which method `BaseEntityBlock.box` runs: the island's `Block.box` is not it,
        // so the call counts even with the entry open.
        let Some(jar) = mixin_jar(
            "route-chain",
            "BaseBox",
            "package demo.mx; import org.spongepowered.asm.mixin.*;
@Mixin(targets = \"net.minecraft.world.level.block.BaseEntityBlock\") public abstract class BaseBox {
  public static net.minecraft.world.phys.shapes.VoxelShape box(double a, double b, double c, double d, double e, double f) { return null; } }",
        ) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new();
        assert!(host.set_island_report(island_report(IslandStatus::Open, &[&block_entry])));
        let mut session = HostSession::new(jar, host, Arc::new(Routes::default()));
        let ctx = session.enter();
        assert_eq!(
            ctx.shape_route(&inherited, None, &args),
            Count,
            "chain Mixin"
        );
    }

    /// I2: the operand and answer conversions the bridge uses (`bridge/island.rs`): exact, and
    /// nothing else converts.
    #[test]
    fn i2_island_values_convert_exactly() {
        use crate::runtime::{
            IslandArg, island_aabb, island_arg, island_constant, island_object, island_slot,
        };
        assert_eq!(
            island_arg(&Value::Float(-0.0)),
            Some(IslandArg::Double(-0.0))
        );
        assert_eq!(island_arg(&Value::Ref(None)), Some(IslandArg::Null));
        assert_eq!(
            island_arg(&island_object("vs", 7)),
            Some(IslandArg::Slot(7))
        );
        assert_eq!(island_slot(&island_object("v3", 3)), Some(3));
        let fields = [0.5, -0.0, f64::NAN, 1.0, 2.0, f64::INFINITY];
        let Some(IslandArg::Aabb(back)) = island_arg(&island_aabb(fields)) else {
            panic!("an island AABB is a host AABB");
        };
        assert_eq!(
            back.map(f64::to_bits),
            fields.map(f64::to_bits),
            "bit for bit"
        );
        let up = island_constant("net/minecraft/core/Direction", "UP").unwrap();
        assert_eq!(
            island_arg(&up),
            Some(IslandArg::Constant(
                "net/minecraft/core/Direction|UP".into()
            ))
        );
        let or = island_constant("net/minecraft/world/phys/shapes/BooleanOp", "OR").unwrap();
        assert_eq!(
            island_arg(&or),
            Some(IslandArg::Constant(
                "net/minecraft/world/phys/shapes/BooleanOp|OR".into()
            ))
        );
        // Not convertible: a host shape, a string, a mod enum, an unknown constant name.
        assert_eq!(island_arg(&crate::runtime::voxel_shape::block_shape()), None);
        assert_eq!(island_arg(&Value::Ref(Some("text".into()))), None);
        assert_eq!(
            island_arg(&Value::Ref(Some("enum/demo/Mode/A".into()))),
            None
        );
        assert_eq!(
            island_constant("net/minecraft/world/phys/shapes/BooleanOp", "XOR"),
            None
        );
        assert_eq!(island_constant("demo/Mode", "A"), None);
    }

    /// M1 (docs/hotspot/mixin.md, "Plugin decisions"): once a launch installs its real Mixin
    /// selection, the runtime index follows it for the mixins it names. A known decline drops a
    /// mixin its config selects (from both lists, on a runtime that had already built its
    /// index); a known apply keeps one its config's gate leaves out (here: listed for the other
    /// side, as a jar-alone plugin session that declines a pack-dependent mixin would); an
    /// unknown decision never removes what the gate keeps and puts what it leaves out on the
    /// selected-only list.
    #[test]
    fn m1_launch_decisions_answer_the_plugin_gate() {
        const HOOK: &str = "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }";
        const NAME: &str = "demo/mx/ShapesHook";
        let decisions = |known: &str, targets: &str| {
            crate::runtime::LaunchMixinDecisions::parse(&[format!("demo.mx.ShapesHook\t{known}\t{targets}")])
                .unwrap()
        };
        let both = |session: &mut HostSession| {
            let ctx = session.enter();
            let rt = ctx.runtime_for_test();
            (
                rt.mixins_targeting(SHAPES).to_vec(),
                rt.selected_mixins_targeting(SHAPES),
            )
        };
        let hook = vec![NAME.to_owned()];
        let none: Vec<String> = Vec::new();
        let common = r#"{"package":"demo.mx","mixins":["ShapesHook"]}"#;
        let client = r#"{"package":"demo.mx","client":["ShapesHook"]}"#;
        let shapes = "net.minecraft.world.phys.shapes.Shapes";
        for (tag, config, launch, base, after) in [
            (
                "m1-declined",
                common,
                decisions("1", ""),
                (&hook, &hook),
                (&none, &none),
            ),
            (
                "m1-applies",
                client,
                decisions("1", shapes),
                (&none, &none),
                (&hook, &hook),
            ),
            (
                "m1-unknown-kept",
                common,
                decisions("0", "-"),
                (&hook, &hook),
                (&hook, &hook),
            ),
            (
                "m1-unknown-left",
                client,
                decisions("0", "-"),
                (&none, &none),
                (&none, &hook),
            ),
        ] {
            let Some(jar) = mixin_jar_config(tag, "ShapesHook", HOOK, Some(config)) else {
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            let mut host = StdHost::new().with_environment_type("SERVER");
            host.link_jar("demo", &jar).unwrap();
            let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));
            let (applied, selected) = both(&mut session);
            assert_eq!((&applied, &selected), base, "{tag}: before");
            // `HostContext::mixin_selection`, the island's question: not known before the launch
            // hands its decisions over, then the same names, uncertain only for an unknown one.
            assert_eq!(session.enter().mixin_selection(SHAPES), None, "{tag}");
            session.follow_launch_mixin_decisions(launch);
            let (applied, selected) = both(&mut session);
            assert_eq!((&applied, &selected), after, "{tag}: after");
            let want: Vec<_> = after
                .1
                .iter()
                .map(|name| crate::runtime::hotspot_api::SelectedMixin {
                    name: name.clone(),
                    certain: !tag.starts_with("m1-unknown"),
                })
                .collect();
            assert_eq!(
                session.enter().mixin_selection(SHAPES),
                Some(want),
                "{tag}: with certainty"
            );
        }
    }

    /// Decisions that name no mixin (no config has a plugin) make the selection known without
    /// changing it: a mixin of a config with no plugin is certain, and the runtime's index is
    /// not built again.
    #[test]
    fn m1_selection_is_known_without_plugins() {
        const HOOK: &str = "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }";
        let Some(jar) = mixin_jar_with("m1-no-plugin", "ShapesHook", HOOK, true) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new().with_environment_type("SERVER");
        host.link_jar("demo", &jar).unwrap();
        let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));
        assert_eq!(session.enter().mixin_selection(SHAPES), None);
        let generation = session.host_mut().launch_mixin_generation();
        session.follow_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
        assert_eq!(session.host_mut().launch_mixin_generation(), generation);
        assert_eq!(
            session.enter().mixin_selection(SHAPES),
            Some(vec![crate::runtime::hotspot_api::SelectedMixin {
                name: "demo/mx/ShapesHook".to_owned(),
                certain: true,
            }])
        );
        assert_eq!(
            session.enter().mixin_selection("demo/Untargeted"),
            Some(Vec::new())
        );
    }
}
