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
//! What is checked, over [`Runtime::proof_mixins_targeting`] (everything real Mixin weaves):
//!
//! * the geometry rule ([`Runtime::shape_geometry_blocked`]): any selected Mixin on a geometry
//!   class of `net/minecraft/world/phys/shapes`, on `AABB` (which `bounds` / `toAabbs` construct)
//!   or on `Direction$Axis` blocks every shape answer, unless it only adds accessor/invoker
//!   members ([`only_adds_accessors`]); so does a Mixin on `Util` that may touch `pauseInIde` or
//!   `make`. `AABB`'s own members ask only about Mixins on `AABB` and `Direction$Axis`;
//! * for `Block`'s static helpers (`box`, `cube`, `column`, reached through `Block` or any vanilla
//!   subclass as the symbolic owner), a selected Mixin on any class from the owner up to `Block`
//!   that may touch any of the three ([`may_touch`]: declares the name, or an annotation string
//!   spells it as a whole identifier or selects by a pattern). `cube` calls `column`, which calls
//!   `box`, so one Mixin on `box` changes all three;
//! * for the host's older `getShape` / `getCollisionShape` answers (review P1-3,
//!   [`Runtime::block_shape_query_blocked`]): the geometry rule, or a selected Mixin on the block's
//!   class chain up to `BlockBehaviour` or on `BlockStateBase` / `BlockState` that may touch
//!   either query;
//! * and a backstop in `HostSession::dispatch`: any host `VoxelShape` an answer hands out while
//!   the geometry rule is closed is counted instead, whichever producer made it.
//!
//! # Mixins compared with vanilla
//!
//! One thing opens the geometry rule for some calls. The shape groups of
//! [`crate::runtime::graph_mixins`]' table pin the Mixins of lithium 0.26.5, CreativeCore 2.14.25 and
//! FerriteCore 9.0.0 on these classes by content, with every class their code runs. Real
//! sponge-mixin wove each subset of them into the real 26.3 classes (FerriteCore's setters count as
//! one, with the deduplication that calls them), and
//! `tests/fixtures/voxel_shapes/ShapeMixinOracle.java` printed the same text for each subset as for
//! vanilla. When every other Mixin on the geometry classes only adds accessors, no config plugin
//! may edit one, and the launch's selection is known for each
//! ([`Runtime::shape_geometry_proven`]), then:
//!
//! * the calls of [`proven_call`] and `Block`'s helpers are answered. `VoxelShape.move` is not one:
//!   lithium adds an offset to a moved shape's offset where vanilla adds it to the coordinate, and
//!   the sums differ in their last bit;
//! * a shape they give is handed out only if it was in the comparison
//!   ([`crate::runtime::voxel_shape::mixin_compared`]): lithium gives a box between two grid points a box
//!   list where vanilla's is empty, and calls a box at infinity empty, and FerriteCore may swap a
//!   side at `-0.0` for `0.0`;
//! * every other producer of a shape, `getShape` included, stays counted, and so does every shape
//!   call of bytecode the runtime runs itself: its shapes never reach that check. A call through
//!   `HostSession::dispatch` runs in a one-instruction frame of the runtime's and does reach it, so
//!   that frame's own call is told apart ([`Runtime::dispatches_shape_call`]);
//! * a shape's runtime class is not known, since lithium's are its own: `instanceof` and casts to
//!   anything but `VoxelShape`'s own types are counted ([`Runtime::shape_classes_replaced`]).
//!
//! An uncertain Mixin of those groups needs no more: the comparison covers the game without it.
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

mod memo;

pub(crate) use memo::ShapeVerdicts;

use crate::runtime::voxel_shape::{BOOLEAN_OP, SHAPES, VOXEL_SHAPE};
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

/// Whether `class` is one of [`SHAPE_GEOMETRY_CLASSES`].
pub(crate) fn is_shape_class(class: &str) -> bool {
    SHAPE_GEOMETRY_CLASSES.contains(&class)
}

/// Whether `m` is a call the shape models answer: a member of a shape geometry class, or one of
/// `Block`'s static shape helpers through `Block` or a vanilla subclass of it.
pub(crate) fn is_shape_call(m: &MethodRef) -> bool {
    is_shape_class(&m.owner) || block_helper_owner(m)
}

