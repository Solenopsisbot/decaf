//! Differential probes with the published H3 surfaces and the original mod jars.
//! Set DECAF_BRIDGE_CORPUS to the directory layout in docs/hotspot/bridge.md.

use horizon_native_java::{
    BootstrapUnit, ExecutionBudget, NativeJar, StdHost, neoforge_lifecycle::LoadingStage,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Corpus {
    dir: PathBuf,
}

impl Corpus {
    fn load() -> Option<Self> {
        let Some(dir) = std::env::var_os("DECAF_BRIDGE_CORPUS") else {
            eprintln!("DECAF_BRIDGE_CORPUS is unset; external H3 fixture skipped");
            return None;
        };
        Some(Self { dir: dir.into() })
    }

    fn hotspot(&self, jar: &Path, side: &str, stages: &str) -> Value {
        let surface = self.dir.join("h3").join(side);
        let mut libs: Vec<_> = std::fs::read_dir(self.dir.join("libs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "jar"))
            .collect();
        libs.sort();
        let classpath = std::env::join_paths(
            [self.dir.join("runtime-classes"), surface.join("shims.jar")]
                .into_iter()
                .chain(libs),
        )
        .unwrap();
        let hotspot = std::env::var_os("DECAF_BRIDGE_RELEASE")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_decaf-hotspot").into());
        report(
            Command::new(hotspot)
                .args(["run", "--kind", stages, "--facts"])
                .arg(surface.join("facts.txt"))
                .arg("--cp")
                .arg(classpath)
                .arg(jar),
        )
    }
}

fn report(command: &mut Command) -> Value {
    let output = command.output().unwrap();
    let json: Value = output
        .stdout
        .split(|&b| b == b'\n')
        .rev()
        .find_map(|line| serde_json::from_slice(line).ok())
        .unwrap_or_else(|| panic!("{command:?}: {}", String::from_utf8_lossy(&output.stderr)));
    assert!(output.status.success(), "{command:?}: {json}");
    assert_eq!(json["status"], "ok", "{json}");
    json
}

fn interpreter_entrypoints(path: &Path, stages: &[&str]) -> (NativeJar, StdHost, usize) {
    // The decoded interpreter frames need the same native stack as the CLI worker.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let jar = NativeJar::from_path(path).unwrap();
                let mut host = jar
                    .try_seed_host(StdHost::with_counted_history().with_environment_type("SERVER"))
                    .unwrap();
                let failures = horizon_native_java::run_bootstrap_injectors(
                    &mut [BootstrapUnit {
                        runner: &jar,
                        host: &mut host,
                        sources: vec![&jar],
                    }],
                    &ExecutionBudget::UNBOUNDED,
                );
                assert!(failures.is_empty(), "{failures:?}");
                let mut ran = 0;
                for &stage in stages {
                    for entry in jar.discover_entrypoints_on(stage, "SERVER") {
                        assert!(
                            entry.adapter.is_none(),
                            "{}: {:?}",
                            entry.class,
                            entry.adapter
                        );
                        jar.execute(&entry.class, entry.method.as_deref(), stage, &mut host)
                            .unwrap();
                        ran += 1;
                    }
                }
                (jar, host, ran)
            })
            .unwrap()
            .join()
            .unwrap()
    })
}

fn listeners(jar: &NativeJar, host: &StdHost) -> Value {
    let listeners = host.game_listeners(jar, true);
    let mut events = BTreeMap::new();
    for listener in listeners.listeners {
        *events.entry(listener.event.name()).or_insert(0) += 1;
    }
    json!({"events": events, "unsupported": listeners.unsupported})
}

