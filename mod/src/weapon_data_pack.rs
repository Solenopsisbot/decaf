//! An opt-in data pack Decaf supplies: the `weapon_attributes` files of two pinned mod jars.
//!
//! A content package may add files only under its own namespaces, and 8 of the 42 files are under
//! `minecraft`. So `tools/weapon_data_pack.py` puts them in a pack folder inside one package, and
//! this module offers that folder to the game through `Hooks::add_pack_finders`.
//!
//! Installing the package is the only switch. Without it, or with it turned off in
//! `sunrise-mods.txt`, nothing is offered. A package whose files are not exactly [`FILES`] is not
//! offered either. The location is a constant: no path comes from a jar, a setting or the
//! environment, and the files are read through the game's own package reader.
//!
//! The offered pack is required, so the game puts it in every world's selection. Its position is
//! the bottom of the selection, so a world's own packs can override it. It shows in the pack screen and
//! in `/datapack list` as `mod/decaf_weapon_attributes:assets/decaf_weapon_attributes/data_pack`.
//!
//! This is not Fabric's loading of mod data: Fabric gives each mod a hidden pack of its own, with
//! all of its data. No Java answer, report row or count reads anything here.

use mod_api::{
    Identifier, PackFinders, PackPosition, PackRegistration, PackType, PackageFiles,
    PackageFilesError, RegistrationContext, Text,
};

use crate::LOG;
use crate::runtime::hotspot_api::blocks::sha256::sha256;

const PACKAGE: &str = "decaf_weapon_attributes";
const FOLDER: &str = "assets/decaf_weapon_attributes/data_pack/";
/// [`FOLDER`] as the pack finder takes it.
const LOCATION: &str = "decaf_weapon_attributes:assets/decaf_weapon_attributes/data_pack";
const TITLE: &str = "Decaf: weapon attributes copied from mod jars";

