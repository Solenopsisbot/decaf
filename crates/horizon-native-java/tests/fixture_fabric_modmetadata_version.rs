//! `ModMetadata.getVersion()` of a Fabric mod (`fabric_version.rs`): the `Version` a mod reads
//! from its own `fabric.mod.json` `version`, which Meteor Client's client entrypoint reads and
//! uses.
//!
//! `fixtures/fabric_modmetadata_version/demo/Probe.java` runs on Java 25 against the real Fabric
//! Loader 0.20.1 (`oracle/OracleMain.java` hands it `Version.parse(text)`; commands in the
//! README) and here as the running jar, whose `fabric.mod.json` carries the text and whose
//! built-in `minecraft` mod carries the second version (the seeded game version). The rows must
//! equal `java25.txt` byte for byte with nothing counted, for every text the loader parses to a
//! `SemanticVersion` and this model answers (ASCII). Every other text (the loader's
//! `StringVersion` texts, a non-ASCII one) and every call the oracle does not model stays counted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const ORACLE: &str = include_str!("fixtures/fabric_modmetadata_version/java25.txt");
const PROBE: &str = include_str!("fixtures/fabric_modmetadata_version/demo/Probe.java");

/// Compile-only stand-ins for the loader API, shared with the `SemanticVersion` fixture.
const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/loader/api/Version.java",
        include_str!("fixtures/fabric_semantic_version/stubs/net/fabricmc/loader/api/Version.java"),
    ),
    (
        "net/fabricmc/loader/api/SemanticVersion.java",
        include_str!(
            "fixtures/fabric_semantic_version/stubs/net/fabricmc/loader/api/SemanticVersion.java"
        ),
    ),
    (
        "net/fabricmc/loader/api/FabricLoader.java",
        include_str!(
            "fixtures/fabric_semantic_version/stubs/net/fabricmc/loader/api/FabricLoader.java"
        ),
    ),
    (
        "net/fabricmc/loader/api/ModContainer.java",
        include_str!(
            "fixtures/fabric_semantic_version/stubs/net/fabricmc/loader/api/ModContainer.java"
        ),
    ),
    (
        "net/fabricmc/loader/api/metadata/ModMetadata.java",
        include_str!(
            "fixtures/fabric_semantic_version/stubs/net/fabricmc/loader/api/metadata/ModMetadata.java"
        ),
    ),
];

const GET_VERSION: &str =
    "net/fabricmc/loader/api/metadata/ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version;";

/// The `text -> row` pairs of every `<kind>("text") -> row` line of the oracle.
fn rows(kind: &str) -> Vec<(String, &'static str)> {
    let prefix = format!("{kind}(\"");
    ORACLE
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix(prefix.as_str())?;
            let (text, row) = line.split_once("\") -> ")?;
            Some((text.to_owned(), row))
        })
        .collect()
}

/// The `describe(mod, game)` rows: `(mod, game, row)`.
fn describes() -> Vec<(String, String, &'static str)> {
    ORACLE
        .lines()
        .filter_map(|line| {
            let line = line.strip_prefix("describe(\"")?;
            let (texts, row) = line.split_once("\") -> ")?;
            let (text, game) = texts.split_once("\", \"")?;
            Some((text.to_owned(), game.to_owned(), row))
        })
        .collect()
}

fn semantic(row: &str) -> bool {
    row.starts_with("instanceof=true ")
}

fn build(test: &str, mod_version: &str) -> Fixture {
    let mut sources: Vec<(&str, &str)> = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    let json =
        serde_json::json!({"id": "probe-fixture", "version": mod_version, "schemaVersion": 1});
    Fixture::build_with_mod_json(test, &sources, &json.to_string())
}

fn host(game: Option<&str>) -> StdHost {
    let host = StdHost::new().with_environment_type("SERVER");
    match game {
        Some(game) => host.with_game_version(game),
        None => host,
    }
}

fn counted_get_version(host: &StdHost) -> bool {
    host.unknown_host_calls()
        .iter()
        .any(|(call, _)| call == GET_VERSION)
}

#[test]
fn the_oracle_holds_what_the_runtime_answers() {
    let singles = rows("single");
    assert!(singles.iter().filter(|(_, row)| semantic(row)).count() > 30);
    // The texts the loader turns into a `StringVersion`, the fixture's counted cases.
    for text in ["v1.0.0", "abc", "x", "1.x", "2147483648", "1.0.0-a..b"] {
        let (_, row) = singles.iter().find(|(t, _)| t == text).expect(text);
        assert!(!semantic(row), "{text}");
    }
    // The game id `2.0` is rewritten by the loader to `1.5.2-2.0`: the row the runtime does not
    // answer for a seeded game version `2.0` (it counts it).
    let (_, april_fools) = singles
        .iter()
        .find(|(t, _)| t == "1.5.2-2.0")
        .expect("1.5.2-2.0");
    assert!(
        april_fools.contains("friendly=1.5.2-2.0 ")
            && april_fools.contains("components=1,5,2 ")
            && april_fools.contains("prerelease=2.0 "),
        "{april_fools}"
    );
    // Every ASCII `SemanticVersion` text pairs with every game version.
    let pairs = describes();
    for (text, row) in singles
        .iter()
        .filter(|(t, row)| semantic(row) && !t.is_empty())
    {
        let count = pairs.iter().filter(|(t, _, _)| t == text).count();
        assert_eq!(count, 7, "{text}: {row}");
    }
}

