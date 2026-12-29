//! Check the live server data at startup and level load.
//!
//! The game thread looks for a vanilla file before it counts weapon attributes. An empty
//! listing alone cannot distinguish an empty pack from a stack that is not ready.
//! Logs contain only counts and statuses. Java still cannot read the resource manager.
//!
//! At server start the firing receives a snapshot only if all 42 reviewed files match.
//! At level load we log the result and drop the files.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};

use mod_api::{Identifier, PackType, ServerHost};

use crate::runtime::events::WeaponFiles;

/// The version whose jar is known to hold [`CANARY`]. Any other version gets no reading.
const PINNED_GAME: &str = "26.3";

/// A file of 26.3's own data (`data/server-26.3-entries.txt` in `crates/decaf-hotspot`; the test
/// below checks it). Not a tag, because `tools/bake.py` lets a content package add tags under
/// `minecraft`: finding one would not show that the game's own data is there.
const CANARY: &str = "minecraft:damage_type/generic.json";
const CANARY_FOLDER: &str = "damage_type";

/// The most bytes read of [`CANARY`]. They are counted and dropped.
const CANARY_LIMIT: u64 = 64 * 1024;

/// The folder Better Combat lists in `SERVER_STARTING`.
const WATCHED_FOLDER: &str = "weapon_attributes";

/// The ids listed under [`WATCHED_FOLDER`]. The two namespaces are fixed names; any other one is
/// only counted, since a world's data pack chooses its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) reviewed_weapon_bytes: bool,
    pub(crate) listed: usize,
    pub(crate) json: usize,
    pub(crate) bettercombat: usize,
    pub(crate) minecraft: usize,
}

/// Why the stack is not proven readable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotProven {
    OtherGame,
    CanaryAbsent,
    CanaryOpenFailed,
    CanaryReadFailed,
    CanaryEmpty,
    CanaryTooLarge,
    CanaryNotListed,
    HostPanicked,
}

pub(crate) type Reading = Result<Counts, NotProven>;

/// The open server's readings: at its start, and at the latest level load that took one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Readings {
    pub(crate) start: Option<Reading>,
    pub(crate) level: Option<Reading>,
}

impl Readings {
    /// Level loads take readings until one proves the stack readable.
    pub(crate) fn wants_level(&self) -> bool {
        !matches!(self.level, Some(Ok(_)))
    }
}

/// One reading, on the calling (game) thread with the host the hook lent. The host's reads never
/// reload packs, and nothing here waits or retries. A host without these reads panics (the SDK's
/// test hosts), which is a status too.
pub(crate) fn read(host: &dyn ServerHost) -> Reading {
    read_with_weapon_files(host).0
}

/// Return the files alongside the reading only when `reviewed_weapon_bytes` is true.
pub(crate) fn read_with_weapon_files(host: &dyn ServerHost) -> (Reading, Option<WeaponFiles>) {
    let ids = match listed_ids(host) {
        Ok(ids) => ids,
        Err(why) => return (Err(why), None),
    };
    let files = crate::weapon_snapshot::read(host, &ids);
    let count = |test: &dyn Fn(&Identifier) -> bool| ids.iter().filter(|id| test(id)).count();
    let counts = Counts {
        reviewed_weapon_bytes: files.is_some(),
        listed: ids.len(),
        json: count(&|id| id.path().ends_with(".json")),
        bettercombat: count(&|id| id.namespace() == "bettercombat"),
        minecraft: count(&|id| id.namespace() == "minecraft"),
    };
    (Ok(counts), files.map(WeaponFiles::from))
}

pub(crate) fn listed_ids(host: &dyn ServerHost) -> Result<Vec<Identifier>, NotProven> {
    catch_unwind(AssertUnwindSafe(|| read_stack(host))).unwrap_or(Err(NotProven::HostPanicked))
}

