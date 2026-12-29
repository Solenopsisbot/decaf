//! Real Sunrise dispatch and report file. The mock replaces only the attached JVM owner.
//! The companion embed_ticks test exercises the actual bridge on the other side of Fire.
use super::*;
use mod_api::{
    LevelRef, ServerHost, ServerReadError, TransactionContext, TransactionScopeError,
    TransactionUnavailable, testing::FakeJournal,
};
use std::ops::ControlFlow;

const OVER: &str = "minecraft:overworld";
const NETHER: &str = "minecraft:the_nether";
const END: &str = "minecraft:the_end";

#[derive(Clone, Copy)]
enum Finish {
    Complete,
    Unavailable,
    Break,
    Reopened,
    Mixed,
}

struct TestHost {
    journal: FakeJournal<Vec<LevelRef>>,
    dir: PathBuf,
    levels: Vec<LevelRef>,
    finish: Finish,
    world: Option<PathBuf>,
    /// The server-data stack is there: it holds every file opened and two weapon files.
    server_data: bool,
    weapons: std::collections::BTreeMap<mod_api::Identifier, Vec<u8>>,
    probe_key: Option<mod_api::ItemKey>,
    probe_reads: std::cell::Cell<usize>,
}

impl TestHost {
    fn new() -> Self {
        Self {
            journal: FakeJournal::default(),
            dir: private_folder().unwrap(),
            levels: vec![],
            finish: Finish::Complete,
            world: None,
            server_data: false,
            weapons: Default::default(),
            probe_key: None,
            probe_reads: Default::default(),
        }
    }
    fn report(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.dir.join(crate::REPORT)).unwrap()).unwrap()
    }
}
impl Drop for TestHost {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// No clock backend. A level in a complete visit must still be a member.
impl mod_api::Host for TestHost {
    fn backend(&self) -> Option<mod_api::BackendRef<'_>> {
        None
    }
}
impl mod_api::prelude::ConfigHost for TestHost {
    fn dist(&self) -> mod_api::Dist {
        mod_api::Dist::Client
    }
    fn game_version(&self) -> &'static str {
        "26.3"
    }
    fn on(&self, _: &str) -> bool {
        true
    }
    fn config_dir(&self) -> &Path {
        &self.dir
    }
    fn dimension(&self) -> &'static str {
        OVER
    }
    fn server_has_time(&self) -> bool {
        true
    }
    fn instance_dir(&self) -> PathBuf {
        self.dir.clone()
    }
}
impl mod_api::prelude::KeysHost for TestHost {
    fn block_keys(&self) -> Vec<mod_api::BlockKey> {
        vec![]
    }
    fn item_keys(&self) -> Vec<mod_api::ItemKey> {
        vec![]
    }
    fn entity_type_keys(&self) -> Vec<mod_api::EntityTypeKey> {
        vec![]
    }
    fn menu_keys(&self) -> Vec<mod_api::MenuKey> {
        vec![]
    }
    fn enchantment_keys(&self) -> Vec<mod_api::EnchantmentKey> {
        vec![]
    }
}
impl mod_api::prelude::ResourcesHost for TestHost {
    fn open_resource(
        &self,
        _: mod_api::PackType,
        id: &mod_api::Identifier,
    ) -> Result<Option<Box<dyn std::io::Read + '_>>, mod_api::ResourceOpenError> {
        if self.server_data
            && let Some(bytes) = self.weapons.get(id)
        {
            return Ok(Some(Box::new(bytes.as_slice())));
        }
        Ok(self
            .server_data
            .then(|| Box::new(&b"{}"[..]) as Box<dyn std::io::Read>))
    }
    fn list_resources(
        &self,
        _: mod_api::PackType,
        folder: &str,
        _: &str,
    ) -> Vec<mod_api::Identifier> {
        let ids: &[&str] = match folder {
            _ if !self.server_data => &[],
            "damage_type" => &["minecraft:damage_type/generic.json"],
            "weapon_attributes" if !self.weapons.is_empty() => {
                return self.weapons.keys().cloned().collect();
            }
            "weapon_attributes" => &[
                "bettercombat:weapon_attributes/axe.json",
                "minecraft:weapon_attributes/iron_sword.json",
            ],
            _ => &[],
        };
        ids.iter()
            .map(|id| mod_api::Identifier::parse(id).unwrap())
            .collect()
    }
}
// A server firing may ask about the current dimension even before any level has
// opened. Report exactly the levels exposed by this host's visit_levels implementation.
impl mod_api::prelude::EntitiesHost for TestHost {
    fn level(&self, dimension: &str) -> Option<LevelRef> {
        self.levels
            .iter()
            .copied()
            .find(|level| level.dimension_id() == dimension)
    }
}
impl mod_api::prelude::ItemsHost for TestHost {
    fn item_key(&self, id: &mod_api::Identifier) -> Option<mod_api::ItemKey> {
        self.probe_reads.set(self.probe_reads.get() + 1);
        self.probe_key
            .filter(|_| id.as_str() == "minecraft:iron_axe")
    }

    fn item_default_component(&self, key: mod_api::ItemKey, id: &str) -> Option<mod_api::Tag> {
        self.probe_reads.set(self.probe_reads.get() + 1);
        assert_eq!(Some(key), self.probe_key);
        Some(match id {
            "minecraft:max_stack_size" => mod_api::Tag::Int(1),
            "minecraft:attribute_modifiers" => mod_api::Tag::List(vec![]),
            _ => unreachable!(),
        })
    }
}
mod_api::impl_host_areas!(TestHost, except(config, entities, items, keys, resources));
impl ServerHost for TestHost {
    fn backend_mut(&mut self) -> Option<mod_api::BackendMutRef<'_>> {
        None
    }
    fn with_current_transaction_scope(
        &mut self,
        callback: &mut dyn for<'loan> FnMut(&'loan mut dyn ServerHost, &'loan TransactionContext),
    ) -> Result<(), TransactionUnavailable> {
        FakeJournal::with_current_scope(self, |host| &host.journal, callback)
    }
    fn with_transaction_scope(
        &mut self,
        callback: &mut dyn for<'loan> FnMut(
            &'loan mut dyn ServerHost,
            &'loan TransactionContext,
        ) -> bool,
    ) -> Result<bool, TransactionScopeError> {
        FakeJournal::with_scope(
            self,
            |host| &mut host.journal,
            |host| host.levels.clone(),
            |host, world| host.levels = world,
            callback,
        )
    }
    fn transaction_matches(&self, tx: Option<&TransactionContext>) -> bool {
        self.journal.matches(tx)
    }
}
impl mod_api::prelude::ConfigServerHost for TestHost {
    fn world_dir(&self) -> Option<PathBuf> {
        self.world.clone()
    }
}
impl mod_api::prelude::ServicesServerHost for TestHost {
    fn levels(&self) -> &dyn mod_api::Levels {
        self
    }
    /// No player is online in these server lifetimes. Every server firing reads the online
    /// players (`server_facts::player_abilities`, wave 1220 P10), and the SDK's default
    /// `players` is unimplemented.
    fn players(&self) -> &dyn mod_api::Players {
        &NoPlayers
    }
}
/// An empty player list ([`TestHost`]'s `players`).
struct NoPlayers;
impl mod_api::Players for NoPlayers {
    fn server_players(&self) -> Vec<mod_api::PlayerRef> {
        Vec::new()
    }
    fn acting_player(&self) -> Option<mod_api::PlayerRef> {
        None
    }
}
impl mod_api::prelude::ModStateServerHost for TestHost {
    fn transaction_lifecycle(&self) -> mod_api::TransactionLifecycle {
        if self.journal.depth() > 0 {
            mod_api::TransactionLifecycle::Open
        } else {
            mod_api::TransactionLifecycle::None
        }
    }
}
mod_api::impl_server_host_areas!(TestHost, except(config, mod_state, services));
impl mod_api::Levels for TestHost {
    fn visit_levels(
        &self,
        visit: &mut dyn FnMut(LevelRef) -> ControlFlow<()>,
    ) -> Result<ControlFlow<()>, ServerReadError> {
        for &level in &self.levels {
            if visit(level).is_break() {
                return Ok(ControlFlow::Break(()));
            }
        }
        match self.finish {
            Finish::Complete | Finish::Reopened | Finish::Mixed => Ok(ControlFlow::Continue(())),
            Finish::Unavailable => Err(ServerReadError::Unavailable),
            Finish::Break => Ok(ControlFlow::Break(())),
        }
    }
}

