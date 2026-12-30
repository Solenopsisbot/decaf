//! What a mod block reads while [`crate::embed::placement`] runs its `getStateForPlacement` or
//! `updateShape`.
//!
//! The context is the interpreter's own `BlockPlaceContext` snapshot, so the host answers most of
//! its accessors. This module adds what the host has no answer for, for the one running placement
//! only, and only for the objects that placement handed out:
//!
//! * `getClickedPos` and `getClickLocation` answer one object each, as in the game, and
//!   `Vec3.x`, `y` and `z` of that click location are its numbers;
//! * `BlockPos.relative(Direction)` and the six one-step methods make the neighbouring position;
//! * `Level.getBlockState(pos)` goes to the host's own answer for a clicked block, with the state
//!   the caller read from the live world. A position the caller did not give is left to the
//!   host, which counts it. So a missing neighbour costs a count only when the mod reads it.
//!
//! # `updateShape`
//!
//! It gets no context, so only the positions and `Level.getBlockState` apply, by the same rules.
//! The level is both its `LevelReader` and its `ScheduledTickAccess`, as in the game, and any other
//! call on it is counted and refused here, whatever the host could answer: that covers every block
//! write and scheduled tick. Its random argument is [`random_argument`].
//!
//! # Mixins
//!
//! A game class's Mixins are never woven here. Each answer above, and each accessor of the context,
//! therefore needs every Mixin the launch may apply to the classes its body runs in to be one of
//! [`PINS`]: read once, and known to keep that answer, by the SHA-256 of its class file. Many Mixins
//! target `Level`, so for `getBlockState` one that provably has no code in that method passes too.
//! Any other Mixin, an incomplete selection, or a config plugin that may edit the class counts the call.
//! Two of Carpet's change where the player looks when a rule is on. Its two rules are read
//! before each placement ([`Proofs::carpet_idle`]).
//!
//! The answers are for boxed stubs, the ABI of the pinned releases. A lane stub never reaches this
//! module, and the host counts what it can't answer there.
use super::*;
use horizon_native_java::events::{
    ClickedState, EventContext, EventFacade, EventFiring, GameEvent,
};
use horizon_native_java::mixin_handlers::{MixinSummary, Role, Selector};
use horizon_native_java::{BlockPlaceContextData, GameMixins};
use std::collections::BTreeSet;

const PLACE_CONTEXT: &str = "net/minecraft/world/item/context/BlockPlaceContext";
const USE_CONTEXT: &str = "net/minecraft/world/item/context/UseOnContext";
const BLOCK_POS: &str = "net/minecraft/core/BlockPos";
const VEC3I: &str = "net/minecraft/core/Vec3i";
const DIRECTION: &str = "net/minecraft/core/Direction";
const VEC3: &str = "net/minecraft/world/phys/Vec3";
const DIRECTION_VALUE: &str = "enum/net/minecraft/core/Direction/";
const LEVEL: &str = "game/level/";
const GET_STATE: &str = "getBlockState";
/// The member [`random_argument`] names, and so the text every refusal of its use holds.
pub(crate) const RANDOM_ARGUMENT: &str =
    "net/minecraft/world/level/block/state/BlockBehaviour#updateShape(random)";
/// The classes whose `getBlockState(BlockPos)` a server level's read runs.
const STATE_READ: [&str; 3] = [
    "net/minecraft/server/level/ServerLevel",
    "net/minecraft/world/level/Level",
    "net/minecraft/world/level/chunk/LevelChunk",
];

pub(crate) const CARPET_CONTEXT: &str = "carpet/mixins/UseOnContext_cactusMixin";
pub(crate) const CARPET_DIRECTION: &str = "carpet/mixins/DirectionMixin";

