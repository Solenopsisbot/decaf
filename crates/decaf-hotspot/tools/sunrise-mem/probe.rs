//! Memory probe for Sunrise's server, with many block states and items declared by a native mod.
//!
//! Not part of Sunrise and not part of Decaf's build. `build.sh` copies this file into a
//! throwaway copy of Sunrise at the pinned commit, as one more test module of `sunrise-gameplay`,
//! because the pieces that boot a server without its command line (and without its EULA gate:
//! no server is started) are test fixtures of that crate. See `README.md`.
//!
//! The declarations go through the same mod API Decaf's mod uses (`mod/src/content.rs`,
//! `block_entry` and `item_entry`): `BlocksEvent::register` with a `minecraft:stone` template,
//! `item = false`, boolean and enum state properties, no shapes of its own.
//!
//! Environment:
//! * `SUNRISE_TEST_RESOURCES`: prepared resources (output version 9). Read only.
//! * `MEM_SHAPE`: `blocks:states,blocks:states,...`; empty declares no block.
//! * `MEM_ITEMS`: how many items to declare.
//! * `MEM_REPORT`: file the readings are appended to.
//! * `MEM_CHUNKS`: `1` force-loads 81 chunks after the idle readings and reads again.

use crate::game::server_side::resource_load_server::load_resources_for_role;
use mod_api::__private::native::BuiltMod;
use mod_api::{
    Block, BlockStateProperty, BlocksEvent, Hooks, Item, ItemsEvent, ModEntry, RegistrationContext,
};
use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sunrise_game_data::lang::{self, Language};
use sunrise_gameplay_common::game::{
    Options,
    execution_role::ExecutionRole,
    mods::{LoadRole, ModsState},
    resource_load::Progress,
    test_fixtures::{offline_profiles, prepare_game_boot, resolve_parts, tempfile},
};
use sunrise_level::sim_settings::SimSettings;
use sunrise_mod_package::{mod_list::NATIVE_DIR, runtime::Runtime};

/// The game's allocator (`sunrise-client/src/lib.rs`), so that the heap is laid out as the game's.
#[global_allocator]
static ALLOCATOR: sunrise_threads::GameAllocator = sunrise_threads::GAME_ALLOCATOR;

const ID: &str = "memblocks";
static BUILT: &[BuiltMod] = &[BuiltMod {
    id: ID,
    version: "1.0.0",
    side: mod_api::Side::Both,
}];

/// `states` as a list of property sizes, each at most 5, so that a block's states come from
/// several small properties as vanilla's do (stairs: 4 x 2 x 5 x 2).
fn factors(mut states: u32) -> Vec<u32> {
    let mut primes = Vec::new();
    let mut p = 2;
    while states > 1 {
        if states % p == 0 {
            primes.push(p);
            states /= p;
        } else {
            p += 1;
        }
    }
    primes.sort_unstable_by(|a, b| b.cmp(a));
    let mut out: Vec<u32> = Vec::new();
    for prime in primes {
        match out.iter_mut().find(|f| **f * prime <= 5) {
            Some(f) => *f *= prime,
            None => out.push(prime),
        }
    }
    out
}

struct Synth {
    shape: Vec<(u32, u32)>,
    items: u32,
}

#[mod_api::__subscriptions]
impl Hooks for Synth {
    fn blocks(&self, _: &RegistrationContext, event: &mut BlocksEvent<'_>) {
        const NAMES: [&str; 5] = ["facing", "half", "shape", "kind", "layers"];
        const VALUES: [&str; 5] = ["north", "south", "west", "east", "up"];
        let mut n = 0;
        let mut refused = 0;
        for &(count, states) in &self.shape {
            let properties: Vec<(String, BlockStateProperty)> = factors(states)
                .into_iter()
                .enumerate()
                .map(|(i, size)| {
                    let name = format!("{}_{i}", NAMES[i % NAMES.len()]);
                    let property = if size == 2 {
                        BlockStateProperty::Boolean
                    } else {
                        BlockStateProperty::Enum {
                            values: VALUES[..size as usize]
                                .iter()
                                .map(|v| (*v).to_owned())
                                .collect(),
                        }
                    };
                    (name, property)
                })
                .collect();
            for _ in 0..count {
                let mut block = Block::default();
                block.id = format!("{ID}:decorative_block_{n}");
                block.template = "minecraft:stone".into();
                block.item = false;
                block.state_properties = properties.iter().cloned().collect();
                if event.register(block).is_err() {
                    refused += 1;
                }
                n += 1;
            }
        }
        eprintln!("MEM declared blocks={n} refused={refused}");
    }

