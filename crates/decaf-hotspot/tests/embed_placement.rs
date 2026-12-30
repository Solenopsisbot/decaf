//! Block placement on a real embedded session: `embed::placement::place` calls a registered mod
//! block's own `getStateForPlacement(BlockPlaceContext)` on this process's JVM, on the release
//! shims. `embed::placement::reshape` calls its `updateShape` the same way.
//!
//! The unit tests beside the module ask the bridge's rules on host values. What only a JVM shows is
//! pinned here: the JNI call on the block's own Java object, the context, positions and states as
//! Java objects, and the reading of what comes back. One block per case, each called through the
//! public API as the game's `BlockItem` step does it:
//!
//! * `position`: the clicked position (negative, one Java object per context), its neighbour and
//!   the face, as the mod prints them; the player's direction as a state property;
//! * `height`: the click's height inside the block, read as the field `Vec3.y`;
//! * `neighbour`: the live state east of the click, with a different one west of it. The mod finds
//!   its own block object in it and copies both properties, neither of them the default's;
//! * `nothing`: Java `null` is [`Placement::Null`], not a refusal and not the default state;
//! * `throws`: the mod's own exception is [`Placement::Threw`] with its text, and is not left
//!   pending;
//! * `guesses`: the mod reads a position the caller left out, swallows everything and answers its
//!   default state. That is [`Placement::Refused`], and counted;
//! * `ignores`: the same read with its answer unused, so nothing is refused in Java. The count
//!   alone refuses the placement, and the reason names the method;
//! * an id nobody registered is [`Placement::NotRun`], and a stopped server refuses.
//!
//! The shape updates all ask a `place/Shaped`, one registered block per case:
//!
//! * `shape_live`: the event's neighbour state and the live one differ, and the mod reads both. Its
//!   level is its tick access, the neighbour's block is itself, and the state it changes is the
//!   event's, whose `lit` no default has;
//! * `shape_same` answers the state it was handed, `shape_null` null, and `shape_throws` throws;
//! * `shape_forwards` stores the random and passes it on without reading it, which costs nothing;
//! * `shape_random`, `shape_tests_random`, `shape_writes`, `shape_ticks` and `shape_far` draw from
//!   the random, test it for null, write a block, schedule a tick and read a position the caller
//!   left out. Each swallows the refusal and answers a state, which is refused and counted;
//! * a vertical neighbour and one of another block are refused before the mod runs.
//!
//! Every exact answer must count nothing, and no placement may leave its context behind. `position`
//! runs again after the throw, the refusal and the shape updates, so none may spoil the next
//! placement.
//!
//! Its own test binary: a process holds one JVM. Inputs as `embed_ticks` (skipped without them,
//! failed with `DECAF_REQUIRE_MODMETA=1`).
#[allow(
    dead_code,
    reason = "this test keeps its session open, so it starts its own"
)]
mod dual;

use decaf_hotspot::embed::placement::{self, Placement, Request, ShapeRequest};
use decaf_hotspot::embed::{self, ServerBoundary};
use decaf_hotspot::vm::{Vm, VmConfig};
use dual::{Inputs, inputs, javac, sources, work};
use horizon_native_java::events::{ClickedState, EventFacade, FacadeLevel, ServerLevels};
use horizon_native_java::{
    BlockPlaceContextData, HostKind, HostRef, Placer, ServerFacts, StdHost, Value,
};
use jni::JNIEnv;
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::{ZipWriter, write::SimpleFileOptions};

