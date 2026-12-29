//! The 42 reviewed `weapon_attributes` files as the running game's server data holds them.
//!
//! [`read`] gives every file of `weapon_data_pack.rs`'s list with its bytes, or nothing. The bytes
//! come only from the host's `PackType::ServerData` stack: never from a jar, a package or this
//! crate, and a world whose packs change, add or hide one of the files gets no snapshot.
//!
//! The server data probe records a successful check, and the `SERVER_STARTING` firing carries the
//! files (`EventFacade::weapon_files`). No Java answer reads them yet.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};

use mod_api::{Identifier, PackType, ServerHost};

use crate::runtime::hotspot_api::blocks::sha256::sha256;
use crate::weapon_data_pack;

const FOLDER: &str = "weapon_attributes";
const COUNT: usize = 42;

/// The most bytes of one file. The largest reviewed one has 1,706.
const FILE_LIMIT: u64 = 4 * 1024;

/// Each reviewed file's resource id and bytes, in identifier order (path, then namespace), if the
/// live server data lists exactly those ids and each opens with the reviewed bytes. `None` for
/// anything else, including a stack `server_data_probe.rs` does not prove readable.
///
/// Pass the ids from the same game-thread call to [`crate::server_data_probe::listed_ids`].
pub(crate) fn read(host: &dyn ServerHost, listed: &[Identifier]) -> Option<Vec<(String, Vec<u8>)>> {
    read_reviewed(host, listed, weapon_data_pack::reviewed_files())
}

/// A panicking host gives `None`, as in the probe.
fn read_reviewed(
    host: &dyn ServerHost,
    listed: &[Identifier],
    reviewed: &[(&str, &str)],
) -> Option<Vec<(String, Vec<u8>)>> {
    if listed.len() != COUNT {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| read_stack(host, listed, reviewed)))
        .ok()
        .flatten()
}

fn read_stack(
    host: &dyn ServerHost,
    listed: &[Identifier],
    reviewed: &[(&str, &str)],
) -> Option<Vec<(String, Vec<u8>)>> {
    let wanted = wanted(reviewed)?;
    // The host lists each id once, in identifier order, so any difference is a refusal. No suffix:
    // a file that is not `.json` is an extra one too.
    if !listed.iter().eq(wanted.iter().map(|(id, _)| id)) {
        return None;
    }
    wanted
        .iter()
        .map(|(id, digest)| {
            let file = host.open_resource(PackType::ServerData, id).ok()??;
            let mut bytes = Vec::new();
            file.take(FILE_LIMIT + 1).read_to_end(&mut bytes).ok()?;
            let reviewed = bytes.len() as u64 <= FILE_LIMIT
                && weapon_data_pack::hex(&sha256(&bytes)) == *digest;
            reviewed.then(|| (id.to_string(), bytes))
        })
        .collect()
}