/// `m` is `box`/`cube`/`column` returning `VoxelShape` on `Block` or a vanilla subclass (by
/// 26.3's block hierarchy table, `vanilla_block_use_methods`; a class it lacks is not one).
pub(crate) fn block_helper_owner(m: &MethodRef) -> bool {
    BLOCK_HELPERS.contains(&m.name.as_str())
        && m.descriptor.starts_with("(D")
        && m.descriptor.ends_with(SHAPE_RETURN)
        && crate::runtime::vanilla_block_use_methods::extends(&m.owner, BLOCK)
}

/// Whether `m` is a call whose answer was compared with vanilla's under every subset of the pinned
/// shape Mixins (module docs); `Block`'s helpers ([`block_helper_owner`]) were too. A shape call
/// modelled later stays counted under those Mixins until the comparison covers it.
fn proven_call(m: &MethodRef) -> bool {
    // No pinned Mixin is on `BooleanOp`: its constants and `apply` are vanilla's.
    if m.owner == BOOLEAN_OP {
        return true;
    }
    let descriptor = m
        .descriptor
        .replace("net/minecraft/world/phys/shapes/", "")
        .replace("net/minecraft/world/phys/", "")
        .replace("net/minecraft/core/Direction$", "");
    matches!(
        (m.owner.as_str(), m.name.as_str(), descriptor.as_str()),
        (SHAPES, "empty" | "block", "()LVoxelShape;")
            | (SHAPES, "box" | "create", "(DDDDDD)LVoxelShape;")
            | (SHAPES, "create", "(LAABB;)LVoxelShape;")
            | (
                SHAPES,
                "or",
                "(LVoxelShape;LVoxelShape;)LVoxelShape;"
                    | "(LVoxelShape;[LVoxelShape;)LVoxelShape;"
            )
            | (
                SHAPES,
                "join" | "joinUnoptimized",
                "(LVoxelShape;LVoxelShape;LBooleanOp;)LVoxelShape;"
            )
            | (VOXEL_SHAPE, "isEmpty", "()Z")
            | (VOXEL_SHAPE, "bounds", "()LAABB;")
            | (VOXEL_SHAPE, "toAabbs", "()Ljava/util/List;")
            | (VOXEL_SHAPE, "optimize", "()LVoxelShape;")
            | (VOXEL_SHAPE, "min" | "max", "(LAxis;)D")
            | (VOXEL_SHAPE, "toString", "()Ljava/lang/String;")
            | (VOXEL_SHAPE, "equals", "(Ljava/lang/Object;)Z")
            | (VOXEL_SHAPE, "forAllBoxes", "(LShapes$DoubleLineConsumer;)V")
    )
}