/// The Mixins that were read (javap), with their class files' SHA-256.
pub(crate) const PINS: [(&str, &str); 9] = [
    // Overwrites `above`, `below`, `north`, `south`, `west`, `east` with the same sums.
    (
        "net/caffeinemc/mods/lithium/mixin/math/fast_blockpos/BlockPosMixin",
        "bdbce7967ed5fe4217ba82455a5242bcc217998f5faf5c51b2156c1d3a432a62",
    ),
    // `getStepX`, `getStepY` and `getStepZ` answer fields filled from the same normal.
    (
        "net/caffeinemc/mods/lithium/mixin/math/fast_blockpos/DirectionMixin",
        "b4c669bb801cd7f829473a3b79be614db45a1bd0a562505f5ddd7c0269b4fb82",
    ),
    // `getOpposite` and `getRandom`, by index.
    (
        "net/caffeinemc/mods/lithium/mixin/math/fast_util/DirectionMixin",
        "2348445412049d9af8cd7a02e63eb5903ba09bffdb7011f209498bb8037bad46",
    ),
    // `getApproximateNearest(FFF)` only.
    (
        "net/caffeinemc/mods/sodium/mixin/features/render/immediate/DirectionMixin",
        "5b59a3c55458a66051d9a33d6b53da9107f59837e5bcb2991b85987c81e89104",
    ),
    // Adds `toVector3i` and `fromVector3i`. The second writes, and only a mod's own call runs it,
    // which Decaf refuses.
    (
        "nl/enjarai/cicada/mixin/Vec3iMixin",
        "20cd9f4879aafe1ac1bbb54a07fdee5940db363683a7f2af50d3a63fd5b085c8",
    ),
    // `Level.getBlockState` and `LevelChunk.getBlockState` with their calls inlined: the live state.
    (
        "net/caffeinemc/mods/lithium/mixin/world/inline_block_access/LevelMixin",
        "c9a597cfdf5c4c9fcf0f1c9b6d35c47a5c36d0878d09246f9900d6c0185b47e2",
    ),
    (
        "net/caffeinemc/mods/lithium/mixin/world/inline_block_access/LevelChunkMixin",
        "4ef1e3ce87e93b945ee3e337c972eced33c0dd435b4ae3707e60cb7dd220d425",
    ),
    // `getHorizontalDirection`, turned round under `flippinCactus`.
    (
        CARPET_CONTEXT,
        "e7259648c126249dcc11d9e8a9175eb03127286d871fd165f4578ae3848ec661",
    ),
    // `orderedByNearest`, under `placementRotationFix` or `flippinCactus`.
    (
        CARPET_DIRECTION,
        "fae3a39fe1e5a994aa05cba73e7c519a4c153e08a0457716546989dab1550543",
    ),
];

/// What the owner thread read from the launch before the placement, outside the bridge.
#[derive(Clone, Debug, Default)]
pub(crate) struct Proofs {
    /// The [`PINS`] whose class file in this launch is the one that was read.
    pub(crate) pinned: BTreeSet<&'static str>,
    /// Neither Carpet rule that changes a placement's direction is on. True without Carpet.
    pub(crate) carpet_idle: bool,
}

/// The running placement or shape update.
pub(super) struct Open {
    /// `None` for a shape update.
    click: Option<Click>,
    /// `game/level/<dimension>`.
    level: String,
    states: BTreeMap<[i32; 3], ClickedState>,
    facade: Arc<EventFacade>,
    proofs: Proofs,
}

/// What only a placement has.
struct Click {
    context: Value,
    pos: Value,
    location: Value,
    coordinates: [f64; 3],
}

/// The arguments of one `updateShape` that the host has values for. The random is
/// [`random_argument`].
#[derive(Clone, Debug)]
pub(crate) struct ShapeArgs {
    pub(crate) level: Value,
    pub(crate) pos: Value,
    pub(crate) neighbour_pos: Value,
    pub(crate) state: Value,
    pub(crate) neighbour: Value,
}

/// A state the mod answered, read exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Placed {
    State(ClickedState),
    /// The default state of a vanilla block, whose properties the host does not list.
    VanillaDefault(String),
}

/// One call this module may answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    ClickedPos,
    ClickLocation,
    /// The host answers it, from the player's rotation.
    Look,
    /// The host answers it, from the snapshot.
    Snapshot,
    Coordinate(usize),
    /// A position plus one step: this one, or the argument's.
    Step([i32; 3], Option<[i32; 3]>),
    BlockState,
    /// Anything else on the level during a shape update: never answered.
    Forbidden,
}

/// What stands for `updateShape`'s `RandomSource`. The game passes the level's live stream, which
/// nobody lent to this call, so there is no exact object to pass. `null` or a source of Decaf's
/// own would be an answer the mod could act on. This is the bridge's placeholder instead: it can be
/// forwarded unread, and Java gets a refusal for every use the placeholder guards know
/// (docs/hotspot/bridge.md, "Placeholders"). No counted call made it, so whoever hands it out must
/// count such a refusal itself, by [`RANDOM_ARGUMENT`] in its text.
pub(crate) fn random_argument() -> Value {
    let (owner, member) = RANDOM_ARGUMENT
        .split_once('#')
        .expect("the constant names a member");
    Value::Host(HostRef::new(
        HostKind::UnknownValue,
        serde_json::json!([owner, member, ""]).to_string(),
    ))
}

