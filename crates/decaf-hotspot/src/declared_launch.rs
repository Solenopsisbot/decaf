//! w1220 P5 stage 1.1: the declared Fabric launch is the default for a configured launch.
//!
//! The honesty reference for a Fabric run is Fabric Loader 0.20.1 and Minecraft 26.3 under the
//! same conditions as Decaf's embedded JVM (docs/hotspot/README.md, "Declared launch"). A
//! declared launch pins those conditions, records them in the report
//! (`fabric_declared_launch`) and in the rewrite cache key, and asserts them before the real
//! Fabric Loader selects any mod and again around opening (Mixin selection). A launch whose
//! inputs do not match refuses; it never runs undeclared instead.
//!
//! What it pins and checks:
//!
//! - the temporary directory: `-Djava.io.tmpdir=/tmp` first among the JVM options, `TMPDIR`
//!   unset, no `io.netty.tmpdir` / `io.netty.native.workdir` (the files lane's
//!   `--fabric-tmpdir /tmp`, now on by default; `NettyTemp.verify` still checks the directory's
//!   identity);
//! - the processor count: `-XX:ActiveProcessorCount=<n>` unless the options already name one,
//!   with `n` the processors this process may use, and `Runtime.availableProcessors()` must
//!   answer exactly that;
//! - the heap: `Runtime.maxMemory()` as the JVM reports it (the effective limit, which can
//!   differ from `-Xmx`), and every JVM option but `-Xlog:` (diagnostic output only);
//! - the JDK build, OS, encodings, separators and the launch environment variables the JVM reads
//!   options from, each absent variable or property recorded as JSON null.
//!
//! `user.dir` and `user.home` are recorded but not keyed: a mod reads `user.dir` as
//! `/horizon/game` (`SystemProperties.STOCK_FIXED`), and the rewrite cache lives under
//! `user.home`, which the measurement harness varies between its cold and warm runs on purpose.
//! `java.home` is recorded and not keyed either: the runtime version properties name the build.
//!
//! `run --kind fabric` and the full sequence `preLaunch,main,server` are both configured server
//! launches ([`server_launch`]): the second also runs the `preLaunch` stage of the same launch.
//!
//! A configured launch that cannot be declared (not Linux, a `TMPDIR` the launch inherits, no
//! real JVM, a stage probe) runs as before and says why in the report. `--fabric-undeclared`
//! asks for that explicitly; `--fabric-tmpdir /tmp` asks for the declared launch and is an error
//! where it cannot be had.
//!
//! A client is declared only by an explicit `--fabric-tmpdir /tmp` on `run --kind fabric-client`
//! with a client profile ([`client_ineligible`]), never by default. Its reference is a real Fabric
//! client on this JVM with exactly the recorded options and environment, not the vanilla
//! launcher's command line. It also records [`NETTY_INPUTS`] and refuses `JDK_JAVA_OPTIONS`
//! ([`check_client`]). Two answers of a declared server stay off: `Runtime.maxMemory()` still
//! counts, and the Mixin-hook set stays unknown (`fabric_config.rs`, `cache_key`).

use jni::JNIEnv;
use jni::objects::{JObjectArray, JString};
use serde_json::{Map, Value, json};
use std::sync::OnceLock;

pub(crate) const TMPDIR_OPTION: &str = "-Djava.io.tmpdir=/tmp";
const PROCESSORS: &str = "-XX:ActiveProcessorCount=";

/// Inputs the report carries and the cache key leaves out (module docs).
const REPORT_ONLY: [&str; 3] = [
    "property:user.dir",
    "property:user.home",
    "property:java.home",
];

/// What a declared client records besides the server's inputs: the launch properties that choose
/// the class of Netty's queue (`DeclaredLaunch.NETTY_PROPERTIES`).
const NETTY_INPUTS: [&str; 4] = [
    "property:sun.misc.unsafe.memory.access",
    "property:io.netty.noUnsafe",
    "property:io.netty.tryUnsafe",
    "property:org.jboss.netty.tryUnsafe",
];

/// The JVM options of this process's declared launch, as [`declare_options`] left them.
static OPTIONS: OnceLock<Vec<String>> = OnceLock::new();

