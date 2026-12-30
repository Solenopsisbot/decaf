//! What the real launch itself makes in the game folder (docs/hotspot/sandbox.md, "What the
//! launch makes itself").
//!
//! The file model holds what the launch was given and what mod code writes, and answers
//! "absent" for everything else. The launcher, Fabric Loader, log4j and the game make files too,
//! which Decaf does not run or does not put in the model. Those names are marked unknown, so a
//! call about one counts. A name is the first segment under the game folder. A mark covers
//! everything below it.

/// Made, or possibly made, before the first entrypoint, on every side.
const BEFORE_MOD_CODE: &[&str] = &[
    // log4j opens `logs/latest.log` while Fabric Loader starts, and rolls older ones there.
    "logs",
    // The bundled server jar unpacks itself here before Fabric Loader runs; a client launcher
    // whose game folder is its own folder keeps its downloads under the same names.
    "libraries",
    "versions",
    // Any crash or profiler call can write here at any time.
    "crash-reports",
    "debug",
    // Mixin's class export, when a property turns it on.
    ".mixin.out",
];

/// Fabric's server launch jar writes its settings file when it has none.
const SERVER_BEFORE_MOD_CODE: &[&str] = &["fabric-server-launcher.properties"];

/// A client writes these from inside `Minecraft`'s constructor or later. The client entrypoints
/// run within the constructor and no reference run shows where each of these falls, so all are
/// unknown from the start.
const CLIENT: &[&str] = &[
    "assets",
    "backups",
    "command_history.txt",
    "debug-profile.json",
    "downloads",
    "hotbar.nbt",
    "options.txt",
    "profilekeys",
    "realms_persistence.json",
    "resourcepacks",
    "saves",
    "screenshots",
    "servers.dat",
    "servers.dat_old",
    "usercache.json",
];

/// A dedicated server makes these after the last `server` entrypoint: the reference trace shows
/// `server.properties` and `eula.txt` written there, and the rest follow them once the EULA is
/// accepted. They are absent while entrypoints run and unknown afterwards. `world` is the
/// default `level-name`; see [`made_after_entrypoints`].
const SERVER_AFTER_ENTRYPOINTS: &[&str] = &[
    "banned-ips.json",
    "banned-players.json",
    "eula.txt",
    "ops.json",
    "server.properties",
    "usercache.json",
    "whitelist.json",
    "world",
];

const GAME: &str = "/horizon/game";

fn at_game(names: &[&str]) -> impl Iterator<Item = String> {
    names.iter().map(|name| format!("{GAME}/{name}"))
}

/// The paths to mark before any mod code of a launch runs.
pub(crate) fn made_before_mod_code(client: bool) -> Vec<String> {
    let side = if client {
        CLIENT
    } else {
        SERVER_BEFORE_MOD_CODE
    };
    at_game(BEFORE_MOD_CODE).chain(at_game(side)).collect()
}

/// The paths to mark once the entrypoints are done. Empty on a client, whose names are all
/// marked from the start.
///
/// `properties_written` says whether the model holds `server.properties`, or lost track of it,
/// at that point: then a mod wrote it, `level-name` and the rest of the server's choices are
/// its, and the whole game folder is unknown.
pub(crate) fn made_after_entrypoints(client: bool, properties_written: bool) -> Vec<String> {
    if client {
        Vec::new()
    } else if properties_written {
        vec![GAME.to_owned()]
    } else {
        at_game(SERVER_AFTER_ENTRYPOINTS).collect()
    }
}

/// [`made_after_entrypoints`], applied to the open session. Where the root is unknown there is
/// nothing to add, and a mark on the game folder would also take the declared session files'
/// exemption from the root's mark.
pub(crate) fn mark_after_entrypoints(
    context: &mut horizon_native_java::hotspot_api::HostContext<'_, '_>,
    client: bool,
) {
    if context.file_held_or_unknown("/") {
        return;
    }
    let written = context.file_held_or_unknown(&format!("{GAME}/server.properties"));
    let paths = made_after_entrypoints(client, written);
    context.mark_made_by_game(paths.iter().map(String::as_str));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_marks_what_it_makes_when_it_makes_it() {
        let server = made_before_mod_code(false);
        let client = made_before_mod_code(true);
        for name in ["logs", "libraries", "versions", "crash-reports"] {
            let path = format!("/horizon/game/{name}");
            assert!(server.contains(&path) && client.contains(&path), "{name}");
        }
        let at = |name: &str| format!("/horizon/game/{name}");
        assert!(client.contains(&at("options.txt")) && !server.contains(&at("options.txt")));
        // Absent while a server's entrypoints run.
        assert!(!server.contains(&at("server.properties")));
        let after = made_after_entrypoints(false, false);
        for name in ["server.properties", "eula.txt", "world", "ops.json"] {
            assert!(after.contains(&at(name)), "{name}");
        }
        assert!(made_after_entrypoints(true, false).is_empty());
        assert_eq!(made_after_entrypoints(false, true), ["/horizon/game"]);
    }

    #[test]
    fn a_written_server_properties_leaves_the_game_folder_unknown() {
        use horizon_native_java::hotspot_api::HostSession;
        for (mark, anything) in [
            (None, false),
            (Some("/horizon/game/server.properties"), true),
        ] {
            let mut session =
                HostSession::new(Default::default(), Default::default(), Default::default());
            let mut context = session.enter();
            if let Some(path) = mark {
                context.mark_path_unknown(path);
            }
            mark_after_entrypoints(&mut context, false);
            let unknown = |name: &str| context.file_held_or_unknown(&format!("{GAME}/{name}"));
            assert!(unknown("world/level.dat"), "{mark:?}");
            assert_eq!(unknown("a-mods-folder/x"), anything, "{mark:?}");
        }
    }
}
