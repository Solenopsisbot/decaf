//! Trace when Sunrise makes weapon data available relative to server startup.
//!
//! Add `--cfg decaf_start_order` to the build flags to enable the probe. Sunrise
//! discovers subscriptions from the mod type, so the build flag controls the hook
//! itself. A runtime setting inside the hook would still subscribe ordinary builds.
//!
//! The extra reload listener asks Sunrise to read `weapon_attributes` once per load.
//! It only compares the winning files with the reviewed digests. It retains no bytes,
//! adds no ordering dependencies and never supplies data to the Java bridge.
//!
//! Sort by the sequence number assigned at entry. Logging can finish out of order
//! across threads. Thread and load numbers are local to this process. They cannot
//! establish which world owns a reload or whether its result was adopted.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread::ThreadId;

use mod_api::{
    FileToIdConverter, Identifier, ReloadResourceError, ServerReloadContext, ServerReloadListener,
    ServerReloadListeners,
};

use crate::LOG;
use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::weapon_data_pack;

const LISTENER: &str = "horizon_java:start_order";
const FOLDER: &str = "weapon_attributes";

/// The most bytes of one file that are hashed. The largest reviewed one has 1,706.
const FILE_LIMIT: usize = 4 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moment {
    DataPackDiscovery,
    Registration { load: u64, added: bool },
    Prepare { load: u64, found: Found },
    Apply { load: u64 },
    ServerAboutToStart,
    LevelLoad,
}

/// What one load's `prepare` was lent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    listed: usize,
    reviewed: usize,
    matching: usize,
}

/// Where a moment stands among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    number: u64,
    thread: usize,
    servers: u64,
}

struct Recorder {
    marks: u64,
    loads: u64,
    /// `server_about_to_start` calls so far.
    servers: u64,
    threads: Vec<ThreadId>,
}

impl Recorder {
    const fn new() -> Self {
        Self {
            marks: 0,
            loads: 0,
            servers: 0,
            threads: Vec::new(),
        }
    }

    fn mark(&mut self, thread: ThreadId) -> Mark {
        self.marks += 1;
        let known = self.threads.iter().position(|seen| *seen == thread);
        let index = known.unwrap_or_else(|| {
            self.threads.push(thread);
            self.threads.len() - 1
        });
        Mark {
            number: self.marks,
            thread: index + 1,
            servers: self.servers,
        }
    }

    fn server_start(&mut self, thread: ThreadId) -> Mark {
        self.servers += 1;
        self.mark(thread)
    }

    fn registration(&mut self, thread: ThreadId) -> (Mark, u64) {
        self.loads += 1;
        (self.mark(thread), self.loads)
    }
}

static RECORDER: Mutex<Recorder> = Mutex::new(Recorder::new());

/// Run `take` on the process's recorder. Nothing is logged while it is locked.
fn record<T>(take: impl FnOnce(&mut Recorder, ThreadId) -> T) -> T {
    let thread = std::thread::current().id();
    take(
        &mut RECORDER.lock().unwrap_or_else(PoisonError::into_inner),
        thread,
    )
}

fn describe(mark: Mark, moment: Moment) -> String {
    let what = match moment {
        Moment::DataPackDiscovery => "data pack discovery".to_owned(),
        Moment::Registration { load, added: true } => {
            format!("data load {load} listener registered")
        }
        Moment::Registration { load, added: false } => {
            format!("data load {load} listener refused, so it has no prepare or apply line")
        }
        Moment::Prepare { load, found } => format!(
            "data load {load} prepared {} {FOLDER} files ({} of {} reviewed files match)",
            found.listed, found.matching, found.reviewed
        ),
        Moment::Apply { load } => format!("data load {load} apply"),
        Moment::ServerAboutToStart => "server_about_to_start".to_owned(),
        Moment::LevelLoad => "level_load".to_owned(),
    };
    format!(
        "start order {} (thread {}, server starts {}) {what}",
        mark.number, mark.thread, mark.servers
    )
}

fn log_line(mark: Mark, moment: Moment) {
    log::info!("{LOG}: {}", describe(mark, moment));
}

pub(crate) fn data_pack_discovery() {
    log_line(record(Recorder::mark), Moment::DataPackDiscovery);
}

