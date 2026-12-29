//! `decaf-hotspot ticks`: H10's in-game round 1 without the game (docs/hotspot/mod-integration.md,
//! "Headless ticks"). A Fabric pack starts through [`crate::hotspot::embed`] exactly as the Sunrise mod
//! starts one (`embed::select_fabric`, `prepare_fabric`, `start_prepared`), then the server's
//! lifecycle and `--n` synthetic server ticks are fired at the listeners the start recorded,
//! through the same calls the mod's HotSpot engine makes (`embed::run_listeners`, the host handed
//! out and back with `Session::hand_over` around every firing, a collection point per tick).
//!
//! Each tick fires `START_SERVER_TICK`, then `START_LEVEL_TICK` and `END_LEVEL_TICK` for each of
//! the three vanilla levels, then `END_SERVER_TICK`: a dedicated server's order, with
//! `tickServer` running every tick (`EventContext::server_ticks`). What the report counts:
//!
//! * per tick, the listener calls dispatched, failed, and the calls counted in the host while
//!   they ran (the bridge's own counts included: `Session::hand_over` drains them);
//! * every counted call by key, over all the firings (the per-gap counts: a listener the bridge
//!   did not pin, an argument with no shim object, a model call Decaf does not answer...);
//! * every failure by reason;
//! * the cost of the hand-over (the lock, the drain, the swap), of the listener calls, and of the
//!   collection point, per firing and per tick;
//! * the host's retained values after the start, after the ticks and after a final collection:
//!   a count that grows with the ticks is a leak (`--gc-between` collects Java's garbage while
//!   the host is out, so the handle reaper's releases queue behind the session's lock);
//! * with `--use-block`, a player's `UseBlockCallback` firing inside every tick (before
//!   `END_SERVER_TICK`): what its listeners answered (an `InteractionResult`, read exactly by
//!   `embed::run_listeners`), and how many ran before one decided (H10 in-game round 3). The
//!   player is `--player`'s while online; without one, no listener can be handed a player.
//!   `--clicked STATE` is the clicked block's state as `/setblock` spells it
//!   (`minecraft:oak_log[axis=y]`), which the mod reads from the live world; without it the
//!   click has none, as for a chunk that isn't loaded.
//!
//! With `--player` one player ([`PLAYER`]) is online in every firing's façade, so a server
//! listener that walks `getPlayerList().getPlayers()` is handed their `ServerPlayer` (wave 1220
//! P11: carryon's `END_SERVER_TICK` reads its Fabric attachment on each player). `--respawn
//! death@T` or `alive@T` clones them into a new life before tick `T` (a death, or the End exit)
//! and hands the clone to the bridge as the mod's engine does (`ServerBoundary::PlayerCloned`);
//! `--leave T` logs them out before tick `T` (the pack's `ServerPlayerEvents.LEAVE` listeners,
//! then `ServerBoundary::PlayerLeft`), and `--join T`
//! logs them in again before tick `T`: a new session, so a new `ServerPlayer` at life 0 (as the
//! mod's `next_life` counts a login), with nothing carried over from the last one.
//!
//! ```text
//! decaf-hotspot ticks --facts F --cp CP [--kind fabric] [--n TICKS] [--collect-per-firing]
//!     [--gc-between] [--use-block [--clicked STATE]] [--player [--respawn death@T|alive@T]... [--leave T] [--join T]] JAR...
//! ```
//! `DECAF_FABRIC_RESOLVER_CP` names the real Fabric Loader, as for `run`.

use super::real;
use crate::hotspot::Args;
use crate::hotspot::embed::{self, FabricLaunch, ListenerOutcome};
use crate::hotspot::vm::Vm;
use crate::runtime::events::{
    ClickedState, EventContext, EventFacade, EventFiring, FacadeLevel, FacadePlayer, GameEvent,
    GameListener, PhaseOrdering, dispatch_order,
};
use crate::runtime::{ServerFacts, StdHost};
use jni::JNIEnv;
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The three vanilla levels a server ticks, in its order.
const LEVELS: [&str; 3] = [
    "minecraft:overworld",
    "minecraft:the_nether",
    "minecraft:the_end",
];

/// The `--player`: one login (session 1), entity id 1, in the overworld.
const PLAYER: u128 = 0x0000_0000_0000_4000_8000_0000_0000_002a;