struct Hooks(Arc<crate::HorizonJava>);
#[mod_api::__subscriptions]
impl mod_api::Hooks for Hooks {
    fn server_about_to_start(
        &self,
        h: &mut dyn ServerHost,
        e: &mut mod_api::ServerAboutToStartEvent,
    ) {
        mod_api::Hooks::server_about_to_start(&*self.0, h, e);
    }
    fn register_commands(
        &self,
        h: &mut dyn ServerHost,
        e: &mut mod_api::RegisterCommandsEvent<'_>,
    ) {
        mod_api::Hooks::register_commands(&*self.0, h, e);
    }
    fn server_stopping(&self, h: &mut dyn ServerHost, e: &mut mod_api::ServerStoppingEvent) {
        mod_api::Hooks::server_stopping(&*self.0, h, e);
    }
    fn register_configuration_tasks(
        &self,
        h: &mut dyn ServerHost,
        e: &mut mod_api::RegisterConfigurationTasksEvent<'_>,
    ) {
        mod_api::Hooks::register_configuration_tasks(&*self.0, h, e);
    }
    fn player_logged_in(&self, h: &mut dyn ServerHost, e: &mut mod_api::PlayerLoggedInEvent<'_>) {
        mod_api::Hooks::player_logged_in(&*self.0, h, e);
    }
    fn player_logged_out(&self, h: &mut dyn ServerHost, e: &mut mod_api::PlayerLoggedOutEvent<'_>) {
        mod_api::Hooks::player_logged_out(&*self.0, h, e);
    }
    fn level_load(&self, h: &mut dyn ServerHost, e: &mut mod_api::LevelLoadEvent<'_>) {
        mod_api::Hooks::level_load(&*self.0, h, e);
    }
    fn level_unload(&self, h: &mut dyn ServerHost, e: &mut mod_api::LevelUnloadEvent<'_>) {
        mod_api::Hooks::level_unload(&*self.0, h, e);
    }
    fn server_stopped(&self, h: &mut dyn ServerHost, e: &mut mod_api::ServerStoppedEvent) {
        mod_api::Hooks::server_stopped(&*self.0, h, e);
    }
}

fn exercise(
    listeners: Vec<GameListener>,
    body: impl FnOnce(&mut TestHost, &crate::HorizonJava),
) -> Vec<String> {
    exercise_stop(listeners, false, body)
}

fn exercise_stop(
    listeners: Vec<GameListener>,
    fail_first_stop: bool,
    body: impl FnOnce(&mut TestHost, &crate::HorizonJava),
) -> Vec<String> {
    let log = install_mock_with_stop_failure(listeners.clone(), usize::MAX, fail_first_stop);
    exercise_mock(listeners, log, body)
}

fn exercise_mock(
    listeners: Vec<GameListener>,
    log: Arc<Mutex<Vec<String>>>,
    body: impl FnOnce(&mut TestHost, &crate::HorizonJava),
) -> Vec<String> {
    let java = Arc::new(crate::HorizonJava::default());
    let mut jar = pack_jar("server-boundary.jar", listeners);
    jar.row.start_counting(&jar.host);
    {
        let mut state = java.state.lock().unwrap();
        state.loaded = true;
        state.jars.push(jar);
    }
    let mods = vec![mod_api::ModEntry::new(
        "horizon_java",
        Box::new(Hooks(java.clone())),
    )];
    STOP_ORDER.set(Some(log.clone()));
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            STOP_ORDER.set(None);
            shutdown();
            not_interpreted().remove("server-boundary.jar");
        }
    }
    let cleanup = Cleanup;
    mod_api::testing::with_mods(mods.into(), || body(&mut TestHost::new(), &java));
    drop(cleanup);
    log.lock().unwrap().clone()
}

// Check the exact JSON written before SERVER_STARTING listeners, not a later sync.
fn report_start(h: &mut TestHost, dedicated: bool, later: bool) {
    let file = h.dir.join(crate::REPORT);
    if file.exists() {
        std::fs::remove_file(file).unwrap();
    }
    mod_api::dispatch_server_about_to_start(h, dedicated);
    let report = h.report();
    let counted = &report["jars"][0]["counted"];
    let expected = if later {
        serde_json::json!({ (format!("bridge: hotspot: {}", runtime::SECOND_SERVER)): 1 })
    } else {
        serde_json::json!({})
    };
    assert_eq!(counted["since_start"], expected, "{report}");
    assert_eq!(counted["since_start_count"], usize::from(later), "{report}");
}

#[test]
fn the_start_report_counts_only_later_worlds_even_without_a_stop_or_listeners() {
    let _serial = serial();
    for stopped in [false, true] {
        for with_listener in [false, true] {
            let listeners = if with_listener {
                vec![listener(GameEvent::ServerStarting)]
            } else {
                vec![]
            };
            let trace = exercise(listeners, |host, java| {
                report_start(host, false, false);
                if stopped {
                    mod_api::dispatch_server_stopped(host, false);
                }
                report_start(host, false, true);
                // Missed STOPPED. Waiting for a stop before counting would silently miss world 3.
                report_start(host, false, true);
                assert_eq!(
                    java.state.lock().unwrap().jars[0].row.callbacks_ran,
                    usize::from(with_listener)
                );
            });
            let mut expected = Vec::new();
            for world in 0..3 {
                expected.push("Start { dedicated: false }");
                expected.push("Levels Some((0, []))");
                if with_listener {
                    expected.push("server_starting [0] collect=true");
                }
                if stopped && world == 0 {
                    expected.extend([
                        "BeforeStopped { dedicated: false, levels: None }",
                        "java_server_stopped",
                        "EndIntegrated",
                    ]);
                }
            }
            expected.push("shutdown");
            assert_eq!(trace, expected);
        }
    }
}

/// Sunrise names the world's folder at level load, not at the start. From then on its files are
/// unknown to the jars' hosts, and stay so when another world opens. No folder is guessed.
#[test]
fn a_worlds_folder_is_withheld_once_known_and_never_guessed() {
    let _serial = serial();
    exercise(vec![listener(GameEvent::ServerStarting)], |host, java| {
        let check = |expected: [bool; 2]| {
            let state = java.state.lock().unwrap();
            let unknown = |path: &str| state.jars[0].host.io_file_unknown(path);
            let worlds = ["/horizon/game/first", "/horizon/game/second"];
            assert_eq!(worlds.map(unknown), expected);
            assert_eq!(
                worlds.map(|world| unknown(&format!("{world}/serverconfig/a.toml"))),
                expected
            );
            assert!(!unknown("/horizon/game/first2"));
            assert!(!unknown("/horizon/game/config/a.toml"));
        };
        report_start(host, false, false);
        assert_eq!(java.state.lock().unwrap().server.world_dir, None);
        check([false, false]);
        host.world = Some(host.dir.join("first"));
        mod_api::dispatch_level_load(host, OVER);
        assert_eq!(
            java.state.lock().unwrap().server.world_dir.as_deref(),
            Some("/horizon/game/first")
        );
        check([true, false]);
        mod_api::dispatch_server_stopped(host, false);
        host.world = None;
        report_start(host, false, true);
        assert_eq!(java.state.lock().unwrap().server.world_dir, None);
        check([true, false]);
        mod_api::dispatch_server_stopped(host, false);
        // A host that names it at the start is followed at once.
        host.world = Some(host.dir.join("second"));
        report_start(host, false, true);
        check([true, true]);
    });
}

/// The server-data diagnostic reads at the start and at level loads until one is ready, starts
/// over with the next server, and changes no fact and no firing.
#[test]
fn server_data_is_read_at_the_start_and_until_a_level_load_finds_it() {
    use crate::server_data_probe::{Counts, NotProven, Readings};
    let _serial = serial();
    let absent = Some(Err(NotProven::CanaryAbsent));
    let ready = Some(Ok(Counts {
        reviewed_weapon_bytes: false,
        listed: 2,
        json: 2,
        bettercombat: 1,
        minecraft: 1,
    }));
    let run = |diagnosed: bool| {
        exercise(vec![listener(GameEvent::ServerStarting)], |host, java| {
            let check = |start, level| {
                if diagnosed {
                    let state = java.state.lock().unwrap();
                    assert_eq!(state.server_data, Readings { start, level });
                    assert!(state.item_defaults.is_none());
                }
            };
            report_start(host, false, false);
            check(absent, None);
            let facts = java.state.lock().unwrap().server.clone();
            mod_api::dispatch_level_load(host, OVER);
            check(absent, absent);
            host.server_data = diagnosed;
            mod_api::dispatch_level_load(host, NETHER);
            check(absent, ready);
            // Not read again once ready.
            host.server_data = false;
            mod_api::dispatch_level_load(host, END);
            check(absent, ready);
            assert!(Arc::ptr_eq(&facts, &java.state.lock().unwrap().server));
            mod_api::dispatch_server_stopped(host, false);
            host.server_data = diagnosed;
            report_start(host, false, true);
            check(ready, None);
        })
    };
    assert_eq!(run(true), run(false));
}

