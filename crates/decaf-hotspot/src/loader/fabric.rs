//! Assemble one shared Fabric class path from Decaf's checked resolver. A selected JiJ
//! archive is both a class path entry and an entrypoint provider.
use horizon_native_java::{
    BootstrapUnit, Entrypoint, ExecutionBudget, FabricExactMod, FabricExactOrigin, Host, MethodRef,
    MixinSide, MixinSkipReason, NativeJar, StdHost, dependencies,
    run_selected_bootstrap_injectors,
};
use jni::JNIEnv;
use jni::objects::{JObject, JObjectArray, JValue};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// URLClassLoader needs real URLs for ServiceLoader and resource streams. Keep the private
/// copies alive through the last callback and never use a ZIP member name as a disk path.
///
/// lazyjars: shared (`Arc`) between the plan and every nested jar read from a copy here
/// (`NativeJar::from_bytes_on_disk`'s `keep`), so the directory is removed only once the plan
/// and every such jar (and the host, or a class, that kept one of its entries) are gone, and
/// after their files are closed: Windows cannot remove a directory with an open file in it,
/// and an embedder may drop its `Session` before the host it got back.
struct Archives(PathBuf, std::sync::atomic::AtomicBool);

impl Archives {
    #[cfg(test)]
    fn new() -> Result<Self, String> {
        let dir = Self::reserve();
        dir.create()?;
        Ok(dir)
    }

    /// Allocate the guard and pick an unused temp directory path on the caller
    /// thread without creating it on disk yet.
    fn reserve() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temp = std::env::temp_dir();
        let pid = std::process::id();
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("decaf-fabric-{pid}-{n}"));
            if !path.exists() {
                return Self(path, std::sync::atomic::AtomicBool::new(false));
            }
        }
    }

    /// Create the private archive directory on disk (after root jars have been
    /// parsed) and return its path.
    fn create(&self) -> Result<&Path, String> {
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder
            .create(&self.0)
            .map_err(|e| format!("create {}: {e}", self.0.display()))?;
        self.1.store(true, Ordering::Release);
        Ok(&self.0)
    }
}

impl Drop for Archives {
    fn drop(&mut self) {
        if *self.1.get_mut() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

pub struct Plan {
    pub paths: Vec<String>,
    pub entries: Vec<(String, Entrypoint)>,
    pub configs: Vec<Value>,
    refused_classes: Vec<String>,
    counted_classes: Vec<String>,
    /// H7: H5a's guards for classes a selected weave changes. They apply only when the real
    /// Mixin does not run (`FabricClassLoader`); with it, Mixin weaves those classes.
    weave_refused: Vec<String>,
    weave_counted: Vec<String>,
    /// H7: classes whose static state only an interpreted config plugin set. With the real
    /// Mixin the JVM reruns the plugins, but a load stays counted unless Mixin gave the plugins
    /// of its jar exactly Fabric's calls (`Weaving.pluginExact`): a mixin left to H5a is never
    /// offered to its plugin's `shouldApplyMixin` (Collective's `DuskConfig` classes).
    plugin_counted: Vec<String>,
    /// H7: `decaf.rt.mixin.Weaving.open`'s config rows (`crate::mixin::config_rows`).
    mixin_rows: Vec<String>,
    side: &'static str,
    query_entries: Vec<String>,
    pub slots: Vec<i32>,
    pub nested_entrypoints: bool,
    pub bootstrap_failures: Vec<String>,
    pub entry_failures: BTreeMap<usize, String>,
    /// Resolve's steps, timed (`timing.resolve_steps` in the report).
    pub steps: crate::scale::Steps,
    /// Linked classes resolve left dormant (`StdHost::make_linked_classes_dormant`).
    pub dormant: usize,
    _archives: std::sync::Arc<Archives>,
}

impl Plan {
    /// Re-allocate all owned buffers of this plan onto the current thread's
    /// allocator arena so it does not pin pages in the ephemeral resolve arena.
    fn rehome(self) -> Self {
        Self {
            paths: self.paths.to_vec(),
            entries: self
                .entries
                .iter()
                .map(|(k, e)| (k.clone(), e.clone()))
                .collect(),
            configs: self.configs.to_vec(),
            refused_classes: self.refused_classes.to_vec(),
            counted_classes: self.counted_classes.to_vec(),
            weave_refused: self.weave_refused.to_vec(),
            weave_counted: self.weave_counted.to_vec(),
            plugin_counted: self.plugin_counted.to_vec(),
            mixin_rows: self.mixin_rows.to_vec(),
            side: self.side,
            query_entries: self.query_entries.to_vec(),
            slots: self.slots.clone(),
            nested_entrypoints: self.nested_entrypoints,
            bootstrap_failures: self.bootstrap_failures.to_vec(),
            entry_failures: self
                .entry_failures
                .iter()
                .map(|(k, v)| (*k, v.clone()))
                .collect(),
            steps: self.steps.rehome(),
            dormant: self.dormant,
            _archives: self._archives,
        }
    }

    /// Everything resolve decided, for comparing two builds (`DECAF_RESOLVE_ONLY`): the class
    /// path, entrypoints and slots, the five guard lists, the Mixin rows and both failure
    /// lists. Identical JSON means the JVM is handed the identical launch.
    pub fn decisions_json(&self) -> Value {
        json!({
            "paths": self.paths.len(),
            "entries": self.entries.iter().map(|(k, e)| format!("{k} {} {:?} {:?}", e.class, e.method, e.adapter)).collect::<Vec<_>>(),
            "slots": self.slots,
            "configs": self.configs,
            "refused_classes": self.refused_classes,
            "counted_classes": self.counted_classes,
            "weave_refused": self.weave_refused,
            "weave_counted": self.weave_counted,
            "plugin_counted": self.plugin_counted,
            "mixin_rows": self.mixin_rows,
            "query_entries": self.query_entries,
            "nested_entrypoints": self.nested_entrypoints,
            "bootstrap_failures": self.bootstrap_failures,
            "entry_failures": self.entry_failures,
        })
    }

    /// Open the mod loader in the JVM. H7: this also registers the weaver's counted-call
    /// native first, and afterwards adds a failed Mixin open or config selection to
    /// [`Plan::bootstrap_failures`], so every launcher that opens a plan stops before the
    /// entrypoints the same way (docs/hotspot/mixin.md, "For launchers").
    pub fn open(&mut self, env: &mut JNIEnv, facts: &JObject) -> Result<(), String> {
        crate::mixin::register(env)?;
        let jars = crate::jstrings(env, &self.paths)?;
        let refused = crate::jstrings(env, &self.refused_classes)?;
        let counted = crate::jstrings(env, &self.counted_classes)?;
        let weave_refused = crate::jstrings(env, &self.weave_refused)?;
        let weave_counted = crate::jstrings(env, &self.weave_counted)?;
        let plugin_counted = crate::jstrings(env, &self.plugin_counted)?;
        let side = env.new_string(self.side).map_err(|e| e.to_string())?;
        let mixin_rows = crate::jstrings(env, &self.mixin_rows)?;
        let declared = crate::jstrings(env, &self.query_entries)?;
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "open",
            "([Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;)V",
            &[
                JValue::Object(&jars),
                JValue::Object(facts),
                JValue::Object(&refused), JValue::Object(&counted),
                JValue::Object(&weave_refused), JValue::Object(&weave_counted),
                JValue::Object(&plugin_counted),
                JValue::Object(&side), JValue::Object(&mixin_rows),
                JValue::Object(&declared),
            ],
        )
        .map_err(|_| crate::java_error(env))?;
        self.bootstrap_failures
            .extend(crate::mixin::start_failure(env)?);
        Ok(())
    }
}

pub fn stages(kind: &str) -> (bool, Vec<&str>) {
    let (kind, client_role) = match kind {
        "fabric-client" => ("fabric", true),
        "main-client" => ("main", true),
        other => (other, false),
    };
    let client = client_role || kind.split(',').any(|k| k == "client");
    if kind == "fabric" {
        return (
            client,
            vec!["main", if client { "client" } else { "server" }],
        );
    }
    (client, kind.split(',').collect())
}

/// lazyjars (docs/hotspot/scale.md): whether resolve keeps the pack's class and resource
/// bytes on disk (`NativeJar::from_path_lazy`, `NativeJar::from_bytes_on_disk`) instead of in
/// memory. On unless `DECAF_LAZY_JARS=off`, which reads every jar as the interpreter does (for
/// A/B measurements and decision-identity checks in one build).
fn lazy_jars() -> bool {
    std::env::var("DECAF_LAZY_JARS").map_or(true, |v| v != "off")
}

/// lazyjars: a disk-backed jar keeps its file open for as long as any of its entries may be
/// read, so a pack holds one descriptor per jar (root and selected nested) through the launch.
/// Before the JVM exists nothing has raised the soft limit yet (HotSpot raises it itself at
/// creation, `-XX:+MaxFDLimit`), so raise it to the hard limit here, as HotSpot would.
///
/// Only where `libc` is a dependency (linux-gnu, as `scale.rs`'s malloc calls); elsewhere the
/// platform's default soft limit applies.
fn raise_open_file_limit() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit/setrlimit only read and write the struct passed.
        unsafe {
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0
                && limit.rlim_cur < limit.rlim_max
            {
                limit.rlim_cur = limit.rlim_max;
                libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            }
        }
    }
}

/// Scale-2: `NativeJar::from_path` for every root, on all cores, in `paths` order. Parsing
/// runs no mod code and shares only the interpreter's thread-safe text interner, so each jar
/// is what a sequential parse gives; the caller still meets the results in order, so the
/// error it reports is the first one in `paths`, as before.
///
/// lazyjars: `NativeJar::from_path_lazy` reads each jar exactly as `from_path` does (every
/// entry inflated and checked, every class parsed, the same errors in the same order) but keeps
/// the bytes on disk.
fn parse_roots(paths: &[String]) -> Vec<Result<NativeJar, String>> {
    let lazy = lazy_jars();
    if lazy {
        raise_open_file_limit();
    }
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    // `DECAF_RESOLVE_THREADS` caps the workers (1 parses on this thread's pace, one at a time).
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers = std::env::var("DECAF_RESOLVE_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(cores)
        .min(paths.len())
        .max(1);
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<NativeJar, String>>>> =
        paths.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            // Class parsing recurses through annotation values: the launcher's own stack, not
            // a default 2 MiB worker's.
            std::thread::Builder::new()
                .name("decaf-parse".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else { break };
                        let jar = if lazy {
                            NativeJar::from_path_lazy(Path::new(path))
                        } else {
                            NativeJar::from_path(Path::new(path))
                        }
                        .map_err(|e| format!("{path}: {e}"));
                        *slots[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(jar);
                    }
                })
                .expect("spawn a parse worker");
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .expect("every root parsed")
        })
        .collect()
}

/// Why a launch stopped before any mod code ran, and in which stage.
///
/// The stage is the loader step that said no, so a report can tell the reader which rule fired
/// instead of collapsing everything to "no entrypoint":
///
/// * `load`: a jar is unreadable, has no `fabric.mod.json`, or no root loads on this side
///   (Fabric Loader skips an `environment`-restricted mod on the other side, so a server launch
///   of client-only mods has nothing to run);
/// * `resolve`: Fabric Loader's `ModResolver.resolve` would refuse the set: a `depends` entry no
///   selected mod, `provides` alias or host-provided id answers, an occupied id, or an ambiguous
///   version choice. Real Fabric stops the whole launch with "Some of your mods are incompatible
///   with the game or each other!" before any entrypoint is registered (`FabricLoaderImpl.load`);
/// * `seed`: Decaf could not seed its host or evaluate the load decisions for the selected set;
/// * `discover`: the set resolved, and the requested stages name no entrypoint on this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub stage: &'static str,
    pub reason: String,
}

impl Refusal {
    fn at(stage: &'static str, reason: impl ToString) -> Self {
        Self {
            stage,
            reason: reason.to_string(),
        }
    }
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::at("load", reason)
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self::at("load", reason)
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        refusal.reason
    }
}

/// [`prepare_staged`] with the stage dropped, for callers that only report the reason.
pub fn prepare(
    paths: &[String],
    kind: &str,
    game_classes: &[&str],
    loader_exact: bool,
) -> Result<(NativeJar, StdHost, Plan), String> {
    prepare_staged(paths, kind, game_classes, loader_exact).map_err(String::from)
}