/// The step of a horizontal `direction` value, `None` for every other value.
pub(crate) fn horizontal_step(direction: &Value) -> Option<[i32; 3]> {
    let Value::Ref(Some(name)) = direction else {
        return None;
    };
    step(name.strip_prefix(DIRECTION_VALUE)?).filter(|by| by[1] == 0)
}

/// A position or vector of this placement's own: its identity is its origin, so an equal one made
/// elsewhere is another object.
fn own(key: String) -> Value {
    let hit = HostRef::event_block_hit("placement-hit", key);
    Value::Host(
        hit.event_hit_pos()
            .expect("a hit holds its position")
            .clone(),
    )
}

fn pos_key([x, y, z]: [i32; 3]) -> String {
    format!("block-pos/{x},{y},{z}")
}

fn pos_of(value: &Value) -> Option<[i32; 3]> {
    let Value::Host(handle) = value else {
        return None;
    };
    let mut parts = handle
        .key()
        .strip_prefix("block-pos/")?
        .split(',')
        .map(str::parse::<i32>);
    let pos = [
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    ];
    parts.next().is_none().then_some(pos)
}

/// `Direction.getStepX`, `getStepY` and `getStepZ`.
fn step(direction: &str) -> Option<[i32; 3]> {
    Some(match direction {
        "DOWN" => [0, -1, 0],
        "UP" => [0, 1, 0],
        "NORTH" => [0, 0, -1],
        "SOUTH" => [0, 0, 1],
        "WEST" => [-1, 0, 0],
        "EAST" => [1, 0, 0],
        _ => return None,
    })
}

/// Java's `int` sums.
pub(crate) fn moved(from: [i32; 3], by: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|axis| from[axis].wrapping_add(by[axis]))
}

fn same(a: &Value, b: &Value) -> bool {
    matches!((a, b), (Value::Host(a), Value::Host(b))
        if a.kind() == b.kind() && a.key() == b.key() && a.origin() == b.origin())
}

impl Open {
    fn ask(&self, route: &Route, receiver: &Value) -> Option<Ask> {
        if route.is_constructor {
            return None;
        }
        let r = &route.member;
        let call = (r.name.as_str(), r.descriptor.as_str());
        let Value::Host(handle) = receiver else {
            return None;
        };
        let click = self.click.as_ref();
        let of_level = handle.kind() == HostKind::GameLevel && handle.key() == self.level;
        let state_read = route.kind == RouteKind::Virtual
            && call
                == (
                    GET_STATE,
                    "(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;",
                );
        if of_level && click.is_none() && !state_read {
            return Some(Ask::Forbidden);
        }
        let located = click.is_some_and(|click| same(receiver, &click.location));
        if route.kind == RouteKind::InstanceField {
            return (located && r.owner == VEC3 && call.1 == "D")
                .then(|| axis(call.0))
                .flatten()
                .map(Ask::Coordinate);
        }
        if route.kind != RouteKind::Virtual {
            return None;
        }
        // The context is one key per placement, and never reused.
        if click.is_some_and(|click| {
            matches!(&click.context, Value::Host(c)
                if c.kind() == handle.kind() && c.key() == handle.key())
        }) {
            return Some(match call {
                ("getClickedPos", "()Lnet/minecraft/core/BlockPos;") => Ask::ClickedPos,
                ("getClickLocation", "()Lnet/minecraft/world/phys/Vec3;") => Ask::ClickLocation,
                (
                    "getHorizontalDirection"
                    | "getNearestLookingDirection"
                    | "getNearestLookingVerticalDirection"
                    | "getNearestLookingDirections",
                    _,
                ) => Ask::Look,
                _ => Ask::Snapshot,
            });
        }
        if located {
            return (r.owner == VEC3 && call.1 == "()D")
                .then(|| axis(call.0))
                .flatten()
                .map(Ask::Coordinate);
        }
        if of_level {
            return state_read.then_some(Ask::BlockState);
        }
        // Only this placement makes such a position: no listener runs beside it.
        if handle.is_event_allocation()
            && r.owner == BLOCK_POS
            && let Some(at) = pos_of(receiver)
        {
            let one = match call {
                ("relative", "(Lnet/minecraft/core/Direction;)Lnet/minecraft/core/BlockPos;") => {
                    return Some(Ask::Step(at, None));
                }
                ("above", "()Lnet/minecraft/core/BlockPos;") => "UP",
                ("below", "()Lnet/minecraft/core/BlockPos;") => "DOWN",
                ("north", "()Lnet/minecraft/core/BlockPos;") => "NORTH",
                ("south", "()Lnet/minecraft/core/BlockPos;") => "SOUTH",
                ("west", "()Lnet/minecraft/core/BlockPos;") => "WEST",
                ("east", "()Lnet/minecraft/core/BlockPos;") => "EAST",
                _ => return None,
            };
            return Some(Ask::Step(at, step(one)));
        }
        None
    }
}