/// The full path through the mod's game hooks, using the released data but a test item host.
/// Keep the files local to the test. Neither mod jar nor any data from them is checked in.
#[test]
#[ignore = "requires DECAF_BETTER_COMBAT_JAR and DECAF_FARMERS_DELIGHT_JAR"]
fn item_component_probe_runs_only_on_verified_first_start_and_first_level() {
    use std::io::Read;
    let _serial = serial();
    let mut files = std::collections::BTreeMap::new();
    for name in ["DECAF_BETTER_COMBAT_JAR", "DECAF_FARMERS_DELIGHT_JAR"] {
        let file = std::fs::File::open(std::env::var_os(name).expect(name)).unwrap();
        let mut jar = zip::ZipArchive::new(file).unwrap();
        for &(path, _) in crate::weapon_data_pack::reviewed_files() {
            let Some(relative) = path.strip_prefix("data/") else {
                continue;
            };
            let Ok(entry) = jar.by_name(path) else {
                continue;
            };
            let (namespace, path) = relative.split_once('/').unwrap();
            let key = mod_api::Identifier::from_parts(namespace, path).unwrap();
            let mut data = Vec::new();
            entry.take(4097).read_to_end(&mut data).unwrap();
            assert!(files.insert(key, data).is_none());
        }
    }
    assert_eq!(files.len(), 42);
    let axe = mod_api::Identifier::parse("minecraft:iron_axe").unwrap();
    let mut fake = mod_api::testing::FakeHost::new();
    fake.registries.resolve_items([axe.clone()]).unwrap();
    let key = mod_api::prelude::ItemsHost::item_key(&fake, &axe).unwrap();
    for (verified_start, verified_level) in
        [(true, true), (true, false), (false, true), (false, false)]
    {
        let listeners = vec![listener(GameEvent::ServerStarting)];
        let (tx, rx) = mpsc::channel();
        let log = install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if fire.firing.event == GameEvent::ServerStarting && !fire.slots.is_empty() {
                tx.send(fire.firing.facade.weapon_files.clone()).unwrap();
            }
        });
        exercise_mock(listeners, log, |host, java| {
            host.server_data = true;
            host.probe_key = Some(key);
            let supply = |host: &mut TestHost, verified: bool| {
                host.weapons = files.clone();
                if !verified {
                    host.weapons.values_mut().next().unwrap().push(b' ');
                }
            };
            supply(host, verified_start);
            report_start(host, false, false);
            let carried = rx.try_recv().unwrap();
            assert_eq!(carried.is_some(), verified_start);
            if let Some(carried) = carried {
                assert_eq!(carried.len(), files.len());
                for ((path, bytes), (id, expected)) in carried.iter().zip(&files) {
                    assert_eq!(path, id.as_str());
                    assert_eq!(bytes, expected);
                }
            }
            assert_eq!(
                java.state.lock().unwrap().item_defaults.is_some(),
                verified_start
            );
            // 14 key lookups and two component reads for the only known item.
            let mut expected = if verified_start { 16 } else { 0 };
            assert_eq!(host.probe_reads.get(), expected);
            supply(host, verified_level);
            mod_api::dispatch_level_load(host, OVER);
            if verified_level {
                expected += 16;
            }
            assert_eq!(host.probe_reads.get(), expected);
            supply(host, true);
            mod_api::dispatch_level_load(host, NETHER);
            mod_api::dispatch_server_stopped(host, false);
            report_start(host, false, true);
            assert_eq!(rx.try_recv().unwrap().unwrap().len(), 42);
            assert!(java.state.lock().unwrap().item_defaults.is_none());
            mod_api::dispatch_level_load(host, OVER);
            assert_eq!(host.probe_reads.get(), expected);
        });
    }
}

/// The verified files cross to the owner thread in the firing they are given to. The mod keeps
/// nothing of them, so neither the stop nor the next server's start sees them.
#[test]
fn verified_weapon_files_travel_in_one_starting_firing_and_no_other() {
    use runtime::events::WeaponFiles;
    let _serial = serial();
    let listeners = vec![
        listener(GameEvent::ServerStarting),
        listener(GameEvent::ServerStopped),
    ];
    let (tx, rx) = mpsc::channel();
    let log = install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
        if !fire.slots.is_empty() {
            let files = fire.firing.facade.weapon_files.clone();
            tx.send((fire.firing.event, files)).unwrap();
        }
    });
    exercise_mock(listeners, log, |host, java| {
        // This host's server data never holds the reviewed files.
        report_start(host, false, false);
        assert_eq!(rx.try_recv(), Ok((GameEvent::ServerStarting, None)));

        let id = "demo:weapon_attributes/axe.json".to_owned();
        let files: WeaponFiles = vec![(id, b"{}".to_vec())].into();
        java.fire_server_starting(host, false, Some(Arc::clone(&files)));
        let (event, carried) = rx.try_recv().unwrap();
        assert_eq!(event, GameEvent::ServerStarting);
        assert!(Arc::ptr_eq(&carried.unwrap(), &files));
        assert_eq!(Arc::strong_count(&files), 1, "nothing outlives the firing");
        assert_eq!(java.state.lock().unwrap().facade().weapon_files, None);

        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(rx.try_recv(), Ok((GameEvent::ServerStopped, None)));
        report_start(host, false, true);
        assert_eq!(rx.try_recv(), Ok((GameEvent::ServerStarting, None)));
    });
}

#[test]
fn stopped_begins_even_without_listeners_and_only_integrated_ends_after_the_hook() {
    let _serial = serial();
    for dedicated in [false, true] {
        for (count, fail_first) in [(0, false), (2, false), (2, true)] {
            let trace = exercise_stop(
                (0..count)
                    .map(|_| listener(GameEvent::ServerStopped))
                    .collect(),
                fail_first,
                |host, java| {
                    report_start(host, dedicated, false);
                    mod_api::dispatch_server_stopped(host, dedicated);
                    assert_eq!(owner_slot().is_none(), dedicated);
                    let state = java.state.lock().unwrap();
                    let row = &state.jars[0].row;
                    let failures = usize::from(fail_first);
                    assert_eq!(row.callbacks_failed, failures);
                    assert_eq!(row.callbacks_ran, count - failures);
                },
            );
            let mut expected = vec![
                format!("Start {{ dedicated: {dedicated} }}"),
                "Levels Some((0, []))".to_owned(),
                format!("BeforeStopped {{ dedicated: {dedicated}, levels: None }}"),
            ];
            if count > 0 {
                let suffix = if dedicated { " dedicated" } else { "" };
                expected.push(format!("server_stopped [0, 1] collect=true{suffix}"));
            }
            expected.push("java_server_stopped".into());
            if !dedicated {
                expected.push("EndIntegrated".into());
            }
            expected.push("shutdown".into());
            assert_eq!(trace, expected);
        }
    }
}

#[test]
fn stopping_membership_is_ordered_complete_and_independent_of_clocks() {
    let _serial = serial();
    use Finish::*;
    let order = [OVER, NETHER, END]; // sorting swaps Nether and End
    for (ids, finish, known) in [
        (&order[..], Complete, true),
        (&[][..], Complete, true),
        (&[][..], Unavailable, false),
        (&order[..1], Unavailable, false),
        (&order[..1], Break, false),
        (&[OVER, OVER][..], Complete, false),
        (&order[..], Reopened, false),
        (&order[..], Mixed, false),
    ] {
        let trace = exercise(vec![], |host, java| {
            let make = |id: &'static str, epoch, generation| {
                LevelRef::with_generation(
                    mod_api::WorldEpoch::new(epoch),
                    mod_api::testing::FakeLevel::new(id).level().dimension(),
                    generation,
                )
            };
            host.levels = order.iter().map(|id| make(id, 51, 0)).collect();
            report_start(host, false, false);
            // Seed a stale ledger. Neither empty nor unknown may fall back to these rows.
            let mut earlier = firing(GameEvent::LevelLoad, None);
            earlier.context.level = Some(END.to_owned());
            java.state.lock().unwrap().jars[0]
                .host
                .note_firing_levels(&earlier);
            if matches!(finish, Reopened) {
                // A runtime unload isn't a final snapshot. The subsequent visit must recheck generation.
                host.levels.clear();
                mod_api::dispatch_level_unload(host, NETHER);
            }
            host.levels = ids.iter().map(|id| make(id, 51, 0)).collect();
            if matches!(finish, Reopened) {
                host.levels[1] = make(NETHER, 51, 2);
            }
            if matches!(finish, Mixed) {
                host.levels[1] = make(NETHER, 52, 0);
            }
            host.finish = finish;
            for level in &host.levels {
                assert!(crate::level_entry(host, *level).is_none());
            }
            mod_api::dispatch_server_stopping(host, false);
            // The visit shrinks across unloads, and after retirement it succeeds with zero rows.
            while let Some(level) = host.levels.first().copied() {
                mod_api::dispatch_level_unload(host, level.dimension_id());
                host.levels.remove(0);
            }
            host.finish = Complete;
            mod_api::dispatch_server_stopped(host, false);
            // A started world with no STOPPING or unload, must not inherit this snapshot.
            report_start(host, false, true);
            mod_api::dispatch_server_stopped(host, false);
        });
        let want = known.then(|| (51u64, ids.iter().map(|id| (*id, 0u32)).collect::<Vec<_>>()));
        let final_visit = trace
            .iter()
            .position(|s| s.starts_with("BeforeStopped"))
            .unwrap();
        assert!(
            trace[..final_visit].contains(&format!("Levels {want:?}")),
            "{trace:?}"
        );
        assert_eq!(trace[final_visit + 4], "Levels Some((0, []))", "{trace:?}");
        let snapshots: Vec<_> = trace
            .iter()
            .filter(|line| line.starts_with("BeforeStopped"))
            .cloned()
            .collect();
        assert_eq!(
            snapshots,
            [
                format!("BeforeStopped {{ dedicated: false, levels: {want:?} }}"),
                "BeforeStopped { dedicated: false, levels: None }".into()
            ],
            "{trace:?}"
        );
    }
}

