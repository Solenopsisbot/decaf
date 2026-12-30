//! Assemble one shared Fabric class path from Decaf's checked resolver. A selected JiJ
//! archive is both a class path entry and an entrypoint provider.
use crate::bridge::bootstrap_hold::BootstrapPass;
use crate::bridge::bootstrap_window::DueCallback;
use horizon_native_java::{
    BootstrapUnit, Entrypoint, ExecutionBudget, FabricExactJar, FabricExactMod, FabricExactOrigin,
    FabricJarKind, Host, LinkedClassTable, MethodRef, MixinInjectionPlan, MixinSide,
    MixinSkipReason, ModLanguage, NativeJar, PlannedCallback, StdHost, dependencies,
    is_platform_class, plan_selected_bootstrap_injectors, run_selected_bootstrap_injectors,
};
use jni::JNIEnv;
use jni::objects::{JObject, JObjectArray, JValue};
use serde_json::{Value, json};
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
    /// Stage 1 (M13'): per-jar comma-separated sorted surviving root ancestor mod IDs, 1-to-1
    /// with `paths`, passed to `ModThreads.registerJarOwners` so nested/shared JiJ jars attribute
    /// to every surviving root mod that ships them (no `CodeSource`).
    jar_owner_mods: Vec<String>,
    /// (private class-path entry, presented jar path) pairs, in Loader's lookup order.
    /// An empty presentation marks an ambiguous or otherwise unprovable path.
    source_paths: Vec<String>,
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
    config_key: Option<String>,
    production_client: bool,
    play_client: bool,
    client_game_cwd: bool,
    client_version: Option<crate::fabric_config::ClientVersion>,
    /// Whether `minecraft`'s names root was made from the verified client jar
    /// (`builtin_roots.rs`).
    client_game_names: bool,
    /// `--fabric-install-view`, with the launch's own files in that folder as (private file,
    /// presented path) pairs: every launch jar, selected or not, and the loader's MixinExtras.
    install_view: Option<(Vec<String>, crate::fabric_config::InstallView)>,
    load_late: Option<String>,
    pub(super) empty_server_arguments: bool,
    side: &'static str,
    query_entries: Vec<String>,
    pub slots: Vec<i32>,
    pub nested_entrypoints: bool,
    pub bootstrap_failures: Vec<String>,
    /// (Mixin, handler) of each callback at the end of `Bootstrap.bootStrap()` that the
    /// interpreter's pass counted instead of running ([`left_at_bootstrap_tail`]): the only ones
    /// [`BootstrapTail`] may run.
    pub bootstrap_left: Vec<(String, String)>,
    /// Every callback of that pass, when the JVM runs them instead
    /// (`FabricConfig::bootstrap_in_jvm`); empty otherwise.
    bootstrap_planned: Vec<PlannedCallback>,
    /// What the interpreter's bootstrap pass left in the host (`bridge/bootstrap_hold.rs`).
    pub(crate) bootstrap_pass: BootstrapPass,
    pub entry_failures: BTreeMap<usize, String>,
    /// Resolve's steps, timed (`timing.resolve_steps` in the report).
    pub steps: crate::scale::Steps,
    /// Linked classes resolve left dormant (`StdHost::make_linked_classes_dormant`).
    pub dormant: usize,
    /// Time spent initializing game logging (`install_game_logging`) inside [`Plan::open`].
    pub game_logging_ms: f64,
    /// Realpack-r20: selected inputs, scan and declaration slots. A veto affects only
    /// file-epoch eligibility. [`Plan::open`] rechecks the inputs before installation.
    audit: Result<crate::fabric_api_audit::PlanAudit, String>,
    // Three selected source positions. The files are hashed at open, before
    // this launch can use the implementations in place of the parent shims.
    transfer_modules: Option<[usize; 3]>,
    // An optional extension. The three storage modules also work without it.
    object_builder_module: Option<usize>,
    /// Path to the loader's private, hash-verified registry sync copy.
    /// Check the active config against the final (possibly reordered) paths.
    registry_sync: Option<String>,
    /// The same copy on a client, where it only proves that the freeze follows the initializers.
    client_registry_sync: Option<String>,
    _archives: std::sync::Arc<Archives>,
}

const OBJECT_BUILDER: &str = "fabric-object-builder-api-v1";

fn object_builder_module<'a>(providers: impl Iterator<Item = Option<&'a str>>) -> Option<usize> {
    let mut positions = providers
        .enumerate()
        .filter_map(|(i, id)| (id == Some(OBJECT_BUILDER)).then_some(i));
    let first = positions.next()?;
    positions.next().is_none().then_some(first)
}

/// The local block entity builder has only been proven with the dedicated server's registries,
/// so a client keeps the shims' builder.
fn block_entity_builder_side(side: &str) -> bool {
    side == "SERVER"
}

const TRANSFER_MODULES: [&str; 3] = [
    "fabric-api-base",
    "fabric-api-lookup-api-v1",
    "fabric-transfer-api-v1",
];

fn transfer_modules<'a>(providers: impl Iterator<Item = Option<&'a str>>) -> Option<[usize; 3]> {
    let mut positions = [None; 3];
    for (i, id) in providers.enumerate() {
        if let Some(slot) = TRANSFER_MODULES.iter().position(|&name| Some(name) == id)
            && positions[slot].replace(i).is_some()
        {
            return None;
        }
    }
    let [Some(base), Some(lookup), Some(transfer)] = positions else {
        return None;
    };
    Some([base, lookup, transfer])
}

// Independent from the file epoch exemption. Loading these classes follows
// ordinary mod selection, weaving and rewriting. Verify all modules again
// after prepare. The loader also verifies the actual class path winners.
fn pinned_transfer_modules(paths: &[String], modules: [usize; 3]) -> bool {
    TRANSFER_MODULES
        .into_iter()
        .zip(modules)
        .all(|(id, index)| pinned_api_module(paths, id, index))
}

fn pinned_api_module(paths: &[String], id: &str, index: usize) -> bool {
    let pins = &crate::fabric_api_audit::audit().modules;
    let (Some(path), Some((_, expected))) = (paths.get(index), pins.get(id)) else {
        return false;
    };
    fs::File::open(path)
        .and_then(crate::file_digest::hash)
        .is_ok_and(|sha| Some(sha) == parse_transfer_digest(expected))
}

fn parse_transfer_digest(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut bytes = [0; 32];
    for (slot, pair) in bytes.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

impl Plan {
    pub(crate) fn matches_production_client(
        &self,
        config_key: &str,
        load_late: Option<&str>,
    ) -> bool {
        self.side == "CLIENT"
            && self.production_client
            && self.config_key.as_deref() == Some(config_key)
            && self.load_late.as_deref() == load_late
    }

    /// The checks of `--fabric-client-version-jar` and `--fabric-install-view` that need no
    /// session, for an owner that can still give the pack back. Runs no mod code, and
    /// [`Plan::open`] still makes its own. `Ok` says whether this pack has the mod that reads the
    /// client version.
    pub(crate) fn check_client_inputs(
        &self,
        env: &mut JNIEnv,
        facts: &crate::facts::Facts,
    ) -> Result<bool, String> {
        if self.client_version.is_some() && !facts.pinned_fabric_surface() {
            return Err("client version requires the pinned Fabric facts".into());
        }
        if let Some((launch, view)) = &self.install_view {
            let view = env
                .byte_array_from_slice(view.bytes())
                .map_err(|e| e.to_string())?;
            let launch = crate::jstrings(env, launch)?;
            let selected = crate::jstrings(env, &self.source_paths)?;
            env.new_object(
                "decaf/rt/FabricInstall",
                "([B[Ljava/lang/String;[Ljava/lang/String;)V",
                &[
                    JValue::Object(&view),
                    JValue::Object(&launch),
                    JValue::Object(&selected),
                ],
            )
            .map_err(|_| crate::java_error(env))?;
        }
        Ok(self.client_version.is_some())
    }

    /// Re-allocate all owned buffers of this plan onto the current thread's
    /// allocator arena so it does not pin pages in the ephemeral resolve arena.
    fn rehome(self) -> Self {
        Self {
            paths: self.paths.to_vec(),
            jar_owner_mods: self.jar_owner_mods.to_vec(),
            source_paths: self.source_paths.to_vec(),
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
            config_key: self.config_key.clone(),
            production_client: self.production_client,
            play_client: self.play_client,
            client_game_cwd: self.client_game_cwd,
            client_version: self.client_version.clone(),
            client_game_names: self.client_game_names,
            install_view: self.install_view.clone(),
            load_late: self.load_late.clone(),
            empty_server_arguments: self.empty_server_arguments,
            side: self.side,
            query_entries: self.query_entries.to_vec(),
            slots: self.slots.clone(),
            nested_entrypoints: self.nested_entrypoints,
            bootstrap_failures: self.bootstrap_failures.to_vec(),
            bootstrap_left: self.bootstrap_left.to_vec(),
            bootstrap_planned: self.bootstrap_planned.to_vec(),
            bootstrap_pass: self.bootstrap_pass,
            entry_failures: self
                .entry_failures
                .iter()
                .map(|(k, v)| (*k, v.clone()))
                .collect(),
            steps: self.steps.rehome(),
            dormant: self.dormant,
            game_logging_ms: self.game_logging_ms,
            audit: self.audit.clone(),
            transfer_modules: self.transfer_modules,
            object_builder_module: self.object_builder_module,
            registry_sync: self.registry_sync.clone(),
            client_registry_sync: self.client_registry_sync.clone(),
            _archives: self._archives,
        }
    }

    /// Everything resolve decided, for comparing two builds (`DECAF_RESOLVE_ONLY`): the class
    /// path, entrypoints and slots, the five guard lists, the Mixin rows and both failure
    /// lists. Identical JSON means the JVM is handed the identical launch.
    pub fn decisions_json(&self) -> Value {
        json!({
            "paths": self.paths.len(),
            "resolver_empty_server_arguments": self.empty_server_arguments,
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
            "bootstrap_left": self.bootstrap_left,
            "entry_failures": self.entry_failures,
        })
    }

    /// Open the mod loader in the JVM. H7: this also registers the weaver's counted-call
    /// native first, and afterwards adds a failed Mixin open or config selection to
    /// [`Plan::bootstrap_failures`], so every launcher that opens a plan stops before the
    /// entrypoints the same way (docs/hotspot/mixin.md, "For launchers").
    pub fn open(&mut self, env: &mut JNIEnv, facts: &JObject) -> Result<(), String> {
        crate::mixin::register(env)?;
        // Realpack-r20: before any entrypoint can be counted.
        let audit = self
            .audit
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|plan| plan.checked(&self.paths));
        let pinned_facts = crate::bridge::try_with(|s| {
            s.fabric_api_audit.install(audit);
            s.install_registry_sync(false);
            s.install_root_walk(None);
            s.pinned_fabric_surface()
        })
        .map_err(|e| format!("installing Fabric API audit: {e:?}"))?;
        crate::mixin::game::pend()?;
        // Fabric leaves Log4j to Mojang's log4j2.xml on a server and the launcher's
        // client-1.21.2.xml on a client (docs/hotspot/sandbox.md, "Game logging").
        let logging = if self.side == "CLIENT" {
            "CLIENT"
        } else {
            "SERVER"
        };
        let t_log = std::time::Instant::now();
        super::install_game_logging(env, logging)?;
        self.game_logging_ms = crate::ms(t_log);
        let jars = crate::jstrings(env, &self.paths)?;
        let owner_mods = crate::jstrings(env, &self.jar_owner_mods)?;
        env.call_static_method(
            "decaf/rt/sandbox/ModThreads",
            "registerJarOwners",
            "([Ljava/lang/String;[Ljava/lang/String;)V",
            &[JValue::Object(&jars), JValue::Object(&owner_mods)],
        )
        .map_err(|_| crate::java_error(env))?;
        let refused = crate::jstrings(env, &self.refused_classes)?;
        let counted = crate::jstrings(env, &self.counted_classes)?;
        let weave_refused = crate::jstrings(env, &self.weave_refused)?;
        let weave_counted = crate::jstrings(env, &self.weave_counted)?;
        let plugin_counted = crate::jstrings(env, &self.plugin_counted)?;
        let side = env.new_string(self.side).map_err(|e| e.to_string())?;
        let mixin_rows = crate::jstrings(env, &self.mixin_rows)?;
        let declared = crate::jstrings(env, &self.query_entries)?;
        // Both names roots require the same client marker and Fabric loader shims.
        // The names root requires the verified game jar. The separate version.json
        // input is private to IMBlocker's plugin and can be absent on a valid client.
        let names_shims = (self.side == "SERVER" || self.client_game_names)
            && pinned_facts
            && env
                .call_static_method(
                    "decaf/rt/fabric/FabricClassLoader",
                    "pinnedServerShims",
                    "()Z",
                    &[],
                )
                .and_then(|value| value.z())
                .map_err(|_| crate::java_error(env))?;
        let pinned_server = self.side == "SERVER" && names_shims;
        self.empty_server_arguments &= pinned_server;
        crate::bridge::try_with(|s| s.empty_server_arguments = self.empty_server_arguments)
            .map_err(|e| format!("installing Fabric server arguments: {e:?}"))?;
        // The server uses its pinned index. A client must have supplied the
        // verified game jar. Withdraw either root before entrypoints if the
        // route table or the Fabric shims differ.
        if !names_shims {
            crate::bridge::try_with(|s| s.withdraw_unpinned_game_names())
                .map_err(|e| format!("withdrawing the minecraft names root: {e:?}"))?;
        }
        // Both sides run the same lookup and storage classes over the same combined shim release,
        // so the proof is the selected modules' and shims' bytes, not the side.
        let transfer = crate::bridge::try_with(|s| s.supports_transfer_api())
            .map_err(|e| format!("checking transfer API surface: {e:?}"))?
            && self
                .transfer_modules
                .is_some_and(|m| pinned_transfer_modules(&self.paths, m));
        let digest = env
            .new_string(self.config_key.as_deref().unwrap_or(""))
            .map_err(|e| e.to_string())?;
        let late = match &self.load_late {
            Some(value) => JObject::from(env.new_string(value).map_err(|e| e.to_string())?),
            None => JObject::null(),
        };
        let block_entities = transfer
            && block_entity_builder_side(self.side)
            && self
                .object_builder_module
                .is_some_and(|i| pinned_api_module(&self.paths, OBJECT_BUILDER, i));
        let sources = crate::jstrings(env, &self.source_paths)?;
        let version = match &self.client_version {
            Some(_) if !pinned_facts => {
                return Err("client version requires the pinned Fabric facts and routes".into());
            }
            Some(input) => JObject::from(
                env.byte_array_from_slice(input.bytes())
                    .map_err(|e| e.to_string())?,
            ),
            None => JObject::null(),
        };
        let (launch, view) = match &self.install_view {
            Some((launch, view)) => (
                JObject::from(crate::jstrings(env, launch)?),
                JObject::from(
                    env.byte_array_from_slice(view.bytes())
                        .map_err(|e| e.to_string())?,
                ),
            ),
            None => (JObject::null(), JObject::null()),
        };
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "open",
            concat!(
                "([Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;",
                "[Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;",
                "[Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;",
                "ZZZZZZ[Ljava/lang/String;[B[Ljava/lang/String;[BZ)V"
            ),
            &[
                JValue::Object(&jars),
                JValue::Object(facts),
                JValue::Object(&refused),
                JValue::Object(&counted),
                JValue::Object(&weave_refused),
                JValue::Object(&weave_counted),
                JValue::Object(&plugin_counted),
                JValue::Object(&side),
                JValue::Object(&mixin_rows),
                JValue::Object(&declared),
                JValue::Object(&digest),
                JValue::Object(&late),
                JValue::Bool(u8::from(pinned_server)),
                JValue::Bool(u8::from(self.empty_server_arguments)),
                JValue::Bool(u8::from(transfer)),
                JValue::Bool(u8::from(block_entities)),
                JValue::Bool(u8::from(self.production_client)),
                JValue::Bool(u8::from(self.play_client)),
                JValue::Object(&sources),
                JValue::Object(&version),
                JValue::Object(&launch),
                JValue::Object(&view),
                JValue::Bool(u8::from(self.client_game_cwd)),
            ],
        )
        .map_err(|_| crate::java_error(env))?;
        self.bootstrap_failures
            .extend(crate::mixin::start_failure(env)?);
        // w1220-p1b: Mixin's selection is final here (`mixin::game`).
        crate::mixin::game::install(env, &self.paths, &self.mixin_rows);
        if self.bootstrap_failures.is_empty()
            && let Some(path) = self.registry_sync.as_deref()
            && registry_sync_selected(path, &self.paths, &self.mixin_rows)
        {
            let plan = root_plan(&self.paths, &self.mixin_rows);
            if horizon_native_java::epoch_ladder::on() {
                eprintln!("registry root plan={plan:?}");
            }
            let additions = plan.as_deref().and_then(root_additions);
            crate::bridge::try_with(|s| {
                s.install_registry_sync(true);
                s.install_root_walk(additions)
            })
            .map_err(|e| format!("installing registry sync: {e:?}"))?;
        }
        if horizon_native_java::epoch_ladder::on() {
            eprintln!(
                "simple registry client candidate={} bootstrap_failures={} paths={} mixin_fields={}",
                self.client_registry_sync.is_some(),
                self.bootstrap_failures.len(),
                self.paths.len(),
                self.mixin_rows.len()
            );
        }
        if self.bootstrap_failures.is_empty()
            && let Some(path) = self.client_registry_sync.as_deref()
            && registry_sync_selected(path, &self.paths, &self.mixin_rows)
        {
            let simple = client_simple_registry_plan(&self.paths, &self.mixin_rows);
            crate::bridge::try_with(|s| {
                s.install_delayed_freeze(true);
                if simple {
                    s.admit_client_simple_registries();
                }
                s.install_unrun_root_entries(if simple { CLIENT_ROOT_ENTRIES } else { &[] });
            })
            .map_err(|e| format!("installing delayed registry freeze: {e:?}"))?;
        }
        // The selection is final and no entrypoint has run.
        crate::mixin::game::extend_categories(env);
        Ok(())
    }

    /// Puts what mods added to stage `kind` after its declared entries, which start at `first`.
    /// Returns where they are in `entries`.
    pub(super) fn add_entries(
        &mut self,
        env: &mut JNIEnv,
        kind: &str,
        first: usize,
        entries: &mut Vec<(String, Entrypoint)>,
    ) -> Result<std::ops::Range<usize>, String> {
        let rows = added(env, kind)?;
        let declared = entries[first..]
            .iter()
            .take_while(|(stage, _)| stage == kind)
            .count();
        let end = first + declared;
        let new = end..end + rows.len();
        if rows.is_empty() {
            return Ok(new);
        }
        self.slots
            .splice(end..end, rows.iter().map(|(slot, _)| *slot));
        self.entry_failures = std::mem::take(&mut self.entry_failures)
            .into_iter()
            .map(|(index, why)| (index + if index < end { 0 } else { rows.len() }, why))
            .collect();
        entries.splice(
            end..end,
            rows.into_iter().map(|(_, entry)| (kind.to_owned(), entry)),
        );
        Ok(new)
    }
}

/// The server stages whose registries stay open the way the pinned registry sync leaves them:
/// `main`, with or without `server` after it, and the whole launch with `preLaunch` before both.
/// `preLaunch` runs before the game's bootstrap and never opens a registry window itself
/// (`State::set_registry_initialization`). It can still add a Mixin config, which the launch
/// answers with `State::keep_registry_sync_after_pre_launch`. Any other list is a probe.
fn registry_sync_stages(stages: &[&str]) -> bool {
    matches!(
        stages,
        ["main"] | ["main", "server"] | ["preLaunch", "main", "server"]
    )
}

/// `Entrypoints.added`: what mods put in the loader's own entrypoint storage under `kind`
/// (`LoaderStorage.java`), each with its slot. An error when they changed the storage in a way the
/// launch does not follow.
fn added(env: &mut JNIEnv, kind: &str) -> Result<Vec<(i32, Entrypoint)>, String> {
    let key = env.new_string(kind).map_err(|e| e.to_string())?;
    let rows = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "added",
            "(Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(&key)],
        )
        .and_then(|v| v.l())
        .map_err(|_| crate::java_error(env))?;
    let rows = crate::mixin::string_array(env, &rows.into())?;
    rows.chunks(4)
        .map(|row| {
            let [slot, class, method, _provider] = row else {
                return Err("a short row of an added entrypoint".to_owned());
            };
            let entry = Entrypoint {
                class: class.clone(),
                method: (!method.is_empty()).then(|| method.clone()),
                adapter: None,
            };
            Ok((slot.parse().map_err(|e| format!("{slot}: {e}"))?, entry))
        })
        .collect()
}