/// Resolve and seed one Fabric launch. `loader_exact` turns on HotSpot's exact loader surface
/// (`StdHost::set_exact_fabric_mods`): pass `loader::exact::loader_exact_shims_present` of the
/// launch's facts, so it is on only where every class it hands out has an exact shim.
pub fn prepare_staged(
    paths: &[String],
    kind: &str,
    game_classes: &[&str],
    loader_exact: bool,
) -> Result<(NativeJar, StdHost, Plan), Refusal> {
    // Allocate the archive guard on the caller thread so nothing owned by `Plan`
    // pins pages in the ephemeral resolve thread's glibc arena, while deferring
    // the filesystem `create_dir` until after `parse_roots` completes.
    let archives = std::sync::Arc::new(Archives::reserve());
    let result = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("decaf-resolve".into())
            .stack_size(32 << 20)
            .spawn_scoped(scope, || {
                let res = refuse_changed_jar(|| {
                    resolve(paths, kind, game_classes, loader_exact, archives.clone())
                })?;
                // Sweep global interners and trim freed parse/resolve arenas before the
                // resident thread allocates its compact copy so HWM stays bounded.
                horizon_native_java::release_unused_pool_text();
                horizon_native_java::release_unused_mixin_meta();
                crate::scale::trim_malloc();
                Ok::<_, Refusal>(res)
            })
            .expect("spawn resolve thread")
            .join()
    });
    let (mut root, mut host, plan) = match result {
        Ok(res) => res?,
        Err(payload) => std::panic::resume_unwind(payload),
    };
    let mut plan = plan.rehome();
    horizon_native_java::rehome_after_resolve_with(&mut root, &mut host, crate::scale::trim_malloc);
    plan.steps.mark("rehome");
    Ok((root, host, plan))
}