#[test]
fn only_interpreter_jars_get_the_reset_marker() {
    let _serial = serial();
    let mut state = State::default();
    for name in ["reset-interpreter.jar", "reset-hotspot.jar"] {
        state.jars.push(pack_jar(name, vec![]));
    }
    let log = install_mock(vec![], true);
    not_interpreted().remove("reset-interpreter.jar");
    state.reset_server();
    state.reset_server();
    state.sync_counted();
    shutdown();
    not_interpreted().remove("reset-hotspot.jar");
    assert_eq!(
        *log.lock().unwrap(),
        [
            "Start { dedicated: false }",
            "Start { dedicated: false }",
            "shutdown"
        ]
    );
    let rows = crate::report_json(&state, &crate::client::State::default());
    assert_eq!(
        rows["jars"][0]["counted"]["since_start"],
        serde_json::json!({ (format!("bridge: {}", runtime::SECOND_SERVER)): 1 })
    );
    assert_eq!(
        rows["jars"][1]["counted"]["since_start"],
        serde_json::json!({ (format!("bridge: hotspot: {}", runtime::SECOND_SERVER)): 1 })
    );
}

#[test]
fn failed_open_keeps_membership_unknown_and_counts_only_the_next_start() {
    let _serial = serial();
    let trace = exercise(vec![], |host, java| {
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(java.state.lock().unwrap().servers_started, 0);
        report_start(host, false, true);
        assert_eq!(java.state.lock().unwrap().servers_started, 1);
    });
    assert_eq!(
        trace,
        [
            "FailedBeforeStart { dedicated: false }",
            "java_server_stopped",
            "EndIntegrated",
            "Start { dedicated: false }",
            "Levels Some((0, []))",
            "shutdown"
        ]
    );
    let mut state = State::default();
    let name = "interpreter-failed-open.jar";
    state.jars.push(pack_jar(name, vec![]));
    not_interpreted().remove(name);
    state.begin_stopped(false);
    crate::engine::server_stopped(&mut state.jars, false);
    assert_eq!(state.servers_started, 0);
    state.reset_server();
    state.sync_counted();
    let report = crate::report_json(&state, &crate::client::State::default());
    assert_eq!(
        report["jars"][0]["counted"]["since_start"],
        serde_json::json!({ (format!("bridge: {}",runtime::SECOND_SERVER)):1 })
    );
}

#[test]
fn a_counted_before_stopped_error_blocks_dispatch_but_still_releases_once() {
    let _serial = serial();
    for listeners in [vec![], vec![listener(GameEvent::ServerStopped)]] {
        let log = install_mock_edges(listeners.clone(), usize::MAX, false, true);
        let mut jar = pack_jar("test-error.jar", listeners);
        server_boundary(
            &mut jar,
            embed::ServerBoundary::BeforeStopped {
                dedicated: false,
                levels: None,
            },
        );
        assert_eq!(jar.row.verdict, "refused");
        assert!(
            jar.row
                .reason
                .as_deref()
                .unwrap()
                .contains("test boundary failed")
        );
        assert_eq!(jar.host.unknown_host_call_count(), 1);
        if !jar.listeners.is_empty() {
            let mut stopped = firing(GameEvent::ServerStopped, None);
            let out = run_listeners_within(&mut jar, &[0], &mut stopped, Duration::from_secs(5));
            assert!(matches!(&out[..],[Err(reason)] if reason.contains("test boundary failed")));
        }
        server_stopped_within(&mut jar, false, Duration::from_secs(5));
        assert_eq!(jar.host.unknown_host_call_count(), 1 + jar.listeners.len());
        shutdown();
        not_interpreted().remove("test-error.jar");
        assert_eq!(
            *log.lock().unwrap(),
            [
                "BeforeStopped { dedicated: false, levels: None }",
                "EndIntegrated",
                "shutdown"
            ]
        );
    }
}

#[test]
fn stopping_without_unload_still_retains_the_last_visit() {
    let _serial = serial();
    let trace = exercise(vec![], |host, _| {
        report_start(host, false, false);
        host.levels = vec![LevelRef::with_generation(
            mod_api::WorldEpoch::new(29),
            mod_api::testing::FakeLevel::new(OVER).level().dimension(),
            7,
        )];
        mod_api::dispatch_server_stopping(host, false);
        host.levels.clear();
        mod_api::dispatch_server_stopped(host, false);
    });
    assert!(
        trace.contains(&format!(
            "BeforeStopped {{ dedicated: false, levels: {:?} }}",
            Some((29, vec![(OVER, 7)]))
        )),
        "{trace:?}"
    );
}

#[test]
fn each_interpreter_host_loses_held_player_certainty_before_any_stopped_callback() {
    use runtime::{Host as _, HostKind, HostRef, MethodRef, Value};
    let _serial = serial();
    let players = MethodRef {
        owner: "net/minecraft/server/players/PlayerList".into(),
        name: "getPlayers".into(),
        descriptor: "()Ljava/util/List;".into(),
    };
    let size = MethodRef {
        owner: "java/util/List".into(),
        name: "size".into(),
        descriptor: "()I".into(),
    };
    let list = Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list"));
    for dedicated in [false, true] {
        let mut state = State {
            dedicated,
            ..Default::default()
        };
        for file in ["interpreter-view-a.jar", "interpreter-view-b.jar"] {
            state.jars.push(pack_jar(file, vec![]));
            not_interpreted().remove(file);
        }
        state.reset_server();
        let mut held = vec![];
        for jar in &mut state.jars {
            jar.host
                .set_game_event_firing(Some(firing(GameEvent::ServerStopping, None)));
            let scoped = jar.host.scope_server_level(list.clone());
            let view = jar.host.invoke_instance(&players, &scoped, &[]).unwrap();
            assert_eq!(
                jar.host.invoke_instance(&size, &view, &[]).unwrap(),
                Value::Int(0)
            );
            assert_eq!(jar.host.unknown_host_call_count(), 0);
            held.push(view);
            jar.host.set_game_event_firing(None);
        }
        state.begin_stopped(dedicated);
        for (jar, view) in state.jars.iter_mut().zip(&held) {
            jar.host
                .set_game_event_firing(Some(firing(GameEvent::ServerStopped, None)));
            assert!(jar.host.server_views_stopped());
            assert!(jar.host.server_level_members().is_none());
            let _ = jar.host.invoke_instance(&size, view, &[]);
            assert_eq!(jar.host.unknown_host_call_count(), 1);
            jar.host.set_game_event_firing(None);
        }
        crate::engine::server_stopped(&mut state.jars, dedicated);
        if !dedicated {
            for (jar, view) in state.jars.iter_mut().zip(&held) {
                let before = jar.host.unknown_host_call_count();
                let _ = jar.host.invoke_instance(&size, view, &[]);
                assert_eq!(jar.host.unknown_host_call_count(), before + 1);
            }
        }
    }
}

#[test]
fn failed_attempt_after_an_ended_world_never_answers_from_its_map() {
    use runtime::{Host as _, HostKind, HostRef, MethodRef, Value};
    let _serial = serial();
    let mut diagnostics = vec![];
    for populated in [false, true] {
        let mut host = TestHost::new();
        if populated {
            host.levels
                .push(mod_api::testing::FakeLevel::new(OVER).level());
        }
        let mut state = State::default();
        let name = "failed-after-a.jar";
        state.jars.push(pack_jar(name, vec![]));
        not_interpreted().remove(name);
        state.reset_server();
        state.refresh_membership(&host, true);
        state.begin_stopped(false);
        crate::engine::server_stopped(&mut state.jars, false);
        let a = state.jars[0].host.server_level_members().unwrap();
        assert_eq!(a.len(), usize::from(populated));
        // A low-level repeat still belongs to A. The next top-level callback is B.
        state.jars[0].host.begin_server_stopped(None);
        assert_eq!(state.jars[0].host.server_level_members().unwrap(), a);
        state.begin_stopped(false);
        let runtime = &mut state.jars[0].host;
        runtime.set_game_event_firing(Some(firing(GameEvent::ServerStopped, None)));
        let before = runtime.unknown_host_call_count();
        let server = runtime.scope_server_level(Value::Host(HostRef::new(
            HostKind::GameSingleton,
            "game/server",
        )));
        assert!(!runtime.stale_server(&server));
        let answer = runtime.invoke_instance(
            &MethodRef {
                owner: "net/minecraft/server/MinecraftServer".into(),
                name: "getAllLevels".into(),
                descriptor: "()Ljava/lang/Iterable;".into(),
            },
            &server,
            &[],
        );
        let delta = runtime.unknown_host_call_count() - before;
        eprintln!("A populated={populated}, B fresh getAllLevels={answer:?}, delta={delta}");
        if delta != 1 || runtime.server_level_members().is_some() {
            diagnostics.push(populated);
        }
        runtime.set_game_event_firing(None);
        crate::engine::server_stopped(&mut state.jars, false);
        assert_eq!(state.servers_started, 1);
        state.reset_server();
        state.sync_counted();
        assert_eq!(state.servers_started, 2);
        let rows = crate::report_json(&state, &crate::client::State::default());
        assert_eq!(
            rows["jars"][0]["counted"]["since_start"],
            serde_json::json!({ (format!("bridge: {}",runtime::SECOND_SERVER)):1 })
        );
    }
    assert!(
        diagnostics.is_empty(),
        "B reused A for populated={diagnostics:?}"
    );
}

