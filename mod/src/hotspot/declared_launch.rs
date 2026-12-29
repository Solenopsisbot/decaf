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
        .map_err(|_| crate::hotspot::java_error(env))?;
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