    fn items(&self, _: &RegistrationContext, event: &mut ItemsEvent<'_>) {
        let mut refused = 0;
        for n in 0..self.items {
            let item = Item::new(format!("{ID}:decorative_item_{n}"), "minecraft:stick");
            if event.register(item).is_err() {
                refused += 1;
            }
        }
        eprintln!("MEM declared items={} refused={refused}", self.items);
    }
}

/// `field:   123 kB` in a `/proc` file, in MiB.
fn field(text: &str, name: &str) -> f64 {
    text.lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(f64::NAN, |kib| kib / 1024.0)
}

struct Report {
    out: std::fs::File,
    started: Instant,
}

impl Report {
    fn line(&mut self, text: &str) {
        eprintln!("{text}");
        writeln!(self.out, "{text}").unwrap();
    }

    fn read(&mut self, stage: &str) {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
        let (commit, peak_commit) = sunrise_threads::allocator_commit();
        let line = format!(
            "MEM stage={stage} t={:.2} rss={:.1} hwm={:.1} pss={:.1} anon={:.1} pss_anon={:.1} \
             pss_file={:.1} swap={:.1} threads={} commit={:.1} peak_commit={:.1} live={:.1}",
            self.started.elapsed().as_secs_f64(),
            field(&rollup, "Rss"),
            field(&status, "VmHWM"),
            field(&rollup, "Pss"),
            field(&rollup, "Anonymous"),
            field(&rollup, "Pss_Anon"),
            field(&rollup, "Pss_File"),
            field(&rollup, "Swap"),
            (field(&status, "Threads") * 1024.0) as u64,
            commit as f64 / 1048576.0,
            peak_commit as f64 / 1048576.0,
            // The mimalloc pages holding live allocations, each counted whole.
            sunrise_threads::allocator_stats::live_bytes()
                .map_or(f64::NAN, |bytes| bytes as f64 / 1048576.0),
        );
        self.line(&line);
    }
}