#[test]
fn consecutive_failed_attempts_retire_once_per_sdk_callback_even_without_listeners() {
    let _serial = serial();
    let trace = exercise(vec![], |host, java| {
        for _ in 0..2 {
            mod_api::dispatch_server_stopped(host, false);
            assert_eq!(java.state.lock().unwrap().servers_started, 0);
        }
        report_start(host, false, true);
    });
    assert_eq!(
        trace,
        [
            "FailedBeforeStart { dedicated: false }",
            "java_server_stopped",
            "EndIntegrated",
            "FailedBeforeStart { dedicated: false }",
            "java_server_stopped",
            "EndIntegrated",
            "Start { dedicated: false }",
            "Levels Some((0, []))",
            "shutdown",
        ]
    );
    let dedicated = exercise(vec![], |host, java| {
        mod_api::dispatch_server_stopped(host, true);
        assert_eq!(java.state.lock().unwrap().servers_started, 0);
    });
    assert_eq!(
        dedicated,
        [
            "FailedBeforeStart { dedicated: true }",
            "java_server_stopped",
            "shutdown",
        ]
    );
}

#[test]
fn each_sdk_retirement_without_an_observed_start_is_a_new_failed_attempt() {
    let _serial = serial();
    for populated in [false, true] {
        let trace = exercise(vec![], |host, java| {
            if populated {
                host.levels
                    .push(mod_api::testing::FakeLevel::new(OVER).level());
            }
            report_start(host, false, false);
            mod_api::dispatch_server_stopping(host, false);
            host.levels.clear();
            mod_api::dispatch_server_stopped(host, false);
            mod_api::dispatch_server_stopped(host, false);
            assert_eq!(java.state.lock().unwrap().servers_started, 1);
            report_start(host, false, true);
            mod_api::dispatch_server_stopped(host, false);
        });
        let edges = trace
            .iter()
            .map(String::as_str)
            .filter(|s| !s.starts_with("Levels "))
            .collect::<Vec<_>>();
        assert_eq!(edges.len(), 12, "{edges:?}");
        assert_eq!(edges[0], "Start { dedicated: false }");
        assert!(edges[1].starts_with("BeforeStopped { dedicated: false, levels: Some("));
        assert_eq!(
            &edges[2..],
            &[
                "java_server_stopped",
                "EndIntegrated",
                "FailedBeforeStart { dedicated: false }",
                "java_server_stopped",
                "EndIntegrated",
                "Start { dedicated: false }",
                "BeforeStopped { dedicated: false, levels: None }",
                "java_server_stopped",
                "EndIntegrated",
                "shutdown",
            ]
        );
    }
}

/// Through Sunrise's own dispatch: each logout carries the login it ends or the reason it can't,
/// before the player's roots go; and a login whose logout is never told is counted once per
/// `LEAVE` listener, at the stop or, without one, at the next start.
#[test]
fn a_logout_carries_its_login_until_the_server_stops() {
    use crate::live_menu_tests::{ListedHost as _, UUID as ALEX, listed_host};
    use crate::logins::{CHANGED, CONFIGURED, NO_LOGIN, OVERLAP, UNLISTED};
    use embed::ServerBoundary;
    let _serial = serial();
    let leave = || {
        GameListener::fabric_source_in_jvm("ServerPlayerEvents.LEAVE", runtime::Value::Int(0))
            .unwrap()
    };
    let listeners = vec![
        leave(),
        listener(GameEvent::ServerStopping),
        listener(GameEvent::ServerStopped),
        leave(),
    ];
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let events = Arc::clone(&seen);
    let log = install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
        let line = match &fire.boundary {
            Some(ServerBoundary::PlayerLeft(uuid)) => {
                assert_eq!(*uuid, ALEX);
                "left".to_owned()
            }
            Some(_) => return,
            None if fire.slots.is_empty() => return,
            None if fire.firing.event == GameEvent::PlayerLeave => {
                let leaver = fire.firing.context.leaver.unwrap();
                assert_eq!(fire.firing.unproven_leaver(), leaver.err());
                match leaver {
                    Ok((session, entity)) => format!("login {session} entity {entity}"),
                    Err(why) => why.to_owned(),
                }
            }
            None => fire.firing.event.name().to_owned(),
        };
        // The pack's listeners can cross in one window or several.
        let mut events = events.lock().unwrap();
        if events.last() != Some(&line) {
            events.push(line);
        }
    });
    exercise_mock(listeners, log, |host, java| {
        let mut game = listed_host();
        let log_in = |game: &mut dyn ServerHost| {
            mod_api::dispatch_player_logged_in(game, ALEX, "Alex");
        };
        let log_out = |game: &mut dyn ServerHost| {
            mod_api::dispatch_player_logged_out(game, ALEX, "Alex");
            std::mem::take(&mut *seen.lock().unwrap())
        };
        let configure = |game: &mut dyn ServerHost| {
            let mut tasks = mod_api::__private::ConfigurationTaskRegistration::default();
            mod_api::dispatch_register_configuration_tasks(
                game,
                mod_api::__private::configuration_connection(1, 1),
                ALEX,
                "Alex",
                &mut tasks,
            );
            assert!(tasks.into_tasks().is_empty());
        };
        let untold = || {
            let state = java.state.lock().unwrap();
            counted(
                &state.jars[0].host,
                &format!("bridge: {}", crate::LOGOUT_UNTOLD),
            )
        };
        mod_api::dispatch_server_about_to_start(host, false);

        // A login, and a relog: another session and another body.
        for (session, id) in [(1, 21), (2, 22)] {
            game.list(Some(id));
            configure(&mut game);
            log_in(&mut game);
            let ended = format!("login {session} entity {id}");
            assert_eq!(log_out(&mut game), [ended.as_str(), "left"]);
        }
        // Told again, or for a kicked fake player.
        assert_eq!(log_out(&mut game), [NO_LOGIN, "left"]);

        // Login 3, login 4, then login 3's late logout: the list has login 4's player.
        game.list(Some(23));
        log_in(&mut game);
        game.list(Some(24));
        log_in(&mut game);
        assert_eq!(log_out(&mut game), [OVERLAP, "left"]);
        assert_eq!(log_out(&mut game), [OVERLAP, "left"]);
        game.list(Some(25));
        log_in(&mut game);
        assert_eq!(log_out(&mut game), ["login 5 entity 25", "left"]);

        // Back to configuration with no logout told, then another body, then not listed.
        game.list(Some(26));
        log_in(&mut game);
        configure(&mut game);
        assert_eq!(log_out(&mut game), [CONFIGURED, "left"]);
        log_in(&mut game);
        game.list(Some(27));
        assert_eq!(log_out(&mut game), [CHANGED, "left"]);
        log_in(&mut game);
        game.list(None);
        assert_eq!(log_out(&mut game), [UNLISTED, "left"]);

        // The server stops with them online.
        game.list(Some(29));
        log_in(&mut game);
        mod_api::dispatch_server_stopping(host, false);
        let expected = ["server_stopping", "login 9 entity 29", "left"];
        assert_eq!(log_out(&mut game), expected);
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(
            std::mem::take(&mut *seen.lock().unwrap()),
            ["server_stopped"]
        );
        assert_eq!(untold(), 0);

        // Two logins never logged out, for two listeners.
        mod_api::dispatch_server_about_to_start(host, false);
        log_in(&mut game);
        log_in(&mut game);
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(untold(), 4);
        // They are not the next server's. One whose stop is not told is counted at the next start.
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!(untold(), 4);
        log_in(&mut game);
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!(untold(), 6);
        seen.lock().unwrap().clear();
        assert_eq!(log_out(&mut game), [NO_LOGIN, "left"]);
    });
}

/// The mock bridge's count for a logout it withholds from a `LEAVE` listener.
const LEAVE_REFUSED: &str = "hotspot: test LEAVE refused";

/// Runs `body` on a pack with two `LEAVE` listeners and one of `SERVER_STOPPED`, whose first
/// listener fails. Each `LEAVE` listener withheld from an unproven logout is counted, as the real
/// bridge counts it.
fn exercise_leaves(body: impl FnOnce(&mut TestHost, &crate::HorizonJava)) {
    let leave = || {
        GameListener::fabric_source_in_jvm("ServerPlayerEvents.LEAVE", runtime::Value::Int(0))
            .unwrap()
    };
    let listeners = vec![leave(), listener(GameEvent::ServerStopped), leave()];
    let log = install_mock_observed(listeners.clone(), usize::MAX, true, false, |fire| {
        if fire.boundary.is_none()
            && fire.firing.event == GameEvent::PlayerLeave
            && fire.firing.unproven_leaver().is_some()
        {
            for _ in 0..fire.slots.len() {
                fire.host.note_unknown_game_hook(LEAVE_REFUSED);
            }
        }
    });
    exercise_mock(listeners, log, body);
}