/// The reference launcher reads JDK_JAVA_OPTIONS even when JNI does not. A game
/// path or bundler override also makes the reviewed class path inapplicable.
pub(crate) fn reference_search_path() -> bool {
    std::env::var_os("JDK_JAVA_OPTIONS").is_none()
        && options().iter().all(|s| search_option(s))
        && ["JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"]
            .iter()
            .all(|key| match std::env::var(key) {
                Ok(flags) => search_option(&flags.replace(['\'', '"'], "")),
                Err(std::env::VarError::NotPresent) => true,
                Err(_) => false,
            })
}

fn search_option(s: &str) -> bool {
    ![
        "-Dfabric.",
        "-DbundlerRepoDir",
        "-DbundlerMainClass",
        "-Djava.system.class.loader",
        "-Xbootclasspath",
        "--patch-module",
        "-javaagent:",
        "-agentpath:",
        "-agentlib:",
    ]
    .iter()
    .any(|flag| s.contains(flag))
}

/// The kinds that run a whole dedicated server launch: `fabric` (the `main` and `server` stages,
/// as measured since H7) and the same launch with its `preLaunch` stage. Which stages run changes
/// no declared input, so both have the same reference. Any other list of stages is a probe.
pub(crate) fn server_launch(kind: &str) -> bool {
    matches!(kind, "fabric" | "preLaunch,main,server")
}

/// Why a configured Fabric launch with these inputs cannot be declared, or `None`.
pub(crate) fn ineligible(
    linux: bool,
    cmd: &str,
    kind: &str,
    use_server_arguments: bool,
    resolve_only: bool,
    tmpdir_inherited: bool,
) -> Option<&'static str> {
    if !linux {
        Some("not Linux")
    } else if cmd != "run" || !server_launch(kind) || !use_server_arguments {
        Some("not a run --kind fabric server launch")
    } else if resolve_only {
        Some("DECAF_RESOLVE_ONLY: no JVM")
    } else if tmpdir_inherited {
        Some("TMPDIR is set")
    } else {
        None
    }
}

/// Why an explicit `--fabric-tmpdir /tmp` cannot declare this client launch, or `None`. Asked only
/// for that flag: a client without it is never declared.
pub(crate) fn client_ineligible(
    linux: bool,
    cmd: &str,
    kind: &str,
    production_client: bool,
    resolve_only: bool,
    tmpdir_inherited: bool,
) -> Option<&'static str> {
    if !linux {
        Some("not Linux")
    } else if cmd != "run" || kind != "fabric-client" {
        Some("not a run --kind fabric-client launch")
    } else if !production_client {
        Some("no --fabric-production-client or --fabric-play-client")
    } else if resolve_only {
        Some("DECAF_RESOLVE_ONLY: no JVM")
    } else if tmpdir_inherited {
        Some("TMPDIR is set")
    } else {
        None
    }
}

/// Pin the declared inputs among `options` and remember them for the report: the temporary
/// directory first (a later option that overrides it makes the launch refuse), and the
/// processor count when no option names one already.
pub(crate) fn declare_options(options: &mut Vec<String>) {
    pin(
        options,
        std::thread::available_parallelism().map_or(1, usize::from),
    );
    let _ = OPTIONS.set(options.clone());
}

/// [`declare_options`] with the processor count given.
fn pin(options: &mut Vec<String>, processors: usize) {
    options.insert(0, TMPDIR_OPTION.into());
    if !options.iter().any(|option| option.starts_with(PROCESSORS)) {
        options.push(format!("{PROCESSORS}{processors}"));
    }
}

/// The processor count the options pin: the last `-XX:ActiveProcessorCount=` wins, as in
/// HotSpot's own option parsing.
fn pinned_processors(options: &[String]) -> Option<u64> {
    options
        .iter()
        .rev()
        .find_map(|option| option.strip_prefix(PROCESSORS)?.parse().ok())
}

/// The keyed JVM options: every one but `-Xlog:` (where diagnostics go, which changes no answer).
fn keyed_options(options: &[String]) -> Vec<&str> {
    options
        .iter()
        .map(String::as_str)
        .filter(|option| !option.starts_with("-Xlog:"))
        .collect()
}