fn first_life() -> FacadePlayer {
    FacadePlayer {
        uuid: PLAYER,
        name: "decaf".into(),
        level: Some(LEVELS[0].into()),
        entity_id: Some(1),
        session: 1,
        life: 0,
    }
}

/// Durations of one kind, for percentiles.
#[derive(Default)]
struct Samples(Vec<Duration>);

impl Samples {
    fn push(&mut self, d: Duration) {
        self.0.push(d);
    }

    /// p50, p99 and the maximum, in microseconds.
    fn json(&mut self) -> serde_json::Value {
        if self.0.is_empty() {
            return json!(null);
        }
        self.0.sort();
        let at = |p: f64| {
            let index = ((self.0.len() - 1) as f64 * p).round() as usize;
            self.0[index].as_secs_f64() * 1e6
        };
        let total: Duration = self.0.iter().sum();
        json!({
            "n": self.0.len(),
            "p50_us": at(0.5),
            "p99_us": at(0.99),
            "max_us": at(1.0),
            "mean_us": total.as_secs_f64() * 1e6 / self.0.len() as f64,
        })
    }
}

/// What the listeners of one event did, summed over its firings.
#[derive(Default)]
struct Tally {
    dispatched: usize,
    ok: usize,
    failed: usize,
}

impl Tally {
    fn add(&mut self, outcomes: &[ListenerOutcome], failures: &mut BTreeMap<String, usize>) {
        self.dispatched += outcomes.len();
        for outcome in outcomes {
            match outcome {
                Ok(_) => self.ok += 1,
                Err(reason) => {
                    self.failed += 1;
                    *failures.entry(reason_key(reason)).or_default() += 1;
                }
            }
        }
    }

    fn json(&self) -> serde_json::Value {
        json!({"dispatched": self.dispatched, "ok": self.ok, "failed": self.failed})
    }
}

/// A failure reason as a grouping key: its first line, at most 200 characters.
fn reason_key(reason: &str) -> String {
    let line = reason.lines().next().unwrap_or_default();
    line.chars().take(200).collect()
}

/// The host's counted calls by key.
fn counted(host: &StdHost) -> BTreeMap<String, usize> {
    host.unknown_host_calls().into_iter().collect()
}

/// The `ticks` command (see the module docs).
pub(crate) fn run<'vm>(
    args: &Args,
    owner: &'vm mut Option<Vm>,
    command_attachment: &mut Option<crate::hotspot::vm::ThreadAttachment<'vm>>,
    game_overlay: &mut Option<tempfile::TempDir>,
) -> Result<serde_json::Value, String> {
    let t_all = Instant::now();
    let (vm, create_ms) = super::create_fabric_vm(owner, &args.cp, game_overlay, false)?;
    let resolver = real::class_path_value()?;
    let launch = FabricLaunch {
        jars: &args.jars,
        kind: &args.kind,
        facts: &args.facts,
        resolver: &resolver,
        game_version: Some(real::MINECRAFT),
    };
    // The mod's order: the real selection attached, the preparation detached, the start
    // attached again (`engine_hotspot::owner_main`).
    let selection = crate::hotspot::attached(vm, |env| {
        let selected = embed::select_fabric(env, &launch)?;
        super::reserve_game_access(env, game_overlay.as_ref())?;
        Ok(selected)
    })?;
    let prepared = embed::prepare_fabric_with_config(&launch, selection, &args.fabric_config)?;
    // As for run, publish the result before a potentially blocked JNI detach.
    let attachment = command_attachment.insert(vm.attach().map_err(|e| e.to_string())?);
    {
        // SAFETY: every JNI reference this command makes stays inside this block, on this
        // thread, before the attachment is detached.
        let mut env = unsafe { attachment.raw_env() };
        let t = Instant::now();
        let (start, mut session) = embed::start_prepared(&mut env, prepared, &args.facts)?;
        let start_ms = t.elapsed().as_secs_f64() * 1e3;
        let report = crate::hotspot::bridge::try_with(|s| s.empty_server_arguments)
            .map_err(|e| format!("reading Fabric server argument source: {e:?}"))
            .and_then(|verified| {
                // These are server ticks: they run no client task.
                let undrained = super::count_undrained_client_tasks()?;
                let mut report = ticks(&mut env, args, &start, &mut session)?;
                super::report_undrained_client_tasks(&mut report, undrained);
                Ok((verified, report))
            });
        // The supervised workers stop here, not after the entrypoints (threads.md §7.6).
        let shutdown = session.close(&mut env);
        report.map(|(verified, mut report)| {
            if verified {
                report["fabric_argument_source"] = json!("resolver");
            }
            // What the session's shutdown counted as outliving it, or why it failed.
            report["mod_threads_at_shutdown"] = json!(shutdown);
            let mut by_cause = std::collections::BTreeMap::<&str, usize>::new();
            for cause in &start.causes {
                *by_cause.entry(cause.key()).or_default() += 1;
            }
            report["start"] = json!({
                "ran": start.ran,
                "entrypoints": start.entrypoints.len(),
                "failures": start.failures.len(),
                "failures_sample": start.failures.iter().take(8).collect::<Vec<_>>(),
                // H10 in-game round 2: what each failure traces to, and every failure with
                // its cause, so a run's breakdown can be read and checked by hand.
                "causes": by_cause,
                "failures_by_cause": start
                    .failures
                    .iter()
                    .zip(&start.causes)
                    .map(|(failure, cause)| json!({"cause": cause.key(), "failure": failure}))
                    .collect::<Vec<_>>(),
                "selected_roots": start.selected_roots,
                "nested_entrypoints": start.nested_entrypoints,
                "start_ms": start_ms,
            });
            report["timing_ms"] = json!({
                "jvm_create": create_ms,
                "total": t_all.elapsed().as_secs_f64() * 1e3,
            });
            report
        })
    }
}