pub(crate) fn server_about_to_start() {
    log_line(record(Recorder::server_start), Moment::ServerAboutToStart);
}

pub(crate) fn level_load() {
    log_line(record(Recorder::mark), Moment::LevelLoad);
}

/// Add this load's listener. A refusal is only logged; the game goes on without it.
pub(crate) fn register(listeners: &mut dyn ServerReloadListeners) {
    let (mark, load) = record(Recorder::registration);
    let added = add_listener(listeners, load).is_some();
    log_line(mark, Moment::Registration { load, added });
}

fn add_listener(listeners: &mut dyn ServerReloadListeners, load: u64) -> Option<()> {
    let id = Identifier::parse(LISTENER).ok()?;
    // No suffix: a file that is not `.json` is counted too.
    let files = FileToIdConverter::new(FOLDER, "").ok()?;
    listeners
        .add_listener(id, files, Arc::new(Listener { load }))
        .ok()
}

/// One data load's listener.
struct Listener {
    load: u64,
}

impl ServerReloadListener for Listener {
    /// Always `Ok`: an error here would abort the whole data load.
    fn prepare(
        &self,
        context: &ServerReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let mark = record(Recorder::mark);
        let load = self.load;
        let found = compare(
            context.list().count(),
            weapon_data_pack::reviewed_files(),
            |id| context.read(id),
        );
        log_line(mark, Moment::Prepare { load, found });
        Ok(Box::new(move || {
            log_line(record(Recorder::mark), Moment::Apply { load });
        }))
    }
}

fn compare<'a>(
    listed: usize,
    reviewed: &[(&str, &str)],
    read: impl Fn(&Identifier) -> Option<&'a [u8]>,
) -> Found {
    let mut found = Found {
        listed,
        reviewed: 0,
        matching: 0,
    };
    for (path, digest) in reviewed {
        let Some(id) = converted(path) else {
            continue;
        };
        found.reviewed += 1;
        let matches = read(&id).is_some_and(|bytes| {
            bytes.len() <= FILE_LIMIT && weapon_data_pack::hex(&sha256(bytes)) == *digest
        });
        found.matching += usize::from(matches);
    }
    found
}