/// The failure of a stage no mod declares, if a mod added entries to it. The launch has no place
/// for that stage, so they did not run.
pub(super) fn added_to_undeclared(env: &mut JNIEnv, kind: &str) -> Option<String> {
    match added(env, kind) {
        Ok(rows) if rows.is_empty() => None,
        Ok(rows) => Some(format!(
            "{kind}: {} added entrypoints of a stage no mod declares did not run",
            rows.len()
        )),
        Err(why) => Some(format!("{kind}: {why}")),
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

/// Review of r5 (B5): `host`, with the jars' real bytes in its own resource table for every
/// metadata file a Fabric view rewrote ([`super::fabric_view::real_entries_of_path`]).
///
/// The view is for hnj's Mixin scan only (`parse_roots`, `parse_nested`), but hnj answers the
/// interpreter's `getResource`, `getResourceAsStream` and `getResources` from the same jar
/// models. It answers from the host's own table first, then from the linked jars in link order,
/// the first one that holds the name (`linked_resources.rs`): one copy for the whole class path,
/// as the JVM's class loader gives. The host's own table is seeded from the primary, and the
/// links are the other providers in order. So the copy it answers is the first provider's that
/// holds the name; when that provider's model is a view, its real bytes go in under the marker
/// the host already answers (the JVM loads `urls`, so that file is the one to read).
fn real_metadata(
    mut host: StdHost,
    providers: &[NativeJar],
    urls: &[String],
) -> Result<StdHost, Refusal> {
    use super::fabric_view::{MANIFEST, TOML_METADATA, real_entries_of_path};
    for name in TOML_METADATA.iter().chain([&MANIFEST]) {
        let Some(marker) = host.resource(name).map(str::to_owned) else {
            continue;
        };
        // `resource_names` is sorted, so the walk stops at the first name not before `name`.
        let Some(owner) = providers
            .iter()
            .position(|jar| jar.resource_names().find(|held| *held >= *name) == Some(*name))
        else {
            continue;
        };
        let real =
            real_entries_of_path(Path::new(&urls[owner])).map_err(|e| Refusal::at("seed", e))?;
        if let Some((_, bytes)) = real.into_iter().find(|(entry, _)| entry == name) {
            host = host
                .with_resource(*name, marker)
                .with_resource_bytes(*name, bytes);
        }
    }
    Ok(host)
}

pub(crate) fn resolve_worker_count(items: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::env::var("DECAF_RESOLVE_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(cores)
        .min(items)
        .max(1)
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
    let parse_one = |path: &str| {
        // H10 in-game r4 B5: a dual-loader jar whose NeoForge or Forge metadata names Mixin
        // configs is read from its Fabric view (`fabric_view`), in memory, so the model holds
        // only the configs Fabric applies. The JVM still loads the jar at `path`.
        let view = super::fabric_view::fabric_view_of_path(Path::new(path));
        if let Ok(Some(view)) = &view {
            return NativeJar::from_bytes(view).map_err(|e| format!("{path}: {e}"));
        }
        let jar = if lazy {
            NativeJar::from_path_lazy(Path::new(path))
        } else {
            NativeJar::from_path(Path::new(path))
        }
        .map_err(|e| format!("{path}: {e}"))?;
        // A jar the view could not read refuses with the parse's own error when it has one,
        // else with the view's: never a model that may hold another loader's configs.
        view.map(|_| jar)
    };
    let workers = resolve_worker_count(paths.len());
    if workers <= 1 {
        return paths.iter().map(|p| parse_one(p)).collect();
    }
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<NativeJar, String>>>> =
        paths.iter().map(|_| Mutex::new(None)).collect();
    let run_worker = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(path) = paths.get(i) else { break };
        let jar = parse_one(path);
        *slots[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(jar);
    };
    std::thread::scope(|scope| {
        // Spawn `workers - 1` extra threads and participate on this resolve thread so we
        // avoid allocating an extra 32 MiB stack and glibc arena.
        for _ in 1..workers {
            // Class parsing recurses through annotation values: the launcher's own stack, not
            // a default 2 MiB worker's.
            std::thread::Builder::new()
                .name("decaf-parse".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, run_worker)
                .expect("spawn a parse worker");
        }
        run_worker();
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

/// Move (or copy on cross-device fallback) each selected nested jar into `archives_dir` and
/// parse it in parallel across cores, returning results in exact `nested` order so error
/// Exact equivalent of `providers.iter().any(|p| p.contains_class(name))` once
/// `providers[1..]` have been linked into `linked`. `LinkedClassTable` intentionally
/// skips `PLATFORM_CLASS_ROOTS` (`net/fabricmc/`, `kotlin/`, `org/slf4j/`,
/// `org/apache/logging/log4j/`), so platform-rooted names fall back to scanning
/// `providers[1..]`.
fn provider_has_class(
    name: &str,
    primary: &NativeJar,
    providers: &[NativeJar],
    linked: &LinkedClassTable,
) -> bool {
    if primary.contains_class(name) {
        return true;
    }
    if is_platform_class(name) {
        providers[1..].iter().any(|p| p.contains_class(name))
    } else {
        linked.contains_key(name)
    }
}

/// Move `src` to `dst` and read its bytes, falling back to read+write when `fs::rename`
/// fails (e.g. `EXDEV` across mounts). `try_rename` is `true` in production and `false` in
/// tests exercising the fallback path directly.
fn move_or_copy_nested_bytes(src: &Path, dst: &Path, try_rename: bool) -> Result<Vec<u8>, String> {
    if try_rename && fs::rename(src, dst).is_ok() {
        fs::read(dst).map_err(|e| format!("{}: {e}", dst.display()))
    } else {
        let bytes = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
        fs::write(dst, &bytes).map_err(|e| format!("{}: {e}", dst.display()))?;
        Ok(bytes)
    }
}

/// One nested jar's parse result: the extracted file and its parsed jar, or why it was refused.
type NestedParse = Result<(PathBuf, NativeJar, bool), Refusal>;

// The selected module redirects Bootstrap.bootStrap to createContents,
// cancels repeated createContents and delays freeze until after the
// initializers. Hash the resolver's own bytes, before discarding them.
fn delayed_registry_freeze(id: &str, bytes: &[u8]) -> bool {
    use sha2::{Digest, Sha256};
    id == "fabric-registry-sync-v0"
        && format!("{:x}", Sha256::digest(bytes))
            == "b1045a1888b237af3c673d2a52bb68e1e1f0a8b65ba85b87aa266a41c913f229"
}

// A root walk also sees <clinit> injections. Pin every selected mixin
// provider and its ordered server config rows, including nested jars.
// Archive indices and extraction paths are incidental.
fn root_plan(paths: &[String], rows: &[String]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let (configs, remainder) = rows.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let mut digest = Sha256::new();
    let mut archives = std::collections::BTreeMap::new();
    for [provider, config, compatibility, index] in configs {
        if index == "-1"
            && provider == "mixinextras"
            && config == "mixinextras.init.mixins.json"
            && compatibility == "10000"
        {
            continue;
        }
        let path = paths.get(index.parse::<usize>().ok()?)?;
        let archive = match archives.entry(path) {
            std::collections::btree_map::Entry::Occupied(o) => *o.get(),
            std::collections::btree_map::Entry::Vacant(v) => *v.insert(
                fs::File::open(path)
                    .and_then(crate::file_digest::hash)
                    .ok()?,
            ),
        };
        digest.update(archive);
        for value in [provider, config, compatibility] {
            digest.update(value.as_bytes());
            digest.update([0]);
        }
    }
    Some(format!("{:x}", digest.finalize()))
}

/// What the reviewed [`root_plan`]s add to vanilla's root registry.
fn root_additions(plan: &str) -> Option<&'static [&'static str]> {
    match plan {
        // Fabric API 0.168.0, server.
        "71fd585285fc9847916ff5a703d25cec7065e5a6bb97c4e70a8a01ba931220d3" => Some(&[]),
        // 26.3 settled server. Repurposed Structures 7.8.5 injects at
        // BuiltInRegistries.<clinit> RETURN and runs RSConditionsRegistry.
        "7eb51614b94345e8f3c8a482feb85f66a7c2846d87883eb74869cca03c56dd2e"
        // The same archives in the order without `fabric.debug.loadLate`. Only the rows of C2ME and
        // Distant Horizons move. None of their Mixins targets BuiltInRegistries, MappedRegistry or
        // Bootstrap, so the handlers there keep their order among themselves.
        | "80ccdf35877e069a8518a4fbf0f76eb9c1de8890292f9adea1f83822df0b8375" => {
            Some(&["repurposed_structures:json_conditions"])
        }
        _ => None,
    }
}

/// The 26.3 client pack (198 launch jars, 389 selected with nested ones) whose every class
/// was scanned for code that can reach `BuiltInRegistries.registerSimple` and the registrations that
/// follow it. Two plain libraries (asyncutil 0.1.0, exp4j 0.4.8) come in two builds of one version;
/// Fabric selects the ones C2ME nests, and only that selection is admitted.
///
/// The Mixin rows are in Fabric's mod order, as [`crate::mixin::config_rows`] makes them. The
/// report's `mixin_configs` are in dependency order and give another digest.
///
/// What the review found, with every Mixin of these archives counted whether or not it applies:
/// * `registerSimple` has one handler, TerraBlender's, which acts only on `MATERIAL_RULE_TYPE`.
///   `internalRegister` and `checkBootstrapCalled` have none.
/// * the handlers in `MappedRegistry.<init>` and `register` bind the value, run entry-added
///   listeners, keep private side tables, or run Wover's element watchers, whose only key is
///   its biome data registry. None changes the new registry's entries or its identity.
/// * no class asks for the root registry's entry-added event. A refused entrypoint could otherwise
///   have hidden a listener, so the archives without Mixins are pinned as well.
const CLIENT_SIMPLE_REGISTRY_PATHS: usize = 389;
const CLIENT_SIMPLE_REGISTRY_PLAN: &str =
    "7f13136a5fcfbb8ab44834e36b25cd6edab94812f97d53afde6ba14979dbc48f";

/// Root entries of that same selection which its bootstrap pass leaves unrun: mixin, handler and
/// registry id.
///
/// Repurposed Structures 7.8.5 injects at `BuiltInRegistries.<clinit>` RETURN, in a required config
/// without a plugin. `RSConditionsRegistry.<clinit>` then runs `FabricRegistryBuilder.create(key)
/// .buildAndRegister()`, a plain `MappedRegistry` written to the root. That initializer has one
/// `return`, after `REGISTRY` is set, and a throw in it would end the launch. No other class in the
/// pack builds this id. Moog's Structure Lib injects there too, so the pass orders neither and
/// counts both.
const CLIENT_ROOT_ENTRIES: &[(&str, &str, &str)] = &[(
    "com/telepathicgrunt/repurposedstructures/mixins/resources/BuiltInRegistriesMixin",
    "repurposedstructures_initCustomRegistries",
    "repurposed_structures:json_conditions",
)];

/// Whether this client is the reviewed selection: every archive in class-path order, then
/// [`root_plan`]. The count is checked first, so another pack hashes nothing.
fn client_simple_registry_plan(paths: &[String], rows: &[String]) -> bool {
    if paths.len() != CLIENT_SIMPLE_REGISTRY_PATHS {
        return false;
    }
    let digest = selection_plan(paths, rows);
    let reviewed = digest.as_deref() == Some(CLIENT_SIMPLE_REGISTRY_PLAN);
    if horizon_native_java::epoch_ladder::on() {
        eprintln!("simple registry client plan={digest:?} reviewed={reviewed}");
    }
    reviewed
}

fn selection_plan(paths: &[String], rows: &[String]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for path in paths {
        let archive = fs::File::open(path)
            .and_then(crate::file_digest::hash)
            .ok()?;
        digest.update(archive);
    }
    digest.update(root_plan(paths, rows)?.as_bytes());
    Some(format!("{:x}", digest.finalize()))
}

// A matching mod id alone does not identify the hash-verified source.
// Resolve Mixin's actual path index again when the plan opens.
fn registry_sync_selected(source: &str, paths: &[String], rows: &[String]) -> bool {
    let (configs, remainder) = rows.as_chunks::<4>();
    let mut matching = configs
        .iter()
        .filter(|row| row[1] == "fabric-registry-sync-v0.mixins.json");
    let Some(row) = matching.next() else {
        return false;
    };
    remainder.is_empty()
        && matching.next().is_none()
        && row[0] == "fabric-registry-sync-v0"
        && row[3]
            .parse::<usize>()
            .ok()
            .and_then(|i| paths.get(i))
            .is_some_and(|path| path == source)
}

/// Parse the nested jars Fabric selected, in parallel when there are several. Results come
/// back in input order, so error reporting and provider ordering are identical to the serial
/// loop.
fn parse_nested(
    nested: &[super::real::Nested],
    url_base: usize,
    archives_dir: &Path,
    archives: &std::sync::Arc<Archives>,
) -> Vec<NestedParse> {
    if nested.is_empty() {
        return Vec::new();
    }
    let lazy = lazy_jars();
    let parse_one = |i: usize, item: &super::real::Nested| -> NestedParse {
        let file = archives_dir.join(format!("{}.jar", url_base + i));
        // `item.file` lives in `RealResolver`'s ephemeral 0700 folder on the same temp
        // filesystem and is dropped right after this loop. Moving it avoids writing all
        // nested jar bytes a second time; fall back to read+write if rename fails (e.g. EXDEV).
        let bytes = move_or_copy_nested_bytes(&item.file, &file, true)?;
        // lazyjars: the jar is read from the private copy so its entries stay on disk there;
        // the copy lives in `archives`, which the plan keeps through the last callback and the
        // jar's file source keeps until its last entry is dropped.
        // H10 in-game r4 B5: as a root jar (`parse_roots`), a nested dual-loader jar's model is
        // its Fabric view; `file`, which the JVM loads, keeps the bytes Fabric extracted.
        let view = super::fabric_view::fabric_view(&bytes);
        let jar = if let Ok(Some(view)) = &view {
            NativeJar::from_bytes(view)
        } else if lazy {
            let keep: std::sync::Arc<dyn std::any::Any + Send + Sync> = archives.clone();
            NativeJar::from_bytes_on_disk(&bytes, &file, Some(keep))
        } else {
            NativeJar::from_bytes(&bytes)
        }
        .map_err(|e| Refusal::at("load", format!("{}: {e}", item.origin)))?;
        // As for a root: a view error refuses, after the parse's own error.
        view.map_err(|e| Refusal::at("load", format!("{}: {e}", item.origin)))?;
        let registry_sync = delayed_registry_freeze(&item.id, &bytes);
        drop(bytes);
        same_mod(&jar, &item.id, &item.version, &item.origin)?;
        Ok((file, jar, registry_sync))
    };
    let workers = resolve_worker_count(nested.len());
    if workers <= 1 {
        return nested
            .iter()
            .enumerate()
            .map(|(i, item)| parse_one(i, item))
            .collect();
    }
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<NestedParse>>> = nested.iter().map(|_| Mutex::new(None)).collect();
    let run_worker = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(item) = nested.get(i) else { break };
        let res = parse_one(i, item);
        *slots[i].lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            std::thread::Builder::new()
                .name("decaf-parse-nested".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, run_worker)
                .expect("spawn a nested parse worker");
        }
        run_worker();
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(|p| p.into_inner())
                .expect("every nested jar parsed")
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
/// * `resolve`: the real Fabric Loader 0.20.1 refused the set (`loader::real`; the reason carries
///   its own "Some of your mods are incompatible with the game or each other!" message), or it
///   selected a set Decaf cannot run as selected (a MixinExtras other than the loader's own, a
///   builtin Decaf's host does not supply);
/// * `setup`: Fabric Loader 0.20.1's `setupMods` would fail: an entrypoint names an adapter no
///   selected mod declares (`Could not find adapter '<name>' (mod <id>!)`, realpack-r6);
/// * `seed`: Decaf could not seed its host or evaluate the load decisions for the selected set;
/// * `discover`: the set resolved, and the requested stages name no entrypoint on this side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub stage: &'static str,
    pub reason: String,
}

impl Refusal {
    pub(crate) fn at(stage: &'static str, reason: impl ToString) -> Self {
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
    game_jar: Option<&str>,
    selection: super::real::Selection,
    config: &crate::fabric_config::FabricConfig,
) -> Result<(NativeJar, StdHost, Plan), String> {
    prepare_staged(
        paths,
        kind,
        game_classes,
        loader_exact,
        game_jar,
        selection,
        config,
    )
    .map_err(String::from)
}

/// The side `kind` launches, as the real resolver takes it (`loader::real`).
pub fn side(kind: &str) -> &'static str {
    if stages(kind).0 { "CLIENT" } else { "SERVER" }
}

/// Prepare one launch of `paths` from the real loader's `selection` of them
/// (`loader::real::select_in_vm` or `select_in_process`, for the same paths and [`side`]).
///
/// `loader_exact` turns on HotSpot's exact loader surface (`StdHost::set_exact_fabric_mods`):
/// pass `loader::exact::loader_exact_shims_present` of the launch's facts, so it is on only
/// where every class it hands out has an exact shim.
///
/// `game_jar` is the SHA-256 of the server game jar the launch's facts were generated from
/// (`builtin_roots::server_game_jar`; `None` when it is not proven). Only the indexed 26.3 jar
/// gets the built-in `minecraft` names root (integration 1220a).
pub fn prepare_staged(
    paths: &[String],
    kind: &str,
    game_classes: &[&str],
    loader_exact: bool,
    game_jar: Option<&str>,
    selection: super::real::Selection,
    config: &crate::fabric_config::FabricConfig,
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
                    resolve(
                        paths,
                        kind,
                        game_classes,
                        loader_exact,
                        game_jar,
                        archives.clone(),
                        selection,
                        config,
                    )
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

/// Whether Decaf reads `jar` as the mod the real loader selected (`id` and `version`, as
/// Fabric's `ModCandidateImpl` reports them). Both read the same `fabric.mod.json`; a jar they
/// read differently refuses, since Decaf would launch a mod Fabric did not select.
///
/// Fabric reports a version as `Version.getFriendlyString()`, and Decaf holds the document's
/// text. Those are equal for a `StringVersion`; a `SemanticVersionImpl` prints its components
/// as integers, so `2026.04.01` reads back as `2026.4.1` (review round 3, B4). The version
/// matches when Fabric's text is Decaf's, or is what [`fabric_semantic_friendly`] makes of it.
fn same_mod(jar: &NativeJar, id: &str, version: &str, origin: &str) -> Result<(), Refusal> {
    let read = jar.fabric_version.as_deref();
    if jar.fabric_id.as_deref() == Some(id)
        && read.is_some_and(|read| {
            read == version || fabric_semantic_friendly(read).as_deref() == Some(version)
        })
    {
        return Ok(());
    }
    Err(Refusal::at(
        "load",
        format!(
            "{origin}: Fabric selected {id} {version}, but Decaf reads this jar as {} {}",
            jar.fabric_id.as_deref().unwrap_or("no id"),
            jar.fabric_version.as_deref().unwrap_or("no version")
        ),
    ))
}

/// `getFriendlyString()` of the `SemanticVersionImpl` Fabric Loader 0.20.1's
/// `VersionParser.parse(text, false)` builds from `text`, or `None` where it would build a
/// `StringVersion` (whose friendly string is `text`) or Decaf cannot be sure. The constructor
/// (javap, and checked against the real `VersionParser`): the build is everything after the
/// first `+`, unchecked; the prerelease everything after the first `-` before it, which must
/// be empty or dot-separated `[0-9A-Za-z-]+` identifiers; the rest is one or more
/// `.`-separated components, none empty, each an `Integer.parseInt` in range. The friendly
/// string joins the components as integers (`04` is `4`), then `-prerelease`, then `+build`.
/// Only ASCII digits are read: Java's `parseInt` takes other Unicode digits too (`１.2` is
/// `1.2`), and such a version stays `None`, so `same_mod` refuses it.
fn fabric_semantic_friendly(text: &str) -> Option<String> {
    let (rest, build) = match text.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (text, None),
    };
    let (core, prerelease) = match rest.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (rest, None),
    };
    if let Some(prerelease) = prerelease
        && !prerelease.is_empty()
        && !prerelease.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    let mut components = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        components.push(part.parse::<i32>().ok()?.to_string());
    }
    let mut friendly = components.join(".");
    if let Some(prerelease) = prerelease {
        friendly.push('-');
        friendly.push_str(prerelease);
    }
    if let Some(build) = build {
        friendly.push('+');
        friendly.push_str(build);
    }
    Some(friendly)
}

/// Fabric Loader 0.20.1's built-in mods: their metadata is `BuiltinModMetadata` (in a
/// `BuiltinMetadataWrapper`) or the loader's own document, never a jar of the run's, so a jar
/// claiming one of these ids is never answered exactly.
const LOADER_BUILTIN_IDS: &[&str] = &["java", "minecraft", "fabricloader", "mixinextras"];

/// realpack-r8: the install Decaf presents to mods. `FabricLoader.getGameDir()` answers
/// `/horizon/game`, and the mods folder is `/horizon/game/mods`: what a real 0.20.1 install
/// uses with no `fabric.modsFolder` property (`FabricLoaderImpl.getModsDirectory0` is
/// `gameDir.resolve("mods")`; `fabric_roots`' oracle asks it), and NeoForge's `FMLPaths.MODSDIR`
/// too. Every path a mod sees for a mod jar is that install's. realpack-r12: it was
/// `/horizon/mods` before, which needed `-Dfabric.modsFolder=/horizon/mods` and which no NeoForge
/// launch gives.
const HORIZON_MODS: &str = "/horizon/game/mods";
/// `FabricLoaderImpl.setup`: `gameDir.resolve(".fabric").resolve("processedMods")`, where
/// `ModCandidateImpl.copyToDir` puts every nested jar under its `getDefaultFileName()`.
const HORIZON_PROCESSED_MODS: &str = "/horizon/game/.fabric/processedMods";

/// realpack-r8: each root jar as Decaf holds it (its real path) and as the presented install
/// shows it. `ModDiscoverer` takes a mods-folder jar at `LoaderUtil.normalizeExistingPath(path)`
/// (`Path.toRealPath()`), which in that install is `/horizon/game/mods/<file name>`: the jar is a
/// plain file there. A path that is not UTF-8 or does not resolve, and a file name two root jars
/// share (one folder cannot hold both), has none: its origin and roots are counted.
fn presented_root_jars(root_paths: &[&str]) -> Vec<Option<FabricExactJar>> {
    let names: Vec<Option<&str>> = root_paths
        .iter()
        .map(|path| Path::new(path).file_name()?.to_str())
        .collect();
    let mut counts: std::collections::HashMap<&str, usize> =
        std::collections::HashMap::with_capacity(names.len());
    for name in names.iter().flatten() {
        *counts.entry(name).or_default() += 1;
    }
    root_paths
        .iter()
        .zip(&names)
        .map(|(path, name)| {
            let name = (*name)?;
            if counts.get(name).copied().unwrap_or(0) != 1 {
                return None;
            }
            let file = fs::canonicalize(path).ok()?.to_str()?.to_owned();
            Some(FabricExactJar {
                file,
                shown: format!("{HORIZON_MODS}/{name}"),
                kind: FabricJarKind::Placed,
            })
        })
        .collect()
}

/// Fabric's own folder in the presented game folder: `FabricLoaderImpl.setup`'s
/// `gameDir.resolve(".fabric")`, which holds `processedMods` ([`HORIZON_PROCESSED_MODS`]).
const HORIZON_FABRIC: &str = "/horizon/game/.fabric";

/// realpack-r9: the presented install's paths that hold files the file model does not, each to
/// be marked unknown (`StdHost::mark_presented_paths_unknown`): every launch jar where the mods
/// folder shows it (`/horizon/game/mods/<file>`, whether or not its roots are answered), and Fabric's
/// `.fabric` folder, where it extracts the Jar-in-Jar mods. A default-file-system call on one of
/// them, below one, or listing `/horizon/game/mods` or `/horizon/game`, is then counted: the real
/// loader's install holds those files, and the model would answer "absent" or write over them.
fn presented_unknown_paths(root_paths: &[&str]) -> Vec<String> {
    let mut paths: BTreeSet<String> = root_paths
        .iter()
        .filter_map(|path| Path::new(path).file_name()?.to_str())
        .map(|name| format!("{HORIZON_MODS}/{name}"))
        .collect();
    paths.insert(HORIZON_FABRIC.to_owned());
    paths.into_iter().collect()
}

/// realpack-r9: two Jar-in-Jar mods whose copies Fabric would give the same file name. 0.20.1's
/// `ModCandidateImpl.copyToDir` keeps an existing file of that name when its size matches the
/// candidate's and copies over it otherwise, so one of the two reads the other's bytes. Neither
/// mod's roots are answered: both are left counted.
fn drop_colliding_nested(jars: &mut [Option<FabricExactJar>], nested_from: usize) {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for jar in jars[nested_from..].iter().flatten() {
        *seen.entry(jar.shown.clone()).or_default() += 1;
    }
    for jar in &mut jars[nested_from..] {
        if jar.as_ref().is_some_and(|jar| seen[&jar.shown] > 1) {
            *jar = None;
        }
    }
}

/// A root jar's origin: what Fabric's `ModDiscoverer` makes of a jar in its mods folder, a
/// `PATH` origin over its real path, which in the presented install is the path
/// [`presented_root_jars`] shows (realpack-r8; it was the host's real path before).
fn root_origin(jar: &Option<FabricExactJar>) -> Option<FabricExactOrigin> {
    Some(FabricExactOrigin::Path(jar.as_ref()?.shown.clone()))
}

/// A selected nested jar's origin, from the real loader's own answer (`loader::real::Nested`).
/// `ModContainerImpl` builds a `NESTED` origin from `getParentMods().iterator().next()` and
/// `getLocalPath()`. By then `ModResolver.resolve` has taken every candidate it left out of the
/// parent set, so `parents` holds exactly the parents that survived selection. With one, the
/// parent is known. With more, the sorted ids omit Fabric's discovery order, so it stays counted.
///
/// The entry is another matter (review round 4). Discovery dedups nested jars by their bytes
/// across its scanning threads, so `getLocalPath()` is the entry name of whichever parent was
/// scanned first, dropped parents included, and resolution never revisits it. Where the real
/// resolver cannot show every discovered parent used the same name
/// (`Nested::entry_certain`), the entry is left out: `getParentSubLocation` and the origin's
/// `toString` are counted, `getParentModId` is still answered.
fn nested_origin(nested: &super::real::Nested) -> Option<FabricExactOrigin> {
    match nested.parents.as_slice() {
        [parent] if !parent.is_empty() => Some(FabricExactOrigin::Nested {
            parent: parent.clone(),
            entry: nested.entry_certain.then(|| nested.entry.clone()),
        }),
        _ => None,
    }
}

/// The containers whose metadata HotSpot answers exactly (`fabric_exact.rs` in
/// horizon-native-java, `docs/hotspot/fabric.md`, "ModContainer metadata"): each provider with a
/// strict schema-1 `fabric.mod.json` and an id that is not the loader's own, met once. Its
/// origin is exact too where Decaf can place it. A nested origin's parent must itself be a
/// provider of the run: Fabric names a parent *candidate's* id, and a parent that is one of the
/// loader's builtins is a case Decaf has not checked. Without a placeable origin the metadata
/// stays exact and `getOrigin` is counted (realpack-r5).
///
/// realpack-r7: `jars` (indexed like `providers`) is the file each one's root is opened over
/// (`FabricExactMod::jar`): a root jar's real path, a nested jar's private copy of Fabric's own
/// extracted copy. `None` leaves the container's path members counted.
fn exact_fabric_mods(
    providers: &[NativeJar],
    origins: &[Option<FabricExactOrigin>],
    jars: &[Option<FabricExactJar>],
) -> BTreeMap<String, FabricExactMod> {
    let ids: BTreeSet<&str> = providers
        .iter()
        .filter_map(|jar| jar.fabric_id.as_deref())
        .collect();
    let mut exact = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for ((jar, origin), file) in providers.iter().zip(origins).zip(jars) {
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
        // realpack-r5: the jar is the one Fabric selected (a root as given, a nested jar from
        // Fabric's own extracted copy), so its document is certain even where its origin is not
        // (two surviving parents, a parent that is no provider, a path that does not resolve).
        // Such a container's metadata is exact and its `getOrigin` counted.
        let origin = origin.clone().filter(|origin| {
            !matches!(origin, FabricExactOrigin::Nested { parent, .. } if !ids.contains(parent.as_str()))
        });
        if let Some(found) = jar.fabric_exact_mod(origin) {
            exact.insert(id.to_owned(), found.with_jar(file.clone()));
        }
    }
    // The loader's own mod: its metadata is the 0.20.1 jar's own document (exact), its origin
    // counted. A jar of the run claiming the id is the resolver's case, not answered here.
    if !seen.contains("fabricloader") {
        exact.insert("fabricloader".to_owned(), FabricExactMod::fabric_loader());
    }
    // The loader's nested MixinExtras (realpack-r5): `real::parse` refuses every selection in
    // which Fabric's `mixinextras` is not the loader's own 0.5.5 (`builtin` line), so in a
    // launch that runs its metadata is that jar's document (exact), its origin counted. A
    // provider of the run claiming the id never reaches here: `mixin::mixinextras_matches`
    // refuses it.
    if !seen.contains("mixinextras") {
        exact.insert("mixinextras".to_owned(), FabricExactMod::mixinextras());
    }
    exact
}

#[allow(
    clippy::too_many_arguments,
    reason = "prepare_staged's inputs plus the archive guard it owns"
)]
fn resolve(
    paths: &[String],
    kind: &str,
    game_classes: &[&str],
    loader_exact: bool,
    game_jar: Option<&str>,
    archives: std::sync::Arc<Archives>,
    selection: super::real::Selection,
    config: &crate::fabric_config::FabricConfig,
) -> Result<(NativeJar, StdHost, Plan), Refusal> {
    let mut steps = crate::scale::Steps::default();
    let (client, stages) = stages(kind);
    let side = if client { "CLIENT" } else { "SERVER" };
    // Decaf reads every launch jar, the ones Fabric leaves out too: one it cannot read, or one
    // with no `fabric.mod.json` (which Fabric would skip as a non-Fabric mod), refuses.
    let mut parsed = Vec::new();
    for (path, jar) in paths.iter().zip(parse_roots(paths)) {
        let jar = jar?;
        if !jar.has_fabric_metadata() {
            return Err(Refusal::at("load", format!("{path}: no fabric.mod.json")));
        }
        parsed.push(Some(jar));
    }
    // The real loader's selection (`loader::real`): the launch jars it selected, in launch order.
    // A jar that does not load on this side, or that Fabric left out, is not here.
    let mut roots = Vec::new();
    for (index, id, version) in &selection.roots {
        let jar = parsed[*index]
            .take()
            .ok_or("the real resolver selected a jar twice")?;
        same_mod(&jar, id, version, &paths[*index])?;
        roots.push((paths[*index].as_str(), jar));
    }
    drop(parsed);
    steps.mark("parse");
    let (root_paths, root_jars): (Vec<_>, Vec<_>) = roots.into_iter().unzip();
    if root_jars.is_empty() {
        return Err("no Fabric mod for this side".into());
    }
    let archives_dir = archives.create()?;
    let mut urls: Vec<String> = root_paths.iter().map(|s| s.to_string()).collect();
    let mut origins = urls.clone();
    let mut providers = root_jars;
    // hotspot-modmeta: where Fabric Loader 0.20.1 says each container came from, for the ones
    // Decaf can place exactly (`exact_fabric_mods`). Indexed like `providers`.
    // realpack-r7/r8: the jar Fabric opens as each one's root (`ModContainerImpl.obtainRootPath`
    // over the code source path), and where the presented install shows it. Indexed like
    // `providers`.
    let mut exact_jars: Vec<Option<FabricExactJar>> = presented_root_jars(&root_paths);
    let mut exact_origins: Vec<Option<FabricExactOrigin>> =
        exact_jars.iter().map(root_origin).collect();
    // The nested jars it selected, from Fabric's own extracted copies. The loader's own
    // MixinExtras is a builtin and not here; any other MixinExtras provider refuses below.
    let parsed_nested = parse_nested(&selection.nested, urls.len(), archives_dir, &archives);
    let mut registry_sync = None;
    for (nested, parsed) in selection.nested.iter().zip(parsed_nested) {
        let (file, jar, delayed) = parsed?;
        urls.push(file.to_string_lossy().into_owned());
        if delayed {
            registry_sync = urls.last().cloned();
        }
        origins.push(nested.origin.clone());
        providers.push(jar);
        exact_origins.push(nested_origin(nested));
        // realpack-r8: a nested jar's root is a zip file system over Fabric's extracted copy,
        // `<gameDir>/.fabric/processedMods/<getDefaultFileName()>`. `RealResolver` extracted
        // with Fabric's own `copyToDir`, so `nested.file`'s name is that name; the presented
        // install shows it under `/horizon/game`, and Decaf reads its private copy.
        exact_jars.push(
            nested
                .file
                .file_name()
                .and_then(|name| name.to_str())
                .zip(file.to_str())
                .map(|(name, copy)| FabricExactJar {
                    file: copy.to_owned(),
                    shown: format!("{HORIZON_PROCESSED_MODS}/{name}"),
                    kind: FabricJarKind::Placed,
                }),
        );
    }
    // Stage 1 (M13'): compute surviving root ancestor mod IDs for every jar in `urls`
    // (1-to-1 with `Plan.paths`), resolving nested and shared JiJ archives transitively.
    let root_id_set: BTreeSet<String> = selection
        .roots
        .iter()
        .map(|(_, id, _)| id.clone())
        .collect();
    let nested_parents_map: BTreeMap<String, Vec<String>> = selection
        .nested
        .iter()
        .map(|n| (n.id.clone(), n.parents.clone()))
        .collect();
    let mut jar_owner_mods: Vec<String> = Vec::with_capacity(urls.len());
    for (_, id, _) in &selection.roots {
        jar_owner_mods.push(id.clone());
    }
    for nested in &selection.nested {
        let mut roots_found = BTreeSet::new();
        let mut stack: Vec<String> = nested.parents.clone();
        let mut seen = BTreeSet::new();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur.clone()) {
                continue;
            }
            if root_id_set.contains(&cur) {
                roots_found.insert(cur);
            } else if let Some(parents) = nested_parents_map.get(&cur)
                && !parents.is_empty()
            {
                for p in parents {
                    stack.push(p.clone());
                }
            } else if !cur.is_empty() {
                roots_found.insert(cur);
            }
        }
        if roots_found.is_empty() {
            roots_found.insert(nested.id.clone());
        }
        jar_owner_mods.push(roots_found.into_iter().collect::<Vec<_>>().join(","));
    }
    let exact_builtins: BTreeMap<String, String> = selection.builtins.iter().cloned().collect();
    let empty_server_arguments =
        config.use_server_arguments && !client && loader_exact && selection.empty_server_arguments;
    let exact_children = selection.children.clone();
    let exact_containing = selection.containing.clone();
    // The client jar's own names and structure sets, for its `minecraft` root: only for the game
    // this launch runs.
    let client_game = config
        .client_version
        .as_ref()
        .filter(|_| {
            client
                && config.production_client
                && loader_exact
                && exact_builtins
                    .get("minecraft")
                    .is_some_and(|v| v == super::real::MINECRAFT)
        })
        .map(|input| (input.names(), input.data()));
    let client_game_names = client_game.is_some();
    // wave-1220 P2: the built-in containers' roots (`builtin_roots.rs`), with the exact loader
    // surface only (it alone answers container paths). Their files leave the selection's folder.
    let builtin_roots = if loader_exact {
        super::builtin_roots::builtin_roots(
            selection.loader_jar.as_deref(),
            selection.mixinextras_file.as_deref(),
            archives_dir,
            client,
            game_jar,
            client_game,
        )?
    } else {
        Default::default()
    };
    let install_view = config.install_view.clone().map(|view| {
        let launch: Vec<String> = paths
            .iter()
            .flat_map(|path| {
                // A name that is not UTF-8 has no presented path, and the view refuses the launch.
                let name = Path::new(path).file_name().and_then(|name| name.to_str());
                let shown = name.map(|name| format!("{HORIZON_MODS}/{name}"));
                [path.clone(), shown.unwrap_or_default()]
            })
            .chain(
                builtin_roots
                    .placed()
                    .flat_map(|jar| [jar.file.clone(), jar.shown.clone()]),
            )
            .collect();
        (launch, view)
    });
    drop(selection);
    drop_colliding_nested(&mut exact_jars, root_paths.len());
    steps.mark("nested");
    // Loader 0.20.1 applies fabric.debug.loadLate after resolution and before freeze.
    // A nested provider moves independently of its origin. Keep each URL, owner set
    // and container together. Even without a property, finishModLoading adds paths
    // in ModResolver's id order, interleaving roots and nested providers.
    let late = config
        .load_late
        .as_deref()
        .map(horizon_native_java::fabric_load_late_rank);
    let mut nested: Vec<bool> = (0..providers.len())
        .map(|i| i >= root_paths.len())
        .collect();
    {
        let mut order: Vec<usize> = (0..providers.len()).collect();
        order.sort_by_key(|&i| {
            let id = providers[i].fabric_id.as_deref().unwrap_or_default();
            (late.as_ref().and_then(|rank| rank.get(id).copied()), id)
        });
        let mut destination = vec![0; order.len()];
        for (i, old) in order.into_iter().enumerate() {
            destination[old] = i;
        }
        for i in 0..destination.len() {
            while destination[i] != i {
                let j = destination[i];
                providers.swap(i, j);
                urls.swap(i, j);
                origins.swap(i, j);
                exact_origins.swap(i, j);
                exact_jars.swap(i, j);
                jar_owner_mods.swap(i, j);
                nested.swap(i, j);
                destination.swap(i, j);
            }
        }
    }
    config.configure_plugins(providers.iter_mut());
    let primary = &providers[0];
    let nodes = providers
        .iter()
        .enumerate()
        .map(|(url, jar)| {
            jar.fabric_dependency_node()
                .map(|node| (url, node))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    // The definition path is still the actual selected archive. Resource lookup
    // follows Fabric's resolver order (including loadLate), independently of input order.
    let source_paths = nodes
        .iter()
        .flat_map(|(i, _)| {
            [
                urls[*i].clone(),
                exact_jars[*i]
                    .as_ref()
                    .map(|jar| jar.shown.clone())
                    .unwrap_or_default(),
            ]
        })
        .collect();
    // The plan orders the load decisions (dependencies first). Fabric has already checked the
    // set's dependencies, so only an id or alias two selected mods share is an error here.
    let graph = dependencies::plan(
        &nodes
            .iter()
            .map(|(i, node)| (urls[*i].as_str(), node))
            .collect::<Vec<_>>(),
    );
    if !graph.resolution_errors.is_empty() {
        return Err(Refusal::at("resolve", graph.resolution_errors.join("; ")));
    }
    // hotspot-compat review: Decaf runs only the loader's own MixinExtras 0.5.5. Fabric chose
    // between every provider of `mixinextras` or its alias and that one; when it chose another
    // (a root, or nested at any depth, through `id` or `provides`), Decaf refuses. Mod-id
    // order, so the reason is the same on every run.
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
    // realpack-r6 NB2: 0.20.1's `setupMods` (before Mixin starts) stores every entrypoint of
    // every selected mod, in mod order, and fails on an adapter name it has no adapter for: its
    // own `default` or a key of a selected mod's `languageAdapters`. The name is the one the
    // metadata spells: a declaration without `adapter` is `default`, an explicit `""` is `""`.
    if let Some(reason) = missing_adapter(nodes.iter().map(|(i, _)| &providers[*i])) {
        return Err(Refusal::at("setup", reason));
    }
    // H7: Fabric adds configs in `getModsInternal()` order, including any loadLate moves. Read
    // before any mod code runs (seed, config plugins): a `depends` or `breaks` range on either
    // MixinExtras id that leaves the builtin copy out is a resolver answer, so it refuses here,
    // at resolve; a `fabric.mod.json` the reader cannot take refuses at load as before.
    let mut mixin_rows = crate::mixin::config_rows(&urls, nodes.iter().map(|(i, _)| *i), client)
        .map_err(|e| match e {
            crate::mixin::RowsError::MixinExtras(reason) => Refusal::at("resolve", reason),
            crate::mixin::RowsError::Metadata(reason) => Refusal::at("load", reason),
        })?;
    // MixinExtras comes from the loader, outside providers. Mark its exact place
    // among the reordered rows, even if none of the late ids declares a config.
    if let Some(rank) = &late
        && !mixin_rows.is_empty()
    {
        let key = |id: &str| rank.get(id).copied();
        let at = mixin_rows
            .as_chunks::<4>()
            .0
            .iter()
            .take_while(|row| (key(&row[0]), row[0].as_str()) < (key("mixinextras"), "mixinextras"))
            .count()
            * 4;
        mixin_rows.splice(
            at..at,
            ["mixinextras", "mixinextras.init.mixins.json", "10000", "-1"].map(String::from),
        );
    }
    // Registry sync 8.0.7's BootstrapMixin drops the freeze from Bootstrap.bootStrap on both
    // sides. Its client MinecraftMixin freezes after the mod initializers.
    let client_registry_sync = registry_sync
        .clone()
        .filter(|_| client && matches!(stages.as_slice(), ["main"] | ["main", "client"]));
    if client || !registry_sync_stages(&stages) {
        registry_sync = None;
    }
    steps.mark("mixin_rows");
    // This private read is specific to the live JVM utility. Do not seed a global
    // resource or upgrade the interpreter's provisional Mixin decisions.
    let client_version = config
        .client_version
        .as_ref()
        .filter(|_| {
            client
                && config.production_client
                && loader_exact
                && exact_builtins
                    .get("minecraft")
                    .is_some_and(|v| v == super::real::MINECRAFT)
                && mixin_rows
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|[id, path, _, index]| {
                        id == "imblocker"
                            && path == "imblocker.mixins.json"
                            && index
                                .parse::<usize>()
                                .ok()
                                .and_then(|i| providers.get(i))
                                .is_some_and(|jar| {
                                    jar.fabric_id.as_ref() == Some(id)
                                        && jar.fabric_version.as_deref() == Some("7.3.4")
                                })
                    })
        })
        .cloned();
    let links: Vec<_> = providers
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, jar)| (origins[i].as_str(), jar, nested[i]))
        .collect();
    // The host answers the mod set Fabric selected and its builtins, and nothing else as
    // loaded: no Fabric API stand-in (`StdHost::with_real_fabric_selection`).
    let mut seed = StdHost::with_counted_history()
        .with_environment_type(side)
        .with_real_fabric_selection()
        .with_neoforge_game_classes(false);
    if let Some(raw) = &config.load_late {
        seed.set_fabric_load_late(raw);
    }
    let host = primary
        .seed_selected_fabric_with_origin(seed, nested[0].then_some(origins[0].as_str()), &links)
        .map_err(|e| Refusal::at("seed", e))?;
    // Review of r5 (B5): a dual-loader jar's model is its Fabric view, and hnj answers the
    // interpreter's resource reads from the models. The real bytes of what a view rewrote go in
    // the host's own table, so a config plugin or bootstrap injector reads the jar as it is.
    let mut host = real_metadata(host, &providers, &urls)?;
    // Only with an exact shim for every class it hands out (`loader/exact.rs`); without one
    // the run keeps the interpreter's loader model.
    if loader_exact {
        let mut exact = exact_fabric_mods(&providers, &exact_origins, &exact_jars);
        builtin_roots.attach(&mut exact);
        host.set_exact_fabric_mods(exact);
        host.set_fabric_builtin_roots(builtin_roots.others);
        host.set_exact_fabric_builtins(exact_builtins);
        host.set_exact_fabric_children(exact_children);
        host.set_exact_fabric_containing(exact_containing);
    }
    // realpack-r9: the presented install holds these files and the file model does not, in
    // either mode (`getModsDir` answers `/horizon/game/mods` in both). Every launch jar is in the
    // mods folder, the ones Fabric leaves out on this side too.
    let launched: Vec<&str> = paths.iter().map(String::as_str).collect();
    let unknown = presented_unknown_paths(&launched);
    host.mark_presented_paths_unknown(unknown.iter().map(String::as_str));
    config.seed(&mut host).map_err(|e| Refusal::at("seed", e))?;
    // The default language of the same game, unless a mod's jar may change what it was read from.
    if client_game_names && let Some(input) = &config.client_version {
        match input.language().beside(&providers) {
            Ok(language) => host.set_client_default_language(language),
            Err(why) => eprintln!("decaf: the default language stays counted: {why}"),
        }
    }
    // What Fabric adds to a dedicated server's language from the selected mods' own files.
    if side == "SERVER" && loader_exact {
        match ModLanguage::of(&providers) {
            Ok(Some(language)) => host.set_server_mod_language(language),
            Ok(None) => {}
            Err(why) => eprintln!("decaf: the mods' language files stay counted: {why}"),
        }
    }
    steps.mark("seed");
    let mut refused_classes = BTreeSet::new();
    let mut counted_classes = BTreeSet::new();
    let mut weave_refused = BTreeSet::new();
    let mut weave_counted = BTreeSet::new();
    let mut plugin_counted = BTreeSet::new();
    let mut query_entries = Vec::new();
    let adapters = adapter_classes(nodes.iter().map(|(i, _)| &providers[*i]));
    let mut slots_by_stage = BTreeMap::new();
    // FabricLoader.getEntrypoints exposes providers in loader order.
    for (i, _) in &nodes {
        let provider = &providers[*i];
        for (kind, declared) in &provider.fabric_entrypoints {
            for (ordinal, entry) in provider
                .discover_entrypoints_on(kind, side)
                .into_iter()
                .enumerate()
            {
                slots_by_stage.insert(
                    (*i, kind.as_str(), ordinal),
                    (query_entries.len() / 6) as i32,
                );
                // `Entrypoints.open`'s rows: key, class, member, adapter, declaring mod's id
                // (which pairs a host container with its row, realpack-r5), and exact JSON
                // definition string (`EntrypointContainer.getDefinition()`).
                // The adapter is the one the declaration names (realpack-r5b): the discovered
                // copy clears `kotlin` too, which the lifecycle enters like a class, but
                // `Entrypoints` answers only Fabric's own adapter and a class-only value of
                // fabric-language-kotlin's, and refuses every other.
                let definition = match entry.method.as_deref() {
                    Some(m) => format!("{}::{m}", entry.class),
                    None => entry.class.clone(),
                };
                query_entries.extend([
                    kind.clone(),
                    entry.class,
                    entry.method.unwrap_or_default(),
                    entry_adapter(declared, ordinal, &adapters),
                    provider.fabric_id.clone().unwrap_or_default(),
                    definition,
                ]);
            }
        }
    }
    // Realpack-r20: hash the jars of Fabric API's audited modules (every launch jar, nested ones
    // included, by its own `fabric.mod.json` id) before any mod code runs.
    let audit = crate::fabric_api_audit::pins(
        providers
            .iter()
            .zip(&urls)
            .map(|(jar, url)| (jar.fabric_id.as_deref(), url.as_str())),
        client,
        &stages,
        &query_entries,
    );
    steps.mark("fabric_api_audit");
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
                ) && provider_has_class(
                    &skipped.target.owner,
                    primary,
                    &providers,
                    host.linked_classes(),
                ) {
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
    // order, including explicit loadLate moves, then
    // declaration order within a mod: not dependency-first. `RealpackOracle resolve` against
    // the real loader prints that order (WorldEdit with Fabric API: fabric-events-interaction,
    // fabric-lifecycle-events, fabric-networking's two, worldedit, worldeditcui); `nodes` is
    // sorted the same way above.
    for stage in stages {
        for node in 0..nodes.len() {
            let provider = &providers[nodes[node].0];
            let entries = provider.discover_entrypoints_on(stage, side);
            nested_entrypoints |= nested[nodes[node].0] && !entries.is_empty();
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
    let root_unknown_before_bootstrap = host.io_file_unknown("/");
    // w1220 P5 stage 2: the first-mark ladder records the pass's attempts under slot
    // `bootstrap` (each counted callback, by name). The epoch they set is held until open
    // (below), where the ladder records it again under slot `open`.
    if config.epoch_ladder {
        horizon_native_java::epoch_ladder::enable("bootstrap");
        host.record_registry_attempts("bootstrap");
        horizon_native_java::epoch_ladder::enable_causes("bootstrap callbacks");
    }
    let files_before_bootstrap = host.files_snapshot();
    let mut unit = BootstrapUnit {
        runner: primary,
        host: &mut host,
        sources: providers.iter().collect(),
    };
    let (bootstrap_planned, bootstrap_failures) = if config.bootstrap_in_jvm {
        (plan_selected_bootstrap_injectors(&mut unit), Vec::new())
    } else {
        let failures = run_selected_bootstrap_injectors(&mut [unit], &ExecutionBudget::UNBOUNDED);
        (Vec::new(), failures)
    };
    // Before the epoch is held below: the root mark the pass made is one of its changes.
    let changed = files_before_bootstrap.changed_since(&host.files_snapshot());
    let bootstrap_pass = BootstrapPass::of(&host, &changed);
    if config.epoch_ladder {
        crate::game_init_trace::bootstrap_changed(changed);
    }
    let bootstrap_left = left_at_bootstrap_tail(host.bootstrap_callbacks_left());
    // H7: static state that exists before the entrypoint checks came from bootstrap. What
    // the checks add came from interpreted config plugins, which the real Mixin reruns in
    // the JVM itself (see `plugin_counted`).
    let bootstrap_state = host.persistent_class_state_shared().1;
    // w1220 P5 review (P1-1): real Fabric runs these callbacks in `Bootstrap.bootStrap()`,
    // after the config plugins and Mixin selection below: the file epoch the pass set waits
    // until selection is done (`loader/run.rs` sets it again, cause and all).
    host.defer_file_epoch_past_selection(root_unknown_before_bootstrap);
    steps.mark("bootstrap");
    // w1220 P5 re-check 2 (R2-P3-1): what the entrypoint checks' config plugins attempt below
    // is theirs, not the pass's: the ladder records it under slot `checks`.
    if config.epoch_ladder {
        horizon_native_java::epoch_ladder::slot("checks");
        host.registry_attempts_slot("checks");
    }
    let mut entries = Vec::new();
    let mut entry_failures = BTreeMap::new();
    // Fileio round 11 (docs/hotspot/sandbox.md, "Config plugins and the file model"): the
    // checks below run each jar's config plugins in the interpreter
    // (`prepare_config_plugins_for_entrypoint`), on this host, and the real Mixin runs them
    // again in the JVM on the same host. Real Fabric runs a plugin once, so what the
    // interpreter's copy did to the files (a config it created, a mark or the epoch its counted
    // calls set) is put back before the JVM's run. The bootstrap injectors above, which the
    // JVM does not rerun, keep their effects. Its counted calls stay counted.
    let files_before_plugins = host.files_snapshot();
    // Evaluate Decaf's config plugins and load decisions on the declaring jar, on the
    // Rust launcher stack. Once the JVM is attached it owns this thread's guard pages.
    for (provider, stage, entry) in declarations {
        if config.epoch_ladder {
            let label = format!("config plugins checked for {stage} {}", entry.class);
            horizon_native_java::epoch_ladder::stage(&label);
        }
        if bootstrap_failures.is_empty()
            && entry.adapter.is_none()
            && let Err(failure) = provider.check_fabric_entrypoint(stage, &entry.class, &mut host)
        {
            entry_failures.insert(entries.len(), failure.to_string());
        }
        entries.push((stage.to_owned(), entry));
    }
    host.restore_files(files_before_plugins);
    steps.mark("entrypoint_checks");
    // The interpreter owns these static values: the bootstrap injectors above and the
    // config plugins an entrypoint check runs both set them on the same host. Count a
    // Java load that can initialize a second copy until bootstrap itself runs on the JVM.
    for name in host.persistent_class_state_shared().1.iter() {
        if provider_has_class(name, primary, &providers, host.linked_classes()) {
            if bootstrap_state.contains(name) {
                counted_classes.insert(name.replace('/', "."));
            } else {
                plugin_counted.insert(name.replace('/', "."));
            }
        }
    }
    counted_classes.retain(|name| !refused_classes.contains(name));
    // H7: Fabric adds configs in `getModsInternal()` order, including any loadLate moves.
    steps.mark("state_and_rows");
    // Only now, after interpreter checks, switch to the bridge's empty
    // primary. The class path starts at URL zero, independently of configs.
    host.relink_fabric_model(origins.iter().map(String::as_str).zip(&providers))
        .map_err(|e| Refusal::at("seed", e))?;
    // Scale-2 (docs/hotspot/scale.md): the interpreter's work over the whole pack is done; from
    // here the JVM runs mod code, and the host's linked classes serve only what H4's models
    // still read. Keep each class's bytes and drop its parsed form: a class read again is
    // parsed again from the same bytes, so no answer changes. With the providers dropped
    // below, this frees most of what resolve parsed.
    let dormant = host.make_linked_classes_dormant();
    // lazyparse: the root jar outlives resolve (the bridge keeps it). A class of it that
    // resolve parsed again goes back to its summary and bytes, like the linked classes.
    let transfer_modules = transfer_modules(providers.iter().map(|p| p.fabric_id.as_deref()));
    let object_builder_module =
        object_builder_module(providers.iter().map(|p| p.fabric_id.as_deref()));
    let mut root = providers.swap_remove(0);
    root.make_classes_dormant();
    steps.mark("dormant");
    Ok((
        root,
        host,
        Plan {
            paths: urls,
            jar_owner_mods,
            source_paths,
            entries,
            configs,
            refused_classes: refused_classes.into_iter().collect(),
            counted_classes: counted_classes.into_iter().collect(),
            weave_refused: weave_refused.into_iter().collect(),
            weave_counted: weave_counted.into_iter().collect(),
            plugin_counted: plugin_counted.into_iter().collect(),
            mixin_rows,
            config_key: config.cache_key(),
            production_client: config.production_client,
            play_client: config.play_client,
            client_game_cwd: config.client_game_cwd,
            client_version,
            client_game_names,
            install_view,
            load_late: config.load_late.clone(),
            empty_server_arguments,
            side: if client { "CLIENT" } else { "SERVER" },
            query_entries,
            slots,
            nested_entrypoints,
            bootstrap_failures,
            bootstrap_left,
            bootstrap_planned,
            bootstrap_pass,
            entry_failures,
            steps,
            dormant,
            game_logging_ms: 0.0,
            audit,
            transfer_modules,
            object_builder_module,
            registry_sync,
            client_registry_sync,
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

/// The hooks selected Mixins put at the `HEAD` of the side's launch class's `main(String[])`,
/// which Decaf never runs (docs/hotspot/mixin.md, "The launch class's main"). Fabric runs them
/// after every `preLaunch` entrypoint and before the game's bootstrap, so before the first
/// `main` entrypoint: call [`launch_main_hooks`] there, then [`LaunchMain::run`].
pub struct LaunchMain {
    hooks: Vec<LaunchHook>,
}

struct LaunchHook {
    /// The mod, for the report.
    provider: String,
    mixin: String,
    handler: String,
    ran: bool,
    /// Why Decaf does not run it.
    left: Option<String>,
}

/// Read the hooks, in the game's order. Running none of them changes nothing.
pub fn launch_main_hooks(env: &mut JNIEnv) -> Result<LaunchMain, String> {
    Ok(LaunchMain {
        hooks: read_hooks(env, "launchMainHooks")?,
    })
}

/// The rows of `Entrypoints.<method>`, each hook left when a live Mixin extension may change it.
fn read_hooks(env: &mut JNIEnv, method: &str) -> Result<Vec<LaunchHook>, String> {
    let cells = crate::mixin::strings(env, method)?;
    let (rows, remainder) = cells.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(format!("incomplete {method} row"));
    }
    let mut hooks: Vec<_> = rows
        .iter()
        .map(|hook| LaunchHook {
            provider: hook[0].clone(),
            mixin: hook[1].clone(),
            handler: hook[2].clone(),
            ran: false,
            left: (!hook[3].is_empty()).then(|| hook[3].clone()),
        })
        .collect();
    let ready: Vec<_> = hooks
        .iter()
        .filter(|hook| hook.left.is_none())
        .map(|hook| hook.mixin.clone())
        .collect();
    if !ready.is_empty() && !crate::bridge::mixin_extensions_spare(env, &ready) {
        for hook in &mut hooks {
            hook.left
                .get_or_insert_with(|| "a live Mixin extension may change it".to_owned());
        }
    }
    Ok(hooks)
}

/// Run hook `index` of `Entrypoints.<method>`; `Some` is why it failed.
fn run_hook(env: &mut JNIEnv, method: &str, index: usize) -> Result<Option<String>, String> {
    let thrown = crate::bridge::mod_call(|| {
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            method,
            "(I)Ljava/lang/String;",
            &[JValue::Int(index as i32)],
        )
    })
    .and_then(|v| v.l())
    .map_err(|_| crate::java_error(env))?;
    if thrown.is_null() {
        return Ok(None);
    }
    env.get_string((&thrown).into())
        .map(|text| Some(text.into()))
        .map_err(|e| e.to_string())
}

/// One row per hook for the report. A hook Decaf leaves is not a counted call here.
fn hooks_report(hooks: &[LaunchHook]) -> Value {
    hooks
        .iter()
        .map(|hook| {
            serde_json::json!({
                "mod": hook.provider, "mixin": hook.mixin, "handler": hook.handler,
                "ran": hook.ran, "left": hook.left,
            })
        })
        .collect()
}

impl LaunchMain {
    /// Whether [`Self::run`] runs anything.
    pub fn ready(&self) -> bool {
        self.hooks.iter().any(|hook| hook.left.is_none())
    }

    /// Run the hooks Decaf can run. `Some` is the first failure: the exception leaves `main`, so
    /// the game does not start and no later hook or entrypoint runs.
    pub fn run(&mut self, env: &mut JNIEnv) -> Result<Option<String>, String> {
        let mut failure: Option<String> = None;
        for (index, hook) in self.hooks.iter_mut().enumerate() {
            if hook.left.is_some() {
                continue;
            }
            if failure.is_some() {
                hook.left = Some("an earlier hook failed".to_owned());
                continue;
            }
            hook.ran = true;
            if let Some(text) = run_hook(env, "launchMain", index)? {
                failure = Some(format!(
                    "launch main {}#{}: {text}",
                    hook.mixin, hook.handler
                ));
            }
        }
        Ok(failure)
    }

    /// One row per hook for the report. A hook Decaf leaves is not a counted call.
    pub fn report(&self) -> Value {
        hooks_report(&self.hooks)
    }
}

/// The hooks selected Mixins put at the end of the game's `Bootstrap.bootStrap()`, which Decaf
/// never runs (docs/hotspot/mixin.md, "The end of the game's bootstrap"). Fabric runs them after
/// the launch class's `main` starts and before the first `main` entrypoint: read them with
/// [`bootstrap_tail_hooks`] once [`LaunchMain::run`] is done, then [`BootstrapTail::run`].
///
/// The interpreter's bootstrap pass counted each of them and set the file epoch. Running one here
/// takes neither back.
///
/// A failure of one ends the bootstrap in the game, and no entrypoint runs after it. It may be
/// Decaf's own: the hook can lack what an earlier callback Decaf skipped, a failed `preLaunch`
/// entrypoint or a missing shim class would have given it. So the entrypoints still run, and the
/// report marks them hypothetical, as after a failed `preLaunch` one (`run.rs`). [`LaunchMain`]'s
/// still stops the launch.
pub struct BootstrapTail {
    hooks: Vec<LaunchHook>,
}

/// Whether `plan` is at the `TAIL` of `Bootstrap.bootStrap()`, in the form
/// [`left_at_bootstrap_tail`] takes.
fn at_bootstrap_tail(plan: &MixinInjectionPlan) -> bool {
    !left_at_bootstrap_tail(std::slice::from_ref(plan)).is_empty()
}

/// (Mixin, handler) of each of the pass's counted callbacks at the `TAIL` of
/// `Bootstrap.bootStrap()`. One counted for another target or point says nothing about this one:
/// a Mixin into `Bootstrap` and `BuiltInRegistries` can have run here and been counted there. So
/// the whole plan is matched, with the handler's descriptor, since handlers can share a name. The
/// selector's forms are those `BootstrapTail.java` takes as exact.
fn left_at_bootstrap_tail(left: &[MixinInjectionPlan]) -> Vec<(String, String)> {
    const OWNER: &str = "net/minecraft/server/Bootstrap";
    const HANDLER: &str = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
    left.iter()
        .filter(|plan| {
            let target = &plan.target;
            let method = target
                .name
                .strip_prefix("Lnet/minecraft/server/Bootstrap;")
                .unwrap_or(&target.name);
            target.owner == OWNER
                && method == "bootStrap"
                && matches!(target.descriptor.as_str(), "" | "()V")
                && plan.at == "TAIL"
                && plan.callback.descriptor == HANDLER
        })
        .map(|plan| {
            (
                plan.callback.owner.replace('/', "."),
                plan.callback.name.clone(),
            )
        })
        .collect()
}

/// Leave each hook the interpreter's pass did not count (it ran there, or is none of the pass's),
/// then every hook after one that is left. What an earlier hook did in the interpreter is not in
/// the JVM's statics, so a later one would start from a state the game never has. The later ones
/// stay counted, as the pass counted them.
///
/// With [`Plan::bootstrap_planned`] the pass ran none, and `left` has all of them.
fn leave_unready(hooks: &mut [LaunchHook], left: &[(String, String)]) {
    let mut stop: Option<String> = None;
    for hook in hooks {
        if !left
            .iter()
            .any(|(mixin, handler)| *mixin == hook.mixin && *handler == hook.handler)
        {
            hook.left.get_or_insert_with(|| {
                "the interpreter's bootstrap pass did not leave it to the JVM".to_owned()
            });
        }
        if let Some(reason) = &stop {
            hook.left.get_or_insert_with(|| reason.clone());
        } else if hook.left.is_some() {
            stop = Some(format!(
                "it runs after {}#{}, which does not run in the JVM",
                hook.mixin, hook.handler
            ));
        }
    }
}

/// Read the hooks, in the game's order. `left` are the callbacks the interpreter's pass counted
/// ([`Plan::bootstrap_left`]): any other one already ran there, and never runs twice, and no hook
/// after it runs here either ([`leave_unready`]).
pub fn bootstrap_tail_hooks(
    env: &mut JNIEnv,
    left: &[(String, String)],
) -> Result<BootstrapTail, String> {
    let mut hooks = read_hooks(env, "bootstrapTailHooks")?;
    leave_unready(&mut hooks, left);
    Ok(BootstrapTail { hooks })
}

/// The callbacks of [`Plan::bootstrap_planned`]: those that run in the JVM, where the game runs
/// them, and those that are counted (docs/hotspot/mixin.md, "Callbacks inside the game's
/// bootstrap"). The ones at the end of `Bootstrap.bootStrap()` are [`BootstrapTail`]'s to run.
///
/// The plan reads annotations. Mixin's own selection has the last word on what applies where: a
/// planned callback is left out only when Mixin considered this Mixin for this target and does not
/// apply it, and a callback of the selection that the plan does not have is counted.
pub struct BootstrapCallbacks {
    client: bool,
    selected: bool,
    rows: Vec<BootstrapCallback>,
}

struct BootstrapCallback {
    planned: PlannedCallback,
    provider: String,
    /// Its place among the callbacks at its own point.
    order: usize,
    at_tail: bool,
    state: CallbackState,
}

enum CallbackState {
    /// Mixin's selection does not apply it: the game has no such callback.
    Absent,
    /// It runs, unless something keeps it from doing so exactly.
    Due,
    /// Counted before anything ran.
    Left(String),
    Ran(Option<String>),
}

/// A callback or hook of the game's bootstrap that ran, in the order they ran.
pub struct BootstrapResult {
    /// The Mixin, a binary name.
    pub mixin: String,
    pub handler: String,
    pub failure: Option<String>,
}

impl BootstrapResult {
    /// The launch's failure row, if it failed.
    pub fn failure_text(&self) -> Option<String> {
        let text = self.failure.as_ref()?;
        Some(format!("bootstrap {}#{}: {text}", self.mixin, self.handler))
    }
}

/// `Weaving.Applies`.
#[derive(Clone, Copy, PartialEq)]
enum Applies {
    No,
    May,
    /// Mixin never considered the planned target for this Mixin.
    Misread,
}

/// What the JVM says of one callback.
struct CallbackAnswer {
    provider: String,
    order: usize,
    applies: Applies,
    left: Option<String>,
}

fn ask_callbacks<'a>(
    env: &mut JNIEnv,
    planned: impl Iterator<Item = &'a PlannedCallback>,
) -> Result<Vec<CallbackAnswer>, String> {
    let mut asked = Vec::new();
    let mut handlers = Vec::new();
    for PlannedCallback { plan, .. } in planned {
        let target = plan.target.owner.replace('/', ".");
        let mixin = plan.callback.owner.replace('/', ".");
        asked.extend([target, plan.target.name.clone()]);
        asked.extend([mixin.clone(), plan.callback.name.clone()]);
        asked.push(plan.callback.descriptor.clone());
        handlers.push(mixin);
    }
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let cells = crate::mixin::strings_for(env, "bootstrapCallbacks", &asked)?;
    let (rows, remainder) = cells.as_chunks::<4>();
    if !remainder.is_empty() || rows.len() != handlers.len() {
        return Err("incomplete bootstrapCallbacks rows".into());
    }
    let ready = rows
        .iter()
        .zip(&handlers)
        .filter(|(row, _)| row[3].is_empty());
    let ready: Vec<String> = ready.map(|(_, mixin)| mixin.clone()).collect();
    let spared = ready.is_empty() || crate::bridge::mixin_extensions_spare(env, &ready);
    rows.iter()
        .map(|row| {
            let left = (!row[3].is_empty()).then(|| row[3].clone());
            Ok(CallbackAnswer {
                provider: row[0].clone(),
                order: row[1].parse().map_err(|_| "unreadable callback order")?,
                applies: match row[2].as_str() {
                    "NO" => Applies::No,
                    "MISREAD" => Applies::Misread,
                    _ => Applies::May,
                },
                left: left.or_else(|| {
                    (!spared).then(|| "a live Mixin extension may change it".to_owned())
                }),
            })
        })
        .collect()
}

/// Every callback of Mixin's own selection that the game's bootstrap runs or may run, with its mod,
/// and why the list may lack one. An injector of any kind is one: it changes what the bootstrap
/// does.
#[allow(clippy::type_complexity)]
fn selected_callbacks(
    env: &mut JNIEnv,
    client: bool,
) -> Result<(Vec<(MixinInjectionPlan, String)>, Option<String>), String> {
    let methods: Vec<String> = horizon_native_java::bootstrap_methods(client)
        .into_iter()
        .map(|method| method.replace('/', "."))
        .collect();
    let cells = crate::mixin::strings_for(env, "selectedCallbacks", &methods)?;
    let (rows, remainder) = cells.as_chunks::<8>();
    if !remainder.is_empty() {
        return Err("incomplete selectedCallbacks row".into());
    }
    let mut found = Vec::new();
    let mut unknown = None;
    for [
        target,
        name,
        descriptor,
        provider,
        mixin,
        handler,
        signature,
        how,
    ] in rows
    {
        if target.is_empty() {
            unknown = Some(mixin.clone());
            continue;
        }
        let at = if how.contains("tail") { "TAIL" } else { "?" };
        let mut plan = MixinInjectionPlan::inject_at_return(
            MethodRef {
                owner: target.replace('.', "/"),
                name: name.clone(),
                descriptor: descriptor.clone(),
            },
            MethodRef {
                owner: mixin.replace('.', "/"),
                name: handler.clone(),
                descriptor: signature.clone(),
            },
        );
        plan.at = at.to_owned();
        let is_static = how.contains("static");
        if horizon_native_java::bootstrap_callback(client, &plan.target, at, is_static) {
            found.push((plan, provider.clone()));
        }
    }
    Ok((found, unknown))
}

/// Whether the two say the same callback: one handler, into one method of one class. A selector
/// can name the class or how often it has to match, and one of the two may lack the descriptor.
fn same_callback(planned: &MixinInjectionPlan, selected: &MixinInjectionPlan) -> bool {
    let owner = format!("L{};", planned.target.owner);
    let name = planned.target.name.as_str();
    let name = name.strip_prefix(owner.as_str()).unwrap_or(name);
    let name = name.trim_end_matches(['*', '+']);
    let descriptors = [&planned.target.descriptor, &selected.target.descriptor];
    planned.callback == selected.callback
        && planned.target.owner == selected.target.owner
        && (name == selected.target.name || name.is_empty() && selected.target.name == "*")
        && (descriptors[0] == descriptors[1] || descriptors.iter().any(|text| text.is_empty()))
}

impl BootstrapCallback {
    /// One the selection has and the plan does not: counted, at no known time.
    fn unplanned(plan: MixinInjectionPlan, provider: String, why: &str) -> Self {
        Self {
            planned: PlannedCallback {
                plan,
                turn: None,
                interpreted: false,
            },
            provider,
            order: 0,
            at_tail: false,
            state: CallbackState::Left(why.to_owned()),
        }
    }
}

impl BootstrapCallbacks {
    /// Mixin's selection is over (`selected`: without an error). Count each callback that applies,
    /// or may, and cannot run in the JVM. Call it before what the pass did to the files is
    /// settled (`bridge/bootstrap_hold.rs`).
    pub fn settle(env: &mut JNIEnv, plan: &Plan, selected: bool) -> Result<Self, String> {
        let planned = &plan.bootstrap_planned;
        let client = plan.side == "CLIENT";
        let answers = if selected {
            ask_callbacks(env, planned.iter())?
                .into_iter()
                .map(Some)
                .collect()
        } else {
            planned.iter().map(|_| None).collect::<Vec<_>>()
        };
        let mut misread = Vec::new();
        let rows: Vec<_> = planned
            .iter()
            .zip(answers)
            .enumerate()
            .map(|(index, (planned, answer))| {
                let at_tail = at_bootstrap_tail(&planned.plan);
                let provider = answer
                    .as_ref()
                    .map(|a| a.provider.clone())
                    .unwrap_or_default();
                let order = answer.as_ref().map_or(0, |answer| answer.order);
                if matches!(&answer, Some(answer) if answer.applies == Applies::Misread) {
                    misread.push(index);
                }
                let state = match answer {
                    None => CallbackState::Left("Mixin's selection failed".into()),
                    Some(answer) if answer.applies == Applies::No => CallbackState::Absent,
                    Some(CallbackAnswer {
                        left: Some(why), ..
                    }) => CallbackState::Left(why),
                    Some(_) if planned.turn.is_none() => CallbackState::Left(
                        "the bootstrap does not reach it at one known time".into(),
                    ),
                    // As the pass: with a second mod in `Bootstrap`, or a config plugin, what
                    // runs before it there and not here is not known to leave it alone.
                    Some(_) if at_tail && !planned.interpreted => {
                        CallbackState::Left("what runs before it there is not known".into())
                    }
                    Some(_) => CallbackState::Due,
                };
                BootstrapCallback {
                    planned: planned.clone(),
                    provider,
                    order,
                    at_tail,
                    state,
                }
            })
            .collect();
        let mut this = Self {
            client,
            // A failure so far stops the launch before anything of the bootstrap.
            selected: selected && plan.bootstrap_failures.is_empty(),
            rows,
        };
        let unplanned = this.unplanned(env)?;
        // The same handler under the target Mixin gives it is counted in its place.
        for index in misread.into_iter().rev() {
            let callback = &this.rows[index].planned.plan.callback;
            if unplanned
                .iter()
                .any(|other| other.planned.plan.callback == *callback)
            {
                this.rows.remove(index);
            }
        }
        this.rows.extend(unplanned);
        let mut left = Vec::new();
        let mut due = Vec::new();
        for row in &this.rows {
            let plan = row.planned.plan.clone();
            match (&row.state, row.planned.turn) {
                (CallbackState::Left(why), _) => left.push((plan, why.clone())),
                (CallbackState::Due, Some(turn)) => due.push(DueCallback {
                    plan,
                    turn,
                    inside: !row.at_tail,
                }),
                _ => {}
            }
        }
        crate::bridge::try_with(|s| s.settle_bootstrap_callbacks(client, left, due))
            .map_err(|e| format!("{e:?}"))?;
        Ok(this)
    }

    /// The callbacks of the selection, as it is now, that no row has or that a row says do not
    /// apply.
    fn unplanned(&self, env: &mut JNIEnv) -> Result<Vec<BootstrapCallback>, String> {
        if !self.selected {
            return Ok(Vec::new());
        }
        let (found, unknown) = selected_callbacks(env, self.client)?;
        let mut new: Vec<BootstrapCallback> = Vec::new();
        for (plan, provider) in found {
            let has = |row: &BootstrapCallback| {
                !matches!(row.state, CallbackState::Absent)
                    && same_callback(&row.planned.plan, &plan)
            };
            if !self.rows.iter().chain(&new).any(has) {
                let why = "only Mixin's own selection has it";
                new.push(BootstrapCallback::unplanned(plan, provider, why));
            }
        }
        if let Some(why) = unknown {
            let member = MethodRef {
                owner: "org/spongepowered/asm/mixin/Mixins".into(),
                name: "addConfiguration".into(),
                descriptor: "(Ljava/lang/String;)V".into(),
            };
            let plan = MixinInjectionPlan::inject_at_return(member.clone(), member);
            if !self.rows.iter().any(|row| row.planned.plan == plan) {
                new.push(BootstrapCallback::unplanned(plan, String::new(), &why));
            }
        }
        Ok(new)
    }

    /// The bootstrap begins. A `preLaunch` entrypoint can have added a Mixin config, or changed what
    /// the selection says: count what is new.
    pub fn select_again(&mut self, env: &mut JNIEnv) -> Result<(), String> {
        for row in self.unplanned(env)? {
            if let CallbackState::Left(why) = &row.state {
                crate::bridge::try_with(|s| s.count_unplanned_callback(&row.planned.plan, why))
                    .map_err(|e| format!("{e:?}"))?;
            }
            self.rows.push(row);
        }
        Ok(())
    }

    /// Run the callbacks the game reaches before the end of `Bootstrap.bootStrap()` (`before`),
    /// or after it, in its order, and add what became of them to `results`. A failure ends the
    /// game's bootstrap: nothing runs after one, and what does not run is counted.
    pub fn run(
        &mut self,
        env: &mut JNIEnv,
        before: bool,
        results: &mut Vec<BootstrapResult>,
    ) -> Result<(), String> {
        let end = horizon_native_java::bootstrap_end(self.client);
        let mut turns: Vec<usize> = (0..self.rows.len())
            .filter(|&at| {
                let row = &self.rows[at];
                matches!(row.state, CallbackState::Due)
                    && !row.at_tail
                    && (row.planned.turn < end) == before
            })
            .collect();
        if turns.is_empty() {
            return Ok(());
        }
        turns.sort_by_key(|&at| (self.rows[at].planned.turn, self.rows[at].order));
        // A `preLaunch` entrypoint can have added a config: ask again, for the last word.
        let planned: Vec<_> = turns
            .iter()
            .map(|&at| self.rows[at].planned.clone())
            .collect();
        let answers = ask_callbacks(env, planned.iter())?;
        for (index, (at, answer)) in turns.into_iter().zip(answers).enumerate() {
            let row = &mut self.rows[at];
            let plan = &row.planned.plan;
            let failed = results.iter().any(|result| result.failure.is_some());
            let stopped = failed.then(|| AFTER_A_FAILURE.to_owned());
            if let Some(why) = stopped.or(answer.left) {
                crate::bridge::try_with(|s| s.drop_bootstrap_callback(plan, &why))
                    .map_err(|e| format!("{e:?}"))?;
                row.state = CallbackState::Left(why);
                continue;
            }
            crate::bridge::try_with(|s| s.open_bootstrap_callback(plan))
                .map_err(|e| format!("{e:?}"))?;
            let failure = run_hook(env, "bootstrapCallback", index);
            let failed = !matches!(failure, Ok(None));
            crate::bridge::try_with(|s| s.close_bootstrap_callback(failed))
                .map_err(|e| format!("{e:?}"))?;
            let failure = failure?;
            results.push(BootstrapResult {
                mixin: plan.callback.owner.replace('/', "."),
                handler: plan.callback.name.clone(),
                failure: failure.clone(),
            });
            row.state = CallbackState::Ran(failure);
        }
        Ok(())
    }

    /// The due callback at the end of `Bootstrap.bootStrap()` that `hook` is.
    fn at_tail(&mut self, hook: &LaunchHook) -> Option<&mut BootstrapCallback> {
        self.rows.iter_mut().find(|row| {
            let callback = &row.planned.plan.callback;
            row.at_tail
                && matches!(row.state, CallbackState::Due)
                && callback.name == hook.handler
                && callback.owner.replace('/', ".") == hook.mixin
        })
    }

    /// One row per callback that applies or may, with why it is counted, if it is, and the ones
    /// Mixin does not apply.
    pub fn report(&self) -> Result<Value, String> {
        let counted = crate::bridge::try_with(|s| s.counted_bootstrap_callbacks().to_vec())
            .map_err(|e| format!("{e:?}"))?;
        let mut absent = Vec::new();
        let mut rows = Vec::new();
        for row in &self.rows {
            let plan = &row.planned.plan;
            let target = format!("{}#{}", plan.target.owner, plan.target.name);
            let mixin = plan.callback.owner.replace('/', ".");
            let (ran, failed) = match &row.state {
                CallbackState::Absent => {
                    absent.push(json!({
                        "target": target, "mixin": mixin, "handler": plan.callback.name,
                    }));
                    continue;
                }
                CallbackState::Ran(failure) => (true, failure.clone()),
                CallbackState::Due | CallbackState::Left(_) => (false, None),
            };
            let why = counted.iter().find(|row| row.plan == *plan);
            rows.push(json!({
                "mod": row.provider,
                "target": target,
                "mixin": mixin,
                "handler": plan.callback.name,
                "turn": row.planned.turn,
                "ran": ran,
                "failed": failed,
                "counted": why.map(|row| row.why.clone()),
            }));
        }
        Ok(json!({
            "not_applied": absent.len(),
            "not_applied_callbacks": absent,
            "callbacks": rows,
        }))
    }
}

/// Why nothing runs after a failure inside the bootstrap: in the game the exception ends it.
const AFTER_A_FAILURE: &str = "an earlier callback of the bootstrap failed";

impl BootstrapTail {
    /// Run the hooks Decaf can run, up to the first failure in `results`, which gets what became
    /// of each. A hook of `callbacks` is not counted unless it fails.
    pub fn run(
        &mut self,
        env: &mut JNIEnv,
        mut callbacks: Option<&mut BootstrapCallbacks>,
        results: &mut Vec<BootstrapResult>,
    ) -> Result<(), String> {
        for (index, hook) in self.hooks.iter_mut().enumerate() {
            if hook.left.is_some() {
                continue;
            }
            if results.iter().any(|result| result.failure.is_some()) {
                hook.left = Some("an earlier hook failed".to_owned());
                continue;
            }
            hook.ran = true;
            let mut row = callbacks.as_mut().and_then(|all| all.at_tail(hook));
            if let Some(row) = &row {
                crate::bridge::try_with(|s| s.open_bootstrap_callback(&row.planned.plan))
                    .map_err(|e| format!("{e:?}"))?;
            }
            let thrown = run_hook(env, "bootstrapTail", index);
            if let Some(row) = &mut row {
                let failed = !matches!(thrown, Ok(None));
                crate::bridge::try_with(|s| s.close_bootstrap_callback(failed))
                    .map_err(|e| format!("{e:?}"))?;
                row.state = CallbackState::Ran(thrown.clone().ok().flatten());
            }
            results.push(BootstrapResult {
                mixin: hook.mixin.clone(),
                handler: hook.handler.clone(),
                failure: thrown?,
            });
        }
        // One the last look at the selection leaves does not run after all.
        for row in callbacks.iter_mut().flat_map(|all| &mut all.rows) {
            if row.at_tail && matches!(row.state, CallbackState::Due) {
                let why = "it is left at the end of the bootstrap";
                crate::bridge::try_with(|s| s.drop_bootstrap_callback(&row.planned.plan, why))
                    .map_err(|e| format!("{e:?}"))?;
                row.state = CallbackState::Left(why.into());
            }
        }
        Ok(())
    }

    /// One row per hook for the report. One Decaf leaves was counted by the interpreter's pass.
    pub fn report(&self) -> Value {
        hooks_report(&self.hooks)
    }
}

/// The slots that failed while they ran code of the jar of `slot`'s class
/// (`Entrypoints.unfinishedBy`).
pub fn unfinished_by(env: &mut JNIEnv, slot: i32) -> Result<Vec<i32>, String> {
    let array = env
        .call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "unfinishedBy",
            "(I)[I",
            &[JValue::Int(slot)],
        )
        .and_then(|v| v.l())
        .map(jni::objects::JIntArray::from)
        .map_err(|_| crate::java_error(env))?;
    let length = env.get_array_length(&array).map_err(|e| e.to_string())?;
    let mut slots = vec![0; length as usize];
    env.get_int_array_region(&array, 0, &mut slots)
        .map_err(|e| e.to_string())?;
    env.delete_local_ref(array).map_err(|e| e.to_string())?;
    Ok(slots)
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
        (None, "preLaunch") => "onPreLaunch",
        (None, "main") => "onInitialize",
        (None, "client") => "onInitializeClient",
        (None, "server") => "onInitializeServer",
        (None, _) => return Err(format!("no invocation method for entrypoint kind {kind}")),
    };
    let method = env.new_string(method).map_err(|e| e.to_string())?;
    let registration_phase = |running: Option<&str>| {
        crate::bridge::try_with(|s| {
            s.set_registry_initialization(running == Some("main"));
            s.set_entity_type_phase(running);
        })
        .map_err(|e| format!("Fabric registry initialization: {e:?}"))
    };
    let render = matches!(kind, "main" | "client")
        && crate::bridge::try_with(|s| {
            s.pinned_fabric_surface() && s.backend.host().client_entrypoint_thread_exact()
        })
        .map_err(|e| format!("client entrypoint thread: {e:?}"))?;
    registration_phase(Some(kind))?;
    let result = crate::bridge::mod_call(|| {
        env.call_static_method(
            "decaf/rt/fabric/Entrypoints",
            "invoke",
            "(Ljava/lang/String;Ljava/lang/String;IZ)Ljava/lang/String;",
            &[
                JValue::Object(class),
                JValue::Object(&method),
                JValue::Int(slot),
                JValue::Bool(u8::from(render)),
            ],
        )
    })
    .map_err(|_| crate::java_error(env));
    registration_phase(None)?;
    result
}

/// The adapter the declaration at `ordinal` of one key names, as Fabric Loader 0.20.1's
/// metadata answers it: `"default"` when the declaration names none (realpack-r6: an explicit
/// `""` stays `""`, which `missing_adapter` has already refused). Any other name is followed by
/// `=` and the class [`adapter_classes`] gives it, empty when that is not known. The `=` is always
/// there, so no name a mod chooses can read as another row's pair.
fn entry_adapter(
    declared: &[horizon_native_java::Entrypoint],
    ordinal: usize,
    adapters: &BTreeMap<String, Option<String>>,
) -> String {
    let name = declared
        .get(ordinal)
        .and_then(|entry| entry.adapter.as_deref())
        .unwrap_or("default");
    if name == "default" {
        return name.to_owned();
    }
    let class = adapters.get(name).and_then(Option::as_deref);
    format!("{name}={}", class.unwrap_or_default())
}

/// The class each `languageAdapters` name of the mods in `selected` maps to. A name declared
/// twice has none: 0.20.1's `setupLanguageAdapters` fails on it.
fn adapter_classes<'a>(
    selected: impl Iterator<Item = &'a horizon_native_java::NativeJar>,
) -> BTreeMap<String, Option<String>> {
    let mut classes = BTreeMap::new();
    for (name, class) in selected.flat_map(|jar| jar.fabric_language_adapter_classes()) {
        classes
            .entry(name)
            .and_modify(|class| *class = None)
            .or_insert(Some(class));
    }
    classes
}