/// The mod: one block class per case, and the entrypoint that registers one of each.
const SOURCES: &[(&str, &str)] = &[
    (
        "place/Turned",
        r#"package place;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
/** The two properties every block here has. Their default is facing=north, lit=true. */
public class Turned extends Block {
    Turned(BlockBehaviour.Properties properties) { super(properties); }
    @Override protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(BlockStateProperties.HORIZONTAL_FACING, BlockStateProperties.LIT);
    }
    BlockState turned(Direction facing, boolean lit) {
        return defaultBlockState()
            .setValue(BlockStateProperties.HORIZONTAL_FACING, facing)
            .setValue(BlockStateProperties.LIT, lit);
    }
}
"#,
    ),
    (
        "place/Position",
        r#"package place;
import net.minecraft.core.BlockPos;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Position extends Turned {
    Position(BlockBehaviour.Properties properties) { super(properties); }
    static String at(BlockPos pos) { return pos.getX() + "," + pos.getY() + "," + pos.getZ(); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        BlockPos pos = context.getClickedPos();
        BlockPos next = pos.relative(context.getClickedFace());
        System.out.println("position " + at(pos) + " one " + (pos == context.getClickedPos())
            + " face " + context.getClickedFace().name() + " next " + at(next)
            + " above " + at(next.above()));
        return turned(context.getHorizontalDirection(), false);
    }
}
"#,
    ),
    (
        "place/Height",
        r#"package place;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Height extends Turned {
    Height(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        double inside = context.getClickLocation().y - context.getClickedPos().getY();
        System.out.println("height " + inside);
        return turned(context.getHorizontalDirection(), inside > 0.5);
    }
}
"#,
    ),
    (
        "place/Neighbour",
        r#"package place;
import net.minecraft.core.Direction;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
public final class Neighbour extends Turned {
    Neighbour(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        BlockState east = context.getLevel().getBlockState(context.getClickedPos().relative(Direction.EAST));
        if (east.getBlock() != this) throw new AssertionError("another block east");
        return turned(east.getValue(BlockStateProperties.HORIZONTAL_FACING),
            east.getValue(BlockStateProperties.LIT));
    }
}
"#,
    ),
    (
        "place/Nothing",
        r#"package place;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Nothing extends Turned {
    Nothing(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        System.out.println("nothing ran");
        return null;
    }
}
"#,
    ),
    (
        "place/Throws",
        r#"package place;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Throws extends Turned {
    Throws(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        throw new IllegalStateException("no room here");
    }
}
"#,
    ),
    (
        "place/Guesses",
        r#"package place;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Guesses extends Turned {
    Guesses(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        try {
            context.getLevel().getBlockState(context.getClickedPos().above()).getBlock();
        } catch (Throwable unanswered) {
            // What a mod that swallows everything does.
        }
        System.out.println("guesses ran");
        return defaultBlockState();
    }
}
"#,
    ),
    (
        "place/Ignores",
        r#"package place;
import net.minecraft.world.item.context.BlockPlaceContext;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
public final class Ignores extends Turned {
    Ignores(BlockBehaviour.Properties properties) { super(properties); }
    @Override public BlockState getStateForPlacement(BlockPlaceContext context) {
        context.getLevel().getBlockState(context.getClickedPos().above());
        System.out.println("ignores ran");
        return defaultBlockState();
    }
}
"#,
    ),
    (
        "place/Shaped",
        r#"package place;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelReader;
import net.minecraft.world.level.ScheduledTickAccess;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
/** What its updateShape does is its name. */
public final class Shaped extends Turned {
    private final String does;
    Shaped(BlockBehaviour.Properties properties, String does) { super(properties); this.does = does; }
    private static RandomSource forwarded(RandomSource random) {
        Object[] kept = { random };
        return kept.length == 1 ? random : null;
    }
    @Override protected BlockState updateShape(BlockState state, LevelReader level, ScheduledTickAccess ticks,
            BlockPos pos, Direction direction, BlockPos neighbourPos, BlockState neighbour, RandomSource random) {
        System.out.println(does + " ran");
        try {
            switch (does) {
                case "shape_live" -> {
                    if (!direction.getAxis().isHorizontal()) throw new AssertionError("vertical");
                    if (neighbour.getBlock() != this) throw new AssertionError("another block");
                    BlockState live = level.getBlockState(pos.relative(direction));
                    System.out.println(Position.at(pos) + " " + direction.name() + " " + Position.at(neighbourPos)
                        + " one level " + ((Object) level == (Object) ticks)
                        + " own " + state.getValue(BlockStateProperties.HORIZONTAL_FACING).name()
                        + " event " + neighbour.getValue(BlockStateProperties.HORIZONTAL_FACING).name()
                        + " live " + live.getValue(BlockStateProperties.HORIZONTAL_FACING).name());
                    return state.setValue(BlockStateProperties.HORIZONTAL_FACING,
                        live.getValue(BlockStateProperties.HORIZONTAL_FACING));
                }
                case "shape_null" -> { return null; }
                case "shape_forwards" -> forwarded(random);
                case "shape_random" -> random.nextInt();
                case "shape_tests_random" -> { if (random == null) System.out.println("no random"); }
                case "shape_writes" -> ((Level) level).setBlock(pos, state, 3);
                case "shape_ticks" -> ticks.scheduleTick(pos, this, 1);
                case "shape_far" -> level.getBlockState(pos.above()).getBlock();
                default -> { }
            }
        } catch (Throwable unanswered) {
            System.out.println(does + " caught");
        }
        if (does.equals("shape_throws")) throw new IllegalStateException("no shape here");
        return state;
    }
}
"#,
    ),
    (
        "place/Main",
        r#"package place;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class Main implements ModInitializer {
    static BlockBehaviour.Properties named(ResourceKey<Block> key) {
        return BlockBehaviour.Properties.of().setId(key);
    }
    static ResourceKey<Block> key(String name) {
        return ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("place", name));
    }
    static void register(ResourceKey<Block> key, Block block) {
        Registry.register(BuiltInRegistries.BLOCK, key, block);
    }
    @Override public void onInitialize() {
        var position = key("position");
        register(position, new Position(named(position)));
        var height = key("height");
        register(height, new Height(named(height)));
        var neighbour = key("neighbour");
        register(neighbour, new Neighbour(named(neighbour)));
        var nothing = key("nothing");
        register(nothing, new Nothing(named(nothing)));
        var throwing = key("throws");
        register(throwing, new Throws(named(throwing)));
        var guesses = key("guesses");
        register(guesses, new Guesses(named(guesses)));
        var ignores = key("ignores");
        register(ignores, new Ignores(named(ignores)));
        for (String does : new String[] {"shape_live", "shape_same", "shape_null", "shape_throws",
                "shape_forwards", "shape_random", "shape_tests_random", "shape_writes", "shape_ticks",
                "shape_far"}) {
            var shaped = key(does);
            register(shaped, new Shaped(named(shaped), does));
        }
    }
}
"#,
    ),
];