#[test]
fn runes_matches_all_interpreter_registrations_in_order() {
    let Some(corpus) = Corpus::load() else { return };
    let path = corpus.dir.join("jars/runes-fabric-1.3.2+26.3.jar");
    let hotspot = corpus.hotspot(&path, "fabric", "fabric");
    let (_, oracle, _) = interpreter_entrypoints(&path, &["main", "server"]);
    // The driver reports registrations with the interpreter's own fact function.
    let rows = horizon_native_java::verdict::registration_facts(&oracle);
    assert_eq!(rows.len(), 17, "{rows:?}");
    assert_eq!(hotspot["registrations"], json!(rows), "{hotspot}");
    assert_eq!(hotspot["verdict"], "ran-partial", "{hotspot}");
    assert_eq!(hotspot["bridge_refusals"], json!([]), "{hotspot}");
}

#[test]
fn collective_matches_the_interpreters_fabric_entrypoint_listeners() {
    let Some(corpus) = Corpus::load() else { return };
    let path = corpus.dir.join("jars/collective-26.3.0-8.88.jar");
    let hotspot = corpus.hotspot(&path, "fabric", "fabric");
    assert_eq!(hotspot["failed"], json!([]), "{hotspot}");
    assert_eq!(hotspot["bridge_refusals"], json!([]), "{hotspot}");

    // The standalone interpreter CLI also injects FML subscribers in this
    // universal jar. Compare on both runtimes at the end of the Fabric stages.
    let (jar, host, ran) = interpreter_entrypoints(&path, &["main", "server"]);
    assert_eq!(
        hotspot["verdict"],
        horizon_native_java::verdict::verdict(ran, 0, host.unknown_host_call_count())
    );
    assert!(host.registrations().is_empty());
    assert_eq!(hotspot["registrations"], json!([]), "{hotspot}");

    let expected = listeners(&jar, &host);
    assert_eq!(expected["events"]["level_tick_start"], 1);
    assert_eq!(hotspot["game_listeners"], expected, "{hotspot}");
}

#[test]
fn natures_compass_matches_interpreter_subscribers_and_counts() {
    let Some(corpus) = Corpus::load() else { return };
    let path = corpus
        .dir
        .join("jars/NaturesCompass-26.3-3.3.1-neoforge.jar");
    let hotspot = corpus.hotspot(&path, "neoforge", "neoforge");
    assert_eq!(hotspot["failed"], json!([]), "{hotspot}");
    let (jar, mut host, ran) = interpreter_entrypoints(&path, &["neoforge"]);
    let budget = ExecutionBudget::UNBOUNDED;
    assert!(
        jar.inject_event_subscribers(&mut host, &budget, &[])
            .is_empty()
    );
    for stage in LoadingStage::ALL {
        assert!(jar.run_loading_stage(stage, &mut host, &budget).is_empty());
        assert!(jar.run_deferred_work(&mut host, &budget).is_empty());
    }
    assert_eq!(
        hotspot["verdict"],
        horizon_native_java::verdict::verdict(ran, 0, host.unknown_host_call_count())
    );
    assert!(host.registrations().is_empty());
    assert_eq!(hotspot["registrations"], json!([]), "{hotspot}");
    assert_eq!(
        hotspot["game_listeners"],
        listeners(&jar, &host),
        "{hotspot}"
    );
    // The driver does not inject `@EventBusSubscriber` classes yet (H5b's phase).
    // The interpreter counts that injection; every other count is the same.
    let counted = host.unknown_host_calls();
    for (site, count) in hotspot["unknown_host_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            (
                pair[0].as_str().unwrap().to_owned(),
                pair[1].as_u64().unwrap() as usize,
            )
        })
    {
        assert_eq!(
            counted.iter().find(|(s, _)| *s == site).map(|(_, c)| *c),
            Some(count),
            "HotSpot counted {site} differently from the interpreter"
        );
    }
    let injection_only: Vec<_> = counted
        .iter()
        .filter(|(site, _)| {
            !hotspot["unknown_host_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|pair| pair[0] == json!(site))
        })
        .collect();
    assert!(
        injection_only
            .iter()
            .all(|(site, _)| site.contains("AutomaticEventSubscriber#inject")),
        "counts the driver should have made: {injection_only:?}"
    );
    assert_eq!(hotspot["bridge_refusals"], json!([]), "{hotspot}");
}