/// The refused and the untold `LEAVE` calls in one of the report's `counted` maps.
fn leaves(counted: &serde_json::Value) -> (u64, u64) {
    let count = |key: &str| counted[format!("bridge: {key}")].as_u64().unwrap_or(0);
    (count(LEAVE_REFUSED), count(crate::LOGOUT_UNTOLD))
}

/// Each name's count for this server and the earlier ones is the host's own total: nothing the
/// host counted is missing from the report, and nothing is there twice.
fn assert_report_is_whole(host: &TestHost, java: &crate::HorizonJava) {
    let report = host.report();
    let row = &report["jars"][0];
    let mut total = BTreeMap::<String, u64>::new();
    for part in [
        &row["counted"]["since_start"],
        &row["earlier_servers"]["counted"],
    ] {
        for (name, count) in part.as_object().into_iter().flatten() {
            *total.entry(name.clone()).or_default() += count.as_u64().unwrap();
        }
    }
    let state = java.state.lock().unwrap();
    let counted: BTreeMap<String, u64> = (state.jars[0].host.unknown_host_calls().into_iter())
        .map(|(name, count)| (name, count as u64))
        .collect();
    assert_eq!(total, counted, "{report}");
}

/// Players log out after `server_stopping` wrote the report. A refused logout, a login never
/// logged out and a failed `SERVER_STOPPED` listener are in it once the server stopped.
#[test]
fn the_stop_reports_refused_and_untold_logouts_on_both_servers() {
    use crate::live_menu_tests::{ListedHost as _, UUID as ALEX, listed_host};
    let _serial = serial();
    for dedicated in [false, true] {
        exercise_leaves(|host, java| {
            let mut game = listed_host();
            game.list(Some(21));
            mod_api::dispatch_server_about_to_start(host, dedicated);
            // Two logins that overlap, and one logout.
            mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
            mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
            mod_api::dispatch_server_stopping(host, dedicated);
            mod_api::dispatch_player_logged_out(&mut game, ALEX, "Alex");
            let before = host.report();
            assert_eq!(leaves(&before["jars"][0]["counted"]["since_start"]), (0, 0));

            mod_api::dispatch_server_stopped(host, dedicated);
            let after = host.report();
            let row = &after["jars"][0];
            assert_eq!(leaves(&row["counted"]["since_start"]), (2, 2), "{after}");
            assert_eq!(row["callbacks"]["failed"], 1, "{after}");
            assert!(row.get("earlier_servers").is_none(), "{after}");
            assert_report_is_whole(host, java);
        });
    }
}

/// A client's worlds share one report: each start moves the last world's counts to
/// `earlier_servers`, whether or not that world told its stop.
#[test]
fn a_later_world_keeps_the_leaves_the_earlier_ones_lost() {
    use crate::live_menu_tests::{ListedHost as _, UUID as ALEX, listed_host};
    let _serial = serial();
    exercise_leaves(|host, java| {
        let mut game = listed_host();
        let now = |host: &TestHost| leaves(&host.report()["jars"][0]["counted"]["since_start"]);
        let earlier =
            |host: &TestHost| leaves(&host.report()["jars"][0]["earlier_servers"]["counted"]);
        // World 1 stops with a login open.
        game.list(Some(21));
        mod_api::dispatch_server_about_to_start(host, false);
        mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
        mod_api::dispatch_server_stopping(host, false);
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!((now(host), earlier(host)), ((0, 2), (0, 0)));
        assert_report_is_whole(host, java);

        // World 2 refuses a logout during its stop: another body is listed.
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!((now(host), earlier(host)), ((0, 0), (0, 2)));
        assert_eq!(
            host.report()["jars"][0]["earlier_servers"]["callbacks"]["failed"],
            1
        );
        game.list(Some(22));
        mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
        mod_api::dispatch_server_stopping(host, false);
        game.list(Some(23));
        mod_api::dispatch_player_logged_out(&mut game, ALEX, "Alex");
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!((now(host), earlier(host)), ((2, 0), (0, 2)));
        assert_report_is_whole(host, java);

        // An open that failed before its start leaves world 2's report alone.
        let kept = std::fs::read(host.dir.join(crate::REPORT)).unwrap();
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(std::fs::read(host.dir.join(crate::REPORT)).unwrap(), kept);

        // World 3 never tells its stop; world 4's start counts its login as world 3's.
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!((now(host), earlier(host)), ((0, 0), (2, 2)));
        mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!((now(host), earlier(host)), ((0, 0), (2, 4)));
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!((now(host), earlier(host)), ((0, 0), (2, 4)));
        assert_report_is_whole(host, java);
    });
}

/// A stop's report that can't be written leaves the one `server_stopping` wrote.
#[test]
fn a_failed_write_at_the_stop_keeps_the_last_report() {
    let _serial = serial();
    exercise_leaves(|host, _| {
        mod_api::dispatch_server_about_to_start(host, false);
        mod_api::dispatch_server_stopping(host, false);
        let path = host.dir.join(crate::REPORT);
        let kept = std::fs::read(&path).unwrap();
        // Even an existing regular file must not be overwritten or removed.
        let partial = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&partial, b"already here").unwrap();
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(std::fs::read(&path).unwrap(), kept);
        assert_eq!(std::fs::read(&partial).unwrap(), b"already here");
    });
}

/// The host of `client_stopping`, on the config folder of a [`TestHost`].
struct ClosingClient(PathBuf);
impl mod_api::Host for ClosingClient {}
mod_api::impl_host_areas!(ClosingClient, except(config));
impl mod_api::ClientHost for ClosingClient {}
mod_api::impl_client_host_areas!(ClosingClient, except(config));
impl mod_api::prelude::ConfigHost for ClosingClient {
    fn dist(&self) -> mod_api::Dist {
        mod_api::Dist::Client
    }
    fn game_version(&self) -> &'static str {
        "26.3"
    }
    fn on(&self, _: &str) -> bool {
        true
    }
    fn config_dir(&self) -> &Path {
        &self.0
    }
    fn dimension(&self) -> &'static str {
        OVER
    }
    fn server_has_time(&self) -> bool {
        true
    }
    fn instance_dir(&self) -> PathBuf {
        self.0.clone()
    }
}
impl mod_api::prelude::ConfigClientHost for ClosingClient {
    fn translate(&self, _: &str) -> Option<String> {
        None
    }
}

/// The client's last report counts the login of a world that never told its stop, once.
#[test]
fn the_client_stop_reports_a_login_whose_world_never_stopped() {
    use crate::live_menu_tests::{ListedHost as _, UUID as ALEX, listed_host};
    let _serial = serial();
    exercise_leaves(|host, java| {
        let mut game = listed_host();
        game.list(Some(21));
        mod_api::dispatch_server_about_to_start(host, false);
        mod_api::dispatch_player_logged_in(&mut game, ALEX, "Alex");
        java.on_client_stopping(&mut ClosingClient(host.dir.clone()));
        let now = |host: &TestHost| leaves(&host.report()["jars"][0]["counted"]["since_start"]);
        assert_eq!(now(host), (0, 2));
        mod_api::dispatch_server_stopped(host, false);
        assert_eq!(now(host), (0, 2), "a late stop counted it again");
        assert_report_is_whole(host, java);
    });
}

fn populate_attempt(state: &mut State, tick: i32, count: i32) {
    use runtime::events::{FacadeLevel, FacadePlayer};
    state.tick_count = tick;
    state.tick_open = true;
    state.players = (1..=count)
        .map(|id| FacadePlayer {
            uuid: id as u128,
            session: 1,
            life: 1,
            entity_id: Some(id),
            level: Some(OVER.into()),
            ..Default::default()
        })
        .collect();
    state.departed = vec![FacadePlayer {
        uuid: 7,
        ..Default::default()
    }];
    state.leavers = state.departed.clone();
    state.live_menus.disconnecting.insert(7, Vec::new());
    state.cloned.insert(1);
    state.entity_incarnations.insert(42, 19);
    state.levels = vec![FacadeLevel {
        id: OVER.into(),
        game_time: 101,
        day_time: 202,
        ..Default::default()
    }];
    let facts = Arc::make_mut(&mut state.server);
    facts.world_dir = Some("/prior".into());
    facts.game_time = Some(101);
    facts.day_time = Some(202);
    facts.permission_levels.insert(1, 4);
}