/// The id the listener's converter gives a file of the reviewed list: its namespace, and its path
/// below [`FOLDER`]. `None` for the pack's metadata.
fn converted(path: &str) -> Option<Identifier> {
    let (namespace, path) = path.strip_prefix("data/")?.split_once('/')?;
    let name = path.strip_prefix(FOLDER)?.strip_prefix('/')?;
    Identifier::from_parts(namespace, name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{
        HookId, Hooks, ReloadOrderError, ServerReloadGraphView, ServerReloadRegistryView,
    };
    use std::any::Any;
    use std::collections::BTreeMap;

    /// The default build must not have the hook at all. This fails if `#[sunrise_mod]` lists a
    /// method that `#[cfg]` removed.
    #[test]
    fn only_the_measuring_build_subscribes() {
        let subscribed = crate::HorizonJava::default()
            .subscribed()
            .iter()
            .flatten()
            .any(|hook| *hook as usize == HookId::AddServerReloadListeners as usize);
        assert_eq!(subscribed, cfg!(decaf_start_order));
    }

    #[derive(Default)]
    struct Registry {
        refuse: bool,
        added: Vec<Identifier>,
    }

    impl ServerReloadListeners for Registry {
        fn add_listener(
            &mut self,
            id: Identifier,
            _: FileToIdConverter,
            _: Arc<dyn ServerReloadListener>,
        ) -> Result<(), ReloadOrderError> {
            if self.refuse {
                return Err(ReloadOrderError::DuplicateListener { id });
            }
            self.added.push(id);
            Ok(())
        }
        fn add_retained(
            &mut self,
            _: Identifier,
            _: FileToIdConverter,
            _: Arc<dyn ServerReloadListener>,
            _: Arc<dyn Any + Send + Sync>,
        ) -> Result<(), ReloadOrderError> {
            panic!("nothing is retained")
        }
        fn add_dependency(&mut self, _: Identifier, _: Identifier) -> Result<(), ReloadOrderError> {
            panic!("no other listener is reordered")
        }
        fn get_registry(&self) -> ServerReloadRegistryView<'_> {
            panic!("other listeners are not looked at")
        }
        fn get_graph(&self) -> ServerReloadGraphView<'_> {
            panic!("other listeners are not looked at")
        }
        fn get_last_vanilla_listener(&self) -> &Identifier {
            panic!("other listeners are not looked at")
        }
    }

    #[test]
    fn a_load_gets_one_listener_and_a_refusal_is_survived() {
        let mut registry = Registry::default();
        register(&mut registry);
        assert_eq!(registry.added, [Identifier::parse(LISTENER).unwrap()]);
        registry.refuse = true;
        register(&mut registry);
        assert_eq!(registry.added.len(), 1);
        assert!(add_listener(&mut registry, 1).is_none());
    }

    #[test]
    fn marks_number_moments_threads_loads_and_servers() {
        let here = std::thread::current().id();
        let other = std::thread::spawn(|| std::thread::current().id())
            .join()
            .unwrap();
        let mut recorder = Recorder::new();
        let mark = |number, thread, servers| Mark {
            number,
            thread,
            servers,
        };
        assert_eq!(recorder.mark(here), mark(1, 1, 0));
        assert_eq!(recorder.registration(other), (mark(2, 2, 0), 1));
        assert_eq!(recorder.server_start(here), mark(3, 1, 1));
        assert_eq!(recorder.registration(other), (mark(4, 2, 1), 2));
    }

    #[test]
    fn files_are_compared_by_converted_id_and_bytes() {
        let digest = weapon_data_pack::hex(&sha256(b"{}"));
        let large = vec![b' '; FILE_LIMIT + 1];
        let large_digest = weapon_data_pack::hex(&sha256(&large));
        let reviewed = [
            ("data/a/weapon_attributes/same.json", digest.as_str()),
            ("data/b/weapon_attributes/changed.json", digest.as_str()),
            ("data/b/weapon_attributes/absent.json", digest.as_str()),
            ("data/b/weapon_attributes/large.json", large_digest.as_str()),
            ("pack.mcmeta", digest.as_str()),
        ];
        let files: BTreeMap<Identifier, Vec<u8>> = [
            ("a:same.json", b"{}".to_vec()),
            ("b:changed.json", b"[]".to_vec()),
            ("b:large.json", large),
            ("private_pack:secret.json", b"{}".to_vec()),
        ]
        .into_iter()
        .map(|(id, bytes)| (Identifier::parse(id).unwrap(), bytes))
        .collect();
        let found = compare(files.len(), &reviewed, |id| {
            files.get(id).map(Vec::as_slice)
        });
        assert_eq!(
            found,
            Found {
                listed: 4,
                reviewed: 4,
                matching: 1,
            }
        );
    }

    #[test]
    fn the_reviewed_list_converts_to_42_ids() {
        let found = compare(0, weapon_data_pack::reviewed_files(), |_| None);
        assert_eq!((found.reviewed, found.matching), (42, 0));
    }

    #[test]
    fn lines_are_fixed_words_and_numbers() {
        let mark = Mark {
            number: 7,
            thread: 2,
            servers: 1,
        };
        let found = Found {
            listed: 43,
            reviewed: 42,
            matching: 41,
        };
        for (moment, what) in [
            (Moment::DataPackDiscovery, "data pack discovery"),
            (
                Moment::Registration {
                    load: 3,
                    added: true,
                },
                "data load 3 listener registered",
            ),
            (
                Moment::Registration {
                    load: 3,
                    added: false,
                },
                "data load 3 listener refused, so it has no prepare or apply line",
            ),
            (
                Moment::Prepare { load: 3, found },
                "data load 3 prepared 43 weapon_attributes files (41 of 42 reviewed files match)",
            ),
            (Moment::Apply { load: 3 }, "data load 3 apply"),
            (Moment::ServerAboutToStart, "server_about_to_start"),
            (Moment::LevelLoad, "level_load"),
        ] {
            assert_eq!(
                describe(mark, moment),
                format!("start order 7 (thread 2, server starts 1) {what}")
            );
        }
    }
}