/// Whether a seeded game version is a release id (ASCII digits and dots), the only kind Fabric
/// Loader's `McVersionLookup.normalizeVersion` leaves with the same `Version`.
fn release_id(game: &str) -> bool {
    !game.is_empty()
        && game
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
}

/// A mod's own `version`, read through `ModMetadata.getVersion()`, against a release game
/// version: friendly string, `toString`, `instanceof`, components, `compareTo` both ways,
/// `equals`, `hashCode`. The rows against a pre-release game version are the loader's answer
/// for a parsed text; the game's own version is normalized first, so the runtime counts those
/// (`a_non_release_game_version_is_counted`).
#[test]
fn a_mods_version_and_its_comparisons_are_java25s() {
    let mut answered = 0;
    let mut fixtures = std::collections::BTreeMap::new();
    for (text, game, row) in describes() {
        if !text.is_ascii() || !release_id(&game) {
            continue;
        }
        let fixture = fixtures
            .entry(text.clone())
            .or_insert_with(|| build("fabric-modmetadata-version-mod", &text));
        let mut host = fixture.jar.seed_host(host(Some(&game)));
        assert_eq!(
            fixture.text_on(&mut host, "mod"),
            row,
            "{text} against {game}"
        );
        assert!(
            host.unknown_host_calls().is_empty(),
            "{text} against {game}: {:?}",
            host.unknown_host_calls()
        );
        answered += 1;
    }
    assert!(answered > 100, "{answered}");
}

/// Fabric Loader rewrites the game's own version id before it parses it (fabric-loader 0.20.1
/// on Java 25: `1.21.1-pre1` gives `1.21.1-beta.1`, `26.3-snapshot-1` gives `26.3-alpha.1`,
/// `26.3+v260915` gives `26.3.v.260915`, and the April Fools id `2.0` gives `1.5.2-2.0`), so a
/// seeded game version that is not a release id, and `2.0`, is counted, never answered from its
/// raw text.
#[test]
fn a_non_release_game_version_is_counted() {
    let fixture = build("fabric-modmetadata-version-prerelease-game", "1.2.3");
    for game in [
        "1.21.1-pre1",
        "1.20.5-rc1",
        "26.3-snapshot-1",
        "26.3+v260915",
        "1.0.0-rc.1",
        "0.4.0-beta.1+build.5",
        "2.0",
    ] {
        let mut host = fixture.jar.seed_host(host(Some(game)));
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "mod",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        assert!(
            counted_get_version(&host),
            "{game}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// The same version alone (no game version read): every accessor of `single`.
#[test]
fn a_mods_version_alone_is_java25s() {
    let mut answered = 0;
    for (text, row) in rows("single") {
        if !semantic(row) || !text.is_ascii() {
            continue;
        }
        let fixture = build("fabric-modmetadata-version-alone", &text);
        let mut host = fixture.jar.seed_host(host(None));
        assert_eq!(fixture.text_on(&mut host, "alone"), row, "{text}");
        assert!(
            host.unknown_host_calls().is_empty(),
            "{text}: {:?}",
            host.unknown_host_calls()
        );
        answered += 1;
    }
    assert!(answered > 30, "{answered}");
}

/// What Java 25 builds a `StringVersion` for, or a `SemanticVersion` this model does not answer
/// (non-ASCII text), stays counted at `getVersion()`: no plain `String` stands in for it.
#[test]
fn the_other_texts_stay_counted() {
    let mut counted = 0;
    for (text, row) in rows("single") {
        let answered = semantic(row) && text.is_ascii();
        if answered {
            continue;
        }
        let fixture = build("fabric-modmetadata-version-counted", &text);
        for method in ["alone", "mod"] {
            let mut host = fixture.jar.seed_host(host(Some("26.3")));
            let _ = fixture.jar.invoke_method_with_args(
                "demo/Probe",
                method,
                "()Ljava/lang/String;",
                None,
                &[],
                &mut host,
            );
            assert!(
                counted_get_version(&host),
                "{text:?} {method}: {:?}",
                host.unknown_host_calls()
            );
        }
        counted += 1;
    }
    assert!(counted > 15, "{counted}");
    // The empty text is no `fabric.mod.json` the loader loads: counted as well.
    let fixture = build("fabric-modmetadata-version-empty", "");
    let mut host = fixture.jar.seed_host(host(Some("26.3")));
    let _ = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "alone",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(
        counted_get_version(&host),
        "{:?}",
        host.unknown_host_calls()
    );
}

/// A game version the loader makes a `StringVersion` of is counted even when the mod's own
/// version is answered.
#[test]
fn a_string_version_game_version_stays_counted() {
    let fixture = build("fabric-modmetadata-version-game", "1.2.3");
    for game in ["abc", "v26.3", "26.3-é"] {
        let mut host = fixture.jar.seed_host(host(Some(game)));
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "mod",
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        assert!(
            counted_get_version(&host),
            "{game}: {:?}",
            host.unknown_host_calls()
        );
    }
}

/// Calls the oracle shows but this model does not answer stay counted on an answered version:
/// `compareTo(null)` and the version's class.
#[test]
fn calls_the_model_does_not_answer_stay_counted() {
    let fixture = build("fabric-modmetadata-version-calls", "1.2.3");
    for (method, needle) in [("nullCompare", "compareTo"), ("type", "getClass")] {
        let mut host = fixture.jar.seed_host(host(None));
        let result = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        assert!(
            host.unknown_host_calls()
                .iter()
                .any(|(call, _)| call.contains(needle)),
            "{method}: {result:?} {:?}",
            host.unknown_host_calls()
        );
    }
}