/// Ticks the server at 20 TPS for `seconds`.
fn idle(game: &mut crate::game::ServerGame<'_>, seconds: u64) {
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        let next = Instant::now() + Duration::from_millis(50);
        game.tick_server(false).unwrap();
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

fn run() {
    sunrise_threads::configure_allocator();
    let shape: Vec<(u32, u32)> = std::env::var("MEM_SHAPE")
        .unwrap_or_default()
        .split(',')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (count, states) = part.split_once(':').unwrap();
            (count.parse().unwrap(), states.parse().unwrap())
        })
        .collect();
    let items: u32 = std::env::var("MEM_ITEMS").map_or(0, |v| v.parse().unwrap());
    let mut report = Report {
        out: std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::var_os("MEM_REPORT").unwrap())
            .unwrap(),
        started: Instant::now(),
    };
    let extra_blocks: u64 = shape.iter().map(|&(n, _)| u64::from(n)).sum();
    let extra_states: u64 = shape.iter().map(|&(n, s)| u64::from(n) * u64::from(s)).sum();
    report.line(&format!(
        "MEM run shape={shape:?} extra_blocks={extra_blocks} extra_states={extra_states} extra_items={items}"
    ));
    report.line(&format!(
        "MEM sizes block_state={} state_facts={} api_block_state={}",
        size_of::<sunrise_world::chunk::BlockState>(),
        size_of::<sunrise_items::blocks::StateFacts>(),
        size_of::<mod_api::BlockState>(),
    ));
    report.read("process");

    let work = tempfile::tempdir().unwrap();
    let package = work.path().join(NATIVE_DIR).join(ID);
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(
        package.join("sunrise-mod.toml"),
        format!(
            "id='{ID}'\nname='{ID}'\nversion='1.0.0'\napi='0.2'\nside='both'\ncapabilities=['registries']\n[native]\ngame='26.3'\nsunrise='{}'\n",
            "a".repeat(40),
        ),
    )
    .unwrap();
    std::fs::write(
        package.join("Cargo.toml"),
        format!("[package]\nname='{ID}'\nversion='1.0.0'\n"),
    )
    .unwrap();
    std::fs::write(package.join("src/lib.rs"), "").unwrap();
    let sources = ModsState {
        native: Arc::new(
            Runtime::load_with_builtins(&work.path().join("sunrise-engine"), BUILT, &[]).unwrap(),
        ),
        installation_side: sunrise_mod_package::manifest::Side::Server,
        ..Default::default()
    };
    let mods: mod_api::Mods = vec![ModEntry::new(ID, Box::new(Synth { shape, items }))].into();

    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::test_platform::install();
        sunrise_gameplay_common::game::api_values::install_packages(sources.native.packages(), &[])
            .unwrap();
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        mod_api::__private::mark_game_thread();
        let _data_maps = sunrise_sim::data_map_net::isolate_server_publication();
        let _language = lang::isolate_publication(Language::of("en_us", []));
        let base = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        report.read("boot");

        let root = sunrise_gameplay_common::game::mods::content_root(&base, &sources).unwrap();
        report.read("content");
        let prepared = root.prepared().to_path_buf();
        prepare_game_boot(&prepared, mod_api::testing::engine_platform::register_game_keys);
        report.read("keys");

        let role = ExecutionRole::DedicatedServer;
        let (resources, pack) = load_resources_for_role(
            root,
            Vec::new(),
            &base,
            LoadRole::startup(role),
            std::thread::available_parallelism().unwrap().get(),
            Instant::now(),
            &sources,
            &Progress::new(),
            true,
        )
        .unwrap();
        report.read("resources");
        report.line(&format!(
            "MEM loaded states={} items={}",
            pack.assets.registry.len(),
            pack.item_ids.len()
        ));

        let saves = tempfile::tempdir().unwrap();
        let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
        options.resources = prepared;
        options.execution_role = role;
        options.game_dir = Some(saves.path().to_path_buf());
        options.mods = sources.clone();
        options.dedicated = Some(Vec::new());
        let mut game = crate::game::ServerGame::new(
            &resources,
            pack,
            options,
            SimSettings::default(),
            None,
            offline_profiles,
        )
        .unwrap();
        report.read("game");
        game.reset_entity_residency();
        game.native_lifecycle.begin_open(role.native_authority());
        resolve_parts(&game).unwrap();
        game.install_root_registry_snapshots();
        game.server.save.0 = Arc::new(sunrise_sim::save::SaveDir::new(
            saves.path().to_path_buf(),
            sunrise_sim::save::LevelShape::OVERWORLD,
            Some(Default::default()),
        ));
        game.refresh_attachment_codec_context();
        report.read("parts");
        let mut request = crate::game::world_loading::WorldRequest::new(
            "memworld",
            None,
            Some(1234),
            true,
            None,
            Arc::new(sunrise_game_data::gamerules::RuleRegistry::vanilla()),
        )
        .unwrap();
        request.save_root = saves.path().to_owned();
        game.load_world(request).unwrap();
        report.read("world");
        report.line(&format!("MEM chunks={}", game.world.chunks.len()));

        // As `scale.md`: idle, then read; here three readings 10 s apart.
        idle(&mut game, 60);
        for i in 1..=3 {
            report.read(&format!("idle{i}"));
            if i < 3 {
                idle(&mut game, 10);
            }
        }
        report.line(&format!("MEM chunks={}", game.world.chunks.len()));

        if std::env::var_os("MEM_CHUNKS").is_some_and(|v| v == "1") {
            let ok = game.run_command("forceload add -64 -64 79 79");
            report.line(&format!("MEM forceload ok={ok}"));
            idle(&mut game, 45);
            report.line(&format!("MEM chunks={}", game.world.chunks.len()));
            report.read("forced");
        }
    });
}

#[test]
#[ignore = "a measurement, run by crates/decaf-hotspot/tools/sunrise-mem/run.sh"]
fn decaf_mem_probe() {
    sunrise_gameplay_common::game::test_fixtures::run_with_game_stack(run);
}