/// 0.20.1's `EntrypointStorage.add` failure for the first entrypoint (mod order, then key and
/// declaration order) whose adapter name is neither `default` nor a `languageAdapters` key of a
/// mod in `selected`, or `None`.
fn missing_adapter<'a>(
    selected: impl Iterator<Item = &'a horizon_native_java::NativeJar> + Clone,
) -> Option<String> {
    let mut adapters = BTreeSet::from(["default".to_owned()]);
    for jar in selected.clone() {
        adapters.extend(jar.fabric_language_adapters());
    }
    selected.into_iter().find_map(|jar| {
        jar.fabric_entrypoints.values().flatten().find_map(|entry| {
            let name = entry.adapter.as_deref().unwrap_or("default");
            (!adapters.contains(name)).then(|| {
                format!(
                    "Could not find adapter '{name}' (mod {}!)",
                    jar.fabric_id.as_deref().unwrap_or("")
                )
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};

    /// The launch as `run` makes it: the real Fabric Loader's selection of `paths`
    /// (`loader::real`, in its own `java` process here), then Decaf's preparation of that
    /// selection. Shadows the module's `prepare_staged`, which takes the selection.
    fn prepare_staged(
        paths: &[String],
        kind: &str,
        game_classes: &[&str],
    ) -> Result<(NativeJar, StdHost, Plan), Refusal> {
        let selection = crate::loader::real::tests::select(paths, side(kind))?;
        super::prepare_staged(
            paths,
            kind,
            game_classes,
            false,
            None,
            selection,
            &Default::default(),
        )
    }

    /// [`prepare_staged`] with the stage dropped.
    fn prepare(
        paths: &[String],
        kind: &str,
        game_classes: &[&str],
    ) -> Result<(NativeJar, StdHost, Plan), String> {
        prepare_staged(paths, kind, game_classes).map_err(String::from)
    }

    /// Whether `reason` is the real Fabric Loader's refusal (`loader::real`) and mentions
    /// every one of `parts`.
    fn fabric_refused(reason: &str, parts: &[&str]) -> bool {
        reason.starts_with("Fabric Loader 0.20.1 refuses the mod set: ")
            && parts.iter().all(|part| reason.contains(part))
    }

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

    /// Only a callback counted at the `TAIL` of `Bootstrap.bootStrap()` is left to the JVM: one
    /// counted for another target, point or handler of the same name may have run there.
    #[test]
    fn only_callbacks_counted_at_the_bootstraps_end_are_left() {
        const BOOTSTRAP: &str = "net/minecraft/server/Bootstrap";
        const INFO: &str = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
        let method = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let plan = |owner: &str, name: &str, descriptor: &str, at: &str, handler: &str| {
            let mut plan = MixinInjectionPlan::inject_at_head(
                method(owner, name, descriptor),
                method("demo/mixin/End", "tail", handler),
            );
            plan.at = at.into();
            plan
        };
        for (name, descriptor) in [
            ("bootStrap", ""),
            ("bootStrap", "()V"),
            ("Lnet/minecraft/server/Bootstrap;bootStrap", ""),
            ("Lnet/minecraft/server/Bootstrap;bootStrap", "()V"),
        ] {
            assert_eq!(
                left_at_bootstrap_tail(&[plan(BOOTSTRAP, name, descriptor, "TAIL", INFO)]),
                [("demo.mixin.End".to_owned(), "tail".to_owned())],
                "{name}{descriptor}"
            );
        }
        let registries = "net/minecraft/core/registries/BuiltInRegistries";
        let local = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;I)V";
        for other in [
            plan(registries, "bootStrap", "", "TAIL", INFO),
            plan(BOOTSTRAP, "<clinit>", "", "TAIL", INFO),
            plan(BOOTSTRAP, "validate", "()V", "TAIL", INFO),
            plan(BOOTSTRAP, "bootStrap", "(I)V", "TAIL", INFO),
            plan(BOOTSTRAP, "bootStrap", "", "HEAD", INFO),
            plan(BOOTSTRAP, "bootStrap", "", "TAIL", local),
        ] {
            assert!(
                left_at_bootstrap_tail(std::slice::from_ref(&other)).is_empty(),
                "{other:?}"
            );
        }
    }

    /// A hook that ran in the interpreter set no static of the JVM's: every later one is left,
    /// though the pass counted it. Those before it still run.
    #[test]
    fn a_hook_after_one_the_jvm_does_not_run_is_left() {
        let hook = |handler: &str, left: Option<&str>| LaunchHook {
            provider: "demo".into(),
            mixin: "demo.mixin.M".into(),
            handler: handler.into(),
            ran: false,
            left: left.map(str::to_owned),
        };
        let counted = |handlers: &[&str]| -> Vec<(String, String)> {
            handlers
                .iter()
                .map(|handler| ("demo.mixin.M".to_owned(), (*handler).to_owned()))
                .collect()
        };
        let reasons = |mut hooks: Vec<LaunchHook>, left: &[(String, String)]| {
            leave_unready(&mut hooks, left);
            hooks
                .into_iter()
                .map(|hook| hook.left.unwrap_or_default())
                .collect::<Vec<_>>()
        };
        let there = "the interpreter's bootstrap pass did not leave it to the JVM";
        let after = "it runs after demo.mixin.M#b, which does not run in the JVM";
        let hooks =
            || -> Vec<LaunchHook> { ["a", "b", "c", "d"].map(|name| hook(name, None)).into() };
        assert_eq!(
            reasons(hooks(), &counted(&["a", "b", "c", "d"])),
            ["", "", "", ""]
        );
        assert_eq!(
            reasons(hooks(), &counted(&["a", "c", "d"])),
            ["", there, after, after]
        );
        // A hook's own reason stays, and stops the later ones as well.
        assert_eq!(
            reasons(
                vec![hook("a", None), hook("b", Some("own")), hook("c", None)],
                &counted(&["a", "b", "c"])
            ),
            ["", "own", after]
        );
    }

    /// realpack-r5: a provider's metadata is exact wherever Decaf holds its document, origin or
    /// not. A Jar-in-Jar copy with two surviving parents (no origin) and one whose parent is no
    /// provider keep exact metadata with `getOrigin` counted; a placeable origin stays exact; the
    /// loader's `fabricloader` and nested `mixinextras` are exact from their own documents; a
    /// duplicate id is left out (a jar claiming a builtin id never parses: `NativeJar` refuses it).
    #[test]
    fn a_provider_without_a_placeable_origin_keeps_exact_metadata() {
        let jar = |id: &str| {
            NativeJar::from_bytes(&archive(
                json!({"schemaVersion":1,"id":id,"version":"1.0.0","custom":{"k":1}}),
                &[],
            ))
            .unwrap()
        };
        let jars = [
            jar("pa"),
            jar("leaf"),
            jar("orphan"),
            jar("dup"),
            jar("dup"),
        ];
        let providers = jars;
        let nested = |parent: &str| FabricExactOrigin::Nested {
            parent: parent.to_owned(),
            entry: Some("META-INF/jars/x.jar".to_owned()),
        };
        let origins = [
            Some(FabricExactOrigin::Path("/pa.jar".to_owned())),
            None,
            Some(nested("absent")),
            None,
            None,
        ];
        let pa = FabricExactJar {
            file: "/srv/pa.jar".to_owned(),
            shown: "/horizon/game/mods/pa.jar".to_owned(),
            kind: FabricJarKind::Placed,
        };
        let jars = [Some(pa.clone()), None, None, None, None];
        let exact = exact_fabric_mods(&providers, &origins, &jars);
        assert_eq!(
            exact.keys().map(String::as_str).collect::<Vec<_>>(),
            ["fabricloader", "leaf", "mixinextras", "orphan", "pa"]
        );
        assert_eq!(exact["pa"].origin, origins[0]);
        assert_eq!(exact["leaf"].origin, None);
        assert_eq!(exact["orphan"].origin, None);
        assert_eq!(exact["leaf"].document["custom"], json!({"k":1}));
        assert_eq!(exact["mixinextras"].document["version"], "0.5.5");
        // realpack-r7: a provider's jar is kept; the loader's own mods have none.
        assert_eq!(exact["pa"].jar, Some(pa));
        assert_eq!(exact["leaf"].jar, None);
        assert_eq!(exact["fabricloader"].jar, None);
        assert_eq!(exact["mixinextras"].jar, None);
    }

    /// realpack-r8: a root jar is shown at `/horizon/game/mods/<its file name>`, read from its real
    /// path, and that is its origin too. A file name two roots share, or a path that does not
    /// resolve, has no jar and no origin.
    #[test]
    fn root_jars_are_shown_in_the_presented_mods_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        let other = dir.path().join("other");
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(&other).unwrap();
        for path in [mods.join("a.jar"), mods.join("b.jar"), other.join("b.jar")] {
            fs::write(path, b"").unwrap();
        }
        let link = mods.join("link.jar");
        std::os::unix::fs::symlink(mods.join("a.jar"), &link).unwrap();
        let paths = [
            mods.join("a.jar"),
            mods.join("b.jar"),
            other.join("b.jar"),
            link,
            mods.join("absent.jar"),
        ];
        let paths: Vec<String> = paths
            .iter()
            .map(|p| p.to_str().unwrap().to_owned())
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let jars = presented_root_jars(&paths);
        let real_a = fs::canonicalize(mods.join("a.jar")).unwrap();
        assert_eq!(
            jars[0],
            Some(FabricExactJar {
                file: real_a.to_str().unwrap().to_owned(),
                shown: "/horizon/game/mods/a.jar".to_owned(),
                kind: FabricJarKind::Placed,
            })
        );
        assert_eq!(jars[1], None);
        assert_eq!(jars[2], None);
        // A link in the mods folder is the file it names on the host, and a plain file of
        // its own name in the presented install.
        assert_eq!(
            jars[3],
            Some(FabricExactJar {
                file: real_a.to_str().unwrap().to_owned(),
                shown: "/horizon/game/mods/link.jar".to_owned(),
                kind: FabricJarKind::Placed,
            })
        );
        assert_eq!(jars[4], None);
        assert_eq!(
            root_origin(&jars[0]),
            Some(FabricExactOrigin::Path(
                "/horizon/game/mods/a.jar".to_owned()
            ))
        );
        assert_eq!(root_origin(&jars[1]), None);
    }

    #[test]
    fn the_presented_mod_files_and_fabric_folder_are_unknown() {
        assert_eq!(
            presented_unknown_paths(&["/srv/a b.jar", "/other/c.jar", "/srv/dup/c.jar"]),
            [
                "/horizon/game/.fabric",
                "/horizon/game/mods/a b.jar",
                "/horizon/game/mods/c.jar"
            ]
        );
        assert_eq!(presented_unknown_paths(&[]), ["/horizon/game/.fabric"]);
    }

    #[test]
    fn nested_copies_fabric_would_name_alike_are_counted() {
        let jar = |shown: &str| {
            Some(FabricExactJar {
                file: format!("/tmp/{shown}"),
                shown: shown.to_owned(),
                kind: FabricJarKind::Placed,
            })
        };
        let mut jars = vec![
            jar("/horizon/game/mods/x.jar"),
            jar("/p/a.jar"),
            jar("/p/b.jar"),
            jar("/p/a.jar"),
            None,
        ];
        drop_colliding_nested(&mut jars, 1);
        assert_eq!(
            jars,
            [
                jar("/horizon/game/mods/x.jar"),
                None,
                jar("/p/b.jar"),
                None,
                None
            ]
        );
        // A root jar is never one of them.
        let mut jars = vec![jar("/p/a.jar"), jar("/p/a.jar")];
        drop_colliding_nested(&mut jars, 1);
        assert_eq!(jars, [jar("/p/a.jar"), jar("/p/a.jar")]);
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
                    json!({"schemaVersion":1,"id":"pack","version":"1"}),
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
            json!({"schemaVersion":1,"id":"leaf","version":"1","provides":["compat"],
            "entrypoints":{"main":[{"value":"x.Leaf::one","adapter":"default"},"x.Leaf::two"]}}),
            &[],
        );
        let client = archive(
            json!({"schemaVersion":1,"id":"clientlib","version":"1","environment":"client",
            "entrypoints":{"client":["x.Client"]}}),
            &[],
        );
        let mid = archive(
            json!({"schemaVersion":1,"id":"middle","version":"1","jars":[{"file":"else/lib.jar"}]}),
            &[("else/lib.jar", &leaf)],
        );
        let root = archive(
            json!({"schemaVersion":1,"id":"aaa","version":"1","depends":{"compat":"*"},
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
        let (_, _, plan) = prepare(&files, "fabric", &[]).unwrap();
        assert_eq!(plan.paths.len(), 3);
        // The nested jars come in Fabric's order (by id): `leaf` before `middle`.
        assert_eq!(fs::read(&plan.paths[1]).unwrap(), leaf);
        assert_eq!(fs::read(&plan.paths[2]).unwrap(), mid);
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
        let (_, _, client_plan) = prepare(&files, "fabric-client", &[]).unwrap();
        assert_eq!(client_plan.paths.len(), 4);
        assert_eq!(client_plan.entries.last().unwrap().1.class, "x.Client");
        let (_, _, custom) = prepare(&files, "custom-client", &[]).unwrap();
        assert_eq!(custom.entries[0].1.method.as_deref(), Some("custom"));
    }

    /// Every root shares the newest nested copy of a library, as Fabric selects it. A nested
    /// Fabric API module is a mod like any other now (no host stand-in): Fabric selects its
    /// newest copy and its entrypoint runs.
    #[test]
    fn all_roots_share_the_newest_library() {
        let dir = Archives::new().unwrap();
        let library = |id, version, class| {
            archive(
                json!({"schemaVersion":1,"id":id,"version":version,"entrypoints":{"main":[class]}}),
                &[],
            )
        };
        let selected = library("sharedlib", "2.0.0", "x.New");
        let old = library("sharedlib", "1.0.0", "x.Old");
        let api = library("fabric-api-base", "2", "x.Api");
        let mut roots = Vec::new();
        for (id, bytes, version) in [("aaa", &old, "1"), ("bbb", &selected, "2")] {
            let host_api = library("fabric-api-base", version, "x.Api");
            let root = archive(
                json!({"schemaVersion":1,"id":id,"version":"1","depends":{"sharedlib":"*", "fabric-api-base":"*"},
                "jars":[{"file":"lib.jar"},{"file":"api.jar"}],
                "entrypoints":{"root-only":["x.Root::custom"]}}),
                &[("lib.jar", bytes), ("api.jar", &host_api)],
            );
            let path = dir.0.join(format!("{id}.jar"));
            fs::write(&path, root).unwrap();
            roots.push(path.to_str().unwrap().to_owned());
        }
        for _ in 0..2 {
            let (_, _, plan) = prepare(&roots, "main", &[]).unwrap();
            assert_eq!(plan.paths.len(), 4);
            let nested: Vec<Vec<u8>> = plan.paths[2..]
                .iter()
                .map(|p| fs::read(p).unwrap())
                .collect();
            assert_eq!(nested, [api.clone(), selected.clone()]);
            // Mod-id order: `fabric-api-base` before `sharedlib`.
            assert_eq!(
                plan.entries
                    .iter()
                    .map(|(_, e)| e.class.as_str())
                    .collect::<Vec<_>>(),
                ["x.Api", "x.New"]
            );
            assert!(plan.nested_entrypoints);
            assert!(
                !prepare(&roots, "root-only", &[])
                    .unwrap()
                    .2
                    .nested_entrypoints
            );
            roots.reverse();
        }
        // The same jar named twice is one candidate to Fabric's discovery.
        let (_, _, plan) = prepare(&[roots[0].clone(), roots[0].clone()], "main", &[]).unwrap();
        assert_eq!(plan.paths.len(), 3);
    }

    #[test]
    fn alias_collisions_and_missing_dependencies_refuse_before_vm_creation() {
        let dir = Archives::new().unwrap();
        let a = dir.0.join("aa.jar").to_string_lossy().into_owned();
        let b = dir.0.join("bb.jar").to_string_lossy().into_owned();
        fs::write(
            &a,
            archive(
                json!({"schemaVersion":1,"id":"aa","version":"1","provides":["bb"]}),
                &[],
            ),
        )
        .unwrap();
        fs::write(
            &b,
            archive(json!({"schemaVersion":1,"id":"bb","version":"1"}), &[]),
        )
        .unwrap();
        // Fabric Loader 0.20.1 does not refuse a root whose id another root `provides`: it
        // silently leaves `bb` out and selects `aa` alone (`RealResolver`, 2026-12-09). Decaf
        // runs what it selects, so the launch gets as far as entrypoint discovery.
        let refused = prepare_staged(&[a.clone(), b], "fabric", &[])
            .err()
            .unwrap();
        assert_eq!(refused.stage, "discover", "{}", refused.reason);
        fs::write(
            &a,
            archive(
                json!({"schemaVersion":1,"id":"aa","version":"1","depends":{"nope":"*"}}),
                &[],
            ),
        )
        .unwrap();
        let refused = prepare(&[a], "fabric", &[]).err().unwrap();
        assert!(
            fabric_refused(
                &refused,
                &["requires any version of nope, which is missing"]
            ),
            "{refused}"
        );
    }

    /// Write `metadata` as `<name>.jar` in `dir` and return its path as the launcher takes it.
    fn root(dir: &Archives, name: &str, metadata: Value) -> String {
        let path = dir.0.join(format!("{name}.jar"));
        fs::write(&path, archive(metadata, &[])).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Round-3b, modmeta follow-up (a): a nested mod's `NESTED` origin is answered only when
    /// exactly one of its parents *survived* selection. `leaf` is nested, byte for byte, in the
    /// root `pa` and in `pb 1`, which the root `carrier` nests. The root `pb 2` wins over that
    /// nested copy, so Fabric drops `pb 1` and takes it out of `leaf`'s parents: `leaf` came
    /// from `pa`, and Decaf answers that. Counting every jar that declares `leaf` (two) would
    /// leave it counted. With both parents kept, the origin stays counted.
    #[test]
    fn a_nested_origin_counts_only_the_parents_that_survived_selection() {
        let dir = Archives::new().unwrap();
        let meta = |id: &str, version: &str, jars: &[&str]| {
            json!({"schemaVersion":1,"id":id,"version":version,
                   "jars":jars.iter().map(|f| json!({"file":f})).collect::<Vec<_>>()})
        };
        let entry = "META-INF/jars/leaf.jar";
        let leaf = archive(meta("leaf", "1", &[]), &[]);
        let write = |name: &str, bytes: Vec<u8>| {
            let path = dir.0.join(format!("{name}.jar"));
            fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        };
        let pa = write("pa", archive(meta("pa", "1", &[entry]), &[(entry, &leaf)]));
        let pb_old = archive(meta("pb", "1", &[entry]), &[(entry, &leaf)]);
        let carrier = write(
            "carrier",
            archive(
                meta("carrier", "1", &["META-INF/jars/pb.jar"]),
                &[("META-INF/jars/pb.jar", &pb_old)],
            ),
        );
        let pb_new = write("pb", archive(meta("pb", "2", &[]), &[]));
        let selection =
            crate::loader::real::tests::select(&[pa.clone(), carrier, pb_new], "SERVER").unwrap();
        let ids: Vec<_> = selection.nested.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(
            ids,
            ["leaf"],
            "Fabric keeps the root pb 2 and drops the nested pb 1"
        );
        let found = &selection.nested[0];
        assert_eq!(found.parents, ["pa"]);
        // `ModContainerImpl.parentModId`, one row for every selected mod. The kept `pb 2` is a
        // root: the dropped `pb 1`, which `carrier` nested, says nothing about it.
        assert_eq!(
            selection.containing,
            [
                ("carrier", None),
                ("fabricloader", None),
                ("java", None),
                ("leaf", Some("pa")),
                ("minecraft", None),
                ("mixinextras", Some("fabricloader")),
                ("pa", None),
                ("pb", None),
            ]
            .into_iter()
            .map(|(id, parent)| (id.to_owned(), parent.map(str::to_owned)))
            .collect::<BTreeMap<_, _>>()
        );
        assert_eq!(found.entry, entry);
        // Every discovered parent (the dropped `pb 1` too) nests the leaf under one name.
        assert!(found.entry_certain);
        assert_eq!(
            nested_origin(found),
            Some(FabricExactOrigin::Nested {
                parent: "pa".to_owned(),
                entry: Some(entry.to_owned()),
            })
        );
        // Review round 4: the dropped `pb 1` nests the same bytes under another name. Which
        // name Fabric keeps depends on which parent a discovery thread scanned first (the
        // reviewer saw both), so the parent is answered and the entry is not.
        let raced = Archives::new().unwrap();
        let other = "META-INF/jars/from-pb.jar";
        let write_raced = |name: &str, bytes: Vec<u8>| {
            let path = raced.0.join(format!("{name}.jar"));
            fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        };
        let pb_other = archive(meta("pb", "1", &[other]), &[(other, &leaf)]);
        let race_jars = [
            write_raced(
                "carrier",
                archive(
                    meta("carrier", "1", &["META-INF/jars/pb.jar"]),
                    &[("META-INF/jars/pb.jar", &pb_other)],
                ),
            ),
            write_raced("pb", archive(meta("pb", "2", &[]), &[])),
            write_raced("pa", archive(meta("pa", "1", &[entry]), &[(entry, &leaf)])),
        ];
        for _ in 0..3 {
            let selection = crate::loader::real::tests::select(&race_jars, "SERVER").unwrap();
            let found = &selection.nested[0];
            assert_eq!(
                (found.id.as_str(), found.parents.as_slice()),
                ("leaf", &["pa".to_owned()][..])
            );
            assert!(!found.entry_certain, "{found:?}");
            assert_eq!(
                nested_origin(found),
                Some(FabricExactOrigin::Nested {
                    parent: "pa".to_owned(),
                    entry: None,
                })
            );
        }
        // The sorted parent IDs do not identify the first parent in discovery order.
        let pc = write("pc", archive(meta("pc", "1", &[entry]), &[(entry, &leaf)]));
        let both = crate::loader::real::tests::select(&[pa.clone(), pc.clone()], "SERVER").unwrap();
        assert_eq!(both.nested.len(), 1);
        assert_eq!(both.nested[0].parents, ["pa", "pc"]);
        assert_eq!(nested_origin(&both.nested[0]), None);
        // The parent row does: it follows discovery order, whichever way the ids sort.
        assert_eq!(both.containing["leaf"].as_deref(), Some("pa"));
        let reversed = crate::loader::real::tests::select(&[pc, pa], "SERVER").unwrap();
        assert_eq!(reversed.nested[0].parents, ["pa", "pc"]);
        assert_eq!(reversed.containing["leaf"].as_deref(), Some("pc"));
    }

    /// `fabric_semantic_friendly` against Fabric Loader 0.20.1's own `VersionParser.parse(text,
    /// false).getFriendlyString()`, run on each text (2026-12-09): `Some` for every
    /// `SemanticVersionImpl` with ASCII digits, `None` for every `StringVersion`.
    #[test]
    fn the_semantic_friendly_string_is_fabric_loaders() {
        for (text, fabric) in [
            ("2026.04.01", Some("2026.4.1")),
            ("1.0.0", Some("1.0.0")),
            ("01.2", Some("1.2")),
            ("1.0.0-beta.01+b.02", Some("1.0.0-beta.01+b.02")),
            ("1.0.0+", Some("1.0.0+")),
            ("1.0.0-", Some("1.0.0-")),
            ("1.0.0+bu@ild", Some("1.0.0+bu@ild")),
            ("2147483647", Some("2147483647")),
            ("1.0.0-rc.1-2", Some("1.0.0-rc.1-2")),
            ("00", Some("0")),
            ("1.2.3.4.5", Some("1.2.3.4.5")),
            ("1.0.0+a+b", Some("1.0.0+a+b")),
            ("1.0.0-a-b+c-d", Some("1.0.0-a-b+c-d")),
            ("1.0\r", None),
            ("1..2", None),
            ("1.2.", None),
            ("+1", None),
            (".1", None),
            ("1.0.0-be ta", None),
            ("2147483648", None),
            ("1.x", None),
            ("x", None),
            ("abc", None),
            ("1.0 ", None),
            (" 1.0", None),
            ("1.-2", None),
            ("1.+2", None),
            // Fabric reads `１` (U+FF11) as 1; Decaf reads only ASCII digits and refuses.
            ("\u{ff11}.2", None),
        ] {
            assert_eq!(
                fabric_semantic_friendly(text).as_deref(),
                fabric,
                "{text:?}"
            );
        }
    }

    /// Review round 3, B4: what Fabric's answer can carry. A version holding a carriage return,
    /// a nested jar entry holding a tab, and a CalVer version whose friendly string drops its
    /// leading zeros all launch as Fabric selects them; before, the first two broke the answer's
    /// lines and the third refused at `load`.
    #[test]
    fn versions_and_entry_names_fabric_reports_read_back() {
        let dir = Archives::new().unwrap();
        let write = |name: &str, bytes: Vec<u8>| {
            let path = dir.0.join(format!("{name}.jar"));
            fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        };
        let main = json!({"main":["x.Main"]});
        let cr = write(
            "cr",
            archive(
                json!({"schemaVersion":1,"id":"crmod","version":"1.0\r","entrypoints":main}),
                &[],
            ),
        );
        let cal = write(
            "cal",
            archive(
                json!({"schemaVersion":1,"id":"calmod","version":"2026.04.01"}),
                &[],
            ),
        );
        let inner = archive(json!({"schemaVersion":1,"id":"inner","version":"2"}), &[]);
        let tab = write(
            "tab",
            archive(
                json!({"schemaVersion":1,"id":"tabp","version":"1",
                       "jars":[{"file":"META-INF/jars/a\tb.jar"}]}),
                &[("META-INF/jars/a\tb.jar", &inner)],
            ),
        );
        let selection =
            crate::loader::real::tests::select(&[cr.clone(), cal.clone(), tab.clone()], "SERVER")
                .unwrap();
        let roots: Vec<_> = selection
            .roots
            .iter()
            .map(|(_, id, v)| (id.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            roots,
            [("crmod", "1.0\r"), ("calmod", "2026.4.1"), ("tabp", "1")]
        );
        assert_eq!(selection.nested[0].entry, "META-INF/jars/a\tb.jar");
        let (_, _, plan) = prepare(&[cr, cal, tab], "main", &[]).unwrap();
        assert_eq!(plan.paths.len(), 4, "three roots and the nested jar");
    }

    fn refusal(paths: &[String], kind: &str) -> (&'static str, String) {
        let r = prepare_staged(paths, kind, &[]).err().expect("must refuse");
        (r.stage, r.reason)
    }

    /// The nine jars of the 7 December board that "discovered no entrypoint" were refused by
    /// Fabric Loader's dependency resolution, which runs before any entrypoint is looked up
    /// (`FabricLoaderImpl.load` -> `ModResolver.resolve` throws `ModResolutionException`, so no
    /// entrypoint is registered). The refusal is Fabric's own, at `resolve`.
    #[test]
    fn a_missing_dependency_is_a_resolve_refusal_not_a_missing_entrypoint() {
        let dir = Archives::new().unwrap();
        // The mod declares an entrypoint for the side it runs on. The dependency decides.
        let with_entry = root(
            &dir,
            "aa",
            json!({"schemaVersion":1,"id":"aa","version":"1","depends":{"cloth-config":"*"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        let (stage, reason) = refusal(&[with_entry], "main");
        assert_eq!(stage, "resolve");
        assert!(
            fabric_refused(&reason, &["cloth-config, which is missing"]),
            "{reason}"
        );
        // No entrypoint at all and a missing dependency: the dependency is reported, because
        // the resolver runs first.
        let bare = root(
            &dir,
            "bb",
            json!({"schemaVersion":1,"id":"bb","version":"1","depends":{"nope":"*", "also":"*"}}),
        );
        let (stage, reason) = refusal(&[bare], "main");
        assert_eq!(stage, "resolve");
        assert!(fabric_refused(&reason, &["nope", "also"]), "{reason}");
        // No Fabric API stand-in any more: a Fabric API module (or Fabric API itself) is a
        // jar the pack must have, as on a real server.
        for module in ["fabric-api", "fabric-api-base", "fabric-resource-loader-v0"] {
            let path = root(
                &dir,
                "cc",
                json!({"schemaVersion":1,"id":"cc","version":"1","depends":{module:"*"},
                "entrypoints":{"server":["x.Server"]}}),
            );
            let (stage, reason) = refusal(&[path], "server");
            assert_eq!(stage, "resolve");
            assert!(
                fabric_refused(&reason, &[&format!("{module}, which is missing")]),
                "{reason}"
            );
        }
        // Not a Fabric id: `neoforge` (review round 2, item 3).
        let neo = root(
            &dir,
            "dd",
            json!({"schemaVersion":1,"id":"dd","version":"1","depends":{"neoforge":"*"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        let (stage, reason) = refusal(&[neo], "main");
        assert_eq!(stage, "resolve");
        assert!(
            fabric_refused(&reason, &["neoforge, which is missing"]),
            "{reason}"
        );
    }

    /// Fabric Loader 0.20.1 nests MixinExtras 0.5.5, so a jar that depends on it resolves when
    /// Fabric says its range admits 0.5.5 (Lithium: `"mixinextras": ">=0.5.5"`), and is refused
    /// with Fabric's own message when it does not. Each answer below is the real loader's
    /// (checked with `RealResolver` on 2026-12-09); where Fabric accepts a range Decaf's weave
    /// check cannot read exactly (`["x", ">=0.5.0"]`), Decaf refuses at resolve.
    #[test]
    fn the_loaders_nested_mixinextras_answers_a_dependency_it_satisfies() {
        let dir = Archives::new().unwrap();
        let resolves = |name: &str, depends: Value| {
            let path = root(
                &dir,
                name,
                json!({"schemaVersion":1,"id":name,"version":"1","depends":depends,
                "entrypoints":{"main":["x.Main"]}}),
            );
            prepare_staged(&[path], "main", &[])
                .map(|_| ())
                .map_err(|r| (r.stage, r.reason))
        };
        for (name, depends) in [
            ("lithiumlike", json!({"mixinextras":">=0.5.5"})),
            (
                "alias",
                json!({"com_github_llamalad7_mixinextras":"^0.5.0"}),
            ),
            ("anyof", json!({"mixinextras":[">=0.6.0", "~0.5.0"]})),
            // Fabric's wildcard, pre-release and build forms.
            ("wildcard", json!({"mixinextras":"0.5.x"})),
            ("prerelease", json!({"mixinextras":">=0.5.5-beta.1"})),
            ("build", json!({"mixinextras":"0.5.5+build.3"})),
        ] {
            assert_eq!(resolves(name, depends), Ok(()), "{name}");
        }
        // Fabric refuses each of these, with its own message.
        for (name, depends) in [
            ("newer", json!({"mixinextras":">=0.6.0"})),
            ("banana", json!({"mixinextras":">=banana"})),
            ("empty", json!({"mixinextras":[]})),
            ("number", json!({"mixinextras":5})),
            ("both", json!({"mixinextras":"*", "cloth-config":"*"})),
            // Not a loader id: a case variant, and MixinExtras' other artifacts' ids.
            ("casevariant", json!({"MixinExtras":"*"})),
            ("neoforgeid", json!({"mixinextras-neoforge":"*"})),
            ("commonid", json!({"mixinextras-common":"*"})),
        ] {
            let (stage, reason) = resolves(name, depends).unwrap_err();
            assert_eq!(stage, "resolve", "{name}: {reason}");
            assert!(
                reason.starts_with("Fabric Loader 0.20.1 refuses the mod set: "),
                "{name}: {reason}"
            );
        }
        // Fabric accepts it with its own 0.5.5. Before review round 3 Decaf refused, because
        // its own range reader could not read `x`; Fabric's answer is the one that counts now.
        assert_eq!(
            resolves("unread", json!({"mixinextras":["x", ">=0.5.0"]})),
            Ok(())
        );
    }

    /// hotspot-compat review: the alias id is read as `mixinextras` is, in `depends` and in
    /// `breaks` (by Fabric itself now), and when Fabric picks another provider of either id
    /// than its own 0.5.5 (top level or nested, through `id` or `provides`), Decaf refuses at
    /// resolve: it runs only the loader's copy.
    #[test]
    fn another_mixinextras_provider_or_an_alias_range_refuses_at_resolve() {
        let dir = Archives::new().unwrap();
        let alias = "com_github_llamalad7_mixinextras";
        let staged = |paths: &[String]| {
            prepare_staged(paths, "main", &[])
                .map(|_| ())
                .map_err(|r| (r.stage, r.reason))
        };
        // 1. `depends` alias "*" holds, but `breaks` alias ">=0.5.0" takes the builtin 0.5.5 in.
        let breaker = root(
            &dir,
            "breaker",
            json!({"schemaVersion":1,"id":"breaker","version":"1","depends":{alias:"*"},
            "breaks":{alias:">=0.5.0"},"entrypoints":{"main":["x.Main"]}}),
        );
        let (stage, reason) = staged(&[breaker]).unwrap_err();
        assert_eq!(stage, "resolve", "{reason}");
        assert!(
            fabric_refused(&reason, &["breaker", "mixinextras"]),
            "{reason}"
        );
        // 2. A nested `mixinextras` 0.4.1 providing the alias, and a range only another copy
        // could answer.
        let old = archive(
            json!({"schemaVersion":1,"id":"mixinextras","version":"0.4.1","provides":[alias]}),
            &[],
        );
        let nester = archive(
            json!({"schemaVersion":1,"id":"nester","version":"1","depends":{alias:">=0.6.0"},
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
            json!({"schemaVersion":1,"id":"fake_mx","version":"0.9.0","provides":["mixinextras"],
            "entrypoints":{"main":["x.Fake"]}}),
        );
        let user = root(
            &dir,
            "user",
            json!({"schemaVersion":1,"id":"user","version":"1","depends":{"mixinextras":"*"},
            "entrypoints":{"main":["x.Main"]}}),
        );
        // Fabric selects `fake_mx` as `mixinextras` over its own 0.5.5, so the selection has
        // no builtin MixinExtras (`real::parse`).
        assert_eq!(
            staged(&[user, fake]).unwrap_err(),
            (
                "resolve",
                "Fabric selected the set without its builtin mixinextras, which Decaf's host \
                 always supplies"
                    .to_owned()
            )
        );
        // Without a competing provider or a range on either id, nothing changes.
        let plain = root(
            &dir,
            "plain",
            json!({"schemaVersion":1,"id":"plain","version":"1","breaks":{alias:"<0.5.0"},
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

    /// hotspot-mixinextras-jij: the shapes checked against the real resolver. Since review
    /// round 3 the real Fabric Loader 0.20.1 resolver selects the set, so Decaf runs every row
    /// where Fabric keeps its own 0.5.5 (and every library row Fabric accepts) and refuses the
    /// rest. `decaf_runs` still marks the rows the earlier hand model ran; the rows it refused
    /// as outside its allow-list (`g_fake_nested`, `g_extra_provides_unused`) now run too.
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
            // Fabric keeps 0.5.5 here. The hand model refused the shape as outside its
            // allow-list (`decaf_runs: false`); with the real resolver it runs.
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
            // As `g_fake_nested`: the unused extra alias kept the hand model out; it runs now.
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
            // The same holds for any library. Before review round 3 Decaf's nested selection
            // refused it; now Fabric's choice (the older copy and its child) is what runs.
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

    /// hotspot-mixinextras-jij, with the real resolver: Decaf launches a case only when Fabric
    /// Loader 0.20.1 keeps its own MixinExtras 0.5.5 (no selected jar is a `mixinextras`), and
    /// refuses at resolve wherever Fabric picks another copy or refuses the set. Where Fabric keeps
    /// 0.5.5, Decaf runs it unless a mod's range on either MixinExtras id is one Decaf's weave
    /// check cannot read exactly (`mixin::config_rows`), which refuses too. `decaf_runs` marks
    /// the cases the hand model before the real resolver already ran; those still run.
    #[test]
    fn nested_mixinextras_gives_way_to_the_builtin_only_where_fabric_keeps_it() {
        let dir = Archives::new().unwrap();
        for case in jij_cases() {
            let paths = jij_folder(&dir, &case);
            // A case watching another library (`libx`) says nothing about MixinExtras: there
            // Fabric keeps its 0.5.5 whenever it accepts the set, and Decaf runs its selection.
            let keeps_builtin =
                if case.watch == "mixinextras" || case.watch.ends_with("mixinextras") {
                    case.fabric == "0.5.5 nested"
                } else {
                    case.fabric != "error"
                };
            match prepare_staged(&paths, "main", &[]) {
                Ok((_, _, plan)) => {
                    assert!(
                        keeps_builtin,
                        "{}: launched, Fabric answers {}",
                        case.name, case.fabric
                    );
                    let mut selected = Vec::new();
                    for path in &plan.paths {
                        let metadata = crate::mixin::fabric_metadata(path).unwrap();
                        assert_ne!(
                            metadata["id"], "mixinextras",
                            "{}: {path} selected",
                            case.name
                        );
                        selected.push(format!(
                            "{} {}",
                            metadata["id"].as_str().unwrap(),
                            metadata["version"].as_str().unwrap()
                        ));
                    }
                    // A library row runs Fabric's own choice: the copy it names, and (for
                    // `x_lib_old_nests`) that older copy's nested child with it.
                    if !case.watch.ends_with("mixinextras") {
                        let version = case.fabric.split(' ').next().unwrap();
                        let chosen = format!("{} {version}", case.watch);
                        assert!(selected.contains(&chosen), "{}: {selected:?}", case.name);
                        if case.name == "x_lib_old_nests" {
                            assert!(
                                selected.contains(&"inner 1.0.0".to_owned()),
                                "{}: {selected:?}",
                                case.name
                            );
                            assert!(
                                !selected.contains(&"libx 2.0.0".to_owned()),
                                "{}: {selected:?}",
                                case.name
                            );
                        }
                    }
                }
                Err(refusal) => {
                    assert!(
                        case.watch.ends_with("mixinextras") || case.fabric == "error",
                        "{}: Fabric accepts this library set, Decaf refused: {}",
                        case.name,
                        refusal.reason
                    );
                    assert_eq!(
                        refusal.stage, "resolve",
                        "{}: {}",
                        case.name, refusal.reason
                    );
                    assert!(
                        !case.decaf_runs,
                        "{}: refused, must run: {}",
                        case.name, refusal.reason
                    );
                    if keeps_builtin {
                        assert!(
                            !refusal.reason.starts_with("Fabric Loader"),
                            "{}: Fabric keeps 0.5.5 but refused: {}",
                            case.name,
                            refusal.reason
                        );
                    }
                }
            }
        }
    }

    /// The `fabric` column above against the real Fabric Loader 0.20.1 resolver
    /// (`tests/oracle/JijOracle.java`: its discovery, the loader's own nested MixinExtras
    /// 0.5.5 included, then `ModResolver.resolve`), an oracle independent of `RealResolver`.
    /// Needs the pinned loader and ASM (`DECAF_FABRIC_RESOLVER_CP`, as every launch does) and
    /// `java`. Pure loader code: no game classes, no network.
    #[test]
    fn nested_mixinextras_table_is_fabric_loaders_answer() {
        let cp = crate::loader::real::tests::class_path().expect("the pinned Fabric resolver");
        let source =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/oracle/JijOracle.java");
        let dir = Archives::new().unwrap();
        for case in jij_cases() {
            jij_folder(&dir, &case);
            let output = std::process::Command::new("java")
                .arg("-cp")
                .arg(&cp)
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
        /// Launches exactly Fabric's set.
        Same,
        /// Refuses at `resolve`, with Fabric's own message.
        Refuses,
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
                decaf: Decaf::Refuses,
                jars: vec![(
                    "aa",
                    root("aa", "1", json!({"depends": {"fabric-api": "*"}}), &[]),
                )],
            },
            // Fabric leaves out a nested mod that breaks its own root, and so does Decaf.
            ResolveCase {
                name: "nested_breaks_root",
                fabric: &["aa 1 root"],
                decaf: Decaf::Same,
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

    /// Real pack (review rounds 1-2): with the real resolver, Decaf launches exactly the set
    /// Fabric Loader 0.20.1 selects (the `fabric` column, recorded from `RealpackOracle`) or
    /// refuses with Fabric's own message where Fabric refuses.
    #[test]
    fn resolve_cases_launch_fabrics_set_or_refuse() {
        let dir = Archives::new().unwrap();
        for case in resolve_cases() {
            let paths = resolve_folder(&dir, &case);
            let outcome = prepare_staged(&paths, "main", &[]);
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
                        .map(|line| line.rsplit_once(' ').unwrap().0.to_owned())
                        .collect();
                    assert_eq!(selected, expected, "{}", case.name);
                }
                (Decaf::Refuses, Err(refusal)) => {
                    assert_eq!(case.fabric, ["error"], "{}", case.name);
                    assert_eq!(
                        refusal.stage, "resolve",
                        "{}: {}",
                        case.name, refusal.reason
                    );
                    assert!(
                        fabric_refused(&refusal.reason, &[]),
                        "{}: {}",
                        case.name,
                        refusal.reason
                    );
                }
                (expected, Ok(_)) => panic!("{}: launched, expected {expected:?}", case.name),
                (expected, Err(refusal)) => panic!(
                    "{}: refused ({} {}), expected {expected:?}",
                    case.name, refusal.stage, refusal.reason
                ),
            }
        }
    }

    /// A sibling, its `provides` alias and Fabric's builtins answer dependencies; Fabric API
    /// is no longer answered by the host (it is a jar the pack must have).
    #[test]
    fn dependencies_a_sibling_alias_or_a_builtin_answers_do_not_refuse() {
        let dir = Archives::new().unwrap();
        let lib = root(
            &dir,
            "lib",
            json!({"schemaVersion":1,"id":"lib","version":"1","provides":["libalias"],
            "entrypoints":{"main":["x.Lib"]}}),
        );
        let user = root(
            &dir,
            "user",
            json!({"schemaVersion":1,"id":"user","version":"1",
            "depends":{"lib":"*","libalias":"*","fabricloader":"*","minecraft":"*","java":"*",
                       "mixinextras":"*"},
            "entrypoints":{"main":["x.User"]}}),
        );
        let (_, _, plan) = prepare(&[lib, user], "main", &[]).unwrap();
        // Mod-id order: `lib` sorts before `user`.
        assert_eq!(
            plan.entries
                .iter()
                .map(|(_, e)| e.class.as_str())
                .collect::<Vec<_>>(),
            ["x.Lib", "x.User"]
        );
    }

    /// A mod that takes a builtin's id, by `id` or `provides`: Fabric refuses `minecraft` and
    /// `java` ("Mods share ID with builtin mod"), and for `fabricloader` it selects the mod over
    /// its own jar, which Decaf refuses (review round 2, item 4).
    #[test]
    fn a_mod_with_a_builtin_id_refuses() {
        let dir = Archives::new().unwrap();
        for (name, metadata) in [
            (
                "idmc",
                json!({"schemaVersion":1,"id":"minecraft","version":"99"}),
            ),
            (
                "idjava",
                json!({"schemaVersion":1,"id":"java","version":"99"}),
            ),
            (
                "idloader",
                json!({"schemaVersion":1,"id":"fabricloader","version":"0.99.0"}),
            ),
            (
                "provmc",
                json!({"schemaVersion":1,"id":"aa","version":"1","provides":["minecraft"]}),
            ),
            (
                "provloader",
                json!({"schemaVersion":1,"id":"bb","version":"1","provides":["fabricloader"]}),
            ),
        ] {
            let mut metadata = metadata;
            metadata["entrypoints"] = json!({"main":["x.Main"]});
            let path = root(&dir, name, metadata);
            let (stage, reason) = refusal(&[path], "main");
            assert_eq!(stage, "resolve", "{name}: {reason}");
        }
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
            json!({"schemaVersion":1,"id":"both","version":"1","entrypoints":{"client":["x.Client"]}}),
        );
        assert_eq!(
            refusal(std::slice::from_ref(&both), "fabric"),
            ("discover", "no fabric entrypoint".to_owned())
        );
        assert_eq!(
            refusal(std::slice::from_ref(&both), "server"),
            ("discover", "no server entrypoint".to_owned())
        );
        let (_, _, plan) = prepare(&[both], "fabric-client", &[]).unwrap();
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
            json!({"schemaVersion":1,"id":"co","version":"1","environment":"client",
            "entrypoints":{"client":["x.Client"]}}),
        );
        assert_eq!(
            refusal(std::slice::from_ref(&client_only), "fabric"),
            ("load", "no Fabric mod for this side".to_owned())
        );
        let main = root(
            &dir,
            "all",
            json!({"schemaVersion":1,"id":"all","version":"1","entrypoints":{"main":["x.Main"]}}),
        );
        // Alongside a mod that loads on the server, the client-only one contributes nothing.
        let (_, _, plan) = prepare(&[client_only.clone(), main.clone()], "fabric", &[]).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].1.class, "x.Main");
        // On a client it loads.
        let (_, _, plan) = prepare(&[client_only, main], "fabric-client", &[]).unwrap();
        assert_eq!(plan.entries.len(), 2);
    }

    #[test]
    fn root_plan_pins_selected_bytes_and_config_order() {
        let w = tempfile::tempdir().unwrap();
        let path = w.path().join("selected.jar");
        fs::write(&path, b"first").unwrap();
        let paths = [path.to_string_lossy().into_owned()];
        let mut rows = ["a", "a.json", "10000", "0", "a", "b.json", "10000", "0"].map(String::from);
        let digest = root_plan(&paths, &rows).unwrap();
        assert_eq!(root_plan(&paths, &rows[..7]), None);
        rows.swap(1, 5);
        assert_ne!(root_plan(&paths, &rows).unwrap(), digest);
        rows.swap(1, 5);
        fs::write(&path, b"second").unwrap();
        assert_ne!(root_plan(&paths, &rows).unwrap(), digest);
        rows[3] = "1".into();
        assert_eq!(root_plan(&paths, &rows), None);
    }

    #[test]
    fn both_orders_of_the_settled_server_add_one_root_entry() {
        let with = "7eb51614b94345e8f3c8a482feb85f66a7c2846d87883eb74869cca03c56dd2e";
        let without = "80ccdf35877e069a8518a4fbf0f76eb9c1de8890292f9adea1f83822df0b8375";
        for plan in [with, without] {
            let added = root_additions(plan);
            assert_eq!(added, Some(&["repurposed_structures:json_conditions"][..]));
        }
        // Any other bytes or order stay unreviewed.
        assert_eq!(root_additions(&without.replace('8', "9")), None);
        assert_eq!(root_additions(""), None);
    }

    #[test]
    fn selection_plan_pins_archives_without_mixins() {
        let w = tempfile::tempdir().unwrap();
        let mut paths = ["mixin.jar", "plain.jar"].map(|name| {
            let path = w.path().join(name);
            fs::write(&path, name).unwrap();
            path.to_string_lossy().into_owned()
        });
        let mut rows = ["a", "a.json", "10000", "0"].map(String::from);
        let digest = selection_plan(&paths, &rows).unwrap();
        // The plain archive has no config row, so only this digest sees it change.
        let mixins = root_plan(&paths, &rows).unwrap();
        fs::write(&paths[1], b"listener").unwrap();
        assert_eq!(root_plan(&paths, &rows).unwrap(), mixins);
        assert_ne!(selection_plan(&paths, &rows).unwrap(), digest);
        fs::write(&paths[1], b"plain.jar").unwrap();
        assert_eq!(selection_plan(&paths, &rows).unwrap(), digest);
        assert_ne!(selection_plan(&paths[..1], &rows).unwrap(), digest);
        rows[2] = "17000".into();
        assert_ne!(selection_plan(&paths, &rows).unwrap(), digest);
        rows[2] = "10000".into();
        paths.swap(0, 1);
        rows[3] = "1".into();
        assert_ne!(selection_plan(&paths, &rows).unwrap(), digest);
        fs::remove_file(&paths[0]).unwrap();
        assert_eq!(selection_plan(&paths, &rows), None);
        assert!(!client_simple_registry_plan(&paths, &rows));
    }

    /// The four digests first pinned for the client were computed from the report's
    /// `mixin_configs`. Those follow the dependencies; the hashed rows follow Fabric's mod order.
    #[test]
    fn selection_plan_hashes_rows_in_mod_order_not_report_order() {
        let dir = Archives::new().unwrap();
        let config =
            br#"{"required":true,"package":"x","compatibilityLevel":"JAVA_21","mixins":[]}"#;
        let write = |id: &str, depends: Value| {
            let name = format!("{id}.mixins.json");
            let meta = json!({"schemaVersion":1,"id":id,"version":"1","depends":depends,
                "mixins":[name],"entrypoints":{"main":["x.Main"]}});
            let path = dir.0.join(format!("{id}.jar"));
            fs::write(&path, archive(meta, &[(name.as_str(), &config[..])])).unwrap();
            path.to_string_lossy().into_owned()
        };
        let jars = [write("aa", json!({"bb":"*"})), write("bb", json!({}))];
        let (_, _, plan) = prepare(&jars, "fabric-client", &[]).unwrap();
        let rows = plan.mixin_rows.as_chunks::<4>().0;
        let hashed: Vec<&str> = rows.iter().map(|row| row[0].as_str()).collect();
        assert_eq!(hashed, ["aa", "bb"]);
        let reported: Vec<&str> = plan
            .configs
            .iter()
            .map(|config| config["provider"].as_str().unwrap())
            .collect();
        assert_eq!(reported, ["bb", "aa"]);
        // Same archives, same configs: only the order separates the digests.
        let digest = selection_plan(&plan.paths, &plan.mixin_rows).unwrap();
        let report_order: Vec<String> = rows.iter().rev().flatten().cloned().collect();
        assert_ne!(selection_plan(&plan.paths, &report_order).unwrap(), digest);
    }

    #[test]
    fn registry_sync_stays_open_for_whole_server_stage_lists_only() {
        for kind in ["main", "main,server", "fabric", "preLaunch,main,server"] {
            assert!(registry_sync_stages(&stages(kind).1), "{kind}");
        }
        for kind in [
            "preLaunch",
            "server",
            "preLaunch,main",
            "preLaunch,server",
            "main,preLaunch,server",
            "preLaunch,main,main,server",
            "fabric-client",
            "preLaunch,main,client",
        ] {
            assert!(!registry_sync_stages(&stages(kind).1), "{kind}");
        }
    }

    #[test]
    fn registry_sync_config_must_select_the_pinned_archive() {
        let source = "nested/101.jar";
        let mut paths = ["other.jar", source].map(String::from);
        let mut rows = [
            "fabric-registry-sync-v0",
            "fabric-registry-sync-v0.mixins.json",
            "10000",
            "1",
        ]
        .map(String::from);
        assert!(registry_sync_selected(source, &paths, &rows));
        assert!(!registry_sync_selected(source, &paths, &rows[..3]));
        assert!(!registry_sync_selected(
            source,
            &paths,
            &[rows.as_slice(), rows.as_slice()].concat()
        ));
        paths.swap(0, 1);
        assert!(!registry_sync_selected(source, &paths, &rows));
        rows[3] = "0".into();
        assert!(registry_sync_selected(source, &paths, &rows));
        rows[0] = "other".into();
        assert!(!registry_sync_selected(source, &paths, &rows));
    }

    /// M2 regression: `parse_nested` preserves input order under parallel workers, reports the
    /// first failing nested jar's error deterministically when multiple fail, and falls back to
    /// read+write copy when `fs::rename` is unavailable (e.g. EXDEV).
    #[test]
    fn parse_nested_preserves_order_first_error_and_copy_fallback() {
        let src_dir = Archives::new().unwrap();
        let dst_dir = std::sync::Arc::new(Archives::new().unwrap());

        // 1) Copy fallback when rename is skipped, plus rename path when enabled.
        let sample_bytes = archive(
            json!({"schemaVersion": 1, "id": "fallback_mod", "version": "1.0.0"}),
            &[],
        );
        let src_file = src_dir.0.join("fallback.jar");
        fs::write(&src_file, &sample_bytes).unwrap();
        let copied_dst = dst_dir.0.join("copied.jar");
        let got_copy = move_or_copy_nested_bytes(&src_file, &copied_dst, false).unwrap();
        assert_eq!(got_copy, sample_bytes);
        assert_eq!(fs::read(&copied_dst).unwrap(), sample_bytes);
        assert!(src_file.exists(), "copy fallback must leave source intact");
        let moved_dst = dst_dir.0.join("moved.jar");
        let got_move = move_or_copy_nested_bytes(&src_file, &moved_dst, true).unwrap();
        assert_eq!(got_move, sample_bytes);
        assert!(!src_file.exists(), "rename path must move source");

        // 2) Parallel `parse_nested` preserves exact input order across 8 nested jars.
        let mut items = Vec::new();
        for i in 0..8 {
            let id = format!("nested_{i}");
            let bytes = archive(
                json!({"schemaVersion": 1, "id": id, "version": "1.0.0"}),
                &[],
            );
            let f = src_dir.0.join(format!("in_{i}.jar"));
            fs::write(&f, &bytes).unwrap();
            items.push(crate::loader::real::Nested {
                file: f,
                id,
                version: "1.0.0".into(),
                origin: format!("origin_{i}"),
                parents: vec!["parent".into()],
                entry: format!("META-INF/jars/in_{i}.jar"),
                entry_certain: true,
            });
        }
        let parsed = parse_nested(&items, 10, &dst_dir.0, &dst_dir);
        assert_eq!(parsed.len(), 8);
        for (i, res) in parsed.into_iter().enumerate() {
            let (path, jar, delayed) = res.expect("valid nested jar");
            assert!(!delayed);
            assert!(!delayed_registry_freeze(
                "fabric-registry-sync-v0",
                b"unverified"
            ));
            assert_eq!(
                path.file_name().and_then(|s| s.to_str()),
                Some(format!("{}.jar", 10 + i).as_str())
            );
            assert_eq!(
                jar.fabric_id.as_deref(),
                Some(format!("nested_{i}").as_str())
            );
        }

        // 3) When two nested jars fail, input-order collection reports the first one's error.
        let mut bad_items = Vec::new();
        for i in 0..6 {
            let id = format!("bad_{i}");
            let f = src_dir.0.join(format!("err_{i}.jar"));
            if i == 1 || i == 4 {
                fs::write(&f, b"not a zip archive").unwrap();
            } else {
                let bytes = archive(
                    json!({"schemaVersion": 1, "id": id, "version": "1.0.0"}),
                    &[],
                );
                fs::write(&f, &bytes).unwrap();
            }
            bad_items.push(crate::loader::real::Nested {
                file: f,
                id,
                version: "1.0.0".into(),
                origin: format!("bad-origin-{i}"),
                parents: vec!["parent".into()],
                entry: format!("META-INF/jars/err_{i}.jar"),
                entry_certain: true,
            });
        }
        let err = parse_nested(&bad_items, 20, &dst_dir.0, &dst_dir)
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .expect_err("must fail on corrupt nested jar");
        assert_eq!(err.stage, "load");
        assert!(
            err.reason.contains("bad-origin-1"),
            "must report first failing nested jar (index 1), got: {}",
            err.reason
        );
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn block_entity_builder_needs_one_additional_pinned_module() {
        assert_eq!(
            object_builder_module(TRANSFER_MODULES.into_iter().map(Some)),
            None
        );
        assert_eq!(
            object_builder_module([None, Some(OBJECT_BUILDER)].into_iter()),
            Some(1)
        );
        assert_eq!(
            object_builder_module([Some(OBJECT_BUILDER); 2].into_iter()),
            None
        );
        assert!(block_entity_builder_side(side("fabric")));
        assert!(!block_entity_builder_side(side("fabric-client")));
        assert!(!pinned_api_module(&[], OBJECT_BUILDER, 0));
        let wrong = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert!(!pinned_api_module(&[wrong.to_owned()], OBJECT_BUILDER, 0));
        assert!(
            parse_transfer_digest(&crate::fabric_api_audit::audit().modules[OBJECT_BUILDER].1)
                .is_some()
        );
    }

    #[test]
    fn transfer_requires_unambiguous_selected_modules_and_matching_bytes() {
        let mut ids = vec![
            None,
            Some(TRANSFER_MODULES[2]),
            Some("other"),
            Some(TRANSFER_MODULES[0]),
        ];
        assert_eq!(transfer_modules(ids.iter().copied()), None);
        ids.push(Some(TRANSFER_MODULES[1]));
        assert_eq!(transfer_modules(ids.iter().copied()), Some([3, 4, 1]));
        ids.push(Some(TRANSFER_MODULES[0]));
        assert_eq!(transfer_modules(ids.into_iter()), None);
        assert!(!pinned_transfer_modules(&[], [0, 1, 2]));
        let other = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert!(!pinned_transfer_modules(&[other.to_owned()], [0, 0, 0]));
        for id in TRANSFER_MODULES {
            assert!(
                parse_transfer_digest(&crate::fabric_api_audit::audit().modules[id].1).is_some()
            );
        }
        assert_eq!(parse_transfer_digest(&"x".repeat(64)), None);
    }
}