/// Whether `mixin` provably has no code in, or in place of, a method called `method`.
fn leaves(mixin: &MixinSummary, method: &str) -> bool {
    mixin.opaque.is_none()
        && mixin.members.iter().all(|member| match member.role {
            Role::Merged | Role::Overwrite | Role::Injector(_) => {
                member.selectors.iter().all(|selector| match selector {
                    Selector::Exact { name, .. } => name != method,
                    Selector::Unresolved(raw) => names_other(raw, method),
                })
            }
            _ => true,
        })
}

/// Whether a selector the summary left unresolved plainly names another method: `<init>*`, or
/// `Lowner;name(descriptor)` without a wildcard, a pattern or a second part.
fn names_other(raw: &str, method: &str) -> bool {
    if matches!(raw, "<init>*" | "<clinit>*") {
        return true;
    }
    let Some((head, _)) = raw.split_once('(') else {
        return false;
    };
    let name = head.rsplit([';', '.']).next().unwrap_or_default();
    !name.is_empty()
        && name != method
        && !raw.starts_with(['/', '@'])
        && !raw.contains(['*', '?', '=', '|', '\\', ' ', '{', '+'])
}

fn axis(name: &str) -> Option<usize> {
    ["x", "y", "z"].iter().position(|axis| *axis == name)
}

impl State {
    /// The newest block the pack registered as `id`, when it is a Java object of the mod's.
    pub(crate) fn placement_block(&mut self, id: &str) -> Option<Value> {
        let host = self.backend.host();
        let entry = host
            .registrations()
            .iter()
            .rev()
            .find(|entry| entry.registry == "minecraft:block" && entry.id == id)?;
        java_allocated(&entry.value).then(|| entry.value.clone())
    }

    /// Start a placement and answer its context. [`Self::close_placement`] ends it.
    pub(crate) fn open_placement(
        &mut self,
        mut data: BlockPlaceContextData,
        states: BTreeMap<[i32; 3], ClickedState>,
        facade: Arc<EventFacade>,
        proofs: Proofs,
    ) -> Result<Value, String> {
        let (level, name) = self.placement_level(data.level.clone())?;
        if !data.click_location.iter().all(|x| x.is_finite()) {
            return Err("the click location is not finite".into());
        }
        let ([x, y, z], pos) = (data.click_location, data.clicked_pos);
        data.level = level;
        let context = self.backend.host().new_block_place_context(data);
        self.placement = Some(Open {
            click: Some(Click {
                context: context.clone(),
                pos: own(pos_key(pos)),
                location: own(format!("client/vec3/{x},{y},{z}")),
                coordinates: [x, y, z],
            }),
            level: name,
            states,
            facade,
            proofs,
        });
        Ok(context)
    }

    /// Start a shape update and answer its arguments. [`Self::close_placement`] ends it. `state`
    /// and `neighbour` are the event's own, and stay apart from `states`, the live world.
    #[allow(clippy::too_many_arguments, reason = "one per value the game passes")]
    pub(crate) fn open_shape(
        &mut self,
        level: Value,
        pos: [i32; 3],
        neighbour_pos: [i32; 3],
        state: &ClickedState,
        neighbour: &ClickedState,
        states: BTreeMap<[i32; 3], ClickedState>,
        facade: Arc<EventFacade>,
        proofs: Proofs,
    ) -> Result<ShapeArgs, String> {
        let (level, name) = self.placement_level(level)?;
        let host = self.backend.host();
        let mut known = |which: &str, state: &ClickedState| {
            host.live_block_state(&state.block, &state.properties)
                .ok_or_else(|| format!("the {which} state is no known state of {}", state.block))
        };
        let args = ShapeArgs {
            level,
            pos: own(pos_key(pos)),
            neighbour_pos: own(pos_key(neighbour_pos)),
            state: known("block's", state)?,
            neighbour: known("neighbour's", neighbour)?,
        };
        self.placement = Some(Open {
            click: None,
            level: name,
            states,
            facade,
            proofs,
        });
        Ok(args)
    }