/// Whether [`Runtime::shape_call_blocked`] may leave `m` to that comparison.
pub(crate) fn compared_call(m: &MethodRef) -> bool {
    m.owner == AABB || proven_call(m) || block_helper_owner(m)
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

/// Whether a selector or target string may select a member named in `names`: it spells one as a
/// whole identifier (`make`, `Lx/Util;make(...)`, `lambda$make$0`; not `makeExecutor`), or it need
/// not spell what it selects: a `*` wildcard, a `/regex/` (also as `name=/regex/`), a dynamic `@`
/// selector, or a descriptor with no name before it.
fn selects_name(text: &str, names: &[&str]) -> bool {
    let text: String = text.split_whitespace().collect();
    let identifier = |c: char| c.is_alphanumeric() || c == '_';
    let nameless = text.find('(').is_some_and(|at| {
        !text[..at].ends_with(|c: char| identifier(c) || matches!(c, '$' | '>' | '}' | '+'))
    });
    nameless
        || text.contains('*')
        || text.contains("=/")
        || text.starts_with(['/', '@'])
        || text.ends_with('/')
        || text
            .split(|c: char| !identifier(c))
            .any(|word| names.contains(&word))
}

/// Whether any annotation value (recursively) is a string that may select a member named in
/// `names` ([`selects_name`]).
fn selects_any(value: &AnnotationValue, names: &[&str]) -> bool {
    match value {
        AnnotationValue::String(text) => selects_name(text.as_str(), names),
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
    // Clearing launch decisions leaves the game selection pending. An empty local
    // index cannot prove that the launch has no shape Mixins in this interval.
    fn shape_selection_pending(&self) -> bool {
        matches!(
            self.host.as_std_host().map(crate::runtime::StdHost::game_mixins),
            Some(crate::runtime::GameMixins::Pending)
        )
    }

    fn selected_mixin_class(&self, mixin: &str) -> Option<&ClassFile> {
        let internal = mixin.replace('.', "/");
        self.mixin_class(&internal)
    }

    /// Whether any selected Mixin on one of `classes` is more than an accessor interface
    /// ([`only_adds_accessors`]), or the launch selection is incomplete for one of `classes`
    /// (`all_uncertain` or `uncertain_targets`). An unreadable Mixin class counts as more.
    fn any_rewriting_mixin(&self, classes: &[&str]) -> bool {
        if self.shape_selection_pending() {
            return true;
        }
        classes.iter().any(|class| {
            if let Some(sel) = self.mixin_selection(class) {
                !sel.complete
                    || sel.mixins.iter().any(|mixin| {
                        !self
                            .selected_mixin_class(&mixin.name)
                            .is_some_and(only_adds_accessors)
                    })
            } else {
                self.proof_mixins_targeting(class).iter().any(|mixin| {
                    !self
                        .selected_mixin_class(mixin)
                        .is_some_and(only_adds_accessors)
                })
            }
        })
    }

    /// Whether any selected Mixin on one of `classes` may change a member named in `names`
    /// ([`may_touch`]), or the launch selection is incomplete for one of `classes`. An unreadable
    /// Mixin class counts as one that may.
    fn any_mixin_touching(&self, classes: &[&str], names: &[&str]) -> bool {
        classes.iter().any(|class| {
            if let Some(sel) = self.mixin_selection(class) {
                !sel.complete
                    || sel.mixins.iter().any(|mixin| {
                        self.selected_mixin_class(&mixin.name)
                            .is_none_or(|file| may_touch(file, names))
                    })
            } else {
                self.proof_mixins_targeting(class).iter().any(|mixin| {
                    self.selected_mixin_class(mixin)
                        .is_none_or(|file| may_touch(file, names))
                })
            }
        })
    }

    /// Whether the selection of each of `classes` is known, no config plugin may edit one, and
    /// every Mixin on them is an accessor interface or one compared with vanilla (module docs).
    fn only_compared_mixins(&self, classes: &[&str]) -> bool {
        let Some(host) = self.host.as_std_host() else {
            return false;
        };
        classes.iter().all(|class| {
            host.target_unedited(class)
                && self.mixin_selection(class).is_some_and(|sel| {
                    sel.complete
                        && sel.mixins.iter().all(|mixin| {
                            self.selected_mixin_class(&mixin.name)
                                .is_some_and(only_adds_accessors)
                                || host.shape_mixin_proven(class, &mixin.name.replace('.', "/"))
                        })
                })
        })
    }

    /// Whether the geometry rule is closed only by Mixins that were compared with vanilla: the
    /// calls of [`proven_call`] are then answered all the same (module docs). Kept while what it
    /// was proved from is installed (`memo`).
    fn shape_geometry_proven(&self) -> bool {
        self.kept_shape_verdict(memo::Verdict::Proven, Self::prove_shape_geometry_proven)
    }

    fn prove_shape_geometry_proven(&self) -> bool {
        self.only_compared_mixins(SHAPE_GEOMETRY_CLASSES)
            && self.only_compared_mixins(&[DIRECTION_AXIS])
            && self
                .host
                .as_std_host()
                .is_some_and(|host| host.target_unedited(UTIL))
            && !self.any_mixin_touching(&[UTIL], UTIL_CALLEES)
    }

    /// Whether this launch's shapes may be of other classes than 26.3's own, so a host shape's
    /// class must not be claimed (`voxel_shape_instance_of`).
    pub(crate) fn shape_classes_replaced(&self) -> bool {
        self.shape_geometry_blocked()
    }

    /// `HostSession::dispatch`'s backstop: whether the host shape that call `m` answered with must
    /// be counted instead. While the geometry rule is closed only an open shape call may hand one
    /// out, and only one that was in the comparison (module docs).
    pub(crate) fn shape_handout_blocked(&self, m: &MethodRef, shape: &Value) -> bool {
        self.shape_geometry_blocked()
            && !(is_shape_call(m)
                && !self.shape_answer_blocked(m)
                && self
                    .host
                    .as_std_host()
                    .is_some_and(|host| crate::runtime::voxel_shape::mixin_compared(host, shape)))
    }

    /// The geometry rule (module docs): a selected Mixin may rewrite the shape package, `AABB`,
    /// `Direction$Axis` or the `Util` members the modelled bodies call. Every shape value the host
    /// holds came out of this package, so this also decides whether such a value may be handed
    /// out at all ([`crate::runtime::hotspot_api`]'s `dispatch` backstop). Kept while what it was proved
    /// from is installed (`memo`).
    pub(crate) fn shape_geometry_blocked(&self) -> bool {
        self.kept_shape_verdict(memo::Verdict::Blocked, Self::prove_shape_geometry_blocked)
    }

    fn prove_shape_geometry_blocked(&self) -> bool {
        self.any_rewriting_mixin(SHAPE_GEOMETRY_CLASSES)
            || self.any_rewriting_mixin(&[DIRECTION_AXIS])
            || self.any_mixin_touching(&[UTIL], UTIL_CALLEES)
    }

    /// Whether a selected Mixin may make the host's answer for shape call `m` differ from the
    /// real game's (module docs). An unreadable Mixin class counts as one that may.
    ///
    /// Open under a Mixin, `m`'s answer may still be a shape [`Self::shape_handout_blocked`] keeps
    /// back, so whoever asks this also has to ask that.
    pub(crate) fn shape_answer_blocked(&self, m: &MethodRef) -> bool {
        self.shape_call_blocked(m, true)
    }

    /// [`Self::shape_answer_blocked`]; without `compared`, a Mixin that was compared with vanilla
    /// blocks like any other.
    pub(crate) fn shape_call_blocked(&self, m: &MethodRef, compared: bool) -> bool {
        // `AABB`'s own members read and build only `AABB`s (and call `Direction$Axis.choose`):
        // a Mixin on a shape class does not reach them, so only those two classes are asked.
        // The pinned Mixin on `AABB` replaces only `min(Axis)` and `max(Axis)`, both compared.
        if m.owner == AABB {
            let classes = [AABB, DIRECTION_AXIS];
            return self.any_rewriting_mixin(&classes)
                && !(compared && self.only_compared_mixins(&classes));
        }
        let helper = block_helper_owner(m);
        let replaced = self.shape_geometry_blocked();
        if replaced && !(compared && (helper || proven_call(m)) && self.shape_geometry_proven()) {
            return true;
        }
        if !helper {
            return false;
        }
        // `cube` calls `column`, which calls `box` (all `invokestatic Block`): a Mixin on any
        // of the three may change every helper's answer.
        let chain = chain_to_block(&m.owner);
        self.any_mixin_touching(&chain, BLOCK_HELPERS)
            || (replaced
                && !self
                    .host
                    .as_std_host()
                    .is_some_and(|host| chain.iter().all(|class| host.target_unedited(class))))
    }

    /// Whether `r` is the shape call `HostSession::dispatch` is making right now: the one
    /// instruction of its call-site frame. `dispatch` checks what that call answers with
    /// ([`Self::shape_handout_blocked`]). A jar body run meanwhile is deeper, and one run before or
    /// after finds no site.
    pub(crate) fn dispatches_shape_call(&self, r: &MethodRef) -> bool {
        self.mixin_index
            .shape_site
            .as_ref()
            .is_some_and(|(depth, call)| *depth == self.depth && call == r)
    }

    /// The gate for a host call the runtime makes for bytecode it runs itself (a jar block's
    /// `getShape` that `BlockStateBase.getShape` invokes, say), which never passes
    /// `HostSession::dispatch`, and for the call `dispatch` itself makes
    /// ([`Self::dispatches_shape_call`]): a shape call by [`Self::shape_call_blocked`], and an
    /// inherited `BlockBehaviour.getShape` on a jar block (the host answers `Shapes.block()`) by
    /// [`Self::block_shape_query_blocked`]. A runtime with no Mixin classes can skip
    /// the shape checks when there is no pending launch selection.
    pub(crate) fn host_shape_call_blocked(&self, r: &MethodRef, receiver: Option<&Value>) -> bool {
        if !r.owner.starts_with("net/minecraft/")
            || (!self.has_game_member_mixins() && !self.shape_selection_pending())
        {
            return false;
        }
        if is_shape_call(r) {
            // Bytecode run here can turn a shape into a number or a boolean before `dispatch`
            // sees it, so nothing would keep back one that was not in the comparison.
            return self.shape_call_blocked(r, self.dispatches_shape_call(r));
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

    #[test]
    fn pending_shape_selection_stays_closed_until_a_new_selection_is_installed() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, Selection};

        let mut pending = StdHost::with_counted_history();
        pending.install_game_mixins(GameMixins::Pending);
        assert_eq!(answered_in(empty_jar(), pending), ([false; 5], true));

        let create = shape_call(SHAPES, "create", BOX);
        let bounds = shape_call(super::AABB, "getXsize", "()D");
        for decoded in [false, true] {
            let host = StdHost::with_counted_history();
            let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));
            let launch = LaunchMixinDecisions::parse(&[format!("?\t{SHAPES}")]).unwrap();
            let mut selection = Selection::default();
            selection.mark_incomplete(launch.uncertain_targets());
            if decoded {
                selection = Selection::from_bytes(&selection.to_bytes()).unwrap();
            }
            session.follow_launch_mixin_decisions(launch);
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(selection.into()));
            assert!(!session.enter().shape_answer_open(&create));
            assert!(session.enter().shape_answer_open(&bounds));

            session.clear_launch_mixin_decisions();
            session.clear_launch_mixin_decisions();
            for empty_handover in [false, true] {
                if empty_handover {
                    session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
                }
                let ctx = session.enter();
                assert_eq!(ctx.host_for_test().unknown_host_call_count(), 1);
                for call in [&create, &bounds] {
                    assert!(!ctx.shape_answer_open(call));
                    assert!(ctx.runtime_for_test().host_shape_call_blocked(call, None));
                }
            }
            session
                .host_mut()
                .install_game_mixins(GameMixins::Selected(Selection::default().into()));
            assert!(session.enter().shape_answer_open(&create));
            assert!(session.enter().shape_answer_open(&bounds));
        }
    }

    /// Everything the kept geometry verdict was proved from makes it unusable when replaced, even
    /// by something equal, and nothing is kept while the selection is pending. Needs no javac.
    #[test]
    fn a_kept_geometry_verdict_ends_with_what_it_was_proved_from() {
        use crate::runtime::{GameMixins, LaunchMixinDecisions, RunLoader, Selection};
        type Change = fn(&mut HostSession);
        let changes: [(&str, Change); 9] = [
            ("nothing before", |_| {}),
            ("first empty decisions", |s| {
                s.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
            }),
            ("decisions cleared", |s| s.clear_launch_mixin_decisions()),
            ("selection", |s| {
                let selection = Selection::default();
                s.host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
            }),
            ("equal selection", |s| {
                let selection = Selection::default();
                s.host_mut()
                    .install_game_mixins(GameMixins::Selected(selection.into()));
            }),
            ("linked classes", |s| {
                Arc::make_mut(&mut s.host_mut().linked_classes).bump_cache_id();
            }),
            ("mixin index", |s| {
                s.enter().runtime_mut_for_test().mixin_index.cache = Arc::default();
            }),
            ("loader", |s| s.host_mut().run_loader = RunLoader::Fabric),
            ("own loader classes", |s| {
                let own = &mut s.host_mut().own_loader_classes;
                own.insert("net/neoforged/demo/Own".into());
            }),
        ];
        let create = shape_call(SHAPES, "create", BOX);
        let ask = |session: &mut HostSession| {
            let ctx = session.enter();
            let open = ctx.shape_answer_open(&create);
            let proofs = ctx.runtime_for_test().mixin_index.shape_verdicts.proofs();
            (open, proofs)
        };
        let mut session =
            HostSession::new(empty_jar(), StdHost::new(), Arc::new(Routes::default()));
        for (i, (name, change)) in changes.into_iter().enumerate() {
            change(&mut session);
            assert_eq!(ask(&mut session), (true, i + 1), "{name}");
            assert_eq!(ask(&mut session), (true, i + 1), "{name}: kept");
        }

        let host = session.host_mut();
        host.install_game_mixins(GameMixins::Pending);
        assert_eq!(ask(&mut session), (false, 9), "pending");
        assert_eq!(ask(&mut session), (false, 9), "pending again");
        let selection = GameMixins::Selected(Selection::default().into());
        session.host_mut().install_game_mixins(selection);
        assert_eq!(ask(&mut session), (true, 10), "selected after pending");

        // The launch is not sure of a target. No earlier decisions are there to differ from, so
        // the selection stays installed; both verdicts are proved again (blocked, not proven).
        session.follow_launch_mixin_decisions(
            LaunchMixinDecisions::parse(&[format!("?\t{SHAPES}")]).unwrap(),
        );
        assert_eq!(ask(&mut session), (false, 12), "uncertain target");
        assert_eq!(ask(&mut session), (false, 12), "uncertain target: kept");
        // Changed decisions take the selection away until the launch installs another.
        session.follow_launch_mixin_decisions(LaunchMixinDecisions::default());
        assert_eq!(ask(&mut session), (false, 12), "late change: pending");
        let selection = GameMixins::Selected(Selection::default().into());
        session.host_mut().install_game_mixins(selection);
        assert_eq!(ask(&mut session), (true, 13), "late selection");

        // Rebuilding the runtime must discard the old proofs even with the same selection.
        session.collection_point().unwrap();
        assert_eq!(ask(&mut session), (true, 1), "new runtime");
        assert_eq!(ask(&mut session), (true, 1), "new runtime: kept");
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
            // Nor does one whose name only begins with theirs: modernfix's `UtilMixin`.
            (
                "util-make-executor",
                "UtilExecutor",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilExecutor {
  @Inject(method = \"makeExecutor\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([T, T, T, T, T], F),
            ),
            // A lambda inside `make` is part of its body.
            (
                "util-make-lambda",
                "UtilLambda",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilLambda {
  @Inject(method = \"lambda$make$0\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([F, F, F, F, F], T),
            ),
            // A selector with only a descriptor selects by type, whatever the name.
            (
                "util-descriptor",
                "UtilDescriptor",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.util.Util\") public abstract class UtilDescriptor {
  @Inject(method = \"(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                ([F, F, F, F, F], T),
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

    /// A selector counts when it spells the name whole, or need not spell what it selects.
    #[test]
    fn a_selector_matches_whole_names_or_fails_closed() {
        for (text, want) in [
            ("make", true),
            (" make ", true),
            (
                "make(Ljava/util/function/Supplier;)Ljava/lang/Object;",
                true,
            ),
            ("Lnet/minecraft/util/Util;make", true),
            ("net.minecraft.util.Util.make", true),
            ("lambda$make$0", true),
            ("make*", true),
            ("*", true),
            ("m*", true),
            ("/^ma.e$/", true),
            ("name=/^ma.e$/", true),
            ("@MixinSquared:Handler", true),
            ("(Ljava/lang/Object;)V", true),
            ("Lnet/minecraft/util/Util;(Ljava/lang/Object;)V", true),
            ("makeExecutor", false),
            ("makeExecutor(Ljava/lang/String;)Ljava/lang/Object;", false),
            ("Lnet/minecraft/util/Util;makeExecutor(I)V", false),
            ("remake", false),
            ("make_it", false),
            ("<init>(I)V", false),
            ("HEAD", false),
        ] {
            assert_eq!(
                super::selects_name(text, super::UTIL_CALLEES),
                want,
                "{text}"
            );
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
            let want_certain = want.iter().all(|m| m.certain);
            assert_eq!(
                session.enter().mixin_selection(SHAPES),
                Some(crate::runtime::hotspot_api::ClassMixinSelection {
                    mixins: want.clone(),
                    certain: want_certain,
                    complete: true,
                }),
                "{tag}: with certainty"
            );
            let whole = session
                .enter()
                .launch_mixin_selection()
                .expect("installed selection");
            assert_eq!(
                whole.for_class(SHAPES),
                session.enter().mixin_selection(SHAPES).unwrap(),
                "{tag}: whole vs per-class"
            );
        }
    }

    #[test]
    fn primary_selection_respects_declined_and_early_targets() {
        const HOOK: &str = r#"package demo.mx;
            import org.spongepowered.asm.mixin.Mixin;
            class Removed {}
            class Early {}
            class Kept {}
            @Mixin({Removed.class, Early.class, Kept.class}) public class PrimaryHook {}"#;
        let Some(jar) = mixin_jar("m1-primary", "PrimaryHook", HOOK) else {
            return;
        };
        let mut session = HostSession::new(
            jar,
            StdHost::new().with_environment_type("SERVER"),
            Arc::new(Routes::default()),
        );
        for (row, expected) in [
            ("1\t", [None, None, None]),
            (
                "early\tdemo.mx.Early,demo.mx.Kept\tdemo.mx.Early",
                [None, Some(false), Some(true)],
            ),
        ] {
            session.follow_launch_mixin_decisions(
                crate::runtime::LaunchMixinDecisions::parse(&[format!("demo.mx.PrimaryHook\t{row}")])
                    .unwrap(),
            );
            let selection = session.enter().launch_mixin_selection().unwrap();
            let selected = session.enter().selected_game_mixins();
            for (name, want) in ["Removed", "Early", "Kept"].into_iter().zip(expected) {
                let target = format!("demo/mx/{name}");
                let actual = session.enter().mixin_selection(&target).unwrap();
                assert_eq!(actual, selection.for_class(&target));
                assert!(actual.complete);
                assert_eq!(actual.certain, want != Some(false));
                assert_eq!(
                    selected
                        .get("demo/mx/PrimaryHook")
                        .is_some_and(|targets| targets.contains(&target)),
                    want.is_some(),
                    "proof selection disagrees with public selection at {target}"
                );
                assert_eq!(
                    actual
                        .mixins
                        .iter()
                        .map(|m| (m.name.as_str(), m.certain))
                        .collect::<Vec<_>>(),
                    want.map(|certain| ("demo/mx/PrimaryHook", certain))
                        .into_iter()
                        .collect::<Vec<_>>(),
                    "{row:?} at {target}"
                );
            }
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
        assert_eq!(session.enter().launch_mixin_selection(), None);
        let generation = session.host_mut().launch_mixin_generation();
        session.follow_launch_mixin_decisions(crate::runtime::LaunchMixinDecisions::parse(&[]).unwrap());
        assert_eq!(session.host_mut().launch_mixin_generation(), generation);
        assert_eq!(
            session.enter().mixin_selection(SHAPES),
            Some(crate::runtime::hotspot_api::ClassMixinSelection {
                mixins: vec![crate::runtime::hotspot_api::SelectedMixin {
                    name: "demo/mx/ShapesHook".to_owned(),
                    certain: true,
                }],
                certain: true,
                complete: true,
            })
        );
        assert_eq!(
            session.enter().mixin_selection("demo/Untargeted"),
            Some(crate::runtime::hotspot_api::ClassMixinSelection {
                mixins: Vec::new(),
                certain: true,
                complete: true,
            })
        );
    }

    /// P2-2 + P1-1: `mixin_selection` and `launch_mixin_selection` answer alone without Java:
    /// - `*\tglobal` marks every class (including untargeted empty rows) uncertain and incomplete;
    /// - `?\t<target>` marks a target uncertain and incomplete even with zero mixin rows;
    /// - a non-config-listed mixin (companion or late config) named in the handover is returned;
    /// - `clear_launch_mixin_decisions()` returns both queries to `None`.
    #[test]
    fn m1_unified_selection_carries_uncertainty_and_unlisted_mixins() {
        const HOOK: &str = "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }";
        // Jar has NO mixin config (simulating a companion or late-added config).
        let Some(jar) = mixin_jar_config("m1-p2-2-unlisted", "ShapesHook", HOOK, None) else {
            eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
            return;
        };
        let mut host = StdHost::new().with_environment_type("SERVER");
        host.relink_fabric_model([("demo", &jar)]).unwrap();
        let mut session = HostSession::new(empty_jar(), host, Arc::new(Routes::default()));

        // Case 1: target-level uncertainty on a class with NO rows, plus a known unlisted mixin.
        let decisions = crate::runtime::LaunchMixinDecisions::parse(&[
            "demo.mx.ShapesHook\t1\tnet.minecraft.world.phys.shapes.Shapes".into(),
            "?\tnet.minecraft.world.level.Level".into(),
        ])
        .unwrap();
        session.follow_launch_mixin_decisions(decisions);
        let whole = session.enter().launch_mixin_selection().unwrap();
        assert!(!whole.all_uncertain);
        assert_eq!(
            whole.uncertain_targets_without_rows(),
            std::collections::BTreeSet::from(["net/minecraft/world/level/Level".to_owned()])
        );
        // Unlisted mixin IS returned on Shapes (certain & complete).
        let shapes_sel = session.enter().mixin_selection(SHAPES).unwrap();
        assert_eq!(shapes_sel, whole.for_class(SHAPES));
        assert!(shapes_sel.certain && shapes_sel.complete);
        assert_eq!(
            shapes_sel.mixins,
            vec![crate::runtime::hotspot_api::SelectedMixin {
                name: "demo/mx/ShapesHook".to_owned(),
                certain: true,
            }]
        );
        // Target with NO rows in `by_target` is STILL uncertain and incomplete!
        let level_sel = session
            .enter()
            .mixin_selection("net/minecraft/world/level/Level")
            .unwrap();
        assert_eq!(
            level_sel,
            whole.for_class("net/minecraft/world/level/Level")
        );
        assert!(level_sel.mixins.is_empty());
        assert!(!level_sel.certain && !level_sel.complete);
        // Untargeted clean class is certain and complete with empty list.
        let clean = session.enter().mixin_selection("demo/Clean").unwrap();
        assert!(clean.mixins.is_empty() && clean.certain && clean.complete);

        // Zero-row uncertain target (`?\tShapes`) must also close the shape answer gate.
        let shapes_create = MethodRef {
            owner: SHAPES.into(),
            name: "create".into(),
            descriptor: "(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;".into(),
        };
        let target_unc =
            crate::runtime::LaunchMixinDecisions::parse(&[format!("?\t{}", SHAPES.replace('/', "."))])
                .unwrap();
        session.follow_launch_mixin_decisions(target_unc);
        assert!(
            !session.enter().shape_answer_open(&shapes_create),
            "zero-row uncertain target on Shapes must block shape answers"
        );

        // Case 2: launch-wide uncertainty (`*\tglobal`) makes every class uncertain.
        let global = crate::runtime::LaunchMixinDecisions::parse(&[
            "*\tglobal".into(),
            "demo.mx.ShapesHook\t0\tnet.minecraft.world.phys.shapes.Shapes".into(),
        ])
        .unwrap();
        session.follow_launch_mixin_decisions(global);
        assert_eq!(session.enter().launch_mixin_decision_counts(), Some((1, 0)));
        assert!(
            !session.enter().shape_answer_open(&shapes_create),
            "global uncertainty must block shape answers"
        );
        let whole_g = session.enter().launch_mixin_selection().unwrap();
        assert!(whole_g.all_uncertain);
        let shapes_g = session.enter().mixin_selection(SHAPES).unwrap();
        assert_eq!(shapes_g, whole_g.for_class(SHAPES));
        assert!(!shapes_g.certain && !shapes_g.complete);
        assert_eq!(
            shapes_g.mixins,
            vec![crate::runtime::hotspot_api::SelectedMixin {
                name: "demo/mx/ShapesHook".to_owned(),
                certain: false,
            }]
        );
        let untargeted_g = session.enter().mixin_selection("demo/Clean").unwrap();
        assert_eq!(untargeted_g, whole_g.for_class("demo/Clean"));
        assert!(untargeted_g.mixins.is_empty());
        assert!(!untargeted_g.certain && !untargeted_g.complete);

        // Case 3: clearing returns both queries to `None`.
        session.clear_launch_mixin_decisions();
        assert_eq!(session.enter().mixin_selection(SHAPES), None);
        assert_eq!(session.enter().launch_mixin_selection(), None);
        assert_eq!(session.enter().launch_mixin_decision_counts(), None);
    }
}