/// Every file of the package below [`FOLDER`] with its sha256, sorted by path.
/// `tools/weapon_data_pack.py` reads this list too. The files are from
/// `bettercombat-fabric-3.2.2+26.3.jar` (`bettercombat`, `minecraft`) and
/// `FarmersDelight-26.3-3.6.30+refabricated.jar` (`farmersdelight`).
const FILES: &[(&str, &str)] = &[
    (
        "data/bettercombat/weapon_attributes/anchor.json",
        "893d7b8402f1a91bd9ba3dd81689b9626a1c3c9fa18b1585e28efec75b54160d",
    ),
    (
        "data/bettercombat/weapon_attributes/axe.json",
        "b75bc82ee12f3a3851a3c55d84bb31f4aa925ecfbdcfb76b152ea3c11d9f280d",
    ),
    (
        "data/bettercombat/weapon_attributes/battlestaff.json",
        "4a12793d61aed1fc14be75cea8cd01488fbad61a1249e06fc320fffc8304043b",
    ),
    (
        "data/bettercombat/weapon_attributes/bow_two_handed_heavy.json",
        "6b6c5e00725631f1b08a6d992abd9ee84538f1115030e721c3b5c76d3796008a",
    ),
    (
        "data/bettercombat/weapon_attributes/bow_two_handed_light.json",
        "5a6adab5ef615a563c6d576308fef0573f01c86fe3d8c843897507f5c35c4feb",
    ),
    (
        "data/bettercombat/weapon_attributes/claw.json",
        "6bf190e1d5b51342d11a0b6ba583aa378e65ab4d7bd69d28dfa8955a274d45fd",
    ),
    (
        "data/bettercombat/weapon_attributes/claymore.json",
        "e134c75977e21f8be6038ed605660e808631cb95045df5c7d4e83aadcfdeac16",
    ),
    (
        "data/bettercombat/weapon_attributes/coral_blade.json",
        "dcb616ff9410112cdecbb2ee721e08d6ae8996b63083fc9cd758e8e562c45870",
    ),
    (
        "data/bettercombat/weapon_attributes/crossbow_two_handed_heavy.json",
        "32e270b1d5ce296eb730ec0912263d8873c9d15d6029e89348540529f6fc6437",
    ),
    (
        "data/bettercombat/weapon_attributes/crossbow_two_handed_light.json",
        "5a6adab5ef615a563c6d576308fef0573f01c86fe3d8c843897507f5c35c4feb",
    ),
    (
        "data/bettercombat/weapon_attributes/cutlass.json",
        "266550dc9c05bb1e8412fe8ae3fb892317da1c4c97621218dd9d3dd31232952a",
    ),
    (
        "data/bettercombat/weapon_attributes/dagger.json",
        "be7aca4b3e7f1ba91bc4c739d0809b812a14dfd90be5c13bdb7ed8a60f19b21e",
    ),
    (
        "data/bettercombat/weapon_attributes/double_axe.json",
        "e0c48641721d84e95d5470c2f9aeef7528eafcb81158969d2dbf0b1023dc5e6d",
    ),
    (
        "data/bettercombat/weapon_attributes/fist.json",
        "377fa339a34106b21c909f53bc6ee0edb62d5c520c9d78a2b2d713584929dbc0",
    ),
    (
        "data/bettercombat/weapon_attributes/glaive.json",
        "ba6bf203d777ff4c6871ade8771d0493f110ebf363ddc6f9edabec24a202629d",
    ),
    (
        "data/bettercombat/weapon_attributes/halberd.json",
        "b0d5a0ad8b09b2c76c87d2f7809a676e5e41f1f6e7b8f66c3bc09aaca70e3378",
    ),
    (
        "data/bettercombat/weapon_attributes/hammer.json",
        "fc01bc0dba08ef0d55319778bb862efba376e72cae07659236573b7eab7bf324",
    ),
    (
        "data/bettercombat/weapon_attributes/heavy_axe.json",
        "737205037cda194b9a1a7902413462dc0d2f644a1db5cf3f6589629277fbc88d",
    ),
    (
        "data/bettercombat/weapon_attributes/katana.json",
        "0e4c58573e764fbbb2bedcbf3936f4f88d87b4c53dbc62c4f1e86b931c2ca0ff",
    ),
    (
        "data/bettercombat/weapon_attributes/lance.json",
        "7630457876081d4de873384954d53235d631bc8ac5d3c543e38ef1e56035bf5d",
    ),
    (
        "data/bettercombat/weapon_attributes/mace.json",
        "70b4ec0dfd0b6e9cf4902e3ff913141b0f529bbed280bb9d8ae553fa2f658665",
    ),
    (
        "data/bettercombat/weapon_attributes/pickaxe.json",
        "9d1db19c04778497f9e0e4b2b1fa2b81916c53f80c9ae085dc3a50039a3441ac",
    ),
    (
        "data/bettercombat/weapon_attributes/rapier.json",
        "82866fa6aa8eae120952fd8c4140d1dbf1378efd6e7ee531e4c1083f3ca51376",
    ),
    (
        "data/bettercombat/weapon_attributes/scythe.json",
        "174304625d03eb4b30e2df71f5086d9cc8ce7c05ea8f003ae274db96939004df",
    ),
    (
        "data/bettercombat/weapon_attributes/sickle.json",
        "d814251dc16890feab2ca426f18d366e5eede09fde63d1e358f91a03bf763272",
    ),
    (
        "data/bettercombat/weapon_attributes/soul_knife.json",
        "fe0894d34e1a24d22579221cbe92c208dc81e89f135bf7a0414d8de6cb08d9f6",
    ),
    (
        "data/bettercombat/weapon_attributes/spear.json",
        "e4d4693e92e01f96ac299381065a0a4ac54498ca187594adfe314907366e1877",
    ),
    (
        "data/bettercombat/weapon_attributes/staff.json",
        "0709ceb1e755c1ef94258aea279955c1d295f7ca49cf722e2327c6100529788a",
    ),
    (
        "data/bettercombat/weapon_attributes/sword.json",
        "438aa10220b7a54c78ffee2232e0087791f02fd6579ecce1c3f5a4329714cee2",
    ),
    (
        "data/bettercombat/weapon_attributes/trident.json",
        "9c6e469cd9a55a07aacfb3b0aba97b8a21dfb3938c18fc0ab223b5dc7962556f",
    ),
    (
        "data/bettercombat/weapon_attributes/twin_blade.json",
        "32298782a673e684ce7e1d884cfcc678932d852275d14b63cdbc4d799ec0412a",
    ),
    (
        "data/bettercombat/weapon_attributes/vanilla_mace.json",
        "82982c268136e217048e4395024cfa3b922ad9c7629763ff7dc7dae23659ee6b",
    ),
    (
        "data/bettercombat/weapon_attributes/wand.json",
        "2b8ed2e9fcb0bd1bb0f27615a973a0ddd1b4892c4bbb2eed91d9667e74bd0932",
    ),
    (
        "data/farmersdelight/weapon_attributes/skillet.json",
        "480fe53110b8575c0cfaf84370fed669cf016c77e1902120c402ec775046098b",
    ),
    (
        "data/minecraft/weapon_attributes/diamond_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "data/minecraft/weapon_attributes/golden_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "data/minecraft/weapon_attributes/iron_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "data/minecraft/weapon_attributes/mace.json",
        "01c6379c7505da6dd3e0885aeb8a86b5b635e4d16a4a9bc5d3192469b1690259",
    ),
    (
        "data/minecraft/weapon_attributes/netherite_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "data/minecraft/weapon_attributes/stone_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "data/minecraft/weapon_attributes/trident.json",
        "3380115a2a0b0a6dd59ba3fa560bbd1b970977e43f0845741af7fc83c84faa1a",
    ),
    (
        "data/minecraft/weapon_attributes/wooden_sword.json",
        "1884cbfaa2ce24d99ec6b17eb2b65e3b3ad9b71b1cc8125785444f4b2defcdc0",
    ),
    (
        "pack.mcmeta",
        "20d9cec6b66f5f2c9e6c4ced88f320ad38e6169b33f428637b05fd7bba8b24be",
    ),
];