/// What the firings measured, and how they fire.
struct Firings {
    /// One synthetic world's rules and virtual path throughout the server lifetime.
    server: Arc<ServerFacts>,
    by_event: BTreeMap<GameEvent, Vec<GameListener>>,
    /// `--collect-per-firing`: a collection point after every firing, not once per tick.
    per_firing: bool,
    /// `--gc-between`: Java collects its garbage while the host is out.
    gc_between: bool,
    failures: BTreeMap<String, usize>,
    hand_over: Samples,
    listeners: Samples,
    collect: Samples,
    /// Counts the bridge kept on its own side that the hand-overs moved into the host.
    drained: usize,
    /// `--use-block`: each firing's answer, and how many listeners ran.
    decided: BTreeMap<String, usize>,
    /// `--player`, while online: in every firing's façade.
    player: Option<FacadePlayer>,
    /// `--clicked`: the state of the block every use is on.
    clicked: Option<ClickedState>,
}

impl Firings {
    /// Hand the host out and take it straight back, as the mod's engine does around every
    /// firing it dispatches: the bridge's own counts move into the host, and the reaper's
    /// queued releases reach it once the lock is let go.
    fn swap(&mut self, env: &mut JNIEnv<'_>, session: &mut embed::Session) -> Result<(), String> {
        let t = Instant::now();
        let out: RefCell<Option<StdHost>> = RefCell::new(None);
        let mut moved_now = 0;
        let gc = self.gc_between;
        let back = session.hand_over(
            |host, _, moved| {
                moved_now = moved;
                *out.borrow_mut() = Some(host);
            },
            || {
                if gc {
                    // While the host is out: the reaper's releases wait for the lock.
                    let _ = env.call_static_method("java/lang/System", "gc", "()V", &[]);
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_clear();
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                out.borrow_mut().take().map(|host| (host, ()))
            },
        )?;
        self.drained += moved_now;
        self.hand_over.push(t.elapsed());
        back.ok_or_else(|| "the host did not come back".to_owned())
    }

    /// One firing of `event` (see [`Self::swap`]), then a collection point when it ends a
    /// tick or the lifecycle, or always under `--collect-per-firing`.
    fn fire(
        &mut self,
        env: &mut JNIEnv<'_>,
        session: &mut embed::Session,
        event: GameEvent,
        level: Option<&str>,
        tick: i32,
    ) -> Result<Tally, String> {
        let facade = EventFacade {
            server: Arc::clone(&self.server),
            dedicated: true,
            tick_count: tick,
            levels: LEVELS
                .iter()
                .map(|id| FacadeLevel {
                    id: (*id).to_owned(),
                    game_time: i64::from(tick),
                    day_time: i64::from(tick),
                    ..FacadeLevel::default()
                })
                .collect(),
            players: self.player.iter().cloned().collect(),
            ..EventFacade::default()
        };
        let mut context = EventContext {
            level: level.map(str::to_owned),
            has_time: Some(true),
            server_ticks: Some(true),
            ..EventContext::default()
        };
        if event == GameEvent::UseBlock {
            // The online player (`--player`), or player 1, whom no façade names, uses the
            // block at 1,64,2 with the main hand, from above.
            context.player = Some(self.player.as_ref().map_or(1, |player| player.uuid));
            context.pos = Some([1, 64, 2]);
            context.face = Some([0, 1, 0]);
            context.off_hand = Some(false);
            context.clicked = self.clicked.clone();
        }
        if event == GameEvent::PlayerLeave
            && let Some(player) = &self.player
        {
            context.player = Some(player.uuid);
            // `first_life` and `--join` are its logins.
            context.leaver = player.entity_id.map(|entity| Ok((player.session, entity)));
        }
        let mut firing = EventFiring::new(event, Arc::new(facade), context);
        self.swap(env, session)?;
        let listeners = self
            .by_event
            .get(&event)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let t = Instant::now();
        let outcomes = embed::run_listeners(env, listeners, &mut firing);
        self.listeners.push(t.elapsed());
        let mut tally = Tally::default();
        tally.add(&outcomes, &mut self.failures);
        if event == GameEvent::UseBlock {
            let ran = outcomes
                .iter()
                .filter(|outcome| outcome.as_ref().is_ok_and(|run| run.ran))
                .count();
            let answer = match (&firing.interaction, firing.cancelled) {
                (Some(name), _) => name.clone(),
                (None, true) => "cancelled, no result".to_owned(),
                (None, false) => "PASS".to_owned(),
            };
            *self
                .decided
                .entry(format!("{answer} after {ran} ran"))
                .or_default() += 1;
        }
        // A player's use fires inside the tick: its collection point is the tick's.
        if self.per_firing
            || event == GameEvent::ServerTickEnd
            || (!is_tick(event) && !embed::DECIDING_EVENTS.contains(&event))
        {
            let t = Instant::now();
            session.collection_point()?;
            self.collect.push(t.elapsed());
        }
        Ok(tally)
    }
}

/// `into += one`.
fn add(into: &mut Tally, one: &Tally) {
    into.dispatched += one.dispatched;
    into.ok += one.ok;
    into.failed += one.failed;
}

/// The lifecycle and the ticks, on a started session (see the module docs).
fn ticks(
    env: &mut JNIEnv<'_>,
    args: &Args,
    start: &embed::FabricStart,
    session: &mut embed::Session,
) -> Result<serde_json::Value, String> {
    let n = usize::try_from(args.n.max(0)).unwrap_or(0);
    // The listeners the start recorded, as the mod's engine reads them: every one in the JVM,
    // whichever of the pack's jars declares its class.
    let recorded = session.with_host(|host| {
        embed::read_jar(host, |host| host.game_listeners_in_jvm(&start.jar, true))
    })??;
    let mut by_event: BTreeMap<GameEvent, Vec<GameListener>> = BTreeMap::new();
    let mut withheld: BTreeMap<&'static str, usize> = BTreeMap::new();
    for listener in &recorded.listeners {
        if embed::dispatched(listener) {
            by_event
                .entry(listener.event)
                .or_default()
                .push(listener.clone());
        } else {
            *withheld.entry(listener.event.name()).or_default() += 1;
        }
    }
    // The order the mod runs them in (`lib.rs`'s `listener_order`): Fabric phases with the
    // pack's `addPhaseOrdering`, then registration order (H10 in-game review m1).
    let orderings: Vec<&PhaseOrdering> = recorded.phase_orderings.iter().collect();
    for listeners in by_event.values_mut() {
        let entries: Vec<(usize, usize, &GameListener)> = listeners
            .iter()
            .enumerate()
            .map(|(slot, listener)| (0, slot, listener))
            .collect();
        let order = dispatch_order(&entries, &orderings);
        *listeners = order
            .iter()
            .map(|&(_, slot)| listeners[slot].clone())
            .collect();
    }
    let dispatchable: BTreeMap<&'static str, usize> = by_event
        .iter()
        .map(|(event, listeners)| (event.name(), listeners.len()))
        .collect();
    let mut run = Firings {
        server: Arc::new(ServerFacts {
            // The dedicated-server layout used by Sunrise's virtual_world_dir.
            // This describes a path only. No world files are created or imported.
            world_dir: Some("/horizon/game/world".into()),
            ..ServerFacts::fresh_dedicated_server()
        }),
        by_event,
        per_firing: args.collect_per_firing,
        gc_between: args.gc_between,
        failures: BTreeMap::new(),
        hand_over: Samples::default(),
        listeners: Samples::default(),
        collect: Samples::default(),
        drained: 0,
        decided: BTreeMap::new(),
        player: args.player.then(first_life),
        clicked: args
            .clicked
            .as_deref()
            .map(|text| {
                ClickedState::parse(text)
                    .ok_or_else(|| format!("--clicked expects a block state, not {text:?}"))
            })
            .transpose()?,
    };
    let mut player_steps: Vec<String> = Vec::new();
    // The last session the player had (`first_life`'s is 1), for a `--join`'s next one.
    let mut sessions = 1;
    // The start's own bridge counts first, so the counts below are the firings'.
    run.swap(env, session)?;
    let counted_start = session.with_host(|host| counted(host))?;
    let retained_start = session.with_host(|host| host.retained_count())?;

    let mut lifecycle: BTreeMap<&'static str, Tally> = BTreeMap::new();
    // Vanilla builds the server's `Commands` (and fires `CommandRegistrationCallback`) with its
    // resources, before the server starts (H10 in-game round 4). The tree is read once
    // `SERVER_STARTING` ran too: its listeners can still register (`Commands#getDispatcher`), and
    // in game Sunrise registers commands after that event.
    use embed::ServerBoundary;
    let levels = std::sync::Arc::new(crate::runtime::events::ServerLevels {
        epoch: 1,
        ordered: LEVELS.iter().map(|id| ((*id).to_owned(), 0)).collect(),
    });
    embed::server_boundary(env, ServerBoundary::Start { dedicated: true })?;
    embed::server_boundary(env, ServerBoundary::Levels(Some(levels.clone())))?;
    let one = run.fire(env, session, GameEvent::RegisterCommands, None, 0)?;
    add(
        lifecycle
            .entry(GameEvent::RegisterCommands.name())
            .or_default(),
        &one,
    );
    let one = run.fire(env, session, GameEvent::ServerStarting, None, 0)?;
    add(
        lifecycle
            .entry(GameEvent::ServerStarting.name())
            .or_default(),
        &one,
    );
    // The run's server is a dedicated one (the facade's `dedicated`).
    let commands = embed::commands::walk(env, true).map(|read| commands_report(&read));
    let one = run.fire(env, session, GameEvent::ServerStarted, None, 0)?;
    add(
        lifecycle
            .entry(GameEvent::ServerStarted.name())
            .or_default(),
        &one,
    );
    let mut per_tick: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(n);
    let mut tick_tally: BTreeMap<&'static str, Tally> = BTreeMap::new();
    let mut tick_time = Samples::default();
    run.swap(env, session)?;
    let mut before = session.with_host(|host| host.unknown_host_call_count())?;
    for tick in 1..=n {
        let tick = i32::try_from(tick).unwrap_or(i32::MAX);
        // The player's lifecycle before this tick: a clone (the game counts the new life at
        // the clone moment, `FacadePlayer`) handed over as the mod's engine hands it, then a
        // logout.
        for &(at, death) in &args.respawns {
            if at == tick
                && let Some(player) = run.player.as_mut()
            {
                let from = (player.session, player.life);
                player.life += 1;
                let to = (player.session, player.life);
                embed::server_boundary(
                    env,
                    ServerBoundary::PlayerCloned {
                        uuid: PLAYER,
                        from,
                        to,
                        death,
                    },
                )?;
                player_steps.push(format!(
                    "{} before tick {tick}: {from:?} -> {to:?}",
                    if death { "death" } else { "End exit" }
                ));
            }
        }
        // Still listed, as at `PlayerList.remove` entry. A pack with no such listener fires
        // nothing, so its report stays as it was.
        if args.leave == Some(tick)
            && run.player.is_some()
            && run.by_event.contains_key(&GameEvent::PlayerLeave)
        {
            let one = run.fire(env, session, GameEvent::PlayerLeave, None, tick)?;
            add(
                lifecycle.entry(GameEvent::PlayerLeave.name()).or_default(),
                &one,
            );
        }
        if args.leave == Some(tick)
            && let Some(left) = run.player.take()
        {
            sessions = left.session;
            embed::server_boundary(env, ServerBoundary::PlayerLeft(PLAYER))?;
            player_steps.push(format!("left before tick {tick}"));
        }
        if args.join == Some(tick) && args.player && run.player.is_none() {
            // A login: the next session's first life, and a new entity id, as vanilla gives
            // the new `ServerPlayer` (no boundary: the bridge learns the life from its key).
            sessions += 1;
            run.player = Some(FacadePlayer {
                session: sessions,
                entity_id: i32::try_from(sessions).ok(),
                ..first_life()
            });
            player_steps.push(format!("joined before tick {tick}: session {sessions}"));
        }
        let t = Instant::now();
        let mut this = Tally::default();
        let mut firings = vec![(GameEvent::ServerTickStart, None)];
        for level in LEVELS {
            firings.push((GameEvent::LevelTickStart, Some(level)));
            firings.push((GameEvent::LevelTickEnd, Some(level)));
        }
        if args.use_block {
            firings.push((GameEvent::UseBlock, Some(LEVELS[0])));
        }
        firings.push((GameEvent::ServerTickEnd, None));
        for (event, level) in firings {
            let one = run.fire(env, session, event, level, tick)?;
            add(&mut this, &one);
            add(tick_tally.entry(event.name()).or_default(), &one);
        }
        tick_time.push(t.elapsed());
        // The bridge's own counts of this tick land in the host at a hand-over.
        run.swap(env, session)?;
        let after = session.with_host(|host| host.unknown_host_call_count())?;
        per_tick.push((
            this.dispatched,
            this.ok,
            this.failed,
            after.saturating_sub(before),
        ));
        before = after;
    }
    let retained_ticks = session.with_host(|host| host.retained_count())?;
    for event in [GameEvent::ServerStopping, GameEvent::ServerStopped] {
        if event == GameEvent::ServerStopped {
            embed::server_boundary(
                env,
                ServerBoundary::BeforeStopped {
                    dedicated: true,
                    levels: Some(levels.clone()),
                },
            )?;
        }
        let one = run.fire(env, session, event, None, 0)?;
        add(lifecycle.entry(event.name()).or_default(), &one);
    }
    // A last collection after Java's: whatever the ticks crossed and Java dropped is released
    // by the reaper, then collected.
    let _ = env.call_static_method("java/lang/System", "gc", "()V", &[]);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    std::thread::sleep(Duration::from_millis(100));
    session.collection_point()?;
    run.swap(env, session)?;
    let retained_end = session.with_host(|host| host.retained_count())?;
    let counted_end = session.with_host(|host| counted(host))?;
    let gaps: BTreeMap<&String, usize> = counted_end
        .iter()
        .filter_map(|(key, count)| {
            let since = count.saturating_sub(counted_start.get(key).copied().unwrap_or(0));
            (since > 0).then_some((key, since))
        })
        .collect();
    // H10 in-game round 2: the shim gaps the start counted (`embed::shim_gap`), which the
    // firings' `gaps` leave out.
    let start_shim_gaps: BTreeMap<&String, &usize> = counted_start
        .iter()
        .filter(|(key, _)| key.contains("hotspot: shim gap: "))
        .collect();
    let row = |(d, o, f, c): (usize, usize, usize, usize)| json!({"dispatched": d, "ok": o, "failed": f, "counted": c});
    let tallies = |map: &BTreeMap<&'static str, Tally>| {
        map.iter()
            .map(|(name, tally)| (*name, tally.json()))
            .collect::<BTreeMap<_, _>>()
    };
    // What the pack wrote to `System.out` (the sandbox sends it to the host's console, which the
    // mod logs after every firing): the last lines, for a test to read.
    let console: Vec<String> = session.with_host(|host| {
        let text = host.take_stdout();
        let lines: Vec<&str> = text.lines().collect();
        let skip = lines.len().saturating_sub(CONSOLE_LINES);
        lines[skip..]
            .iter()
            .map(|line| (*line).to_owned())
            .collect()
    })?;
    Ok(json!({
        "status": "ok",
        "command": "ticks",
        "collect": if run.per_firing { "firing" } else { "tick" },
        "listeners": {
            "recorded": recorded.listeners.len(),
            "dispatched": dispatchable,
            "withheld": withheld,
            "unsupported": recorded.unsupported,
        },
        "lifecycle": tallies(&lifecycle),
        "ticks": {
            "n": n,
            "by_event": tallies(&tick_tally),
            "first": per_tick.first().copied().map(row),
            "last": per_tick.last().copied().map(row),
            "counted_total": per_tick.iter().map(|t| t.3).sum::<usize>(),
            "counted_after_first": per_tick.iter().skip(1).map(|t| t.3).sum::<usize>(),
        },
        "gaps": gaps,
        "start_shim_gaps": start_shim_gaps,
        // Everything the start counted, by key (H10 in-game r4 B5: a test reads that a Mixin
        // Fabric never applies left no count of its own).
        "start_counted": &counted_start,
        "bridge_counts_drained": run.drained,
        "use_block": run.decided,
        "player": json!({"online_at_end": run.player.is_some(), "steps": player_steps}),
        "commands": commands.unwrap_or_else(|error| json!({"error": error})),
        "failures": run.failures,
        "notes": [FACADE_NOTE],
        "timing": {
            "hand_over": run.hand_over.json(),
            "listeners": run.listeners.json(),
            "collection_point": run.collect.json(),
            "tick": tick_time.json(),
        },
        "retained": {"after_start": retained_start, "after_ticks": retained_ticks, "after_gc": retained_end},
        "console": console,
    }))
}