    /// The server level `level` with its key, when a placement or shape update may start on it now.
    fn placement_level(&mut self, level: Value) -> Result<(Value, String), String> {
        if self.placement.is_some() {
            return Err("another placement is running".into());
        }
        let host = self.backend.host();
        if host.holds_clicked_state() {
            return Err("a listener firing is running".into());
        }
        let level = host.scope_server_level(level);
        if self.server_stopped || host.server_views_stopped() || host.closed_level(&level) {
            return Err("the server or its level is closed".into());
        }
        let name = match &level {
            Value::Host(h) if h.kind() == HostKind::GameLevel && h.key().starts_with(LEVEL) => {
                h.key().to_owned()
            }
            _ => return Err("the placement names no server level".into()),
        };
        Ok((level, name))
    }

    /// End the placement or shape update. The host counts every later call on its context.
    pub(crate) fn close_placement(&mut self) {
        if let Some(open) = self.placement.take() {
            let host = self.backend.host();
            // Still set only when a panic left `block_state_at`.
            host.set_game_event_firing(None);
            if let Some(click) = &open.click {
                host.release_block_place_context(&click.context);
            }
        }
    }

    /// The state `value` is, or `None` when the host can't name it with all its properties.
    pub(crate) fn placed_state(&mut self, value: &Value) -> Option<Placed> {
        let Value::Host(handle) = value else {
            return None;
        };
        let host = self.backend.host();
        if host.jvm_verified_state(value) {
            let (block, properties) =
                host.block_state_content(&Value::Ref(Some(handle.key().to_owned())))?;
            return Some(Placed::State(ClickedState { block, properties }));
        }
        if handle.kind() != HostKind::GameRegistryObject {
            return None;
        }
        if let Some(id) = handle.key().strip_prefix("game/default-block-state/") {
            return Some(Placed::VanillaDefault(id.to_owned()));
        }
        // A state the mod read from the world and answered. Without a list its properties are
        // unknown.
        let state = ClickedState::parse(handle.key().strip_prefix("game/block-state/")?)?;
        (!state.properties.is_empty()).then_some(Placed::State(state))
    }