fn read_stack(host: &dyn ServerHost) -> Result<Vec<Identifier>, NotProven> {
    if host.game_version() != PINNED_GAME {
        return Err(NotProven::OtherGame);
    }
    let canary = Identifier::parse(CANARY).map_err(|_| NotProven::CanaryAbsent)?;
    let file = host
        .open_resource(PackType::ServerData, &canary)
        .map_err(|_| NotProven::CanaryOpenFailed)?
        .ok_or(NotProven::CanaryAbsent)?;
    let mut bytes = Vec::new();
    file.take(CANARY_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NotProven::CanaryReadFailed)?;
    if bytes.is_empty() {
        return Err(NotProven::CanaryEmpty);
    }
    if bytes.len() as u64 > CANARY_LIMIT {
        return Err(NotProven::CanaryTooLarge);
    }
    // Opening and listing are separate host reads, and an empty list is the ambiguous answer.
    if !host
        .list_resources(PackType::ServerData, CANARY_FOLDER, "")
        .contains(&canary)
    {
        return Err(NotProven::CanaryNotListed);
    }
    Ok(host.list_resources(PackType::ServerData, WATCHED_FOLDER, ""))
}

/// A reading for the log.
pub(crate) fn describe(reading: Option<&Reading>) -> String {
    let why = match reading {
        None => return "not read".to_owned(),
        Some(Ok(counts)) => {
            let other = counts.listed - counts.bettercombat - counts.minecraft;
            let verified = if counts.reviewed_weapon_bytes {
                ", reviewed weapon bytes verified"
            } else {
                ""
            };
            return format!(
                "ready, {} {WATCHED_FOLDER} ids ({} .json; bettercombat {}, minecraft {}, other {other}){verified}",
                counts.listed, counts.json, counts.bettercombat, counts.minecraft
            );
        }
        Some(Err(why)) => match why {
            NotProven::OtherGame => "the game is not the pinned 26.3",
            NotProven::CanaryAbsent => "the vanilla canary is absent",
            NotProven::CanaryOpenFailed => "the vanilla canary did not open",
            NotProven::CanaryReadFailed => "the vanilla canary could not be read",
            NotProven::CanaryEmpty => "the vanilla canary is empty",
            NotProven::CanaryTooLarge => "the vanilla canary is over the read limit",
            NotProven::CanaryNotListed => "the vanilla canary opens but is not listed",
            NotProven::HostPanicked => "the host's read panicked",
        },
    };
    format!("not proven ready ({why}), {WATCHED_FOLDER} not counted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::ResourceOpenError;
    use std::io;

    #[derive(Clone, Copy)]
    enum Canary {
        Absent,
        OpenFails,
        ReadFails,
        Bytes(usize),
        Panics,
    }

    struct FailingRead;
    impl Read for FailingRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("secret-path"))
        }
    }

    /// The SDK's default host with the two reads the probe makes.
    struct DataHost {
        version: &'static str,
        canary: Canary,
        canary_listed: bool,
        weapons: Vec<&'static str>,
    }

    impl mod_api::Host for DataHost {}
    mod_api::impl_host_areas!(DataHost, except(config, resources));
    impl ServerHost for DataHost {}
    mod_api::impl_server_host_areas!(DataHost);
    impl mod_api::prelude::ConfigHost for DataHost {
        fn game_version(&self) -> &'static str {
            self.version
        }
    }
    impl mod_api::prelude::ResourcesHost for DataHost {
        fn open_resource(
            &self,
            pack_type: PackType,
            identifier: &Identifier,
        ) -> Result<Option<Box<dyn Read + '_>>, ResourceOpenError> {
            assert_eq!(pack_type, PackType::ServerData);
            assert_eq!(identifier.as_str(), CANARY);
            match self.canary {
                Canary::Absent => Ok(None),
                Canary::OpenFails => Err(ResourceOpenError::Io(io::Error::other("secret-path"))),
                Canary::ReadFails => Ok(Some(Box::new(FailingRead))),
                Canary::Bytes(count) => Ok(Some(Box::new(io::repeat(b'x').take(count as u64)))),
                Canary::Panics => panic!("no stack"),
            }
        }
        fn list_resources(
            &self,
            pack_type: PackType,
            directory: &str,
            suffix: &str,
        ) -> Vec<Identifier> {
            assert_eq!((pack_type, suffix), (PackType::ServerData, ""));
            let ids = match directory {
                CANARY_FOLDER if self.canary_listed => vec![CANARY],
                CANARY_FOLDER => vec![],
                WATCHED_FOLDER => self.weapons.clone(),
                other => panic!("unexpected folder {other}"),
            };
            ids.into_iter()
                .map(|id| Identifier::parse(id).unwrap())
                .collect()
        }
    }

    fn host() -> DataHost {
        DataHost {
            version: PINNED_GAME,
            canary: Canary::Bytes(20),
            canary_listed: true,
            weapons: vec![
                "bettercombat:weapon_attributes/axe.json",
                "minecraft:weapon_attributes/iron_sword.json",
                "private_pack:weapon_attributes/secret.json",
                "private_pack:weapon_attributes/readme.txt",
            ],
        }
    }

    #[test]
    fn a_proven_stack_gives_counts_and_no_names() {
        let (reading, files) = read_with_weapon_files(&host());
        assert_eq!(files, None);
        assert_eq!(
            reading,
            Ok(Counts {
                reviewed_weapon_bytes: false,
                listed: 4,
                json: 3,
                bettercombat: 1,
                minecraft: 1,
            })
        );
        assert_eq!(
            describe(Some(&reading)),
            "ready, 4 weapon_attributes ids (3 .json; bettercombat 1, minecraft 1, other 2)"
        );
        // A real zero is told apart from an unproven stack.
        let empty = DataHost {
            weapons: vec![],
            ..host()
        };
        assert_eq!(read(&empty), Ok(Counts::default()));
    }

    #[test]
    fn an_unproven_stack_gives_no_count() {
        let limit = CANARY_LIMIT as usize;
        for (canary, why) in [
            (Canary::Absent, NotProven::CanaryAbsent),
            (Canary::OpenFails, NotProven::CanaryOpenFailed),
            (Canary::ReadFails, NotProven::CanaryReadFailed),
            (Canary::Bytes(0), NotProven::CanaryEmpty),
            (Canary::Bytes(limit + 1), NotProven::CanaryTooLarge),
            (Canary::Panics, NotProven::HostPanicked),
        ] {
            let (reading, files) = read_with_weapon_files(&DataHost { canary, ..host() });
            assert_eq!((reading, files), (Err(why), None));
            let text = describe(Some(&reading));
            assert!(text.ends_with("weapon_attributes not counted"), "{text}");
            assert!(!text.contains("secret"), "{text}");
        }
        let largest = DataHost {
            canary: Canary::Bytes(limit),
            ..host()
        };
        assert!(read(&largest).is_ok());
        let unlisted = DataHost {
            canary_listed: false,
            ..host()
        };
        assert_eq!(read(&unlisted), Err(NotProven::CanaryNotListed));
        let other = DataHost {
            version: "26.4",
            ..host()
        };
        assert_eq!(read(&other), Err(NotProven::OtherGame));
    }

    /// The SDK's own test host provides neither read.
    #[test]
    fn a_host_without_the_reads_is_a_status() {
        let host = mod_api::testing::FakeHost::new();
        assert_eq!(read(&host), Err(NotProven::HostPanicked));
    }

    #[test]
    fn level_loads_read_until_one_is_ready() {
        let mut readings = Readings::default();
        assert_eq!(describe(readings.level.as_ref()), "not read");
        assert!(readings.wants_level());
        readings.start = Some(Ok(Counts::default()));
        assert!(
            readings.wants_level(),
            "the start's reading is not a level's"
        );
        readings.level = Some(Err(NotProven::CanaryAbsent));
        assert!(readings.wants_level());
        readings.level = Some(Ok(Counts::default()));
        assert!(!readings.wants_level());
    }

    /// The canary is a file of the pinned game's own jar, by the committed index of its names.
    #[test]
    fn the_canary_is_in_the_pinned_games_jar() {
        let index = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/decaf-hotspot/data/server-26.3-entries.txt"
        );
        let index = std::fs::read_to_string(index).unwrap();
        let (namespace, path) = CANARY.split_once(':').unwrap();
        let entry = format!("data/{namespace}/{path}");
        assert!(index.lines().any(|line| line == entry), "{entry}");
        assert!(path.starts_with(&format!("{CANARY_FOLDER}/")));
        assert!(index.starts_with(&format!(
            "# The entry names of Minecraft {PINNED_GAME}'s server game jar"
        )));
    }
}