#[test]
fn failed_open_discards_the_previous_facade_before_each_stopped_listener() {
    use runtime::events::EventFacade;
    let _serial = serial();
    for stopping in [false, true] {
        let listeners = vec![listener(GameEvent::ServerStopped)];
        let (tx, rx) = mpsc::channel();
        let log = install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            if !fire.slots.is_empty() {
                tx.send(fire.firing.facade.clone()).unwrap();
            }
        });
        let trace = exercise_mock(listeners, log, |host, java| {
            report_start(host, false, false);
            let mut prior = {
                let mut state = java.state.lock().unwrap();
                populate_attempt(&mut state, 613, 2);
                // The previous attempt can have an uncertain order. Its own stopped
                // listener must still see it, but no later attempt may inherit it.
                state.players_unordered = stopping;
                state.facade()
            };
            if stopping {
                mod_api::dispatch_server_stopping(host, false);
            }
            mod_api::dispatch_server_stopped(host, false);
            // A started. Missing STOPPING alone must never erase its facts.
            let a = rx.try_recv().unwrap();
            assert_eq!(*a, prior);
            assert!(Arc::ptr_eq(&a.server, &prior.server));

            for dedicated in [false, false, true] {
                // Include entity facts normally dropped by A's post-listener cleanup.
                java.state
                    .lock()
                    .unwrap()
                    .entity_incarnations
                    .insert(42, 19);
                mod_api::dispatch_server_stopped(host, dedicated);
                let actual = rx.try_recv().unwrap();
                assert!(!Arc::ptr_eq(&prior.server, &actual.server));
                assert_eq!(
                    *actual,
                    EventFacade {
                        dedicated,
                        players_in_order: true,
                        ..Default::default()
                    }
                );
                let state = java.state.lock().unwrap();
                assert!(Arc::ptr_eq(&actual.server, &state.server));
                assert_eq!(state.dedicated, dedicated);
                assert!(state.leavers.is_empty() && state.cloned.is_empty());
                assert!(state.live_menus.disconnecting.is_empty());
                assert!(!state.tick_open);
                assert_eq!(state.servers_started, 1);
                prior = state.facade();
            }
        });
        assert_eq!(trace.iter().filter(|s| s.starts_with("Start {")).count(), 1);
        assert_eq!(
            trace
                .iter()
                .filter(|s| s.starts_with("FailedBeforeStart"))
                .count(),
            3
        );
        assert!(
            trace
                .iter()
                .any(|s| s == "FailedBeforeStart { dedicated: true }")
        );
    }
}

const SERVER_CLASS: &str = "net/minecraft/server/MinecraftServer";
const PLAYER_LIST_CLASS: &str = "net/minecraft/server/players/PlayerList";

#[test]
fn failed_open_counts_server_tick() {
    check_failed_member(SERVER_CLASS, "getTickCount", "()I");
}

#[test]
fn failed_open_counts_server_player_count() {
    check_failed_member(SERVER_CLASS, "getPlayerCount", "()I");
}

#[test]
fn failed_open_counts_the_player_list_alias() {
    check_failed_member(
        SERVER_CLASS,
        "getPlayerList",
        "()Lnet/minecraft/server/players/PlayerList;",
    );
}

#[test]
fn failed_open_counts_direct_player_list_size() {
    check_failed_member(PLAYER_LIST_CLASS, "getPlayerCount", "()I");
}

#[test]
fn failed_open_still_knows_dedicated() {
    check_failed_member(SERVER_CLASS, "isDedicatedServer", "()Z");
}

// Drive one getter per listener on the lenient host. A direct PlayerList receiver
// makes its count independent of getPlayerList and never consumes its placeholder.
fn check_failed_member(class: &'static str, name: &'static str, desc: &'static str) {
    use embed::ServerBoundary;
    use runtime::{Host as _, HostKind, HostRef, MethodRef, Value};
    let _serial = serial();
    for (tick, count, restart) in [(613, 2, false), (997, 3, false), (811, 4, true)] {
        let list = Value::Host(HostRef::new(HostKind::GameSingleton, "game/player-list"));
        let live = match name {
            "getTickCount" => Value::Int(tick),
            "getPlayerCount" => Value::Int(count),
            "getPlayerList" => list.clone(),
            "isDedicatedServer" => Value::Int(0),
            _ => unreachable!(),
        };
        let listeners = vec![
            listener(GameEvent::ServerStopping),
            listener(GameEvent::ServerStopped),
        ];
        let (tx, rx) = mpsc::channel();
        let direct = list;
        let log = install_mock_observed(listeners.clone(), usize::MAX, false, false, move |fire| {
            let host = &mut fire.host;
            match &fire.boundary {
                Some(ServerBoundary::Start { .. }) => return host.start_server_views(),
                Some(ServerBoundary::Levels(levels)) => {
                    return host.set_server_levels(levels.as_deref());
                }
                Some(ServerBoundary::BeforeStopped { levels, .. }) => {
                    return host.begin_server_stopped(levels.as_deref());
                }
                Some(ServerBoundary::FailedBeforeStart { .. }) => {
                    return host.begin_failed_server_stopped();
                }
                Some(ServerBoundary::PlayerLeft(_)) => {
                    panic!("unexpected logout in server lifetime test")
                }
                Some(ServerBoundary::PlayerCloned { .. }) => {
                    panic!("unexpected respawn in server lifetime test")
                }
                Some(ServerBoundary::EndIntegrated) => return host.end_server(),
                None => {}
            }
            if fire.slots.is_empty() {
                return;
            }
            let listener = &fire.listeners[fire.slots[0]];
            let call = listener.enter(&mut fire.firing, host).unwrap().unwrap();
            // Scope the independent list to this attempt. A stale receiver would
            // also count, masking a missing failed-open guard.
            let direct = host.scope_server_level(direct.clone());
            let receiver = if class == PLAYER_LIST_CLASS {
                &direct
            } else {
                &call.arguments[0]
            };
            assert!(!host.stale_server(receiver));
            let before = host.unknown_calls_mark();
            let answer = host.invoke_instance(
                &MethodRef {
                    owner: class.into(),
                    name: name.into(),
                    descriptor: desc.into(),
                },
                receiver,
                &[],
            );
            if name == "getPlayerList" {
                let (Ok(Value::Host(alias)), Value::Host(expected)) = (&answer, &direct) else {
                    panic!("expected a lenient list handle, got {answer:?}");
                };
                assert_eq!(alias.same_object(expected), Some(true));
            }
            tx.send((
                answer,
                host.unknown_calls_since(&before),
                receiver.clone(),
                fire.firing.facade.clone(),
            ))
            .unwrap();
            listener.leave(call, &mut fire.firing, host);
        });
        exercise_mock(listeners, log, |host, java| {
            report_start(host, false, false);
            populate_attempt(&mut java.state.lock().unwrap(), tick, count);
            mod_api::dispatch_server_stopping(host, false);
            let (answer, delta, _, a) = rx.try_recv().unwrap();
            assert_eq!(host.report()["jars"][0]["callbacks"]["ran"], 1);
            assert_eq!(answer.unwrap(), live, "{class}.{name}");
            assert!(delta.is_empty(), "live {class}.{name} {delta:?}");
            mod_api::dispatch_server_stopped(host, false);
            let _a = rx.try_recv().unwrap();
            let snapshot = std::fs::read(host.dir.join(crate::REPORT)).unwrap();
            assert_eq!(host.report()["jars"][0]["callbacks"]["ran"], 2);
            for dedicated in [false, false, true] {
                mod_api::dispatch_server_stopped(host, dedicated);
                let (answer, delta, b, _) = rx.try_recv().unwrap();
                // The report was written by A's STOPPED. Failed attempts update only
                // the in-memory counters until another report writer runs.
                assert_eq!(
                    std::fs::read(host.dir.join(crate::REPORT)).unwrap(),
                    snapshot
                );
                assert!(java.state.lock().unwrap().jars[0].row.callbacks_ran > 2);
                if name == "isDedicatedServer" {
                    assert!(delta.is_empty(), "{delta:?}");
                    assert_eq!(answer.unwrap(), Value::Int(i32::from(dedicated)));
                } else {
                    assert_eq!(
                        delta,
                        BTreeMap::from([(format!("{class}#{name}{desc}"), 1)]),
                        "failed {class}.{name} returned {answer:?}"
                    );
                    if name != "getPlayerList" {
                        assert_ne!(answer.unwrap(), live, "stale {class}.{name}");
                    }
                }
                if restart {
                    // The SDK has completed EndIntegrated for B. Keep its receiver
                    // through the gap, then inject A's stale snapshot as a late firing
                    // without simulating another top-level lifecycle notification.
                    let method = MethodRef {
                        owner: class.into(),
                        name: name.into(),
                        descriptor: desc.into(),
                    };
                    if name != "isDedicatedServer" {
                        let mut state = java.state.lock().unwrap();
                        let rt = &mut state.jars[0].host;
                        assert!(!rt.failed_server_stopped());
                        assert!(!rt.stale_server(&b));
                        for late in [false, true] {
                            rt.set_game_event_firing(late.then(|| {
                                EventFiring::new(
                                    GameEvent::ServerStopped,
                                    a.clone(),
                                    Default::default(),
                                )
                            }));
                            let before = rt.unknown_calls_mark();
                            let value = rt.invoke_instance(&method, &b, &[]);
                            assert_eq!(
                                rt.unknown_calls_since(&before),
                                BTreeMap::from([(format!("{class}#{name}{desc}"), 1)]),
                                "failed gap late={late} {class}.{name} returned {value:?}"
                            );
                        }
                        rt.set_game_event_firing(None);
                    }
                    assert_eq!(
                        std::fs::read(host.dir.join(crate::REPORT)).unwrap(),
                        snapshot
                    );
                    report_start(host, false, true);
                    {
                        let mut state = java.state.lock().unwrap();
                        assert_eq!(state.servers_started, 2);
                        assert!(state.jars[0].host.stale_server(&b));
                        populate_attempt(&mut state, 902, 1);
                        let facts = Arc::make_mut(&mut state.server);
                        facts.world_dir = Some("/fresh-c".into());
                        facts.game_time = Some(902);
                        state.levels[0].game_time = 902;
                    }
                    mod_api::dispatch_server_stopping(host, false);
                    let (answer, delta, _, c) = rx.try_recv().unwrap();
                    assert!(delta.is_empty(), "fresh C {class}.{name} {delta:?}");
                    assert_eq!(c.server.world_dir.as_deref(), Some("/fresh-c"));
                    assert!(!Arc::ptr_eq(&a.server, &c.server));
                    assert_eq!(
                        (c.tick_count, c.players.len(), c.levels[0].game_time),
                        (902, 1, 902)
                    );
                    let expected = match name {
                        "getTickCount" => Value::Int(902),
                        "getPlayerCount" => Value::Int(1),
                        _ => live.clone(),
                    };
                    assert_eq!(answer.unwrap(), expected, "fresh C {class}.{name}");
                    mod_api::dispatch_server_stopped(host, false);
                    break;
                }
            }
        });
    }
}