/// [`FILES`], for `weapon_snapshot.rs`. The constant itself stays private: the tool finds it by its
/// declaration.
pub(crate) fn reviewed_files() -> &'static [(&'static str, &'static str)] {
    FILES
}

/// The package's files, kept to be checked again at each discovery. `None` when it is not installed
/// or not turned on, or its files are not [`FILES`].
pub(crate) fn installed(context: &RegistrationContext) -> Option<PackageFiles> {
    let files = match context.package_files(PACKAGE) {
        Ok(files) => files,
        Err(PackageFilesError::NotEnabled | PackageFilesError::Unavailable) => return None,
        Err(error) => {
            log::warn!("{LOG}: package {PACKAGE} is installed but not used: {error}");
            return None;
        }
    };
    match check_package(&files) {
        Ok(()) => Some(files),
        Err(why) => {
            log::warn!("{LOG}: package {PACKAGE} is installed but not used: {why}");
            None
        }
    }
}

/// Offer the pack to the repository being discovered, if it is the data pack one.
pub(crate) fn offer(files: &PackageFiles, packs: &mut dyn PackFinders) {
    offer_checked(|| check_package(files), packs);
}

fn offer_checked(check: impl FnOnce() -> Result<(), String>, packs: &mut dyn PackFinders) {
    if packs.pack_type() != PackType::ServerData {
        return;
    }
    let offered = check().and_then(|()| {
        packs
            .add_pack_finders(registration()?)
            .map_err(|error| error.to_string())
    });
    match offered {
        Ok(()) => log::info!(
            "{LOG}: offered the required data pack mod/{LOCATION}: {} weapon_attributes files copied from mod jars, not loaded by Fabric",
            FILES.len() - 1
        ),
        Err(why) => log::warn!("{LOG}: data pack mod/{LOCATION} is not offered: {why}"),
    }
}

fn registration() -> Result<PackRegistration, String> {
    let location = Identifier::parse(LOCATION).map_err(|_| "its location is no id".to_owned())?;
    let mut pack = PackRegistration::new(location, PackType::ServerData, Text::literal(TITLE));
    pack.always_active = true;
    pack.position = PackPosition::Bottom;
    Ok(pack)
}

fn check_package(files: &PackageFiles) -> Result<(), String> {
    check(FILES, files.list(""), |name| {
        files.read(name).map_err(|error| error.to_string())
    })
}

/// Whether a package lists exactly the `expected` files below [`FOLDER`], with their bytes.
fn check<'a>(
    expected: &[(&str, &str)],
    names: impl Iterator<Item = &'a str>,
    read: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let wanted = expected.iter().map(|(path, _)| format!("{FOLDER}{path}"));
    if !names.eq(wanted) {
        return Err("its list of files is not the reviewed one".to_owned());
    }
    for (path, digest) in expected {
        let bytes = read(&format!("{FOLDER}{path}")).map_err(|why| format!("{path}: {why}"))?;
        if hex(&sha256(&bytes)) != *digest {
            return Err(format!("{path} is not the reviewed file"));
        }
    }
    Ok(())
}