/// Run `resolve`, refusing the launch when a jar changed on disk under it.
///
/// lazyparse: resolve parses a class again from its jar on disk the first time something
/// needs all of it. A jar that changed on disk since it was read refuses that read (a
/// panic, counted by `jar_source_refusals`), and nothing resolve did after it can be
/// trusted: the unwind went through the interpreter's bookkeeping. The whole launch is
/// refused, at `load` (an unreadable jar), and no host or plan comes back. Any other
/// panic is not ours to name and goes on unwinding.
pub(crate) fn refuse_changed_jar<T>(
    resolve: impl FnOnce() -> Result<T, Refusal>,
) -> Result<T, Refusal> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(resolve)) {
        Ok(result) => result,
        Err(payload) if horizon_native_java::is_jar_source_refusal(&*payload) => {
            let detail = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or_default();
            Err(Refusal::at(
                "load",
                format!("decaf: jar file changed on disk during resolve: {detail}"),
            ))
        }
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// The mod ids Fabric Loader 0.20.1 itself supplies through a nested jar:
/// `fabric-loader-0.20.1.jar` lists `META-INF/jars/mixinextras-fabric-0.5.5.jar` in its own
/// `fabric.mod.json` `jars`, and that jar is `"id": "mixinextras"`,
/// `"provides": ["com_github_llamalad7_mixinextras"]`. Its version is
/// [`crate::mixin::MIXINEXTRAS_VERSION`], the jar `scripts/fetch_mixin.sh` pins (the same
/// SHA-256), so the library a mod's mixins weave with is the one a real launch runs. The host
/// already lists this container (`fabric_mods.rs`, `BUILTIN_MODS` and `MIXINEXTRAS_METADATA`),
/// so `isModLoaded("mixinextras")` answers yes; before this, the resolver still refused a jar
/// that *declared* the dependency (Lithium, `"mixinextras": ">=0.5.5"`).
///
/// `java`, `minecraft` and `fabricloader` are not here: the shared metadata reader drops them
/// from `required_mods` already (`parse_metadata`).
const LOADER_NESTED_MODS: &[&str] = &["mixinextras", "com_github_llamalad7_mixinextras"];

/// Whether Fabric Loader's own nested MixinExtras answers the `depends` entry `id` of the jar
/// whose `fabric.mod.json` is `metadata` (read by `mixin::fabric_metadata`): `id` is one of
/// [`LOADER_NESTED_MODS`], spelled exactly, and the range the jar declares for it admits the
/// builtin version, read by H7's `mixin::compat::admits` (Fabric's `VersionPredicate`, checked
/// against the real 0.20.1 loader in `compat`'s tests). This is the rule `mixin::config_rows`
/// applies to the same range, so the resolver and the weave agree on which MixinExtras runs.
///
/// Anything Decaf cannot read the way Fabric does answers `false`, and the dependency stays
/// missing, naming it rather than guessing that it resolves: a range `admits` cannot read
/// (`None`). A document `serde_json` rejects never gets here (the caller answers nothing).
fn loader_builtin_answers(id: &str, metadata: &Value) -> bool {
    if !LOADER_NESTED_MODS.contains(&id) {
        return false;
    }
    metadata
        .get("depends")
        .and_then(|depends| depends.get(id))
        .is_some_and(|range| {
            crate::mixin::compat::admits(range, crate::mixin::MIXINEXTRAS_VERSION) == Some(true)
        })
}

/// Fabric Loader 0.20.1's built-in mods: their metadata is `BuiltinModMetadata` (in a
/// `BuiltinMetadataWrapper`) or the loader's own document, never a jar of the run's, so a jar
/// claiming one of these ids is never answered exactly.
const LOADER_BUILTIN_IDS: &[&str] = &["java", "minecraft", "fabricloader", "mixinextras"];

/// A root jar's origin: what Fabric's `ModDiscoverer` makes of a jar in its mods folder, a
/// `PATH` origin over `LoaderUtil.normalizeExistingPath(path)`, which is `Path.toRealPath()`.
/// `fs::canonicalize` is `realpath(3)`, the call `UnixPath.toRealPath` makes. A path that is not
/// UTF-8 or cannot be resolved has no exact origin (counted).
fn root_origin(path: &str) -> Option<FabricExactOrigin> {
    let real = fs::canonicalize(path).ok()?;
    Some(FabricExactOrigin::Path(real.to_str()?.to_owned()))
}

/// The containers whose metadata and origin HotSpot answers exactly (`fabric_exact.rs` in
/// horizon-native-java, `docs/hotspot/fabric.md`, "ModContainer metadata"): each provider with a
/// placeable origin, a strict schema-1 `fabric.mod.json` and an id that is not the loader's own.
/// A nested origin's parent must itself be a provider of the run: Fabric names a parent
/// *candidate's* id, and a parent the resolver did not keep is a case Decaf has not checked.
fn exact_fabric_mods(
    providers: &[Cow<'_, NativeJar>],
    origins: &[Option<FabricExactOrigin>],
) -> BTreeMap<String, FabricExactMod> {
    let ids: BTreeSet<&str> = providers
        .iter()
        .filter_map(|jar| jar.fabric_id.as_deref())
        .collect();
    let mut exact = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for (jar, origin) in providers.iter().zip(origins) {
        let Some(id) = jar.fabric_id.as_deref() else {
            continue;
        };
        // Two providers of one id: the resolver refuses that; never guess which one is meant.
        if !seen.insert(id) {
            exact.remove(id);
            continue;
        }
        if LOADER_BUILTIN_IDS.contains(&id) {
            continue;
        }
        let Some(origin) = origin.clone() else {
            continue;
        };
        if let FabricExactOrigin::Nested { parent, .. } = &origin
            && !ids.contains(parent.as_str())
        {
            continue;
        }
        if let Some(found) = jar.fabric_exact_mod(origin) {
            exact.insert(id.to_owned(), found);
        }
    }
    // The loader's own mod: its metadata is the 0.20.1 jar's own document (exact), its origin
    // counted. A jar of the run claiming the id is the resolver's case, not answered here.
    if !seen.contains("fabricloader") {
        exact.insert("fabricloader".to_owned(), FabricExactMod::fabric_loader());
    }
    exact
/// Real pack: whether Fabric Loader 0.20.1 ignores the `depends` entry `id` of the jar whose
/// `fabric.mod.json` is `metadata`, because only a mod that does not load on this side has it.
///
/// `ModResolver.findCompatibleSet` (bytecode offsets 24-262) goes through every candidate of
/// schema version below 2. For each positive dependency that is not already a suggestion, it
/// checks two things. First, the id is not a key of the map `ModPrioSorter.sort` filled with
/// the id and `provides` of every candidate that loads on this side. Second, a candidate in
/// `envDisabledMods.get(id)` has a version the dependency matches. If both hold, it sets the
/// dependency's kind to SUGGESTS, and the solver no longer requires it. `envDisabledMods`
/// is keyed by id alone (`ModDiscoverer`, offsets 795-822). It holds every root and nested
/// candidate that does not load on this side, but not the children of one, which discovery
/// never opens.
///
/// Checked against the real loader (`tests/oracle/RealpackOracle.java resolve`): Emotecraft
/// with Fabric API on a server depends on `fabric-key-mapping-api-v1`, `fabric-rendering-v1`
/// and `fabric-sound-api-v1`. Fabric API nests those as client-only modules, and the real
/// server loads the pack without them.
///
/// Strict allow-list: schema version exactly 1, `id` exactly not in `discovered_keys`, and
/// a range `compat::admits` reads as matching. Any other shape stays missing and refuses.
fn env_disabled_answers(
    id: &str,
    metadata: &Value,
    discovered_keys: &BTreeSet<String>,
    env_disabled: &[(String, Option<String>)],
) -> bool {
    if metadata.get("schemaVersion").and_then(Value::as_u64) != Some(1)
        || discovered_keys.contains(id)
    {
        return false;
    }
    let Some(range) = metadata.get("depends").and_then(|depends| depends.get(id)) else {
        return false;
    };
    env_disabled.iter().any(|(disabled, version)| {
        disabled == id
            && version
                .as_deref()
                .is_some_and(|version| crate::mixin::compat::admits(range, version) == Some(true))
    })
}

/// The mods Fabric Loader 0.20.1 itself puts in every set on this host: the 26.3 server log
/// lists `fabricloader 0.20.1`, `java 25`, `minecraft 26.3` and the loader's nested
/// `mixinextras 0.5.5` (by id and by its alias). Decaf runs the game Fabric would, on JDK 25.
const BUILTIN_MODS: &[(&str, &str)] = &[
    ("fabricloader", "0.20.1"),
    ("java", "25"),
    ("minecraft", "26.3"),
    ("mixinextras", crate::mixin::MIXINEXTRAS_VERSION),
    (
        "com_github_llamalad7_mixinextras",
        crate::mixin::MIXINEXTRAS_VERSION,
    ),
];

/// Whether `version` satisfies the `depends`/`breaks` value `range`, as Fabric's
/// `VersionPredicate` decides it, or `None` when Decaf cannot say for certain. Two readers
/// answer: horizon-native-java's resolver reader, which also reads Fabric's `StringVersion`s,
/// and H7's `compat::admits`, checked against the real loader on the semantic subset. Where
/// both answer they must agree; a disagreement is `None`, and the caller refuses.
fn range_holds(range: &Value, version: Option<&str>) -> Option<bool> {
    let answer = horizon_native_java::fabric_range_matches(range, version)?;
    match version.and_then(|version| crate::mixin::compat::admits(range, version)) {
        Some(other) if other != answer => None,
        _ => Some(answer),
    }
}

/// One mod in the final set, as [`final_set_problem`] reads it.
struct FinalMod<'a> {
    jar: &'a NativeJar,
    /// Its `fabric.mod.json`, as `mixin::fabric_metadata` reads it, or why that failed.
    metadata: Result<Value, String>,
    origin: &'a str,
    /// For a nested archive, its identity and every candidate that nests it (`None` is a
    /// root, `Some` another archive's hash); empty and `None` for a root jar.
    hash: Option<u64>,
    parents: &'a [Option<u64>],
}

/// Real pack: check the final set the way Fabric Loader 0.20.1's solver requires it to be, and
/// say why not. This runs after selection, on every root and selected nested mod.
///
/// - every `depends` entry is satisfied, within its range, by a selected mod (by id or a
///   `provides` alias), a loader builtin ([`BUILTIN_MODS`]), a host-provided candidate Decaf
///   proved Fabric selects, or a mod that does not load on this side
///   ([`env_disabled_answers`]);
/// - no `breaks` entry matches any of them, or any host-provided candidate whether proved or
///   not;
/// - every selected nested mod has a selected parent;
/// - no document declares a schema version other than 1, the only one Decaf reads.
///
/// A range Decaf cannot read the way Fabric does refuses. This may refuse sets Fabric runs
/// (a nested mod Fabric leaves out because it breaks something; a range outside the readers'
/// grammar), but it never passes a set Fabric refuses, with one documented exception. An id
/// the host itself provides (`dependencies::is_host_provided`, Fabric API's modules) that no
/// candidate in the pack has at all is answered by the host's own Fabric API surface. Real
/// Fabric would refuse "requires fabric-api, which is missing", but Decaf stands in for an
/// installed Fabric API, and the single-mod board corpus depends on that. Once a pack has a
/// candidate for the id, only that candidate's version answers.
///
/// Every refusal names the mod, the id and the range, in mod-id order.
fn final_set_problem(
    mods: &[FinalMod<'_>],
    host_candidates: &[horizon_native_java::HostCandidate],
    discovered_keys: &BTreeSet<String>,
    env_disabled: &[(String, Option<String>)],
) -> Option<String> {
    let selected_hashes: BTreeSet<u64> = mods.iter().filter_map(|m| m.hash).collect();
    // Every provider in the final set: builtins, then selected mods by id and alias.
    let mut providers: Vec<(&str, Option<&str>)> = BUILTIN_MODS
        .iter()
        .map(|(id, version)| (*id, Some(*version)))
        .collect();
    for m in mods {
        let version = m.jar.fabric_version.as_deref();
        for key in m.jar.fabric_id.iter().chain(&m.jar.fabric_provides) {
            providers.push((key.as_str(), version));
        }
    }
    for m in mods {
        let name = format!(
            "{} {} ({})",
            m.jar.fabric_id.as_deref().unwrap_or("jar"),
            m.jar.fabric_version.as_deref().unwrap_or("?"),
            m.origin
        );
        if m.hash.is_some()
            && !m
                .parents
                .iter()
                .any(|parent| parent.is_none_or(|hash| selected_hashes.contains(&hash)))
        {
            return Some(format!(
                "{name} is nested only in mods that are not selected; Fabric selects a nested mod only with a parent"
            ));
        }
        let metadata = match &m.metadata {
            Ok(metadata) => metadata,
            Err(e) => return Some(format!("{name}: {e}")),
        };
        // A document with no `schemaVersion` is Fabric's V0 format, which Decaf still reads
        // as V1 everywhere (a known gap, docs/hotspot/fabric.md); only a declared version
        // other than 1 refuses here.
        if let Some(version) = metadata.get("schemaVersion")
            && version.as_u64() != Some(1)
        {
            return Some(format!(
                "{name}: fabric.mod.json schema version {version}; Decaf reads only schema version 1"
            ));
        }
        let empty = serde_json::Map::new();
        for kind in ["depends", "breaks"] {
            let Some(entries) = metadata.get(kind).map_or(Some(&empty), Value::as_object) else {
                return Some(format!("{name}: `{kind}` is not an object"));
            };
            for (id, range) in entries {
                let found: Vec<Option<bool>> = providers
                    .iter()
                    .filter(|(key, _)| key == id)
                    .map(|(_, version)| range_holds(range, *version))
                    .collect();
                if kind == "breaks" {
                    let host = host_candidates
                        .iter()
                        .filter(|c| c.keys.iter().any(|key| key == id))
                        .map(|c| range_holds(range, c.version.as_deref()));
                    if found
                        .into_iter()
                        .chain(host)
                        .any(|holds| holds != Some(false))
                    {
                        return Some(format!(
                            "{name} breaks {id} {range}, and the set has a {id} it matches or Decaf cannot read the range"
                        ));
                    }
                    continue;
                }
                if found.contains(&Some(true)) {
                    continue;
                }
                if found.contains(&None) {
                    return Some(format!(
                        "{name} requires {id} {range}; Decaf cannot read the range against the {id} in the set"
                    ));
                }
                if !found.is_empty() {
                    return Some(format!(
                        "{name} requires {id} {range}, but only the wrong version is present"
                    ));
                }
                let host: Vec<_> = host_candidates
                    .iter()
                    .filter(|c| c.keys.iter().any(|key| key == id))
                    .collect();
                if host.is_empty() && dependencies::HOST_PROVIDED_MODS.contains(&id.as_str()) {
                    continue;
                }
                if host
                    .iter()
                    .any(|c| c.proven && range_holds(range, c.version.as_deref()) == Some(true))
                {
                    continue;
                }
                if !host.is_empty() {
                    return Some(format!(
                        "{name} requires {id} {range}; Decaf cannot prove Fabric selects a {id} that matches"
                    ));
                }
                if env_disabled_answers(id, metadata, discovered_keys, env_disabled) {
                    continue;
                }
                return Some(format!("{name} requires {id} {range}, which is missing"));
            }
        }
    }
    None
}

fn resolve(
    paths: &[String],
    kind: &str,
    game_classes: &[&str],
    loader_exact: bool,
    archives: std::sync::Arc<Archives>,
) -> Result<(NativeJar, StdHost, Plan), Refusal> {
    let mut steps = crate::scale::Steps::default();
    let (client, stages) = stages(kind);
    let side = if client { "CLIENT" } else { "SERVER" };
    let mut roots = Vec::new();
    // Real pack: the root jars that do not load on this side, which Fabric's `ModDiscoverer`
    // keeps in `envDisabledMods` (see `env_disabled_answers`).
    let mut env_disabled = Vec::new();
    for (path, jar) in paths.iter().zip(parse_roots(paths)) {
        let jar = jar?;
        if !jar.has_fabric_metadata() {
            return Err(Refusal::at("load", format!("{path}: no fabric.mod.json")));
        }
        if client || !jar.client_side_only {
            roots.push((path.as_str(), jar));
        } else if let Some(id) = &jar.fabric_id {
            env_disabled.push((id.clone(), jar.fabric_version.clone()));
        }
    }
    steps.mark("parse");
    let (root_paths, root_jars): (Vec<_>, Vec<_>) = roots.into_iter().unzip();
    let primary = root_jars.first().ok_or("no Fabric mod for this side")?;
    let archives_dir = archives.create()?;
    let mut urls: Vec<String> = root_paths.iter().map(|s| s.to_string()).collect();
    let mut origins = urls.clone();
    let mut providers: Vec<_> = root_jars.iter().map(Cow::Borrowed).collect();
    // The client-only roots go in too: a nested `depends` on one may be a suggestion to
    // Fabric, so it must not prune the dependent (`env_disabled_answers`).
    let selection = NativeJar::selected_fabric_archives(&root_jars, side, &env_disabled)
        .map_err(|e| Refusal::at("resolve", e))?;
    let env_disabled = selection.env_disabled;
    let discovered_keys = selection.discovered_keys;
    // hotspot-modmeta: where Fabric Loader 0.20.1 says each container came from, for the ones
    // Decaf can place exactly (`exact_fabric_mods`). Indexed like `providers`.
    let mut exact_origins: Vec<Option<FabricExactOrigin>> =
        root_paths.iter().map(|path| root_origin(path)).collect();
    let host_candidates = selection.host_candidates;
    // Per provider: the nested archive's identity and parents, for the final-set check. Roots
    // have neither.
    let mut links: Vec<(Option<u64>, Vec<Option<u64>>)> =
        root_jars.iter().map(|_| (None, Vec::new())).collect();
    for horizon_native_java::PackArchive {
        jar,
        bytes,
        origin,
        hash,
        parents,
    } in selection.archives
    {
        let file = archives_dir.join(format!("{}.jar", urls.len()));
        fs::write(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        // hotspot-mixinextras-jij: a nested older MixinExtras that Fabric provably drops for
        // its own 0.5.5 (`mixin::dropped_for_builtin`) is dropped here too, before the graph,
        // so it is neither a provider nor a mixin config. Any other provider of either id
        // stays and refuses below. Read only for a jar that names a MixinExtras id.
        if crate::mixin::mixinextras_provider(jar.fabric_id.as_deref(), &jar.fabric_provides)
            .is_some()
            && crate::mixin::fabric_metadata(&file.to_string_lossy())
                .is_ok_and(|metadata| crate::mixin::dropped_for_builtin(&metadata))
        {
            fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            continue;
        }
        // lazyjars: the same jar, read again from the private copy just written so its entries
        // stay on disk there. It is identified by its bytes exactly as discovery's copy is, and
        // the copy lives in `archives`, which the plan keeps through the last callback and the
        // jar's file source keeps until its last entry is dropped.
        let jar = if lazy_jars() {
            let keep: std::sync::Arc<dyn std::any::Any + Send + Sync> = archives.clone();
            NativeJar::from_bytes_on_disk(&bytes, &file, Some(keep))
                .map_err(|e| format!("{}: {e}", file.display()))?
        } else {
            jar
        };
        drop(bytes);
        urls.push(file.to_string_lossy().into_owned());
        origins.push(origin);
        providers.push(Cow::Owned(jar));
        links.push((Some(hash), parents));
        // A nested archive's parents are not placed here yet (counted).
        exact_origins.push(None);
    }
    steps.mark("nested");
    let mut nodes = providers
        .iter()
        .enumerate()
        .map(|(url, jar)| {
            jar.fabric_dependency_node()
                .map(|node| (url, node))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    // ModResolver sorts selected providers by id; entrypoints run in this order (below). The
    // dependency plan uses it as its tie break. A universal archive contributes only its
    // Fabric identity.
    nodes.sort_by(|(_, a), (_, b)| a.fabric_id.cmp(&b.fabric_id));
    let graph = dependencies::plan(
        &nodes
            .iter()
            .map(|(i, node)| (urls[*i].as_str(), node))
            .collect::<Vec<_>>(),
    );
    if !graph.resolution_errors.is_empty() {
        return Err(Refusal::at("resolve", graph.resolution_errors.join("; ")));
    }
    // A dependency only Fabric Loader's own nested MixinExtras answers is not missing, when the
    // range the jar declares is one `loader_builtin_answers` can check exactly and it holds.
    let missing = graph.missing.iter().find_map(|(&index, ids)| {
        // The same reader `mixin::config_rows` gives this jar's configs to; a document it
        // cannot read answers nothing, and the ids stay missing.
        let metadata = crate::mixin::fabric_metadata(&urls[nodes[index].0]).ok();
        let left: Vec<&str> = ids
            .iter()
            .map(String::as_str)
            .filter(|id| {
                !metadata.as_ref().is_some_and(|m| {
                    loader_builtin_answers(id, m)
                        || env_disabled_answers(id, m, &discovered_keys, &env_disabled)
                })
            })
            .collect();
        (!left.is_empty()).then_some((index, left))
    });
    if let Some((index, missing)) = missing {
        return Err(Refusal::at(
            "resolve",
            format!(
                "{} requires {}",
                nodes[index].1.fabric_id.as_deref().unwrap_or("jar"),
                missing.join(", ")
            ),
        ));
    }
    // hotspot-compat review: Fabric picks among every provider of `mixinextras` or its alias,
    // the loader's own 0.5.5 included; Decaf runs only that one and does not model the pick.
    // Any other provider, a root or nested at any depth, through `id` or `provides`, refuses.
    // Mod-id order, so the reason is the same on every run.
    if let Some((i, name)) = nodes.iter().find_map(|(i, _)| {
        let jar = &providers[*i];
        crate::mixin::mixinextras_provider(jar.fabric_id.as_deref(), &jar.fabric_provides)
            .map(|name| (*i, name))
    }) {
        let jar = &providers[i];
        return Err(Refusal::at(
            "resolve",
            format!(
                "{}: mod {} {} provides {name}, so Fabric would choose between it and the \
                 loader's own MixinExtras {}; Decaf runs only that one",
                origins[i],
                jar.fabric_id.as_deref().unwrap_or("jar"),
                jar.fabric_version.as_deref().unwrap_or("?"),
                crate::mixin::MIXINEXTRAS_VERSION
            ),
        ));
    }
    steps.mark("graph");
    // H7: Fabric adds configs in `getModsInternal()` order, which is mod-id order here. Read
    // before any mod code runs (seed, config plugins): a `depends` or `breaks` range on either
    // MixinExtras id that leaves the builtin copy out is a resolver answer, so it refuses here,
    // at resolve; a `fabric.mod.json` the reader cannot take refuses at load as before.
    let mixin_rows = crate::mixin::config_rows(&urls, nodes.iter().map(|(i, _)| *i), client)
        .map_err(|e| match e {
            crate::mixin::RowsError::MixinExtras(reason) => Refusal::at("resolve", reason),
            crate::mixin::RowsError::Metadata(reason) => Refusal::at("load", reason),
        })?;
    steps.mark("mixin_rows");
    // Real pack: the set must be one Fabric's solver accepts (ranges, `breaks`, parents). The
    // narrower refusals above (missing ids, MixinExtras providers and ranges) keep their own
    // messages. Still before any mod code runs.
    let final_mods: Vec<FinalMod<'_>> = nodes
        .iter()
        .map(|(i, _)| FinalMod {
            jar: &providers[*i],
            metadata: crate::mixin::fabric_metadata(&urls[*i]),
            origin: &origins[*i],
            hash: links[*i].0,
            parents: &links[*i].1,
        })
        .collect();
    if let Some(problem) = final_set_problem(
        &final_mods,
        &host_candidates,
        &discovered_keys,
        &env_disabled,
    ) {
        return Err(Refusal::at("resolve", problem));
    }
    drop(final_mods);
    let links: Vec<_> = providers
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, jar)| (origins[i].as_str(), jar.as_ref(), i >= root_jars.len()))
        .collect();
    let mut host = primary
        .seed_selected_fabric(
            StdHost::with_counted_history().with_environment_type(side),
            &links,
        )
        .map_err(|e| Refusal::at("seed", e))?;
    // Only with an exact shim for every class it hands out (`loader/exact.rs`); without one
    // the run keeps the interpreter's loader model.
    if loader_exact {
        host.set_exact_fabric_mods(exact_fabric_mods(&providers, &exact_origins));
    }
    steps.mark("seed");
    let mut refused_classes = BTreeSet::new();
    let mut counted_classes = BTreeSet::new();
    let mut weave_refused = BTreeSet::new();
    let mut weave_counted = BTreeSet::new();
    let mut plugin_counted = BTreeSet::new();
    let mut query_entries = Vec::new();
    let mut slots_by_stage = BTreeMap::new();
    // FabricLoader.getEntrypoints exposes providers in mod-id order.
    for (i, _) in &nodes {
        let provider = &providers[*i];
        for kind in provider.fabric_entrypoints.keys() {
            for (ordinal, entry) in provider
                .discover_entrypoints_on(kind, side)
                .into_iter()
                .enumerate()
            {
                slots_by_stage.insert(
                    (*i, kind.as_str(), ordinal),
                    (query_entries.len() / 4) as i32,
                );
                query_entries.extend([
                    kind.clone(),
                    entry.class,
                    entry.method.unwrap_or_default(),
                    entry.adapter.unwrap_or_default(),
                ]);
            }
        }
    }
    let mut configs = Vec::new();
    for &node in &graph.order {
        let url = nodes[node].0;
        let provider = &providers[url];
        let (refused, counted) = provider
            .fabric_load_decisions(&mut host, game_classes)
            .map_err(|e| Refusal::at("seed", e))?;
        refused_classes.extend(refused);
        counted_classes.extend(counted);
        let declared = provider.mixin_configs();
        if !declared.is_empty() {
            // Without the real Mixin in the JVM (H7, `weave_*`), loading an original
            // target would silently run the wrong bytecode. Only guard a load if Decaf
            // selected a weave for that target on this side. Bootstrap game callbacks
            // run below.
            let side = if client {
                MixinSide::Client
            } else {
                MixinSide::Server
            };
            let weave = provider.plan_load_time_weave(side);
            for skipped in &weave.skipped {
                // A class no config lists, or one listed for the other side only, is
                // never applied by real Mixin. Any other plan names a class that real
                // Fabric weaves with this jar, or fails to load: until H7 supplies the
                // transformed bytes, count the original class's load.
                if !matches!(
                    skipped.reason,
                    MixinSkipReason::NotInConfig | MixinSkipReason::OtherSide
                ) && providers
                    .iter()
                    .any(|p| p.contains_class(&skipped.target.owner))
                {
                    weave_counted.insert(skipped.target.owner.replace('/', "."));
                }
            }
            weave_refused.extend(
                weave
                    .classes
                    .classes
                    .into_keys()
                    .chain(weave.accessors.into_iter().map(|p| p.accessor.owner))
                    .map(|name| name.replace('/', ".")),
            );
        }
        for config in declared {
            configs.push(json!({"provider": provider.fabric_id, "config": config.path, "classpath_index": url}));
        }
    }
    let mut declarations = Vec::new();
    let mut nested_entrypoints = false;
    let mut slots = Vec::new();
    // Real pack: Fabric Loader 0.20.1 runs a stage's entrypoints in `getModsInternal()`
    // order, which is `ModResolver`'s mod-id order (no shuffle outside a dev launch), then
    // declaration order within a mod: not dependency-first. `RealpackOracle resolve` against
    // the real loader prints that order (WorldEdit with Fabric API: fabric-events-interaction,
    // fabric-lifecycle-events, fabric-networking's two, worldedit, worldeditcui); `nodes` is
    // sorted the same way above.
    for stage in stages {
        for node in 0..nodes.len() {
            let provider = &providers[nodes[node].0];
            let entries = provider.discover_entrypoints_on(stage, side);
            nested_entrypoints |= nodes[node].0 >= root_jars.len() && !entries.is_empty();
            slots.extend(
                (0..entries.len()).map(|ordinal| slots_by_stage[&(nodes[node].0, stage, ordinal)]),
            );
            declarations.extend(entries.into_iter().map(|entry| (provider, stage, entry)));
        }
    }
    if declarations.is_empty() {
        return Err(Refusal::at("discover", format!("no {kind} entrypoint")));
    }
    steps.mark("decisions");
    let bootstrap_failures = run_selected_bootstrap_injectors(
        &mut [BootstrapUnit {
            runner: primary,
            host: &mut host,
            sources: providers.iter().map(|p| p.as_ref()).collect(),
        }],
        &ExecutionBudget::UNBOUNDED,
    );
    // H7: static state that exists before the entrypoint checks came from bootstrap. What
    // the checks add came from interpreted config plugins, which the real Mixin reruns in
    // the JVM itself (see `plugin_counted`).
    let bootstrap_state = host.persistent_class_state_shared().1;
    steps.mark("bootstrap");
    let mut entries = Vec::new();
    let mut entry_failures = BTreeMap::new();
    // Evaluate Decaf's config plugins and load decisions on the declaring jar, on the
    // Rust launcher stack. Once the JVM is attached it owns this thread's guard pages.
    for (provider, stage, entry) in declarations {
        if bootstrap_failures.is_empty()
            && entry.adapter.is_none()
            && let Err(failure) = provider.check_fabric_entrypoint(stage, &entry.class, &mut host)
        {
            entry_failures.insert(entries.len(), failure.to_string());
        }
        entries.push((stage.to_owned(), entry));
    }
    steps.mark("entrypoint_checks");
    // The interpreter owns these static values: the bootstrap injectors above and the
    // config plugins an entrypoint check runs both set them on the same host. Count a
    // Java load that can initialize a second copy until bootstrap itself runs on the JVM.
    for name in host.persistent_class_state_shared().1.iter() {
        if providers.iter().any(|p| p.contains_class(name)) {
            if bootstrap_state.contains(name) {
                counted_classes.insert(name.replace('/', "."));
            } else {
                plugin_counted.insert(name.replace('/', "."));
            }
        }
    }
    counted_classes.retain(|name| !refused_classes.contains(name));
    // H7: Fabric adds configs in `getModsInternal()` order, which is mod-id order here.
    steps.mark("state_and_rows");
    // Scale-2 (docs/hotspot/scale.md): the interpreter's work over the whole pack is done; from
    // here the JVM runs mod code, and the host's linked classes serve only what H4's models
    // still read. Keep each class's bytes and drop its parsed form: a class read again is
    // parsed again from the same bytes, so no answer changes. With the providers dropped
    // below, this frees most of what resolve parsed.
    let dormant = host.make_linked_classes_dormant();
    // lazyparse: the root jar outlives resolve (the bridge keeps it). A class of it that
    // resolve parsed again goes back to its summary and bytes, like the linked classes.
    let mut root = root_jars.into_iter().next().unwrap();
    root.make_classes_dormant();
    steps.mark("dormant");
    Ok((
        root,
        host,
        Plan {
            paths: urls,
            entries,
            configs,
            refused_classes: refused_classes.into_iter().collect(),
            counted_classes: counted_classes.into_iter().collect(),
            weave_refused: weave_refused.into_iter().collect(),
            weave_counted: weave_counted.into_iter().collect(),
            plugin_counted: plugin_counted.into_iter().collect(),
            mixin_rows,
            side: if client { "CLIENT" } else { "SERVER" },
            query_entries,
            slots,
            nested_entrypoints,
            bootstrap_failures,
            entry_failures,
            steps,
            dormant,
            _archives: archives,
        },
    ))
}

/// Class resolution can re-enter Java while the bridge has the host borrowed. Read the
/// loader's counters once, outside any JNI callback.
pub fn record_refused_loads(env: &mut JNIEnv, plan: &Plan) -> Result<(), String> {
    // H7: the weave's own counts first; the five guard lists below follow.
    crate::mixin::record_loads(env)?;
    let guarded = plan.refused_classes.len()
        + plan.counted_classes.len()
        + plan.weave_refused.len()
        + plan.weave_counted.len()
        + plan.plugin_counted.len();
    if guarded == 0 {
        return Ok(());
    }
    let array = env
        .call_static_method("decaf/rt/fabric/Entrypoints", "refusedCounts", "()[I", &[])
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let mut counts = vec![0; guarded];
    env.get_int_array_region(jni::objects::JIntArray::from(array), 0, &mut counts)
        .map_err(|e| e.to_string())?;
    crate::bridge::with(|s| {
        for (class, count) in plan
            .refused_classes
            .iter()
            .chain(&plan.counted_classes)
            .chain(&plan.weave_refused)
            .chain(&plan.weave_counted)
            .chain(&plan.plugin_counted)
            .zip(counts)
        {
            let call = MethodRef {
                owner: class.replace('.', "/"),
                name: "<load>".into(),
                descriptor: "()V".into(),
            };
            for _ in 0..count {
                s.host()
                    .unknown_operand_call(&call)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
}

/// Count each class the mod loader was asked for and no path supplied. The JVM raised
/// `NoClassDefFoundError` for the lookup, which the mod may catch, so the count is the
/// only trace of a dependency that is absent from Decaf's class path. Both loaders
/// record it (`ModClassLoader.missingLoads`).
pub fn record_missing_loads(env: &mut JNIEnv) -> Result<(), String> {
    let array = env
        .call_static_method(
            "decaf/rt/Driver",
            "missingLoads",
            "()[Ljava/lang/String;",
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let array = JObjectArray::from(array);
    let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
    let mut names = Vec::with_capacity(length as usize);
    for i in 0..length {
        let element = env
            .get_object_array_element(&array, i)
            .map_err(|e| e.to_string())?;
        let name: String = env
            .get_string((&element).into())
            .map_err(|e| e.to_string())?
            .into();
        names.push(name);
    }
    crate::bridge::with(|s| {
        for name in names {
            let call = MethodRef {
                owner: name.replace('.', "/"),
                name: "<load>".into(),
                descriptor: "()V".into(),
            };
            s.host()
                .unknown_operand_call(&call)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })
}

pub fn invoke<'l>(
    env: &mut JNIEnv<'l>,
    class: &JObject,
    entry: &Entrypoint,
    kind: &str,
    slot: i32,
) -> Result<jni::objects::JValueOwned<'l>, String> {
    let method = match (entry.method.as_deref(), kind) {
        (Some(method), _) => method,
        (None, "main") => "onInitialize",
        (None, "client") => "onInitializeClient",
        (None, "server") => "onInitializeServer",
        (None, _) => return Err(format!("no invocation method for entrypoint kind {kind}")),
    };
    let method = env.new_string(method).map_err(|e| e.to_string())?;
    env.call_static_method(
        "decaf/rt/fabric/Entrypoints",
        "invoke",
        "(Ljava/lang/String;Ljava/lang/String;I)Ljava/lang/String;",
        &[
            JValue::Object(class),
            JValue::Object(&method),
            JValue::Int(slot),
        ],
    )
    .map_err(|_| crate::java_error(env))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn archive(metadata: Value, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", opts).unwrap();
        zip.write_all(metadata.to_string().as_bytes()).unwrap();
        for (path, data) in files {
            zip.start_file(*path, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A class file with no members, padded by one large pool string so its jar entry is
    /// big and compressible: a lazy read keeps it on disk and drops its parse.
    fn padded_class(name: &str, padding: &str) -> Vec<u8> {
        fn utf8(pool: &mut Vec<u8>, text: &str) {
            pool.push(1);
            pool.extend_from_slice(&(text.len() as u16).to_be_bytes());
            pool.extend_from_slice(text.as_bytes());
        }
        let mut pool = Vec::new();
        utf8(&mut pool, name); // #1
        pool.extend_from_slice(&[7, 0, 1]); // #2 class #1
        utf8(&mut pool, "java/lang/Object"); // #3
        pool.extend_from_slice(&[7, 0, 3]); // #4 class #3
        utf8(&mut pool, padding); // #5
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52, 0, 6];
        out.extend_from_slice(&pool);
        // public super, this #2, super #4, no interfaces, fields, methods or attributes.
        out.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
        out
    }

    /// lazyparse: a resolve-time re-parse of a jar that changed on disk since it was read
    /// is refused (counted by `jar_source_refusals`) and the launch is refused at `load`;
    /// it never answers from the changed bytes. A panic that is not a refusal unwinds on.
    #[test]
    fn a_jar_changed_on_disk_during_resolve_refuses_the_launch() {
        let dir = Archives::new().unwrap();
        let path = dir.0.join("pack.jar");
        let write = |padding: &str| {
            let class = padded_class("x/Big", &padding.repeat(400));
            fs::write(
                &path,
                archive(
                    json!({"id":"pack","version":"1"}),
                    &[("x/Big.class", &class)],
                ),
            )
            .unwrap();
        };
        write("lazyparse resolve ");
        let jar = NativeJar::from_path_lazy(&path).unwrap();
        let mut table = horizon_native_java::LinkedClassTable::default();
        table.link_jar("pack", &jar).unwrap();
        write("changed on disk!! ");

        let refusals = horizon_native_java::jar_source_refusals();
        let refused = refuse_changed_jar(|| {
            // A full read of the dropped class parses it again from the changed jar.
            Ok(table.get("x/Big").is_some())
        })
        .unwrap_err();
        assert_eq!(refused.stage, "load");
        assert!(
            refused
                .reason
                .starts_with("decaf: jar file changed on disk during resolve: "),
            "{}",
            refused.reason
        );
        assert!(horizon_native_java::jar_source_refusals() > refusals);

        let other =
            std::panic::catch_unwind(|| refuse_changed_jar::<()>(|| panic!("not a jar refusal")));
        assert!(
            other.is_err(),
            "a panic that is not a refusal goes on unwinding"
        );
    }

    #[test]
    fn recursive_selection_preserves_bytes_stage_order_and_alias_dependencies() {
        let dir = Archives::new().unwrap();
        let leaf = archive(
            json!({"id":"leaf","version":"1","provides":["compat"],
            "entrypoints":{"main":[{"value":"x.Leaf::one","adapter":"default"},"x.Leaf::two"]}}),
            &[],
        );
        let client = archive(
            json!({"id":"clientlib","version":"1","environment":"client",
            "entrypoints":{"client":["x.Client"]}}),
            &[],
        );
        let mid = archive(
            json!({"id":"middle","version":"1","jars":[{"file":"else/lib.jar"}]}),
            &[("else/lib.jar", &leaf)],
        );
        let root = archive(
            json!({"id":"aaa","version":"1","depends":{"compat":"*"},
            "jars":[{"file":"inside/lib.jar"},{"file":"client/lib.jar"}],
            "entrypoints":{"main":["x.Root"], "server":["x.Server"], "custom-client":["x.Root::custom"]}}),
            &[
                ("inside/lib.jar", &mid),
                ("client/lib.jar", &client),
                ("META-INF/jars/unlisted.jar", &client),
            ],
        );
        let file = dir.0.join("root.jar");
        fs::write(&file, root).unwrap();
        let files = [file.to_string_lossy().into_owned()];
        let (_, _, plan) = prepare(&files, "fabric", &[], false).unwrap();
        assert_eq!(plan.paths.len(), 3);
        assert_eq!(fs::read(&plan.paths[1]).unwrap(), mid);
        assert_eq!(fs::read(&plan.paths[2]).unwrap(), leaf);
        // Real pack: each stage runs in mod-id order as Fabric Loader 0.20.1 runs it, so `aaa`
        // runs before `leaf` although it depends on it (through the alias `compat`).
        assert_eq!(
            plan.entries
                .iter()
                .map(|(k, e)| (k.as_str(), e.class.as_str(), e.method.as_deref()))
                .collect::<Vec<_>>(),
            [
                ("main", "x.Root", None),
                ("main", "x.Leaf", Some("one")),
                ("main", "x.Leaf", Some("two")),
                ("server", "x.Server", None)
            ]
        );
        let (_, _, client_plan) = prepare(&files, "fabric-client", &[], false).unwrap();
        assert_eq!(client_plan.paths.len(), 4);
        assert_eq!(client_plan.entries.last().unwrap().1.class, "x.Client");
        let (_, _, custom) = prepare(&files, "custom-client", &[], false).unwrap();
        assert_eq!(custom.entries[0].1.method.as_deref(), Some("custom"));
    }

    #[test]
    fn all_roots_share_the_newest_library_and_host_modules_have_no_entrypoint() {
        let dir = Archives::new().unwrap();
        let library = |id, version, class| {
            archive(
                json!({"id":id,"version":version,"entrypoints":{"main":[class]}}),
                &[],
            )
        };
        let selected = library("sharedlib", "2.0.0", "x.New");
        let old = library("sharedlib", "1.0.0", "x.Old");
        let mut roots = Vec::new();
        for (id, bytes, version) in [("aaa", &old, "1"), ("bbb", &selected, "2")] {
            let host_api = library("fabric-api-base", version, "host.MustNeverRun");
            let root = archive(
                json!({"id":id,"version":"1","depends":{"sharedlib":"*", "fabric-api-base":"*"},
                "jars":[{"file":"lib.jar"},{"file":"api.jar"}],
                "entrypoints":{"root-only":["x.Root::custom"]}}),
                &[("lib.jar", bytes), ("api.jar", &host_api)],
            );
            let path = dir.0.join(format!("{id}.jar"));
            fs::write(&path, root).unwrap();
            roots.push(path.to_str().unwrap().to_owned());
        }
        for _ in 0..2 {
            let (_, _, plan) = prepare(&roots, "main", &[], false).unwrap();
            assert_eq!(plan.paths.len(), 3);
            assert_eq!(fs::read(&plan.paths[2]).unwrap(), selected);
            assert_eq!(plan.entries.len(), 1);
            assert_eq!(plan.entries[0].1.class, "x.New");
            assert!(plan.nested_entrypoints);
            assert!(
                !prepare(&roots, "root-only", &[], false)
                    .unwrap()
                    .2
                    .nested_entrypoints
            );
            roots.reverse();
        }
        assert_eq!(
            prepare(&[roots[0].clone(), roots[0].clone()], "main", &[], false)
                .err()
                .unwrap(),
            "duplicate mod aaa"
        );
    }

    #[test]
    fn alias_collisions_and_missing_dependencies_refuse_before_vm_creation() {
        let dir = Archives::new().unwrap();
        let a = dir.0.join("a.jar").to_string_lossy().into_owned();
        let b = dir.0.join("b.jar").to_string_lossy().into_owned();
        fs::write(
            &a,
            archive(json!({"id":"a","version":"1","provides":["b"]}), &[]),
        )
        .unwrap();
        fs::write(&b, archive(json!({"id":"b","version":"1"}), &[])).unwrap();
        assert_eq!(
            prepare(&[a.clone(), b], "fabric", &[], false)
                .err()
                .unwrap(),
            "duplicate mod b"
        );
        fs::write(
            &a,
            archive(json!({"id":"a","version":"1","depends":{"nope":"*"}}), &[]),
        )
        .unwrap();
        assert_eq!(
            prepare(&[a], "fabric", &[], false).err().unwrap(),
            "a requires nope"
        );
    }

    /// Write `metadata` as `<name>.jar` in `dir` and return its path as the launcher takes it.
    fn root(dir: &Archives, name: &str, metadata: Value) -> String {
        let path = dir.0.join(format!("{name}.jar"));
        fs::write(&path, archive(metadata, &[])).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn refusal(paths: &[String], kind: &str) -> (&'static str, String) {
        let r = prepare_staged(paths, kind, &[], false)
            .err()
            .expect("must refuse");
        (r.stage, r.reason)
    }

    /// The nine jars of the 7 December board that "discovered no entrypoint" were refused by
    /// Fabric Loader's dependency resolution, which runs before any entrypoint is looked up
    /// (`FabricLoaderImpl.load` -> `ModResolver.resolve` throws `ModResolutionException`, so no
    /// entrypoint is registered). The refusal must say which rule fired.
    #[test]
    fn a_missing_dependency_is_a_resolve_refusal_not_a_missing_entrypoint() {
        let dir = Archives::new().unwrap();
        // The mod declares an entrypoint for the side it runs on. The dependency decides.
        let with_entry = root(
            &dir,
            "a",
            json!({"id":"a","version":"1","depends":{"cloth-config":"*"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        assert_eq!(
            refusal(&[with_entry], "main"),
            ("resolve", "a requires cloth-config".to_owned())
        );
        // No entrypoint at all and a missing dependency: the dependency is reported, because
        // the resolver runs first.
        let bare = root(
            &dir,
            "b",
            json!({"id":"b","version":"1","depends":{"nope":"*", "also":"*"}}),
        );
        assert_eq!(
            refusal(&[bare], "main"),
            ("resolve", "b requires also, nope".to_owned())
        );
        // The host answers only the Fabric API ids it models: a module it does not model
        // (`fabric-resource-loader-v0`, midnightlib's) is named, never run on a guess.
        let module = root(
            &dir,
            "c",
            json!({"id":"c","version":"1","depends":{"fabric-resource-loader-v0":"*"},
            "entrypoints":{"server":["x.Server"]}}),
        );
        assert_eq!(
            refusal(&[module], "server"),
            ("resolve", "c requires fabric-resource-loader-v0".to_owned())
        );
    }

    /// Fabric Loader 0.20.1 nests MixinExtras 0.5.5, so a jar that depends on it resolves
    /// when its range admits 0.5.5 (Lithium: `"mixinextras": ">=0.5.5"`), and is refused, as
    /// the real resolver refuses it, when the range does not. A range Decaf cannot read
    /// exactly is refused too, naming the dependency. Only the loader's own ids are answered.
    #[test]
    fn the_loaders_nested_mixinextras_answers_a_dependency_it_satisfies() {
        let dir = Archives::new().unwrap();
        let resolves = |name: &str, depends: Value| {
            let path = root(
                &dir,
                name,
                json!({"id":name,"version":"1","depends":depends,
                "entrypoints":{"main":["x.Main"]}}),
            );
            prepare_staged(&[path], "main", &[], false)
                .map(|_| ())
                .map_err(|r| (r.stage, r.reason))
        };
        assert_eq!(
            resolves("lithiumlike", json!({"mixinextras":">=0.5.5"})),
            Ok(())
        );
        assert_eq!(
            resolves(
                "alias",
                json!({"com_github_llamalad7_mixinextras":"^0.5.0"})
            ),
            Ok(())
        );
        assert_eq!(
            resolves("anyof", json!({"mixinextras":[">=0.6.0", "~0.5.0"]})),
            Ok(())
        );
        assert_eq!(
            resolves("newer", json!({"mixinextras":">=0.6.0"})),
            Err(("resolve", "newer requires mixinextras".to_owned()))
        );
        // Fabric's wildcard, pre-release and build forms are read as Fabric reads them.
        assert_eq!(resolves("wildcard", json!({"mixinextras":"0.5.x"})), Ok(()));
        assert_eq!(
            resolves("prerelease", json!({"mixinextras":">=0.5.5-beta.1"})),
            Ok(())
        );
        assert_eq!(
            resolves("build", json!({"mixinextras":"0.5.5+build.3"})),
            Ok(())
        );
        // An element Decaf cannot read refuses the whole list, even beside one that holds.
        assert_eq!(
            resolves("unread", json!({"mixinextras":["x", ">=0.5.0"]})),
            Err(("resolve", "unread requires mixinextras".to_owned()))
        );
        assert_eq!(
            resolves("banana", json!({"mixinextras":">=banana"})),
            Err(("resolve", "banana requires mixinextras".to_owned()))
        );
        assert_eq!(
            resolves("empty", json!({"mixinextras":[]})),
            Err(("resolve", "empty requires mixinextras".to_owned()))
        );
        assert_eq!(
            resolves("number", json!({"mixinextras":5})),
            Err(("resolve", "number requires mixinextras".to_owned()))
        );
        // Another missing id is still named, beside one the loader answers.
        assert_eq!(
            resolves("both", json!({"mixinextras":"*", "cloth-config":"*"})),
            Err(("resolve", "both requires cloth-config".to_owned()))
        );
        // Not a loader id: a case variant, and MixinExtras' other artifacts' ids.
        for id in ["MixinExtras", "mixinextras-neoforge", "mixinextras-common"] {
            assert_eq!(
                resolves(
                    "other",
                    Value::Object([(id.to_owned(), json!("*"))].into_iter().collect())
                ),
                Err(("resolve", format!("other requires {id}")))
            );
        }
    }

    /// hotspot-compat review: the alias id is read as `mixinextras` is, in `depends` and in
    /// `breaks`, and any other provider of either id (top level or nested, through `id` or
    /// `provides`) refuses at resolve; Decaf does not model which copy Fabric would pick.
    #[test]
    fn another_mixinextras_provider_or_an_alias_range_refuses_at_resolve() {
        let dir = Archives::new().unwrap();
        let alias = "com_github_llamalad7_mixinextras";
        let staged = |paths: &[String]| {
            prepare_staged(paths, "main", &[], false)
                .map(|_| ())
                .map_err(|r| (r.stage, r.reason))
        };
        // 1. `depends` alias "*" holds, but `breaks` alias ">=0.5.0" takes the builtin 0.5.5 in.
        let breaker = root(
            &dir,
            "breaker",
            json!({"id":"breaker","version":"1","depends":{alias:"*"},
            "breaks":{alias:">=0.5.0"},"entrypoints":{"main":["x.Main"]}}),
        );
        let (stage, reason) = staged(&[breaker]).unwrap_err();
        assert_eq!(stage, "resolve", "{reason}");
        assert!(
            reason.contains(&format!("breaks {alias} \">=0.5.0\""))
                && reason.contains("MixinExtras 0.5.5"),
            "{reason}"
        );
        // 2. A nested `mixinextras` 0.4.1 providing the alias, and a range only another copy
        // could answer.
        let old = archive(
            json!({"id":"mixinextras","version":"0.4.1","provides":[alias]}),
            &[],
        );
        let nester = archive(
            json!({"id":"nester","version":"1","depends":{alias:">=0.6.0"},
            "jars":[{"file":"META-INF/jars/mixinextras-fabric-0.4.1.jar"}],
            "entrypoints":{"main":["x.Main"]}}),
            &[("META-INF/jars/mixinextras-fabric-0.4.1.jar", &old)],
        );
        let file = dir.0.join("nester.jar");
        fs::write(&file, nester).unwrap();
        let (stage, reason) = staged(&[file.to_string_lossy().into_owned()]).unwrap_err();
        assert_eq!(stage, "resolve", "{reason}");
        assert!(reason.contains("mixinextras"), "{reason}");
        // 3. A top-level mod that is not MixinExtras but provides `mixinextras`, at 0.9.0.
        let fake = root(
            &dir,
            "fake_mx",
            json!({"id":"fake_mx","version":"0.9.0","provides":["mixinextras"],
            "entrypoints":{"main":["x.Fake"]}}),
        );
        let user = root(
            &dir,
            "user",
            json!({"id":"user","version":"1","depends":{"mixinextras":"*"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        assert_eq!(
            staged(&[user, fake.clone()]).unwrap_err(),
            (
                "resolve",
                format!(
                    "{fake}: mod fake_mx 0.9.0 provides mixinextras, so Fabric would choose \
                     between it and the loader's own MixinExtras 0.5.5; Decaf runs only that one"
                )
            )
        );
        // Without a competing provider or a range on either id, nothing changes.
        let plain = root(
            &dir,
            "plain",
            json!({"id":"plain","version":"1","breaks":{alias:"<0.5.0"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        assert_eq!(staged(&[plain]), Ok(()));
    }

    /// One `nested_mixinextras_*` scenario: a mods folder, the id whose selection matters, the
    /// line Fabric Loader 0.20.1's resolver gives for it (`<version> root|nested`, `none`, or
    /// `error`; `tests/oracle/JijOracle.java`), and whether Decaf launches it (the builtin
    /// 0.5.5 runs, the nested copies are dropped) or refuses at resolve.
    struct JijCase {
        name: &'static str,
        watch: &'static str,
        fabric: &'static str,
        decaf_runs: bool,
        jars: Vec<(&'static str, Vec<u8>)>,
    }

    /// hotspot-mixinextras-jij: the shapes checked against the real resolver. Decaf runs only
    /// where Fabric provably keeps its own 0.5.5; every other row refuses (some, marked, where
    /// Fabric would also keep 0.5.5 but the shape is outside the allow-list).
    fn jij_cases() -> Vec<JijCase> {
        const ALIAS: &str = "com_github_llamalad7_mixinextras";
        let leaf = |metadata: Value| archive(metadata, &[]);
        let nest = |mut metadata: Value, children: &[(&str, &[u8])]| {
            let jars: Vec<Value> = children
                .iter()
                .map(|(name, _)| json!({"file": format!("META-INF/jars/{name}.jar")}))
                .collect();
            metadata["jars"] = Value::Array(jars);
            let paths: Vec<String> = children
                .iter()
                .map(|(name, _)| format!("META-INF/jars/{name}.jar"))
                .collect();
            let files: Vec<(&str, &[u8])> = paths
                .iter()
                .zip(children)
                .map(|(path, (_, bytes))| (path.as_str(), *bytes))
                .collect();
            archive(metadata, &files)
        };
        let mx = |version: &str| {
            leaf(json!({"schemaVersion":1,"id":"mixinextras","version":version,"provides":[ALIAS]}))
        };
        let mx_bare =
            |version: &str| leaf(json!({"schemaVersion":1,"id":"mixinextras","version":version}));
        let user = |id: &str, extra: Value, children: &[(&str, &[u8])]| {
            let mut metadata = json!({"schemaVersion":1,"id":id,"version":"1.0.0"});
            for (key, value) in extra.as_object().unwrap() {
                metadata[key] = value.clone();
            }
            nest(metadata, children)
        };
        // Every folder also holds a plain mod with the launch's entrypoint.
        let host = leaf(
            json!({"schemaVersion":1,"id":"host_mod","version":"1.0.0","entrypoints":{"main":["x.Main"]}}),
        );
        let case = |name, watch, fabric, decaf_runs, mut jars: Vec<(&'static str, Vec<u8>)>| {
            jars.push(("host_mod", host.clone()));
            JijCase {
                name,
                watch,
                fabric,
                decaf_runs,
                jars,
            }
        };
        let none = json!({});
        let real_054 = leaf(
            json!({"schemaVersion":1,"id":"mixinextras","provides":[ALIAS],"version":"0.5.4",
            "environment":"*","mixins":["mixinextras.init.mixins.json"],"depends":{"fabricloader":">=0.14.25"}}),
        );
        let inner = leaf(json!({"schemaVersion":1,"id":"inner","version":"1.0.0"}));
        vec![
            // (a), (b): older nested copies give way to the loader's own 0.5.5.
            case(
                "a_054_alias",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                )],
            ),
            case(
                "a_054_noalias",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx_bare("0.5.4"))]),
                )],
            ),
            case(
                "a_041_alias",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx("0.4.1"))]),
                )],
            ),
            case(
                "a_041_noalias",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx_bare("0.4.1"))]),
                )],
            ),
            case(
                "a_054_deep",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        none.clone(),
                        &[("mid", &user("mid", none.clone(), &[("mx", &mx("0.5.4"))]))],
                    ),
                )],
            ),
            case(
                "a_konkrete_054",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![("mod_a", user("mod_a", none.clone(), &[("mx", &real_054)]))],
            ),
            case(
                "a_prerelease_055",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx("0.5.5-beta.1"))]),
                )],
            ),
            case(
                "a_old_needs_more",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        none.clone(),
                        &[(
                            "mx",
                            &leaf(
                                json!({"schemaVersion":1,"id":"mixinextras","version":"0.5.4","provides":[ALIAS],"depends":{"fabricloader":">=99"}}),
                            ),
                        )],
                    ),
                )],
            ),
            case(
                "b_two_old",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_b",
                        user("mod_b", none.clone(), &[("mx", &mx("0.4.1"))]),
                    ),
                ],
            ),
            case(
                "b_two_same",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_b",
                        user("mod_b", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                ],
            ),
            case(
                "c_ge054",
                "mixinextras",
                "0.5.5 nested",
                true,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_c",
                        user("mod_c", json!({"depends":{"mixinextras":">=0.5.4"}}), &[]),
                    ),
                ],
            ),
            // (c): a range only the older copy satisfies selects it, or fails.
            case(
                "c_lt055",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_c",
                        user("mod_c", json!({"depends":{"mixinextras":"<0.5.5"}}), &[]),
                    ),
                ],
            ),
            case(
                "c_eq054",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_c",
                        user("mod_c", json!({"depends":{"mixinextras":"0.5.4"}}), &[]),
                    ),
                ],
            ),
            case(
                "c_alias_lt055",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_c",
                        user("mod_c", json!({"depends":{ALIAS:"<0.5.5"}}), &[]),
                    ),
                ],
            ),
            case(
                "c_self_lt055",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        json!({"depends":{"mixinextras":"<0.5.5"}}),
                        &[("mx", &mx("0.5.4"))],
                    ),
                )],
            ),
            case(
                "c_lt055_alone",
                "mixinextras",
                "error",
                false,
                vec![(
                    "mod_c",
                    user("mod_c", json!({"depends":{"mixinextras":"<0.5.5"}}), &[]),
                )],
            ),
            // (d): a copy at or above 0.5.5.
            case(
                "d_090",
                "mixinextras",
                "0.9.0 nested",
                false,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx("0.9.0"))]),
                )],
            ),
            case(
                "d_055",
                "mixinextras",
                "0.5.5 nested",
                false,
                vec![(
                    "mod_a",
                    user("mod_a", none.clone(), &[("mx", &mx("0.5.5"))]),
                )],
            ),
            // (e): breaks.
            case(
                "e_breaks_055",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_e",
                        user("mod_e", json!({"breaks":{"mixinextras":"0.5.5"}}), &[]),
                    ),
                ],
            ),
            case(
                "e_breaks_055_alone",
                "mixinextras",
                "none",
                false,
                vec![(
                    "mod_e",
                    user("mod_e", json!({"breaks":{"mixinextras":"0.5.5"}}), &[]),
                )],
            ),
            case(
                "e_breaks_alias",
                "mixinextras",
                "none",
                false,
                vec![
                    (
                        "mod_a",
                        user("mod_a", none.clone(), &[("mx", &mx("0.5.4"))]),
                    ),
                    (
                        "mod_e",
                        user("mod_e", json!({"breaks":{ALIAS:">=0.5.0"}}), &[]),
                    ),
                ],
            ),
            // A top-level copy beats the builtin one whatever its version.
            case(
                "f_root_054",
                "mixinextras",
                "0.5.4 root",
                false,
                vec![("mx", mx("0.5.4"))],
            ),
            // Another id providing MixinExtras.
            case(
                "g_fake_root",
                "mixinextras",
                "none",
                false,
                vec![(
                    "fake_mx",
                    user("fake_mx", json!({"provides":["mixinextras"]}), &[]),
                )],
            ),
            // Fabric keeps 0.5.5 here, but the shape is outside the allow-list: refused.
            case(
                "g_fake_nested",
                "mixinextras",
                "0.5.5 nested",
                false,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        none.clone(),
                        &[(
                            "fk",
                            &leaf(
                                json!({"schemaVersion":1,"id":"fake_mx","version":"0.1.0","provides":["mixinextras"]}),
                            ),
                        )],
                    ),
                )],
            ),
            case(
                "g_extra_provides_unused",
                "mixinextras",
                "0.5.5 nested",
                false,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        none.clone(),
                        &[(
                            "mx",
                            &leaf(
                                json!({"schemaVersion":1,"id":"mixinextras","version":"0.5.4","provides":[ALIAS,"extra_api"]}),
                            ),
                        )],
                    ),
                )],
            ),
            // An older copy that would load more wins: its own nested jars, or a needed alias.
            case(
                "h_old_nests",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![(
                    "mod_a",
                    user(
                        "mod_a",
                        none.clone(),
                        &[(
                            "mx",
                            &nest(
                                json!({"schemaVersion":1,"id":"mixinextras","version":"0.5.4","provides":[ALIAS]}),
                                &[("inner", &inner)],
                            ),
                        )],
                    ),
                )],
            ),
            case(
                "h_old_extra_provides",
                "mixinextras",
                "0.5.4 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user(
                            "mod_a",
                            none.clone(),
                            &[(
                                "mx",
                                &leaf(
                                    json!({"schemaVersion":1,"id":"mixinextras","version":"0.5.4","provides":[ALIAS,"extra_api"]}),
                                ),
                            )],
                        ),
                    ),
                    (
                        "mod_z",
                        user("mod_z", json!({"depends":{"extra_api":"*"}}), &[]),
                    ),
                ],
            ),
            // The same holds for any library: Decaf's nested selection refuses it.
            case(
                "x_lib_old_nests",
                "libx",
                "1.0.0 nested",
                false,
                vec![
                    (
                        "mod_a",
                        user(
                            "mod_a",
                            none.clone(),
                            &[(
                                "lib",
                                &leaf(json!({"schemaVersion":1,"id":"libx","version":"2.0.0"})),
                            )],
                        ),
                    ),
                    (
                        "mod_b",
                        user(
                            "mod_b",
                            none.clone(),
                            &[(
                                "lib",
                                &nest(
                                    json!({"schemaVersion":1,"id":"libx","version":"1.0.0"}),
                                    &[("inner", &inner)],
                                ),
                            )],
                        ),
                    ),
                ],
            ),
        ]
    }

    /// Write a case's jars to `<dir>/<name>/mods` and return their paths, sorted.
    fn jij_folder(dir: &Archives, case: &JijCase) -> Vec<String> {
        let mods = dir.0.join(case.name).join("mods");
        fs::create_dir_all(&mods).unwrap();
        let mut paths: Vec<String> = case
            .jars
            .iter()
            .map(|(name, bytes)| {
                let path = mods.join(format!("{name}.jar"));
                fs::write(&path, bytes).unwrap();
                path.to_string_lossy().into_owned()
            })
            .collect();
        paths.sort();
        paths
    }

    /// hotspot-mixinextras-jij: Decaf launches exactly the cases where Fabric Loader 0.20.1
    /// keeps its own MixinExtras 0.5.5, with every nested copy dropped (no selected jar is a
    /// `mixinextras`), and refuses the rest at resolve.
    #[test]
    fn nested_mixinextras_gives_way_to_the_builtin_only_where_fabric_proves_it() {
        let dir = Archives::new().unwrap();
        for case in jij_cases() {
            if case.decaf_runs {
                assert_eq!(
                    case.fabric, "0.5.5 nested",
                    "{}: Decaf may run only Fabric's 0.5.5",
                    case.name
                );
            }
            let paths = jij_folder(&dir, &case);
            match prepare_staged(&paths, "main", &[], false) {
                Ok((_, _, plan)) => {
                    assert!(case.decaf_runs, "{}: launched, must refuse", case.name);
                    for path in &plan.paths {
                        let metadata = crate::mixin::fabric_metadata(path).unwrap();
                        assert_ne!(
                            metadata["id"], "mixinextras",
                            "{}: {path} selected",
                            case.name
                        );
                    }
                }
                Err(refusal) => {
                    assert!(
                        !case.decaf_runs,
                        "{}: refused, must run: {} {}",
                        case.name, refusal.stage, refusal.reason
                    );
                    assert_eq!(
                        refusal.stage, "resolve",
                        "{}: {}",
                        case.name, refusal.reason
                    );
                }
            }
        }
    }

    /// The `fabric` column above against the real Fabric Loader 0.20.1 resolver
    /// (`tests/oracle/JijOracle.java`: its discovery, the loader's own nested MixinExtras
    /// 0.5.5 included, then `ModResolver.resolve`). Needs `DECAF_FABRIC_LOADER_JAR` and
    /// `DECAF_FABRIC_ASM_CP` (ASM 9, which the loader links against) and `java`. Pure loader
    /// code: no game classes, no network.
    #[test]
    #[ignore = "needs DECAF_FABRIC_LOADER_JAR, DECAF_FABRIC_ASM_CP and java"]
    fn nested_mixinextras_table_is_fabric_loaders_answer() {
        let loader = std::env::var("DECAF_FABRIC_LOADER_JAR").expect("DECAF_FABRIC_LOADER_JAR");
        let asm = std::env::var("DECAF_FABRIC_ASM_CP").expect("DECAF_FABRIC_ASM_CP");
        let source =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle/JijOracle.java");
        let dir = Archives::new().unwrap();
        for case in jij_cases() {
            jij_folder(&dir, &case);
            let output = std::process::Command::new("java")
                .arg("-cp")
                .arg(format!("{loader}:{asm}"))
                .arg(&source)
                .arg(dir.0.join(case.name).join("mods"))
                .output()
                .expect("run java");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{}: {stdout}{}",
                case.name,
                String::from_utf8_lossy(&output.stderr)
            );
            let answer = if stdout.starts_with("error") {
                "error".to_owned()
            } else {
                stdout
                    .lines()
                    .find_map(|line| line.strip_prefix(&format!("{} ", case.watch)))
                    .unwrap_or("none")
                    .to_owned()
            };
            assert_eq!(answer, case.fabric, "{}: {stdout}", case.name);
        }
    }

    /// What Decaf does with a [`ResolveCase`], against Fabric's answer.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Decaf {
        /// Launches exactly Fabric's set, less the nested host-provided modules the host serves
        /// itself (Fabric API's modules).
        Same,
        /// Refuses at `resolve`. Allowed whatever Fabric does: Decaf may refuse more.
        Refuses,
        /// Fabric refuses "requires fabric-api, which is missing"; the host's own Fabric API
        /// surface stands in for it, and Decaf launches (`final_set_problem`'s one documented
        /// exception).
        HostStandsIn,
    }

    /// One real-pack resolve scenario: a mods folder, Fabric Loader 0.20.1's answer
    /// (`tests/oracle/RealpackOracle.java resolve <dir> SERVER`, builtins and entrypoint
    /// lines left out: `id version root|nested` per selected mod, sorted, or `error`), and what
    /// Decaf does.
    struct ResolveCase {
        name: &'static str,
        fabric: &'static [&'static str],
        decaf: Decaf,
        jars: Vec<(&'static str, Vec<u8>)>,
    }

    /// The real-pack review round's resolver shapes (B1-B4 and the final-set check), each
    /// recorded from the real loader. A root gets a `main` entrypoint so Decaf has a stage to
    /// plan; Fabric does not load entrypoint classes to resolve.
    fn resolve_cases() -> Vec<ResolveCase> {
        fn mod_json(id: &str, version: &str, extra: Value) -> Value {
            let mut metadata = json!({"schemaVersion": 1, "id": id, "version": version});
            for (key, value) in extra.as_object().unwrap() {
                metadata[key] = value.clone();
            }
            metadata
        }
        fn jar(metadata: Value, children: &[(&str, &[u8])]) -> Vec<u8> {
            let mut metadata = metadata;
            if !children.is_empty() {
                metadata["jars"] = children
                    .iter()
                    .map(|(name, _)| json!({"file": format!("META-INF/jars/{name}.jar")}))
                    .collect();
            }
            let paths: Vec<String> = children
                .iter()
                .map(|(name, _)| format!("META-INF/jars/{name}.jar"))
                .collect();
            let files: Vec<(&str, &[u8])> = paths
                .iter()
                .zip(children)
                .map(|(path, (_, bytes))| (path.as_str(), *bytes))
                .collect();
            archive(metadata, &files)
        }
        let root = |id: &str, version: &str, extra: Value, children: &[(&str, &[u8])]| {
            let mut metadata = mod_json(id, version, extra);
            metadata["entrypoints"] = json!({"main": [format!("x.{id}")]});
            jar(metadata, children)
        };
        let leaf = |id: &str, version: &str, extra: Value| jar(mod_json(id, version, extra), &[]);
        let none = json!({});
        // The same bytes, nested under two parents (B2).
        let shared_leaf = leaf("leaf", "1", none.clone());
        let mid = jar(
            mod_json("mid", "1", json!({"depends": {"nope": "*"}})),
            &[("leaf", &shared_leaf)],
        );
        let host_case = |base: Value| {
            vec![
                (
                    "fabric-api",
                    root(
                        "fabric-api",
                        "0.168.0",
                        none.clone(),
                        &[("base", &leaf("fabric-api-base", "2.1.0", base))],
                    ),
                ),
                (
                    "aa",
                    root(
                        "aa",
                        "1",
                        none.clone(),
                        &[("lib", &leaf("aaa_lib", "1.0.0", none.clone()))],
                    ),
                ),
                (
                    "bb",
                    root(
                        "bb",
                        "1",
                        none.clone(),
                        &[(
                            "lib",
                            &leaf(
                                "aaa_lib",
                                "2.0.0",
                                json!({"depends": {"fabric-api-base": "*"}}),
                            ),
                        )],
                    ),
                ),
            ]
        };
        let pair = |a: Value, b_version: &str, b: Value| {
            vec![
                ("aa", root("aa", "1", a, &[])),
                ("bb", root("bb", b_version, b, &[])),
            ]
        };
        vec![
            // B1: a module needing a Fabric API id, with no Fabric API anywhere, is left out.
            ResolveCase {
                name: "host_module_without_fabric_api",
                fabric: &["cca 8 root"],
                decaf: Decaf::Same,
                jars: vec![(
                    "cca",
                    root(
                        "cca",
                        "8",
                        none.clone(),
                        &[(
                            "base",
                            &leaf(
                                "cca-base",
                                "8",
                                json!({"depends": {"fabric-api-base": "*"}}),
                            ),
                        )],
                    ),
                )],
            },
            // B2: a child goes with its only parent; another live parent keeps it.
            ResolveCase {
                name: "orphan_of_pruned_parent",
                fabric: &["rr 1 root"],
                decaf: Decaf::Same,
                jars: vec![("rr", root("rr", "1", none.clone(), &[("mid", &mid)]))],
            },
            ResolveCase {
                name: "child_with_a_live_parent",
                fabric: &["leaf 1 nested", "r1 1 root", "r2 1 root"],
                decaf: Decaf::Same,
                jars: vec![
                    ("r1", root("r1", "1", none.clone(), &[("mid", &mid)])),
                    (
                        "r2",
                        root("r2", "1", none.clone(), &[("leaf", &shared_leaf)]),
                    ),
                ],
            },
            // B3: a `depends` on a client-only root is a suggestion on a server.
            ResolveCase {
                name: "depends_on_client_only_root",
                fabric: &["helper 1 nested", "srv 1 root"],
                decaf: Decaf::Same,
                jars: vec![
                    (
                        "client",
                        root("client", "1", json!({"environment": "client"}), &[]),
                    ),
                    (
                        "srv",
                        root(
                            "srv",
                            "1",
                            json!({"depends": {"client": "*"}}),
                            &[(
                                "helper",
                                &leaf("helper", "1", json!({"depends": {"client": "*"}})),
                            )],
                        ),
                    ),
                ],
            },
            // B4: only a host-provided candidate Fabric selects answers a `depends`.
            ResolveCase {
                name: "unprovable_host_candidate",
                fabric: &[
                    "aa 1 root",
                    "aaa_lib 1.0.0 nested",
                    "bb 1 root",
                    "fabric-api 0.168.0 root",
                ],
                decaf: Decaf::Same,
                jars: host_case(json!({"depends": {"nope": "*"}})),
            },
            ResolveCase {
                name: "proven_host_candidate",
                fabric: &[
                    "aa 1 root",
                    "aaa_lib 2.0.0 nested",
                    "bb 1 root",
                    "fabric-api 0.168.0 root",
                    "fabric-api-base 2.1.0 nested",
                ],
                decaf: Decaf::Same,
                jars: host_case(none.clone()),
            },
            // The final-set check: ranges, `breaks`, builtins and aliases.
            ResolveCase {
                name: "depends_range_not_met",
                fabric: &["error"],
                decaf: Decaf::Refuses,
                jars: pair(json!({"depends": {"bb": ">=2"}}), "1", none.clone()),
            },
            ResolveCase {
                name: "depends_range_met",
                fabric: &["aa 1 root", "bb 1.5 root"],
                decaf: Decaf::Same,
                jars: pair(json!({"depends": {"bb": ">=1 <2"}}), "1.5", none.clone()),
            },
            ResolveCase {
                name: "breaks_matches",
                fabric: &["error"],
                decaf: Decaf::Refuses,
                jars: pair(json!({"breaks": {"bb": "*"}}), "1", none.clone()),
            },
            ResolveCase {
                name: "breaks_misses",
                fabric: &["aa 1 root", "bb 1.0 root"],
                decaf: Decaf::Same,
                jars: pair(json!({"breaks": {"bb": "<1"}}), "1.0", none.clone()),
            },
            ResolveCase {
                name: "nested_version_too_old",
                fabric: &["error"],
                decaf: Decaf::Refuses,
                jars: vec![
                    (
                        "aa",
                        root(
                            "aa",
                            "1",
                            none.clone(),
                            &[("lib", &leaf("lib", "1.0", none.clone()))],
                        ),
                    ),
                    (
                        "cc",
                        root("cc", "1", json!({"depends": {"lib": ">=2"}}), &[]),
                    ),
                ],
            },
            ResolveCase {
                name: "builtin_range_not_met",
                fabric: &["error"],
                decaf: Decaf::Refuses,
                jars: vec![(
                    "aa",
                    root("aa", "1", json!({"depends": {"minecraft": ">=27"}}), &[]),
                )],
            },
            ResolveCase {
                name: "builtin_ranges_met",
                fabric: &["aa 1 root"],
                decaf: Decaf::Same,
                jars: vec![(
                    "aa",
                    root(
                        "aa",
                        "1",
                        json!({"depends": {"minecraft": "~26.3", "fabricloader": ">=0.20",
                                           "java": ">=21", "mixinextras": ">=0.5"}}),
                        &[],
                    ),
                )],
            },
            ResolveCase {
                name: "provides_answers_range",
                fabric: &["aa 1 root", "bb 2.1 root"],
                decaf: Decaf::Same,
                jars: pair(
                    json!({"depends": {"alias": ">=2"}}),
                    "2.1",
                    json!({"provides": ["alias"]}),
                ),
            },
            ResolveCase {
                name: "fabric_api_absent",
                fabric: &["error"],
                decaf: Decaf::HostStandsIn,
                jars: vec![(
                    "aa",
                    root("aa", "1", json!({"depends": {"fabric-api": "*"}}), &[]),
                )],
            },
            // Fabric leaves out a nested mod that breaks its own root; Decaf selects it and
            // then refuses the set (more than Fabric, never less).
            ResolveCase {
                name: "nested_breaks_root",
                fabric: &["aa 1 root"],
                decaf: Decaf::Refuses,
                jars: vec![(
                    "aa",
                    root(
                        "aa",
                        "1",
                        none.clone(),
                        &[("lib", &leaf("lib", "1", json!({"breaks": {"aa": "*"}})))],
                    ),
                )],
            },
        ]
    }

    /// Write a case's jars to `<dir>/<name>/mods` and return their paths, sorted.
    fn resolve_folder(dir: &Archives, case: &ResolveCase) -> Vec<String> {
        let mods = dir.0.join(case.name).join("mods");
        fs::create_dir_all(&mods).unwrap();
        let mut paths: Vec<String> = case
            .jars
            .iter()
            .map(|(name, bytes)| {
                let path = mods.join(format!("{name}.jar"));
                fs::write(&path, bytes).unwrap();
                path.to_string_lossy().into_owned()
            })
            .collect();
        paths.sort();
        paths
    }

    /// Real pack (review round): Decaf launches exactly Fabric's set or refuses at resolve, and
    /// never launches a set Fabric refuses, except where the host stands in for Fabric API
    /// ([`Decaf::HostStandsIn`]).
    #[test]
    fn resolve_cases_launch_fabrics_set_or_refuse() {
        let dir = Archives::new().unwrap();
        for case in resolve_cases() {
            let paths = resolve_folder(&dir, &case);
            let outcome = prepare_staged(&paths, "main", &[], false);
            match (case.decaf, outcome) {
                (Decaf::Same, Ok((_, _, plan))) => {
                    let mut selected: Vec<String> = plan
                        .paths
                        .iter()
                        .map(|path| {
                            let metadata = crate::mixin::fabric_metadata(path).unwrap();
                            let id = metadata["id"].as_str().unwrap().to_owned();
                            let version = metadata["version"].as_str().unwrap().to_owned();
                            format!("{id} {version}")
                        })
                        .collect();
                    selected.sort();
                    let expected: Vec<String> = case
                        .fabric
                        .iter()
                        .filter(|line| {
                            let id = line.split(' ').next().unwrap();
                            !(line.ends_with(" nested")
                                && dependencies::HOST_PROVIDED_MODS.contains(&id))
                        })
                        .map(|line| line.rsplit_once(' ').unwrap().0.to_owned())
                        .collect();
                    assert_eq!(selected, expected, "{}", case.name);
                }
                (Decaf::Refuses, Err(refusal)) => {
                    assert_eq!(
                        refusal.stage, "resolve",
                        "{}: {}",
                        case.name, refusal.reason
                    );
                }
                (Decaf::HostStandsIn, Ok(_)) => {
                    assert_eq!(case.fabric, ["error"], "{}", case.name);
                }
                (expected, Ok(_)) => panic!("{}: launched, expected {expected:?}", case.name),
                (expected, Err(refusal)) => panic!(
                    "{}: refused ({} {}), expected {expected:?}",
                    case.name, refusal.stage, refusal.reason
                ),
            }
        }
    }

    /// The `fabric` column above against the real Fabric Loader 0.20.1
    /// (`tests/oracle/RealpackOracle.java resolve`, server side). Needs
    /// `DECAF_FABRIC_LOADER_JAR`, `DECAF_FABRIC_ASM_CP` and `java`. Pure loader code: no game
    /// classes, no network (run it under `unshare -rn` anyway).
    #[test]
    #[ignore = "needs DECAF_FABRIC_LOADER_JAR, DECAF_FABRIC_ASM_CP and java"]
    fn resolve_cases_are_fabric_loaders_answer() {
        let loader = std::env::var("DECAF_FABRIC_LOADER_JAR").expect("DECAF_FABRIC_LOADER_JAR");
        let asm = std::env::var("DECAF_FABRIC_ASM_CP").expect("DECAF_FABRIC_ASM_CP");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/oracle/RealpackOracle.java");
        let dir = Archives::new().unwrap();
        for case in resolve_cases() {
            resolve_folder(&dir, &case);
            let output = std::process::Command::new("java")
                .arg("-cp")
                .arg(format!("{loader}:{asm}"))
                .arg(&source)
                .arg("resolve")
                .arg(dir.0.join(case.name).join("mods"))
                .arg("SERVER")
                .output()
                .expect("run java");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{}: {stdout}{}",
                case.name,
                String::from_utf8_lossy(&output.stderr)
            );
            let mut answer: Vec<&str> = if stdout.starts_with("error") {
                vec!["error"]
            } else {
                stdout
                    .lines()
                    .filter(|line| {
                        let id = line.split(' ').next().unwrap_or("");
                        !line.starts_with("ep ")
                            && !BUILTIN_MODS.iter().any(|(builtin, _)| *builtin == id)
                    })
                    .collect()
            };
            answer.sort();
            assert_eq!(answer, case.fabric, "{}: {stdout}", case.name);
        }
    }

    /// `env_disabled_answers` is a strict allow-list: schema version 1, an id nothing on this
    /// side has, a disabled mod of exactly that id, and a range that provably matches its
    /// version. Each other shape leaves the dependency missing.
    #[test]
    fn env_disabled_answers_only_a_matching_disabled_mod_of_an_undiscovered_id() {
        let metadata = json!({"schemaVersion": 1, "depends": {"keys": ">=1"}});
        let disabled = [("keys".to_owned(), Some("1.1.0".to_owned()))];
        let nothing = BTreeSet::new();
        assert!(env_disabled_answers("keys", &metadata, &nothing, &disabled));
        // A version the range leaves out, or none at all.
        let old = [("keys".to_owned(), Some("0.9".to_owned()))];
        assert!(!env_disabled_answers("keys", &metadata, &nothing, &old));
        let unversioned = [("keys".to_owned(), None)];
        assert!(!env_disabled_answers(
            "keys",
            &metadata,
            &nothing,
            &unversioned
        ));
        // A candidate on this side has the id (`findCompatibleSet` keeps the dependency hard).
        let discovered = BTreeSet::from(["keys".to_owned()]);
        assert!(!env_disabled_answers(
            "keys",
            &metadata,
            &discovered,
            &disabled
        ));
        // Not schema version 1 (the downgrade is for schema versions below 2; Decaf reads
        // only 1 exactly).
        let v0 = json!({"depends": {"keys": ">=1"}});
        assert!(!env_disabled_answers("keys", &v0, &nothing, &disabled));
        // Another id, a different spelling, or no `depends` entry for it.
        let other = [("Keys".to_owned(), Some("1.1.0".to_owned()))];
        assert!(!env_disabled_answers("keys", &metadata, &nothing, &other));
        assert!(!env_disabled_answers(
            "absent", &metadata, &nothing, &disabled
        ));
        // A range Decaf cannot read.
        let unreadable = json!({"schemaVersion": 1, "depends": {"keys": 7}});
        assert!(!env_disabled_answers(
            "keys",
            &unreadable,
            &nothing,
            &disabled
        ));
    }

    #[test]
    fn dependencies_a_sibling_alias_or_the_host_answers_do_not_refuse() {
        let dir = Archives::new().unwrap();
        let lib = root(
            &dir,
            "lib",
            json!({"id":"lib","version":"1","provides":["libalias"],
            "entrypoints":{"main":["x.Lib"]}}),
        );
        let user = root(
            &dir,
            "user",
            json!({"id":"user","version":"1",
            "depends":{"lib":"*","libalias":"*","fabric-api":"*","fabric-api-base":"*",
                       "fabricloader":"*","minecraft":"*","java":"*"},
            "entrypoints":{"main":["x.User"]}}),
        );
        let (_, _, plan) = prepare(&[lib, user], "main", &[], false).unwrap();
        // Mod-id order: `lib` sorts before `user`.
        assert_eq!(
            plan.entries
                .iter()
                .map(|(_, e)| e.class.as_str())
                .collect::<Vec<_>>(),
            ["x.Lib", "x.User"]
        );
    }

    /// A resolved set that declares nothing for the side is the one "no entrypoint" refusal.
    /// A dedicated server runs `main` then `server` (`Hooks.startServer`), a client `main`
    /// then `client` (`Hooks.startClient`); no other key runs for `fabric`/`fabric-client`.
    #[test]
    fn a_resolved_set_with_no_entrypoint_for_the_side_is_a_discover_refusal() {
        let dir = Archives::new().unwrap();
        let both = root(
            &dir,
            "both",
            json!({"id":"both","version":"1","entrypoints":{"client":["x.Client"]}}),
        );
        assert_eq!(
            refusal(std::slice::from_ref(&both), "fabric"),
            ("discover", "no fabric entrypoint".to_owned())
        );
        assert_eq!(
            refusal(std::slice::from_ref(&both), "server"),
            ("discover", "no server entrypoint".to_owned())
        );
        let (_, _, plan) = prepare(&[both], "fabric-client", &[], false).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].0, "client");
    }

    /// Fabric Loader skips a mod whose `environment` excludes the side
    /// (`ModEnvironment.matches`, the mod lands in `envDisabledMods`). A server launch of only
    /// client-only mods has no mod to load, which is a refusal of the load, not of discovery.
    #[test]
    fn a_client_only_mod_is_skipped_on_the_server() {
        let dir = Archives::new().unwrap();
        let client_only = root(
            &dir,
            "co",
            json!({"id":"co","version":"1","environment":"client",
            "entrypoints":{"client":["x.Client"]}}),
        );
        assert_eq!(
            refusal(std::slice::from_ref(&client_only), "fabric"),
            ("load", "no Fabric mod for this side".to_owned())
        );
        let main = root(
            &dir,
            "all",
            json!({"id":"all","version":"1","entrypoints":{"main":["x.Main"]}}),
        );
        // Alongside a mod that loads on the server, the client-only one contributes nothing.
        let (_, _, plan) =
            prepare(&[client_only.clone(), main.clone()], "fabric", &[], false).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].1.class, "x.Main");
        // On a client it loads.
        let (_, _, plan) = prepare(&[client_only, main], "fabric-client", &[], false).unwrap();
        assert_eq!(plan.entries.len(), 2);
    }
}
