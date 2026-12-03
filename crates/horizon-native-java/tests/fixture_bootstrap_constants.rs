//! Constants the game and the loaders answer before any mod runs, checked against a Java 25
//! oracle over the real Minecraft 26.3 server, NeoForge 26.3.0.101 and Fabric Loader 0.20.1.
//!
//! Every expected value in `fixtures/bootstrap_constants/java25.txt` was captured by running
//! `demo/Probe.java` on Temurin 25.0.5+8 against those jars; `fixtures/bootstrap_constants/README.md`
//! has the command, the jars' digests and what the rows do not cover. Each row must be the
//! interpreter's exact answer with no counted call.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = include_str!("fixtures/bootstrap_constants/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/bootstrap_constants/java25.txt");

/// Compile-only stand-ins for the classes the probe names. None is packed: every member of
/// them reaches the interpreter's host.
const STUBS: [(&str, &str); 6] = [
    (
        "net/minecraft/world/level/material/MapColor.java",
        include_str!(
            "fixtures/bootstrap_constants/stubs/net/minecraft/world/level/material/MapColor.java"
        ),
    ),
    (
        "net/minecraft/core/BlockPos.java",
        include_str!("fixtures/bootstrap_constants/stubs/net/minecraft/core/BlockPos.java"),
    ),
    (
        "com/mojang/serialization/Codec.java",
        include_str!("fixtures/bootstrap_constants/stubs/com/mojang/serialization/Codec.java"),
    ),
    (
        "net/neoforged/neoforge/server/permission/nodes/PermissionType.java",
        include_str!(
            "fixtures/bootstrap_constants/stubs/net/neoforged/neoforge/server/permission/nodes/PermissionType.java"
        ),
    ),
    (
        "net/neoforged/neoforge/server/permission/nodes/PermissionTypes.java",
        include_str!(
            "fixtures/bootstrap_constants/stubs/net/neoforged/neoforge/server/permission/nodes/PermissionTypes.java"
        ),
    ),
    (
        "net/fabricmc/loader/api/FabricLoader.java",
        include_str!(
            "fixtures/bootstrap_constants/stubs/net/fabricmc/loader/api/FabricLoader.java"
        ),
    ),
];

#[test]
fn bootstrap_constants_match_java25() {
    let mut sources = vec![("demo/Probe.java", PROBE)];
    sources.extend(STUBS);
    let fixture = Fixture::build("bootstrap-constants", &sources);
    let oracle: Vec<(&str, &str)> = JAVA25
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.split_once('=').expect("an oracle row is name=value"))
        .collect();
    assert_eq!(oracle.len(), 11, "every probe has a row");
    let mut failures = Vec::new();
    for &(method, expected) in &oracle {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let actual = fixture.text_on(&mut host, method);
        let unknown = host.unknown_host_calls();
        if actual != expected || !unknown.is_empty() {
            failures.push(format!(
                "{method}: expected {expected:?}, got {actual:?}, counted {unknown:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} rows differ:\n{}",
        failures.len(),
        oracle.len(),
        failures.join("\n")
    );
}