/// `CommandNode.addChild` along `path`: a node already there keeps its requirement, and the
/// command is the new one's.
fn add_command(nodes: &mut Vec<TreeNode>, path: &str, level: Option<u8>) {
    let (mut at, mut new) = (0, false);
    for word in path.split(' ') {
        let found = nodes[at]
            .children
            .iter()
            .copied()
            .find(|&child| nodes[child].kind.name() == word);
        new = found.is_none();
        at = found.unwrap_or_else(|| {
            let child = nodes.len();
            nodes.push(node(literal(word), vec![], false));
            nodes[at].children.push(child);
            child
        });
    }
    if new {
        nodes[at].requirement = level.map(Requirement::Level);
    }
    nodes[at].command = Some(runtime::Value::Int(0));
}

/// An owner whose two listeners register on one dispatcher, the callback `order sub` for
/// operators and `order open` for everyone, `SERVER_STARTING` the other way round, each with a
/// name of its own. A window without listeners reads the tree. A server's end or start drops it.
fn install_command_mock(listeners: Vec<GameListener>) -> Arc<Mutex<Vec<String>>> {
    let empty = || vec![node(NodeKind::Root, vec![], false)];
    let mut nodes = empty();
    install_mock_observed(listeners, usize::MAX, false, false, move |fire| {
        if let Some(edge) = &fire.boundary {
            if matches!(
                edge,
                embed::ServerBoundary::Start { .. } | embed::ServerBoundary::EndIntegrated
            ) {
                nodes = empty();
            }
            return;
        }
        match (fire.firing.event, fire.slots.is_empty()) {
            (GameEvent::RegisterCommands, true) => {
                *walked() = Some(Ok(embed::commands::CommandsRead {
                    tree: CommandTree {
                        nodes: nodes.clone(),
                    },
                    gaps: BTreeMap::new(),
                }));
            }
            (GameEvent::RegisterCommands, false) => {
                add_command(&mut nodes, "order sub", Some(2));
                add_command(&mut nodes, "order open", None);
                add_command(&mut nodes, "callback", None);
            }
            (GameEvent::ServerStarting, _) => {
                add_command(&mut nodes, "order sub", None);
                add_command(&mut nodes, "order open", Some(2));
                add_command(&mut nodes, "starting", None);
            }
            _ => {}
        }
    })
}

/// Ask for the commands as Sunrise does: the usages the mod offers, with their levels.
fn offered(host: &mut TestHost, java: &crate::HorizonJava) -> Vec<(String, u8)> {
    let mut answers = Vec::new();
    mod_api::dispatch_register_commands(host, &mut answers);
    let state = java.state.lock().unwrap();
    let usages: Vec<_> = state.jars[0]
        .native_commands
        .iter()
        .map(|command| (command.usage.clone(), command.level))
        .collect();
    assert_eq!(answers.len(), usages.len());
    usages
}

fn usages_of(expected: &[(&str, u8)]) -> Vec<(String, u8)> {
    expected
        .iter()
        .map(|&(usage, level)| (usage.to_owned(), level))
        .collect()
}

const BOTH: &[(&str, u8)] = &[
    ("order sub", 2),
    ("order open", 0),
    ("callback", 0),
    ("starting", 0),
];

/// Sunrise tells `server_about_to_start` first and asks for the commands after it. The callbacks
/// still run before `SERVER_STARTING`, and the tree is read once, after both: a path both
/// register keeps the callback's level, whichever of the two is the stricter.
#[test]
fn callbacks_run_before_server_starting_and_the_tree_is_read_after_both() {
    let _serial = serial();
    let listeners = vec![
        listener(GameEvent::RegisterCommands),
        listener(GameEvent::ServerStarting),
    ];
    let log = install_command_mock(listeners.clone());
    let trace = exercise_mock(listeners, log, |host, java| {
        report_start(host, false, false);
        assert_eq!(offered(host, java), usages_of(BOTH));
        {
            let state = java.state.lock().unwrap();
            let row = &state.jars[0].row;
            assert_eq!((row.callbacks_ran, row.callbacks_failed), (2, 0));
            assert_eq!(row.commands_translated, BOTH.len());
        }
        // `/reload` asks again, and so does the next world: the same set, no callback again.
        assert_eq!(offered(host, java), usages_of(BOTH));
        mod_api::dispatch_server_stopped(host, false);
        report_start(host, false, true);
        assert_eq!(offered(host, java), usages_of(BOTH));
    });
    assert_eq!(
        trace,
        [
            "Start { dedicated: false }",
            "Levels Some((0, []))",
            "register_commands [0] collect=false",
            "server_starting [1] collect=true",
            "register_commands [] collect=false",
            "BeforeStopped { dedicated: false, levels: None }",
            "java_server_stopped",
            "EndIntegrated",
            "Start { dedicated: false }",
            "Levels Some((0, []))",
            "server_starting [1] collect=true",
            "shutdown",
        ]
    );
}

/// The game may ask before any server started: the callbacks run then, and the tree is read
/// before `SERVER_STARTING` can register, so nothing of the reverse order is offered.
#[test]
fn commands_asked_for_before_the_start_hold_the_callbacks_alone() {
    let _serial = serial();
    let listeners = vec![
        listener(GameEvent::RegisterCommands),
        listener(GameEvent::ServerStarting),
    ];
    let log = install_command_mock(listeners.clone());
    let trace = exercise_mock(listeners, log, |host, java| {
        let callbacks = usages_of(&[("order sub", 2), ("order open", 0), ("callback", 0)]);
        assert_eq!(offered(host, java), callbacks);
        mod_api::dispatch_server_about_to_start(host, false);
        assert_eq!(offered(host, java), callbacks);
    });
    assert_eq!(
        trace,
        [
            "register_commands [0] collect=false",
            "register_commands [] collect=false",
            "Start { dedicated: false }",
            "Levels Some((0, []))",
            "server_starting [1] collect=true",
            "shutdown",
        ]
    );
}

/// A server that stops before the game asks for its commands takes its dispatcher with it: the
/// next one runs the callbacks again, on its own.
#[test]
fn a_world_that_was_never_asked_leaves_the_callbacks_to_the_next() {
    let _serial = serial();
    let listeners = vec![
        listener(GameEvent::RegisterCommands),
        listener(GameEvent::ServerStarting),
    ];
    let log = install_command_mock(listeners.clone());
    let trace = exercise_mock(listeners, log, |host, java| {
        report_start(host, false, false);
        assert_eq!(java.state.lock().unwrap().registrations.len(), 1);
        mod_api::dispatch_server_stopped(host, false);
        assert!(java.state.lock().unwrap().registrations.is_empty());
        report_start(host, false, true);
        assert_eq!(offered(host, java), usages_of(BOTH));
        assert!(java.state.lock().unwrap().registrations.is_empty());
    });
    let world = [
        "Start { dedicated: false }",
        "Levels Some((0, []))",
        "register_commands [0] collect=false",
        "server_starting [1] collect=true",
    ];
    let mut expected = world.to_vec();
    expected.extend([
        "BeforeStopped { dedicated: false, levels: None }",
        "java_server_stopped",
        "EndIntegrated",
    ]);
    expected.extend(world);
    expected.extend(["register_commands [] collect=false", "shutdown"]);
    assert_eq!(trace, expected);
}

/// A pack that only registers through the running server (CreativeCore's `/cmdconfig`) keeps
/// what it registered, with its own levels, and so does one with callbacks alone.
#[test]
fn a_pack_with_one_kind_of_registration_offers_it_unchanged() {
    let _serial = serial();
    for (event, expected) in [
        (
            GameEvent::RegisterCommands,
            [("order sub", 2), ("order open", 0), ("callback", 0)],
        ),
        (
            GameEvent::ServerStarting,
            [("order sub", 0), ("order open", 2), ("starting", 0)],
        ),
    ] {
        let listeners = vec![listener(event)];
        let log = install_command_mock(listeners.clone());
        exercise_mock(listeners, log, |host, java| {
            report_start(host, false, false);
            assert_eq!(offered(host, java), usages_of(&expected), "{event:?}");
        });
    }
}