pub(crate) fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{PackFinderError, PackSource};
    use std::collections::BTreeMap;

    struct Packs {
        kind: PackType,
        refuse: bool,
        added: Vec<PackRegistration>,
    }

    impl Packs {
        fn new(kind: PackType) -> Self {
            Self {
                kind,
                refuse: false,
                added: Vec::new(),
            }
        }
    }

    impl PackFinders for Packs {
        fn pack_type(&self) -> PackType {
            self.kind
        }

        fn add_pack_finders(&mut self, pack: PackRegistration) -> Result<(), PackFinderError> {
            if self.refuse {
                return Err(PackFinderError::Duplicate);
            }
            self.added.push(pack);
            Ok(())
        }
    }

    #[test]
    fn a_checked_package_is_one_required_data_pack_at_the_bottom() {
        let mut packs = Packs::new(PackType::ServerData);
        offer_checked(|| Ok(()), &mut packs);
        let [pack] = &packs.added[..] else {
            panic!("{} packs", packs.added.len());
        };
        assert_eq!(pack.location.to_string(), LOCATION);
        assert_eq!(pack.pack_type, PackType::ServerData);
        assert_eq!(pack.position, PackPosition::Bottom);
        assert_eq!(pack.source, PackSource::BuiltIn);
        assert!(pack.always_active);
        assert!(!pack.hidden);
    }

    #[test]
    fn a_failed_check_a_refusal_and_resource_packs_offer_nothing() {
        let mut packs = Packs::new(PackType::ServerData);
        offer_checked(|| Err("changed".into()), &mut packs);
        assert!(packs.added.is_empty());
        packs.refuse = true;
        offer_checked(|| Ok(()), &mut packs);
        assert!(packs.added.is_empty());
        let mut packs = Packs::new(PackType::ClientResources);
        offer_checked(
            || panic!("the files are not read for resource packs"),
            &mut packs,
        );
        assert!(packs.added.is_empty());
    }

    /// Outside a registration with the package installed there is nothing to offer.
    #[test]
    fn no_package_is_the_default() {
        use mod_api::__private::game::RegistrationContextNew;
        assert!(installed(&RegistrationContext::new()).is_none());
    }

    #[test]
    fn the_list_is_the_42_files_and_the_pack_metadata() {
        assert!(FILES.is_sorted_by(|a, b| a.0 < b.0));
        assert_eq!(FILES.last().map(|row| row.0), Some("pack.mcmeta"));
        let count = |namespace: &str| {
            let folder = format!("data/{namespace}/weapon_attributes/");
            FILES
                .iter()
                .filter(|(path, _)| path.starts_with(&folder) && path.ends_with(".json"))
                .count()
        };
        assert_eq!(
            ["bettercombat", "farmersdelight", "minecraft"].map(count),
            [33, 1, 8]
        );
        assert_eq!(FILES.len(), 43);
        assert_eq!(FOLDER, format!("assets/{PACKAGE}/data_pack/"));
        assert_eq!(format!("{LOCATION}/"), format!("{PACKAGE}:{FOLDER}"));
    }

    #[test]
    fn only_the_exact_files_pass() {
        let digest = hex(&sha256(b"{}"));
        let expected = [
            ("data/a/x.json", digest.as_str()),
            ("pack.mcmeta", digest.as_str()),
        ];
        let full = |path: &str| format!("{FOLDER}{path}");
        let good = BTreeMap::from([
            (full("data/a/x.json"), b"{}".to_vec()),
            (full("pack.mcmeta"), b"{}".to_vec()),
        ]);
        let run = |files: &BTreeMap<String, Vec<u8>>| {
            check(&expected, files.keys().map(String::as_str), |name| {
                files.get(name).cloned().ok_or_else(|| "absent".to_owned())
            })
        };
        assert_eq!(run(&good), Ok(()));

        let mut changed = good.clone();
        changed.insert(full("data/a/x.json"), b"[]".to_vec());
        assert!(run(&changed).is_err());
        let mut missing = good.clone();
        missing.remove(&full("pack.mcmeta"));
        assert!(run(&missing).is_err());
        for extra in [full("data/a/y.json"), "data/minecraft/recipe/x.json".into()] {
            let mut more = good.clone();
            more.insert(extra, b"{}".to_vec());
            assert!(run(&more).is_err());
        }
        let unreadable = check(&expected, good.keys().map(String::as_str), |_| {
            Err("gone".to_owned())
        });
        assert_eq!(unreadable, Err("data/a/x.json: gone".to_owned()));
    }
}