/// `DeclaredLaunch.snapshot()` from the running JVM, or a client's `clientSnapshot()`, as a JSON
/// object of name to string or null.
pub(crate) fn snapshot(env: &mut JNIEnv, client: bool) -> Result<Value, String> {
    let method = if client { "clientSnapshot" } else { "snapshot" };
    let array = env
        .call_static_method(
            "decaf/rt/sandbox/DeclaredLaunch",
            method,
            "()[Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let array = JObjectArray::from(array);
    let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
    let mut read = Vec::with_capacity(length as usize);
    for i in 0..length {
        let element = env
            .get_object_array_element(&array, i)
            .map_err(|e| e.to_string())?;
        read.push(if element.is_null() {
            None
        } else {
            let text: String = env
                .get_string(&JString::from(element))
                .map_err(|e| e.to_string())?
                .into();
            Some(text)
        });
    }
    pairs(read)
}

fn pairs(read: Vec<Option<String>>) -> Result<Value, String> {
    if !read.len().is_multiple_of(2) {
        return Err("declared launch: an odd snapshot".into());
    }
    let mut inputs = Map::new();
    for pair in read.chunks(2) {
        let name = pair[0].clone().ok_or("declared launch: an unnamed input")?;
        inputs.insert(name, pair[1].clone().map_or(Value::Null, Value::String));
    }
    Ok(Value::Object(inputs))
}

/// What a declared launch requires of `inputs` with `options`: the first unmet requirement.
pub(crate) fn check(inputs: &Value, options: &[String]) -> Result<(), String> {
    let text = |name: &str| inputs.get(name).and_then(Value::as_str);
    let absent = |name: &str| inputs.get(name).is_some_and(Value::is_null);
    let unmet = if text("property:os.name") != Some("Linux") {
        "os.name"
    } else if text("property:java.io.tmpdir") != Some("/tmp") {
        "java.io.tmpdir"
    } else if !absent("property:io.netty.tmpdir") {
        "io.netty.tmpdir"
    } else if !absent("property:io.netty.native.workdir") {
        "io.netty.native.workdir"
    } else if !absent("env:TMPDIR") {
        "TMPDIR"
    } else if !text("runtime:maxMemory")
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|bytes| bytes > 0)
    {
        "Runtime.maxMemory"
    } else if pinned_processors(options).is_none()
        || text("runtime:availableProcessors").and_then(|v| v.parse::<u64>().ok())
            != pinned_processors(options)
    {
        "Runtime.availableProcessors"
    } else {
        return Ok(());
    };
    Err(format!(
        "refused: declared launch (--fabric-tmpdir /tmp) input {unmet} differs"
    ))
}

/// What a declared client requires besides [`check`]: every Netty input recorded, and no
/// `JDK_JAVA_OPTIONS`. The `java` launcher of the reference reads that variable, and a JVM created
/// through JNI does not, so the two would run with different options.
pub(crate) fn check_client(inputs: &Value) -> Result<(), String> {
    let unmet = if !inputs
        .get("env:JDK_JAVA_OPTIONS")
        .is_some_and(Value::is_null)
    {
        "JDK_JAVA_OPTIONS"
    } else if let Some(name) = NETTY_INPUTS
        .iter()
        .find(|name| inputs.get(**name).is_none())
    {
        *name
    } else {
        return Ok(());
    };
    Err(format!(
        "refused: declared client launch (--fabric-tmpdir /tmp) input {unmet} differs"
    ))
}

/// The JVM options [`declare_options`] recorded, or none for a launch that was not declared.
pub(crate) fn options() -> &'static [String] {
    OPTIONS.get().map_or(&[][..], Vec::as_slice)
}

/// The report's `fabric_declared_launch` for a declared launch whose `inputs` were recorded.
pub(crate) fn report(inputs: &Value, options: &[String]) -> Value {
    json!({"declared": true, "jvm_options": options, "inputs": inputs})
}