/// The pack's command tree as the report shows it (H10 in-game round 4): each root command
/// with how many nodes and commands it reaches, and what the walk counted.
fn commands_report(read: &embed::commands::JvmCommands) -> serde_json::Value {
    use crate::runtime::brigadier::NodeKind;
    let tree = &read.tree;
    let mut roots = BTreeMap::new();
    for (id, node) in tree.roots() {
        let (mut nodes, mut commands, mut redirects) = (0usize, 0usize, 0usize);
        let mut seen = std::collections::BTreeSet::new();
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            if !seen.insert(at) {
                continue;
            }
            let n = &tree.nodes[at];
            nodes += 1;
            commands += usize::from(n.command.is_some());
            redirects += usize::from(n.redirect.is_some());
            stack.extend(n.children.iter().copied());
        }
        let name = match &node.kind {
            NodeKind::Literal(name) => name.clone(),
            other => format!("{other:?}"),
        };
        roots.insert(
            name,
            json!({"nodes": nodes, "commands": commands, "redirects": redirects}),
        );
    }
    // A small tree, node by node, for a test to read; a pack's is summarized by its roots.
    let detail: Vec<String> = if tree.nodes.len() <= 64 {
        tree.nodes
            .iter()
            .enumerate()
            .map(|(id, n)| {
                format!(
                    "{id} {:?} children={:?} command={} requirement={:?} redirect={:?} \
                     modifier={} fork={} suggests={}",
                    n.kind,
                    n.children,
                    n.command.is_some(),
                    n.requirement,
                    n.redirect,
                    n.modifier,
                    n.fork,
                    n.suggests.is_some()
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    json!({
        "nodes": tree.nodes.len(),
        "commands": read.commands.len(),
        "roots": roots,
        "gaps": read.gaps,
        "detail": detail,
    })
}

/// The headless run has no saved world or server configuration to read.
const FACADE_NOTE: &str = "Synthetic ticks use the game rules of a fresh 26.3 dedicated server. \
    The synthetic world path is /horizon/game/world. No saved files or registry data are loaded.";

/// How many of the pack's last console lines the report keeps.
const CONSOLE_LINES: usize = 200;

/// A tick's firings before its last (`END_SERVER_TICK`), after which the collection point runs.
fn is_tick(event: GameEvent) -> bool {
    matches!(
        event,
        GameEvent::ServerTickStart
            | GameEvent::ServerTickEnd
            | GameEvent::LevelTickStart
            | GameEvent::LevelTickEnd
    )
}