/// The list's weapon files by resource id, in identifier order. `None` unless they are [`COUNT`]
/// different ids and the list's only other row is the pack's metadata.
fn wanted<'a>(reviewed: &[(&str, &'a str)]) -> Option<Vec<(Identifier, &'a str)>> {
    if reviewed.len() != COUNT + 1 || reviewed.last()?.0 != "pack.mcmeta" {
        return None;
    }
    let mut files = reviewed
        .iter()
        .filter(|(path, _)| *path != "pack.mcmeta")
        .map(|(path, digest)| {
            let (namespace, path) = path.strip_prefix("data/")?.split_once('/')?;
            let name = path.strip_prefix(FOLDER)?.strip_prefix('/')?;
            name.strip_suffix(".json")?;
            Some((Identifier::from_parts(namespace, path).ok()?, *digest))
        })
        .collect::<Option<Vec<_>>>()?;
    files.sort();
    let distinct = files.windows(2).all(|pair| pair[0].0 != pair[1].0);
    (distinct && files.len() == COUNT).then_some(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_data_probe;
    use mod_api::ResourceOpenError;
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::io;

    /// The probe's vanilla file.
    const CANARY: &str = "minecraft:damage_type/generic.json";
    const AXE: &str = "bettercombat:weapon_attributes/axe.json";

    #[derive(Clone)]
    enum File {
        Bytes(Vec<u8>),
        Absent,
        OpenFails,
        /// Gives the bytes, then an error instead of the end.
        ReadFails(Vec<u8>),
        Endless,
        Panics,
    }

    struct FailingRead;
    impl Read for FailingRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("unreadable"))
        }
    }

    /// The SDK's default host with the reads a snapshot makes.
    struct DataHost {
        version: &'static str,
        canary: File,
        canary_listed: bool,
        listed: Vec<String>,
        files: BTreeMap<String, File>,
        weapons_opened: Cell<usize>,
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
            let file = if identifier.as_str() == CANARY {
                &self.canary
            } else {
                self.weapons_opened.set(self.weapons_opened.get() + 1);
                &self.files[identifier.as_str()]
            };
            match file {
                File::Bytes(bytes) => Ok(Some(Box::new(&bytes[..]))),
                File::Absent => Ok(None),
                File::OpenFails => Err(ResourceOpenError::Io(io::Error::other("unopened"))),
                File::ReadFails(bytes) => Ok(Some(Box::new(bytes.as_slice().chain(FailingRead)))),
                File::Endless => Ok(Some(Box::new(io::repeat(b' ')))),
                File::Panics => panic!("no stack"),
            }
        }
        fn list_resources(
            &self,
            pack_type: PackType,
            directory: &str,
            suffix: &str,
        ) -> Vec<Identifier> {
            assert_eq!((pack_type, suffix), (PackType::ServerData, ""));
            match directory {
                FOLDER => self.listed.iter().map(|id| parse(id)).collect(),
                "damage_type" if self.canary_listed => vec![parse(CANARY)],
                "damage_type" => vec![],
                other => panic!("unexpected folder {other}"),
            }
        }
    }

    fn parse(id: &str) -> Identifier {
        Identifier::parse(id).unwrap()
    }

    /// The reviewed ids with made-up contents: the mods' own files are not in this repository.
    struct Fixture {
        /// Path in the pack and digest, as `weapon_data_pack.rs` lists them.
        rows: Vec<(String, String)>,
        /// Id and bytes, in identifier order.
        files: Vec<(String, Vec<u8>)>,
    }

    impl Fixture {
        fn new() -> Self {
            let mut rows = Vec::new();
            let mut files = Vec::new();
            for (path, _) in weapon_data_pack::reviewed_files() {
                let bytes = format!("{{\"file\":\"{path}\"}}").into_bytes();
                rows.push(((*path).to_owned(), weapon_data_pack::hex(&sha256(&bytes))));
                if let Some(path) = path.strip_prefix("data/") {
                    files.push((path.replacen('/', ":", 1), bytes));
                }
            }
            files.sort_by_key(|(id, _)| parse(id));
            Self { rows, files }
        }

        fn host(&self) -> DataHost {
            DataHost {
                version: "26.3",
                canary: File::Bytes(b"{}".to_vec()),
                canary_listed: true,
                listed: self.files.iter().map(|(id, _)| id.clone()).collect(),
                files: self
                    .files
                    .iter()
                    .map(|(id, bytes)| (id.clone(), File::Bytes(bytes.clone())))
                    .collect(),
                weapons_opened: Cell::new(0),
            }
        }

        fn read(&self, host: &DataHost) -> Option<Vec<(String, Vec<u8>)>> {
            let rows: Vec<_> = self
                .rows
                .iter()
                .map(|(path, digest)| (path.as_str(), digest.as_str()))
                .collect();
            read_reviewed(host, &server_data_probe::listed_ids(host).ok()?, &rows)
        }
    }

    #[test]
    fn exactly_the_reviewed_files_are_a_snapshot_in_identifier_order() {
        let fixture = Fixture::new();
        let host = fixture.host();
        let snapshot = fixture.read(&host).unwrap();
        assert_eq!(snapshot, fixture.files);
        assert_eq!(snapshot.len(), 42);
        assert_eq!(host.weapons_opened.get(), 42);
        // Path before namespace, as Java's `Identifier` sorts.
        let at = |wanted: &str| snapshot.iter().position(|(id, _)| id == wanted).unwrap();
        let sword = at("minecraft:weapon_attributes/diamond_sword.json");
        assert_eq!(sword, at("bettercombat:weapon_attributes/dagger.json") + 1);
    }

    /// The real list is well formed, and its digests are what the public read checks.
    #[test]
    fn the_public_read_wants_the_reviewed_digests() {
        assert_eq!(
            wanted(weapon_data_pack::reviewed_files()).map(|files| files.len()),
            Some(42)
        );
        let host = Fixture::new().host();
        assert!(
            !server_data_probe::read(&host)
                .unwrap()
                .reviewed_weapon_bytes
        );
        assert_eq!(
            host.weapons_opened.get(),
            1,
            "stops at the first wrong file"
        );
        assert!(server_data_probe::read(&mod_api::testing::FakeHost::new()).is_err());
    }

    #[test]
    fn an_unproven_stack_opens_no_weapon_file() {
        let fixture = Fixture::new();
        let changes: [fn(&mut DataHost); 9] = [
            |host| host.version = "26.4",
            |host| host.version = "26.3.1",
            |host| host.canary = File::Absent,
            |host| host.canary = File::OpenFails,
            |host| host.canary = File::ReadFails(b"{}".to_vec()),
            |host| host.canary = File::Bytes(vec![]),
            |host| host.canary = File::Endless,
            |host| host.canary = File::Panics,
            |host| host.canary_listed = false,
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut host = fixture.host();
            change(&mut host);
            assert_eq!(fixture.read(&host), None, "change {index}");
            assert_eq!(host.weapons_opened.get(), 0, "change {index}");
        }
    }

    #[test]
    fn any_other_list_of_ids_opens_no_weapon_file() {
        let fixture = Fixture::new();
        let changes: [fn(&mut Vec<String>); 8] = [
            |ids| ids.clear(),
            |ids| drop(ids.remove(0)),
            |ids| drop(ids.pop()),
            |ids| ids.insert(1, ids[0].clone()),
            // The right number, with one id twice and one missing.
            |ids| ids[1] = ids[0].clone(),
            |ids| ids.push("other:weapon_attributes/zweihander.json".to_owned()),
            |ids| ids.push("other:weapon_attributes/zweihander.txt".to_owned()),
            |ids| ids[0] = "other:weapon_attributes/anchor.json".to_owned(),
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut host = fixture.host();
            change(&mut host.listed);
            assert_eq!(fixture.read(&host), None, "change {index}");
            assert_eq!(host.weapons_opened.get(), 0, "change {index}");
        }
    }

    #[test]
    fn one_bad_file_refuses_them_all() {
        let fixture = Fixture::new();
        let last = &fixture.files[41].0;
        for id in [AXE, last.as_str()] {
            let (_, good) = fixture.files.iter().find(|(name, _)| name == id).unwrap();
            let mut longer = good.clone();
            longer.push(b'\n');
            for (index, file) in [
                File::Bytes(b"{}".to_vec()),
                File::Bytes(vec![]),
                File::Bytes(longer),
                File::Absent,
                File::OpenFails,
                File::ReadFails(good.clone()),
                File::Endless,
                File::Panics,
            ]
            .into_iter()
            .enumerate()
            {
                let mut host = fixture.host();
                host.files.insert(id.to_owned(), file);
                assert_eq!(fixture.read(&host), None, "{id}, file {index}");
            }
        }
    }

    /// The limit holds even where the digest would match.
    #[test]
    fn a_file_over_the_limit_is_refused() {
        let limit = FILE_LIMIT as usize;
        for (length, passes) in [(limit, true), (limit + 1, false)] {
            let mut fixture = Fixture::new();
            let bytes = vec![b' '; length];
            let path = "data/bettercombat/weapon_attributes/axe.json";
            let row = fixture.rows.iter_mut().find(|row| row.0 == path).unwrap();
            row.1 = weapon_data_pack::hex(&sha256(&bytes));
            let file = fixture.files.iter_mut().find(|file| file.0 == AXE).unwrap();
            file.1 = bytes;
            assert_eq!(fixture.read(&fixture.host()).is_some(), passes, "{length}");
        }
    }

    #[test]
    fn a_malformed_reviewed_list_is_refused() {
        let good = weapon_data_pack::reviewed_files();
        assert!(wanted(&good[..COUNT]).is_none());
        let mut short = good.to_vec();
        short.remove(0);
        assert!(wanted(&short).is_none());
        for path in [
            good[1].0,
            "data/bettercombat/recipe/axe.json",
            "data/bettercombat/weapon_attributes_old/axe.json",
            "data/bettercombat/weapon_attributes/axe.txt",
            "data/Upper/weapon_attributes/axe.json",
            "assets/bettercombat/weapon_attributes/axe.json",
        ] {
            let mut rows = good.to_vec();
            rows[0].0 = path;
            assert!(wanted(&rows).is_none(), "{path}");
        }
    }
}