/// The cache key's part for a declared launch: [`report`] without the report-only inputs and
/// with the keyed options only. `None` (no inputs recorded yet) keys as such, never as a match.
pub(crate) fn keyed(inputs: Option<&Value>, options: &[String]) -> Value {
    let Some(Value::Object(inputs)) = inputs else {
        return json!({"declared": true, "inputs": "unrecorded"});
    };
    let inputs: Map<String, Value> = inputs
        .iter()
        .filter(|(name, _)| !REPORT_ONLY.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    json!({"declared": true, "jvm_options": keyed_options(options), "inputs": inputs})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(processors: &str) -> Value {
        json!({
            "property:os.name": "Linux", "property:java.io.tmpdir": "/tmp",
            "property:io.netty.tmpdir": null, "property:io.netty.native.workdir": null,
            "property:user.dir": "/work", "property:user.home": "/home/a",
            "property:java.home": "/jdk", "env:TMPDIR": null,
            "runtime:maxMemory": "536870912", "runtime:availableProcessors": processors,
        })
    }

    fn opts(extra: &[&str]) -> Vec<String> {
        let mut options: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
        pin(&mut options, 4);
        options
    }

    #[test]
    fn launcher_overrides_do_not_prove_a_reference_search_path() {
        assert!(search_option("-Xmx512m"));
        for flag in [
            "-DbundlerRepoDir=/other",
            "-Dfabric.gameJarPath=/other",
            "-javaagent:/other.jar",
            "-Djava.system.class.loader=other",
        ] {
            assert!(!search_option(flag));
        }
    }

    #[test]
    fn eligibility_names_its_reason() {
        assert_eq!(ineligible(true, "run", "fabric", true, false, false), None);
        assert!(ineligible(false, "run", "fabric", true, false, false).is_some());
        assert!(ineligible(true, "ticks", "fabric", true, false, false).is_some());
        // The whole server sequence is the same launch as `fabric`, held to the same inputs.
        let full = "preLaunch,main,server";
        assert_eq!(ineligible(true, "run", full, true, false, false), None);
        assert!(ineligible(true, "ticks", full, true, false, false).is_some());
        assert!(ineligible(true, "run", full, false, false, false).is_some());
        assert!(ineligible(true, "run", full, true, true, false).is_some());
        assert_eq!(
            ineligible(true, "run", full, true, false, true),
            Some("TMPDIR is set")
        );
        // A list that leaves a stage out, repeats one or reorders them is a probe.
        for probe in [
            "preLaunch",
            "main",
            "server",
            "main,server",
            "preLaunch,main",
            "preLaunch,server",
            "main,preLaunch,server",
            "preLaunch,main,server,server",
            "preLaunch,main,client",
        ] {
            assert!(
                ineligible(true, "run", probe, true, false, false).is_some(),
                "{probe}"
            );
        }
        assert!(ineligible(true, "run", "fabric", false, false, false).is_some());
        assert!(ineligible(true, "run", "fabric", true, true, false).is_some());
        assert_eq!(
            ineligible(true, "run", "fabric", true, false, true),
            Some("TMPDIR is set")
        );
    }

    #[test]
    fn a_client_is_eligible_only_as_a_real_profiled_run() {
        let ask = client_ineligible;
        assert_eq!(ask(true, "run", "fabric-client", true, false, false), None);
        for refused in [
            ask(false, "run", "fabric-client", true, false, false),
            ask(true, "ticks", "fabric-client", true, false, false),
            ask(true, "run", "fabric", true, false, false),
            ask(true, "run", "main-client", true, false, false),
            ask(true, "run", "fabric-client", false, false, false),
            ask(true, "run", "fabric-client", true, true, false),
            ask(true, "run", "fabric-client", true, false, true),
        ] {
            assert!(refused.is_some());
        }
        // The rule that declares by default never takes a client.
        for server_arguments in [false, true] {
            assert!(
                ineligible(true, "run", "fabric-client", server_arguments, false, false).is_some()
            );
        }
    }

    #[test]
    fn a_client_records_nettys_inputs_and_refuses_launcher_only_options() {
        let mut client = inputs("4");
        client["env:JDK_JAVA_OPTIONS"] = Value::Null;
        assert!(check_client(&client).is_err(), "a server's snapshot");
        for name in NETTY_INPUTS {
            client[name] = Value::Null;
        }
        assert_eq!(check_client(&client), Ok(()));
        let options = opts(&[]);
        let base = keyed(Some(&client), &options);
        for name in NETTY_INPUTS {
            let mut changed = client.clone();
            changed[name] = json!("true");
            assert_eq!(
                check_client(&changed),
                Ok(()),
                "{name} is recorded, not fixed"
            );
            assert_ne!(keyed(Some(&changed), &options), base, "{name}");
            changed.as_object_mut().unwrap().remove(name);
            assert!(check_client(&changed).is_err(), "{name}");
        }
        for value in ["", "-Dio.netty.noUnsafe=true"] {
            client["env:JDK_JAVA_OPTIONS"] = json!(value);
            assert!(check_client(&client).is_err(), "{value:?}");
        }
    }

    /// Revert proof per requirement: each mismatch refuses on its own.
    #[test]
    fn every_declared_input_is_asserted() {
        let options = opts(&["-Xmx512m"]);
        assert_eq!(check(&inputs("4"), &options), Ok(()));
        for (name, value) in [
            ("property:os.name", json!("Other")),
            ("property:java.io.tmpdir", json!("/tmp/../tmp")),
            ("property:io.netty.tmpdir", json!("")),
            ("property:io.netty.native.workdir", json!("config")),
            ("env:TMPDIR", json!("")),
            ("runtime:maxMemory", json!("0")),
            ("runtime:availableProcessors", json!("3")),
        ] {
            let mut changed = inputs("4");
            changed[name] = value;
            let refusal = check(&changed, &options).unwrap_err();
            assert!(refusal.contains("--fabric-tmpdir"), "{name}: {refusal}");
        }
        assert!(
            check(&inputs("4"), &["-Xmx512m".to_string()]).is_err(),
            "no pinned processor count"
        );
    }

    #[test]
    fn an_explicit_processor_count_is_kept_and_the_last_wins() {
        let options = opts(&["-XX:ActiveProcessorCount=2", "-XX:ActiveProcessorCount=6"]);
        assert_eq!(options[0], TMPDIR_OPTION);
        assert_eq!(
            options.iter().filter(|o| o.starts_with(PROCESSORS)).count(),
            2
        );
        assert_eq!(pinned_processors(&options), Some(6));
        assert_eq!(check(&inputs("6"), &options), Ok(()));
        assert!(check(&inputs("2"), &options).is_err());
    }

    /// The key follows every keyed input and option, and ignores the report-only ones and
    /// `-Xlog:` (the harness adds it on cold runs only).
    #[test]
    fn the_key_follows_keyed_inputs_only() {
        let options = opts(&["-Xmx512m"]);
        let base = keyed(Some(&inputs("4")), &options);
        let mut home = inputs("4");
        home["property:user.home"] = json!("/home/b");
        home["property:user.dir"] = json!("/elsewhere");
        assert_eq!(keyed(Some(&home), &options), base);
        let logged = opts(&["-Xmx512m", "-Xlog:exceptions=info:file=t.log"]);
        assert_eq!(keyed(Some(&inputs("4")), &logged), base);
        let mut heap = inputs("4");
        heap["runtime:maxMemory"] = json!("1073741824");
        assert_ne!(keyed(Some(&heap), &options), base);
        assert_ne!(keyed(Some(&inputs("4")), &opts(&["-Xmx1g"])), base);
        assert_ne!(keyed(None, &options), base);
    }

    #[test]
    fn absence_and_the_empty_string_stay_distinct() {
        let read = pairs(vec![
            Some("env:TMPDIR".into()),
            None,
            Some("env:_JAVA_OPTIONS".into()),
            Some(String::new()),
        ])
        .unwrap();
        assert_eq!(read, json!({"env:TMPDIR": null, "env:_JAVA_OPTIONS": ""}));
        assert!(pairs(vec![None, None]).is_err());
        assert!(pairs(vec![Some("x".into())]).is_err());
    }
}