    /// `None` leaves the call to the ordinary path.
    pub(super) fn placement_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let (Some(open), Some(receiver)) = (&self.placement, receiver) else {
            return Ok(None);
        };
        let Some(ask) = open.ask(route, receiver) else {
            return Ok(None);
        };
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if arity != route.params.len() {
            return Ok(None);
        }
        let args = match args {
            Some(args) => self.args(env, args, &route.params, None)?,
            None => Vec::new(),
        };
        Ok(self
            .placement_value(route, receiver, ask, &args)?
            .map(|value| Produced::Value(value, Arc::clone(&route.result))))
    }

    /// [`Self::placement_answer`] on decoded values.
    fn placement_value(
        &mut self,
        route: &Route,
        receiver: &Value,
        ask: Ask,
        args: &[Value],
    ) -> Result<Option<Value>, Fail> {
        let kept = match ask {
            Ask::ClickedPos | Ask::ClickLocation | Ask::Snapshot => {
                self.placement_keeps(&[PLACE_CONTEXT, USE_CONTEXT], None)
            }
            Ask::Look => {
                // The route names `BlockPlaceContext`, and Carpet's handler sits in its parent.
                let admitted = self.backend.answers_for(&[(
                    USE_CONTEXT,
                    route.member.name.as_str(),
                    route.member.descriptor.as_str(),
                )]);
                admitted
                    && self
                        .placement
                        .as_ref()
                        .is_some_and(|p| p.proofs.carpet_idle)
                    && self.placement_keeps(&[PLACE_CONTEXT, USE_CONTEXT, DIRECTION], None)
            }
            Ask::Step(..) => self.placement_keeps(&[BLOCK_POS, VEC3I, DIRECTION], None),
            Ask::BlockState => self.placement_keeps(&STATE_READ, Some(GET_STATE)),
            // Its own gate is below.
            Ask::Coordinate(_) => true,
            Ask::Forbidden => false,
        };
        if !kept {
            self.backend.host_calls += 1;
            self.backend
                .model_context()
                .record_unknown_host_call(&route.member)
                .map_err(native_fail)?;
            return Err(Fail::Counted);
        }
        let Some(open) = &self.placement else {
            return Ok(None);
        };
        let value = match ask {
            Ask::Look | Ask::Snapshot | Ask::Forbidden => return Ok(None),
            Ask::ClickedPos | Ask::ClickLocation => {
                let Some(click) = &open.click else {
                    return Ok(None);
                };
                match ask {
                    Ask::ClickedPos => click.pos.clone(),
                    _ => click.location.clone(),
                }
            }
            Ask::Coordinate(axis) => {
                let Some(click) = &open.click else {
                    return Ok(None);
                };
                let coordinate = click.coordinates[axis];
                if self.vec3.closed() || !self.backend.model_context().vec3_coordinates_open() {
                    return Ok(None);
                }
                Value::Float(coordinate)
            }
            Ask::Step(at, by) => {
                let by = by.or_else(|| match args {
                    [Value::Ref(Some(name))] => step(name.strip_prefix(DIRECTION_VALUE)?),
                    _ => None,
                });
                match by {
                    Some(by) => own(pos_key(moved(at, by))),
                    None => return Ok(None),
                }
            }
            Ask::BlockState => {
                let [pos] = args else {
                    return Ok(None);
                };
                let Some((at, state)) =
                    pos_of(pos).and_then(|at| Some((at, open.states.get(&at)?.clone())))
                else {
                    return Ok(None);
                };
                return self
                    .block_state_at(route, receiver, args, at, state)
                    .map(Some);
            }
        };
        self.backend.host_calls += 1;
        Ok(Some(value))
    }

    /// `Level.getBlockState` through the host's answer for a clicked block, which refuses a state
    /// this session can't name. The firing is there for this one call, so nothing else reads
    /// from it.
    fn block_state_at(
        &mut self,
        route: &Route,
        level: &Value,
        args: &[Value],
        at: [i32; 3],
        state: ClickedState,
    ) -> Result<Value, Fail> {
        let Some(open) = &self.placement else {
            return Err(Fail::Refuse("no placement is running".into()));
        };
        let context = EventContext {
            level: open.level.strip_prefix(LEVEL).map(str::to_owned),
            pos: Some(at),
            clicked: Some(state),
            ..EventContext::default()
        };
        let firing = EventFiring::new(GameEvent::UseBlock, Arc::clone(&open.facade), context);
        self.backend.host().set_game_event_firing(Some(firing));
        let answer = self.backend.dispatch(route, Some(level), args, &[]);
        self.backend.host().set_game_event_firing(None);
        answer
    }

    /// Whether every Mixin the launch may apply to `classes` is one of the verified [`PINS`] or,
    /// when the answer is that of one `method` in each, leaves that method alone.
    fn placement_keeps(&mut self, classes: &[&str], method: Option<&str>) -> bool {
        classes.iter().all(|class| {
            let launch = self.backend.model_context().mixin_selection(class);
            let Some(open) = &self.placement else {
                return false;
            };
            match self.backend.host().game_mixins() {
                GameMixins::Absent => launch.is_none_or(|l| l.complete && l.mixins.is_empty()),
                GameMixins::Pending => false,
                GameMixins::Selected(selection) => {
                    let read = selection.on(class);
                    selection.complete(class)
                        && selection.unlisted().is_empty()
                        // The weaver's own list has nothing that was not read.
                        && launch.is_some_and(|l| {
                            l.complete
                                && l.mixins
                                    .iter()
                                    .all(|m| read.iter().any(|r| r.summary.mixin == m.name))
                        })
                        && read.iter().all(|m| {
                            let mixin = m.summary.mixin.as_str();
                            (open.proofs.pinned.contains(mixin)
                                && selection.plugin_edits_harmless(class, mixin))
                                || method.is_some_and(|method| leaves(&m.summary, method))
                                || (method == Some(GET_STATE) && m.keeps_placement_read())
                        })
                }
            }
        })
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