/// The clicked position. The click is on its east side, three quarters up.
const POS: [i32; 3] = [-3, 70, 5];
const EAST: [i32; 3] = [-2, 70, 5];
const WEST: [i32; 3] = [-4, 70, 5];
const ABOVE: [i32; 3] = [-3, 71, 5];
/// The blocks whose `updateShape` runs, in order. `shape_live` is last, after every refusal.
const SHAPES: [&str; 10] = [
    "shape_same",
    "shape_null",
    "shape_throws",
    "shape_forwards",
    "shape_random",
    "shape_tests_random",
    "shape_writes",
    "shape_ticks",
    "shape_far",
    "shape_live",
];
const LEVEL: &str = "minecraft:overworld";

/// The live states a caller hands over, by position.
type World<'a> = &'a [([i32; 3], &'a str)];

/// The mod's jar, compiled against the release's own shims.
fn mod_jar(work: &Path, inputs: &Inputs) -> PathBuf {
    let classes = work.join("classes");
    javac(&inputs.cp, &sources(&work.join("src"), SOURCES), &classes);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, opts).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put(
        "fabric.mod.json",
        json!({"schemaVersion": 1, "id": "place", "version": "1.0.0",
               "entrypoints": {"main": ["place.Main"]}})
        .to_string()
        .as_bytes(),
    );
    for (class, _) in SOURCES {
        let file = format!("{class}.class");
        put(&file, &fs::read(classes.join(&file)).unwrap());
    }
    let jar = work.join("place.jar");
    fs::write(&jar, zip.finish().unwrap().into_inner()).unwrap();
    jar
}

/// The host out and straight back in, as the mod's engine does around each window: what the bridge
/// counted on its own side reaches the host.
fn hand_over(session: &mut embed::Session) {
    let out: RefCell<Option<StdHost>> = RefCell::new(None);
    session
        .hand_over(
            |host, _, _| *out.borrow_mut() = Some(host),
            || out.borrow_mut().take().map(|host| (host, ())),
        )
        .unwrap()
        .expect("the host came back");
}

fn counts(session: &mut embed::Session) -> BTreeMap<String, usize> {
    session
        .with_host(|host| host.unknown_host_calls().into_iter().collect())
        .unwrap()
}

/// One placement and what it left in the session.
#[derive(Debug)]
struct Ran {
    placement: Placement,
    /// The calls counted since just before it, the bridge's own included.
    counted: BTreeMap<String, usize>,
    /// What the mod printed.
    console: Vec<String>,
    /// Contexts still registered in the host.
    contexts: usize,
    /// A Java exception was left pending.
    pending: bool,
}

/// Place `block` at [`POS`] for a player who looks west, with `states` as the live world.
fn place(
    env: &mut JNIEnv<'_>,
    session: &mut embed::Session,
    block: &str,
    states: World<'_>,
) -> Ran {
    let request = Request {
        block,
        context: BlockPlaceContextData {
            clicked_pos: POS,
            clicked_face: Value::Ref(Some("enum/net/minecraft/core/Direction/EAST".into())),
            click_location: [-2.0, 70.75, 5.5],
            inside: false,
            replacing_clicked_on_block: false,
            can_place: true,
            placer: Placer::Player {
                player: Value::Ref(None),
                yaw: 90.0,
                pitch: 0.0,
                rotation: None,
                secondary_use: false,
            },
            item_in_hand: Value::Ref(None),
            level: level(),
        },
        states: world(states),
        facade: facade(),
    };
    measured(env, session, |env| placement::place(env, request))
}

/// Tell `block` at [`POS`], facing north and unlit, that its neighbour at `at` became `neighbour`.
fn reshape(
    env: &mut JNIEnv<'_>,
    session: &mut embed::Session,
    block: &str,
    (direction, at): (&str, [i32; 3]),
    neighbour: &str,
    states: World<'_>,
) -> Ran {
    let request = ShapeRequest {
        block,
        level: level(),
        pos: POS,
        neighbour_pos: at,
        direction: Value::Ref(Some(format!(
            "enum/net/minecraft/core/Direction/{direction}"
        ))),
        state: state(&format!("{block}[facing=north,lit=false]")),
        neighbour: state(neighbour),
        states: world(states),
        facade: facade(),
    };
    measured(env, session, |env| placement::reshape(env, request))
}

fn level() -> Value {
    Value::Host(HostRef::new(
        HostKind::GameLevel,
        format!("game/level/{LEVEL}"),
    ))
}

fn world(states: World<'_>) -> BTreeMap<[i32; 3], ClickedState> {
    states.iter().map(|(at, text)| (*at, state(text))).collect()
}

fn facade() -> Arc<EventFacade> {
    Arc::new(EventFacade {
        server: Arc::new(ServerFacts::fresh_dedicated_server()),
        dedicated: true,
        levels: vec![FacadeLevel {
            id: LEVEL.into(),
            ..FacadeLevel::default()
        }],
        ..EventFacade::default()
    })
}

/// Make `call`, and see what it left in the session.
fn measured(
    env: &mut JNIEnv<'_>,
    session: &mut embed::Session,
    call: impl FnOnce(&mut JNIEnv<'_>) -> Placement,
) -> Ran {
    hand_over(session);
    let before = counts(session);
    session.with_host(|host| host.take_stdout()).unwrap();
    let placement = call(env);
    let pending = env.exception_check().unwrap();
    if pending {
        env.exception_describe().unwrap();
        env.exception_clear().unwrap();
    }
    hand_over(session);
    let counted = counts(session)
        .into_iter()
        .filter_map(|(call, times)| {
            let more = times.saturating_sub(before.get(&call).copied().unwrap_or(0));
            (more > 0).then_some((call, more))
        })
        .collect();
    let (console, contexts) = session
        .with_host(|host| {
            (
                host.take_stdout().lines().map(str::to_owned).collect(),
                host.block_place_context_count(),
            )
        })
        .unwrap();
    Ran {
        placement,
        counted,
        console,
        contexts,
        pending,
    }
}

fn state(text: &str) -> ClickedState {
    ClickedState::parse(text).unwrap()
}

/// Start the mod, place every case in order, stop the server and place once more.
fn run(inputs: &Inputs, jar: &Path) -> Vec<(&'static str, Ran)> {
    let vm = Vm::create(&VmConfig::from_env(&inputs.cp).unwrap()).unwrap();
    let jars = vec![jar.to_str().unwrap().to_owned()];
    let launch = embed::FabricLaunch {
        jars: &jars,
        kind: "fabric",
        facts: inputs.facts.to_str().unwrap(),
        resolver: &inputs.resolver,
        game_version: Some("26.3"),
    };
    let mut attachment = vm.attach().unwrap();
    // SAFETY: the environment is this attached thread's, used only while it stays attached.
    let mut env = unsafe { attachment.raw_env() };
    let selection = embed::select_fabric(&mut env, &launch).unwrap();
    attachment.detach().unwrap();
    let prepared = embed::prepare_fabric(&launch, selection).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: as above.
    let mut env = unsafe { attachment.raw_env() };
    let (start, mut session) = embed::start_prepared(&mut env, prepared, launch.facts).unwrap();
    assert_eq!(start.ran, 1, "{:?}", start.failures);
    assert!(start.failures.is_empty(), "{:?}", start.failures);

    let levels = Arc::new(ServerLevels {
        epoch: 1,
        ordered: [LEVEL, "minecraft:the_nether", "minecraft:the_end"]
            .iter()
            .map(|id| ((*id).to_owned(), 0))
            .collect(),
    });
    embed::server_boundary(&mut env, ServerBoundary::Start { dedicated: true }).unwrap();
    embed::server_boundary(&mut env, ServerBoundary::Levels(Some(Arc::clone(&levels)))).unwrap();

    let sides = [
        (EAST, "place:neighbour[facing=south,lit=false]"),
        (WEST, "place:neighbour[facing=east,lit=true]"),
    ];
    let cases: [(&'static str, &str, World<'_>); 10] = [
        ("position", "place:position", &[]),
        ("height", "place:height", &[]),
        ("neighbour", "place:neighbour", &sides),
        ("nothing", "place:nothing", &[]),
        ("throws", "place:throws", &[]),
        ("after the throw", "place:position", &[]),
        // The sides are known, and the position above the click is not.
        ("guesses", "place:guesses", &sides),
        ("ignores", "place:ignores", &sides),
        ("after the refusal", "place:position", &[]),
        ("unregistered", "place:absent", &[]),
    ];
    let mut ran = Vec::new();
    for (case, block, states) in cases {
        ran.push((case, place(&mut env, &mut session, block, states)));
    }
    for case in SHAPES {
        let block = format!("place:{case}");
        // The neighbour's live state is not the one the event was queued with.
        let queued = format!("{block}[facing=west,lit=true]");
        let live = format!("{block}[facing=south,lit=true]");
        let one = reshape(
            &mut env,
            &mut session,
            &block,
            ("EAST", EAST),
            &queued,
            &[(EAST, live.as_str())],
        );
        ran.push((case, one));
    }
    let same = "place:shape_same[facing=west,lit=true]";
    for (case, side, neighbour) in [
        ("shape above", ("UP", ABOVE), same),
        (
            "shape beside another",
            ("EAST", EAST),
            "place:shape_live[facing=west,lit=true]",
        ),
        ("shape elsewhere", ("WEST", EAST), same),
    ] {
        let block = "place:shape_same";
        let one = reshape(&mut env, &mut session, block, side, neighbour, &[]);
        ran.push((case, one));
    }
    let after = place(&mut env, &mut session, "place:position", &[]);
    ran.push(("after the shapes", after));
    let stopped = ServerBoundary::BeforeStopped {
        dedicated: true,
        levels: Some(levels),
    };
    embed::server_boundary(&mut env, stopped).unwrap();
    let after = place(&mut env, &mut session, "place:position", &[]);
    ran.push(("stopped", after));

    session.close(&mut env);
    attachment.detach().unwrap();
    // SAFETY: nothing of this JVM is used after it is destroyed.
    let _ = unsafe { vm.destroy() };
    ran
}

/// See the module docs.
#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn a_mod_block_places_its_own_exact_state_or_says_why_not() {
    let Some(inputs) = inputs() else { return };
    let work = work("embed-placement");
    let jar = mod_jar(&work.0, &inputs);
    let ran = run(&inputs, &jar);
    // Every case, so one failure does not hide the others'.
    eprintln!("{ran:#?}");
    let of = |case: &str| &ran.iter().find(|(name, _)| *name == case).unwrap().1;

    for (case, one) in &ran {
        assert_eq!(one.contexts, 0, "{case} left its context");
        assert!(!one.pending, "{case} left an exception pending");
    }

    let position = Placement::State(state("place:position[facing=west,lit=false]"));
    let printed = "position -3,70,5 one true face EAST next -2,70,5 above -2,71,5";
    let exact: [(&str, Placement, &[&str]); 13] = [
        ("position", position.clone(), &[printed]),
        (
            "height",
            Placement::State(state("place:height[facing=west,lit=true]")),
            &["height 0.75"],
        ),
        (
            "neighbour",
            Placement::State(state("place:neighbour[facing=south,lit=false]")),
            &[],
        ),
        ("nothing", Placement::Null, &["nothing ran"]),
        (
            "throws",
            Placement::Threw("java.lang.IllegalStateException: no room here".into()),
            &[],
        ),
        ("after the throw", position.clone(), &[printed]),
        ("after the refusal", position.clone(), &[printed]),
        ("after the shapes", position, &[printed]),
        (
            "shape_live",
            Placement::State(state("place:shape_live[facing=south,lit=false]")),
            &[
                "shape_live ran",
                "-3,70,5 EAST -2,70,5 one level true own NORTH event WEST live SOUTH",
            ],
        ),
        (
            "shape_same",
            Placement::State(state("place:shape_same[facing=north,lit=false]")),
            &["shape_same ran"],
        ),
        (
            "shape_forwards",
            Placement::State(state("place:shape_forwards[facing=north,lit=false]")),
            &["shape_forwards ran"],
        ),
        ("shape_null", Placement::Null, &["shape_null ran"]),
        (
            "shape_throws",
            Placement::Threw("java.lang.IllegalStateException: no shape here".into()),
            &["shape_throws ran"],
        ),
    ];
    for (case, placement, console) in exact {
        let one = of(case);
        assert_eq!(one.placement, placement, "{case}");
        assert_eq!(one.console, console, "{case}");
        assert!(one.counted.is_empty(), "{case}: {:?}", one.counted);
    }

    // The mod got to its default state, which is not handed on as its answer.
    let guesses = of("guesses");
    assert_eq!(guesses.console, ["guesses ran"]);
    let Placement::Refused { why, .. } = &guesses.placement else {
        panic!("a guess passed for an answer: {:?}", guesses.placement);
    };
    assert!(
        !guesses.counted.is_empty(),
        "refused without a count: {why}"
    );
    assert!(
        guesses
            .counted
            .keys()
            .chain([why])
            .any(|text| text.contains("getBlockState")),
        "the refusal names the read: {why}: {:?}",
        guesses.counted
    );

    let ignores = of("ignores");
    assert_eq!(ignores.console, ["ignores ran"]);
    let Placement::Refused { why, counted: 1 } = &ignores.placement else {
        panic!("not refused for one call: {:?}", ignores.placement);
    };
    assert!(
        why.starts_with("1 calls without an exact answer while it ran [counted: net/minecraft/")
            && why.contains("#getBlockState(Lnet/minecraft/core/BlockPos;)"),
        "{why}"
    );
    assert_eq!(ignores.counted.values().sum::<usize>(), 1, "{ignores:?}");

    for (case, names) in [
        ("shape_random", "random argument"),
        ("shape_tests_random", "random argument"),
        ("shape_writes", "setBlock"),
        ("shape_ticks", "scheduleTick"),
        ("shape_far", "getBlockState"),
    ] {
        let one = of(case);
        let ends = [format!("{case} ran"), format!("{case} caught")];
        assert_eq!(one.console, ends, "{case}");
        let Placement::Refused { why, .. } = &one.placement else {
            panic!("{case} passed for an answer: {:?}", one.placement);
        };
        assert!(
            !one.counted.is_empty(),
            "{case} refused without a count: {why}"
        );
        assert!(
            one.counted
                .keys()
                .chain([why])
                .any(|text| text.contains(names)),
            "{case} names {names}: {why}: {:?}",
            one.counted
        );
    }
    // The placeholder's own refusal is not counted, so this is the only count.
    for case in ["shape_random", "shape_tests_random"] {
        assert_eq!(of(case).counted.values().sum::<usize>(), 1, "{case}");
    }
    for (case, names) in [
        ("shape above", "no horizontal direction"),
        (
            "shape beside another",
            "its neighbour is of place:shape_live",
        ),
        ("shape elsewhere", "not one step"),
    ] {
        let one = of(case);
        assert!(
            matches!(&one.placement, Placement::Refused { why, counted: 1 } if why.contains(names)),
            "{case}: {:?}",
            one.placement
        );
        assert_eq!(one.counted.values().sum::<usize>(), 1, "{case}");
        assert!(one.console.is_empty(), "{case}: the block ran");
    }

    let unregistered = of("unregistered");
    assert!(
        matches!(&unregistered.placement, Placement::NotRun(why) if why.contains("place:absent")),
        "{:?}",
        unregistered.placement
    );
    assert!(unregistered.counted.is_empty(), "{unregistered:?}");

    let stopped = of("stopped");
    assert_eq!(
        stopped.placement,
        Placement::Refused {
            why: "the server or its level is closed".into(),
            counted: 1
        }
    );
    assert_eq!(stopped.counted.values().sum::<usize>(), 1, "{stopped:?}");
    assert!(stopped.console.is_empty(), "the block ran: {stopped:?}");
}
