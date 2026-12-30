//! The launch's selected game-target Mixins, handed to the host's answer gates
//! (w1220-p1b, review P2-1; `crate::runtime::game_mixin_gate`).
//!
//! Game targets are never woven on HotSpot (`mixin/mod.rs`), so the host must know which
//! selected handlers the real game would run before it answers about a game class.
//! `loader::fabric::Plan::open` calls:
//!
//! * [`pend`] before the loader opens: until the selection is read, every gated answer counts;
//! * [`install`] once `Entrypoints.open` has run Mixin's selection (every config plugin's
//!   `onLoad`, `getMixins` and `shouldApplyMixin`; `MixinWeaver.start`) and handed its plugin
//!   decisions to the session (`Counted.decided`, M1): the session's Mixin index, which follows
//!   them from then on, is the one selection these gates and P3's block rules read. Each Mixin
//!   is summarized from the mods' own jar bytes, never from Decaf's shim rewrite of a Fabric
//!   API class ([`class_bytes`]). The weaver's `filtered_game_mixins` (mod → mixin → game
//!   targets, the rows `Configs.gameTarget` records) only check it: a row the index lacks (a
//!   config a plugin added, which no jar declares) leaves the host `Pending`.
//!
//! [`scan_pack`] shares one pass over every class between selected array accessors,
//! overridable plugin helpers and [`judge_graph`]'s pinned state-graph proofs.
//!
//! Warm launches reuse a settled [`Selection`] from `<cache>/game-mixins/<sha256>.bin` (unless
//! `DECAF_GAME_MIXIN_CACHE=off`), keyed by the SHA-256 of the running binary, every captured table
//! and gate policy constant (`Selection::feed_cache_schema`), whether the mod class loader is
//! present, the effective multi-release JAR policy and versioned type names, the SHA-256 of every jar in `paths`
//! in classpath order (`file_digest::cached`, with its racy-git rule), the weaver rows,
//! the runtime selection and its certainty,
//! loaded configs and the ordered bytes of launch resources (including parent configs).
//! Prepared governance (including inherited configs) is keyed separately from raw resources.
//! Recheck every Service.supplied answer used in a proof, even negative parent lookups.
//! Every manifest `Class-Path` entry (both absent and resolved-in-`paths`) is re-checked on hit,
//! and any corrupt or mismatched cache file is ignored and rebuilt.
//!
//! The report reads the summary again at the end ([`check_late`] from `mixin::summary`): a
//! selection that grew after [`install`] (a config added late), or a config added late that may
//! own a Mixin the graph was judged with, is one counted call, since earlier answers were given
//! without it.
//!
//! A failure to read or install leaves the host `Pending`, so the gated answers stay counted:
//! the launch does not fail over it.
use crate::runtime::{
    ArrayAccessor, ClassFile, FieldScan, FieldStores, GameMixins, GraphEvidence, GraphPins,
    MixinConfig, NameScan, PackScan, PluginConfigs, PluginEdit, SchemaScan, SelectedRow, Selection,
    Supplied,
};
use jni::JNIEnv;
use jni::objects::{JByteArray, JClass, JValue};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SERVICE: &str = "decaf/rt/mixin/impl/Service";
const CACHE_MAGIC: &[u8; 8] = b"DCGC0017";

/// One manifest `Class-Path` token recorded for cache validation: `(jar_idx, token,
/// resolved_path_idx)` where `resolved_path_idx` is `None` if the sibling file was absent during
/// the build, or `Some(idx)` if it existed and matched `paths[idx]`.
type ManifestClassPath = (u32, String, Option<u32>);

/// Mark the selection unknown: every gated answer counts until [`install`].
pub(crate) fn pend() -> Result<(), String> {
    crate::hotspot::bridge::try_with(|s| s.backend.host().install_game_mixins(GameMixins::Pending))
        .map_err(|e| format!("pending game mixins: {e:?}"))
}

/// Read the weaver's selection and install it in the host. On any error the host stays
/// `Pending` and the reason goes to stderr. `paths` are the launch's jars, nested ones included,
/// and `mixin_rows` its config rows (`super::config_rows`).
pub(crate) fn install(env: &mut JNIEnv, paths: &[String], mixin_rows: &[String]) {
    // The same jars decide who may store `SharedConstants.CHECK_DATA_FIXER_SCHEMA`.
    let _ = crate::hotspot::bridge::try_with(|s| s.set_launch_jars(paths));
    let selection = (|| -> Result<Selection, String> {
        let (rows, prepared, refmaps) = match super::summary_value(env)? {
            Some(summary) => (
                rows(&summary)?,
                governance(&summary, mixin_rows),
                refmaps(&summary),
            ),
            // Entrypoints also publishes an explicit empty handover for zero configs.
            None => Default::default(),
        };
        let (launch, configs, versioned) = crate::hotspot::bridge::try_with(|s| {
            let context = s.backend.model_context();
            (
                context.launch_mixin_selection(),
                context.mixin_configs(),
                context.versioned_type_names(),
            )
        })
        .map_err(|e| format!("runtime selection: {e:?}"))?;
        let launch = launch.ok_or("the launch handed over no selection")?;
        if launch.all_uncertain {
            return Err("globally uncertain Mixin selection".into());
        }
        let mut runtime = BTreeMap::<String, BTreeSet<String>>::new();
        let mut certain = BTreeSet::new();
        for (target, mixins) in launch.by_target {
            for row in mixins {
                if row.certain {
                    certain.insert((target.clone(), row.name.clone()));
                }
                runtime.entry(row.name).or_default().insert(target.clone());
            }
        }
        let loader_present = has_loader(env);
        let cache = cache_root();
        let policy = cache.as_ref().and_then(|_| jar_policy(env));
        let mut evidence = LaunchEvidence::read(mixin_rows, prepared, certain, policy, |row| {
            let path = row.get(1)?;
            if row.get(3)?.as_str() == "-1" {
                return loader_resource(env, path, true).ok().flatten();
            }
            loader_resource(env, path, false).ok()?.or_else(|| {
                use std::io::Read as _;
                let jar =
                    std::fs::File::open(paths.get(row.get(3)?.parse::<usize>().ok()?)?).ok()?;
                let mut jar = zip::ZipArchive::new(std::io::BufReader::new(jar)).ok()?;
                let mut bytes = Vec::new();
                jar.by_name(path).ok()?.read_to_end(&mut bytes).ok()?;
                Some(bytes)
            })
        });
        evidence.incomplete = launch.uncertain_targets;
        evidence.versioned = versioned;
        evidence.refmaps = refmaps;
        // A Java error leaves the selection unread, a loader without the list leaves it unknown.
        evidence.opened = super::optional_strings(env, "mutableFields")?;
        let extendable_classes = super::optional_strings(env, "extendableClasses")?;
        let extendable_methods = super::optional_strings(env, "extendableMethods")?;
        let classes = Classes::new(env);
        let lookup = |name: &str| classes.get(name);
        let (mut selection, _) = build_or_load(
            &lookup,
            &|name| supplied(&mut classes.env.borrow_mut(), name),
            &evidence,
            || {
                (
                    classes.files.borrow().len(),
                    classes.read_time.get(),
                    classes.error.borrow_mut().take(),
                )
            },
            loader_present,
            rows,
            &runtime,
            &configs,
            paths,
            cache.as_deref(),
        )?;
        selection.open_fields(evidence.opened.take());
        selection.open_extendable(extendable_classes, extendable_methods);
        Ok(selection)
    })();
    let result = selection.and_then(|selection| {
        crate::hotspot::bridge::try_with(|s| {
            s.backend
                .host()
                .install_game_mixins(GameMixins::Selected(Arc::new(selection)))
        })
        .map_err(|e| format!("{e:?}"))
    });
    if let Err(error) = result {
        eprintln!("decaf: selected game mixins unread, gated answers stay counted: {error}");
    }
}

/// Give the shim of `MobCategory` the constants a selected enum Mixin adds. Real Fabric weaves
/// them into the class, and Decaf weaves no game class, so `valueOf` would throw for them.
///
/// Only with the live proof the entity factories need (`State::category_extension`), and before
/// any entrypoint can initialize the enum. `LaunchAccess.extendEnum` declines when the class was
/// already defined. The host models the constants only once the JVM has them. In every other case
/// the enum keeps its eight. Whenever a Mixin is on the enum, stderr says which it was, unless the
/// proven Mixins add no constant.
pub(crate) fn extend_categories(env: &mut JNIEnv) {
    // `State::category_extension` runs with the bridge state borrowed, and no Mixin has been
    // applied yet. A launch without a Mixin on the enum has nothing to audit.
    let targeted = env
        .new_string(crate::runtime::entity_builder::MOB_CATEGORY)
        .and_then(|owner| {
            env.call_static_method(
                "decaf/rt/GameMixins",
                "targeted",
                "(Ljava/lang/String;)Z",
                &[JValue::Object(&owner)],
            )
        })
        .and_then(|v| v.z());
    match targeted {
        Ok(true) => crate::hotspot::bridge::load_mixin_extension_registrars(env),
        Ok(false) => {}
        Err(_) => {
            let _ = env.exception_clear();
        }
    }
    let edit = match crate::hotspot::bridge::try_with(|s| s.category_extension(env)) {
        Ok(Ok(Some(edit))) => edit,
        Ok(Ok(None)) => return,
        Ok(Err((check, class))) => {
            eprintln!("decaf: MobCategory keeps its own constants: {check}: {class}");
            return;
        }
        Err(fail) => {
            eprintln!("decaf: MobCategory keeps its own constants: {fail:?}");
            return;
        }
    };
    let mut extend = || -> Result<bool, String> {
        let names: Vec<String> = edit.added_constants().map(str::to_owned).collect();
        let names = crate::hotspot::jstrings(env, &names)?;
        let owner = env
            .new_string(crate::runtime::entity_builder::MOB_CATEGORY)
            .map_err(|e| e.to_string())?;
        let surface = env
            .call_static_method(
                "decaf/rt/sandbox/LaunchAccess",
                "extendEnum",
                "(Ljava/lang/String;[Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&owner), JValue::Object(&names)],
            )
            .and_then(|v| v.l())
            .map_err(|_| crate::hotspot::java_error(env))?;
        if surface.is_null() {
            return Ok(false);
        }
        // Rewrites made from here on read another surface than the shared one.
        let loader = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
            .and_then(|v| v.l())
            .map_err(|_| crate::hotspot::java_error(env))?;
        env.call_method(
            &loader,
            "gameExtended",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&surface)],
        )
        .map_err(|_| crate::hotspot::java_error(env))?;
        // The JVM has the constants now, so this is no launch that kept its own.
        crate::hotspot::bridge::try_with(|s| s.extend_categories(&edit))
            .map_err(|e| format!("{e:?}"))?
            .then_some(true)
            .ok_or_else(|| "the selection changed".to_owned())
    };
    match extend() {
        Ok(true) => {
            let names: Vec<&str> = edit.added_constants().collect();
            eprintln!(
                "decaf: MobCategory has added constants: {}",
                names.join(" ")
            );
        }
        Ok(false) => eprintln!("decaf: MobCategory keeps its own constants: no private surface"),
        Err(error) => eprintln!("decaf: MobCategory's added constants are not modelled: {error}"),
    }
}

/// The weaver's summary, read again for the report: count a selection that changed since
/// [`install`] (`StdHost::note_game_mixin_rows`, `StdHost::note_graph_configs`).
pub(crate) fn check_late(summary: &Value) {
    let configs = governance(summary, &[]);
    let _ = crate::hotspot::bridge::try_with(|s| s.backend.host().note_graph_configs(&configs));
    let Ok(rows) = rows(summary) else {
        return;
    };
    let _ = crate::hotspot::bridge::try_with(|s| s.backend.host().note_game_mixin_rows(&rows));
}

/// The weaver's `governance` (`MixinWeaver.governance`): what each config Mixin holds says about
/// its Mixins, for `GraphEvidence::configs`. A config Mixin could not be asked about, or one of the
/// launch's own (`mixin_rows`) that it does not hold, is `None`; so is the whole list when the
/// weaver gave none.
fn governance(summary: &Value, mixin_rows: &[String]) -> Vec<Option<MixinConfig>> {
    let Some(rows) = summary.get("governance").and_then(Value::as_array) else {
        eprintln!("decaf: game mixin gate: Mixin's configs are not known");
        return vec![None];
    };
    let mut names = BTreeSet::new();
    let mut configs: Vec<Option<MixinConfig>> = rows
        .iter()
        .map(|row| {
            let name = row.get("name").and_then(Value::as_str)?;
            names.insert(name);
            let config = match row.get("unknown") {
                Some(_) => None,
                None => MixinConfig::read(name, row.to_string().as_bytes()),
            };
            if config.is_none() {
                let why = row.get("unknown").and_then(Value::as_str);
                eprintln!(
                    "decaf: game mixin gate: config not known: {name}: {}",
                    why.unwrap_or("unreadable")
                );
            }
            config
        })
        .collect();
    for path in mixin_rows.chunks(4).filter_map(|row| row.get(1)) {
        if !names.contains(path.as_str()) {
            eprintln!("decaf: game mixin gate: config not held by Mixin: {path}");
            configs.push(None);
        }
    }
    configs
}

/// The SHA-256 of the refmap each config's mapper read, for `GraphEvidence::refmaps`. The weaver
/// gives one only when that file, from the mods, is all the config maps names by.
fn refmaps(summary: &Value) -> BTreeMap<String, [u8; 32]> {
    let rows = summary.get("governance").and_then(Value::as_array);
    rows.into_iter()
        .flatten()
        .filter_map(|row| {
            let name = row.get("name").and_then(Value::as_str)?;
            let hex = row.get("refmap_sha256").and_then(Value::as_str)?;
            if hex.len() != 64 {
                return None;
            }
            let mut digest = [0; 32];
            for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
                *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            }
            Some((name.to_owned(), digest))
        })
        .collect()
}

/// `filtered_game_mixins` (`{mod: {mixin: [dotted target, ...]}}`) as rows with internal names.
fn rows(summary: &Value) -> Result<Vec<SelectedRow>, String> {
    let Some(mods) = summary.get("filtered_game_mixins") else {
        return Ok(Vec::new());
    };
    let mods = mods
        .as_object()
        .ok_or("filtered_game_mixins is not an object")?;
    let mut out = Vec::new();
    for (mod_id, mixins) in mods {
        let mixins = mixins
            .as_object()
            .ok_or_else(|| format!("filtered_game_mixins[{mod_id}] is not an object"))?;
        for (mixin, targets) in mixins {
            let targets = targets
                .as_array()
                .ok_or_else(|| format!("targets of {mixin} are not a list"))?
                .iter()
                .map(|t| t.as_str().map(|t| t.replace('.', "/")))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("a target of {mixin} is not a string"))?;
            out.push(SelectedRow {
                mod_id: mod_id.clone(),
                mixin: mixin.replace('.', "/"),
                targets,
            });
        }
    }
    out.sort();
    Ok(out)
}

/// Base directory for the persistent selection cache (`DECAF_CACHE_DIR` or
/// `~/.cache/decaf/hotspot`), or `None` when `DECAF_GAME_MIXIN_CACHE=off`.
fn cache_root() -> Option<PathBuf> {
    if std::env::var_os("DECAF_GAME_MIXIN_CACHE").is_some_and(|v| v == "off") {
        return None;
    }
    if let Some(dir) = std::env::var_os("DECAF_CACHE_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/decaf/hotspot"))
}

/// URLClassLoader and JarIndex can select different class bodies from identical
/// jar bytes on different launches. Use JarFile's frozen settings: a plugin may
/// have changed the corresponding system properties since JarFile initialized.
/// If a JDK does not expose this layout, keep building the selection cold.
fn jar_policy(env: &mut JNIEnv) -> Option<[u8; 6]> {
    const JAR: &str = "java/util/jar/JarFile";
    let policy = env.with_local_frame(8, |env| -> jni::errors::Result<_> {
        let version = env
            .call_static_method(JAR, "runtimeVersion", "()Ljava/lang/Runtime$Version;", &[])?
            .l()?;
        let feature = env.call_method(&version, "feature", "()I", &[])?.i()?;
        let enabled = env
            .get_static_field(JAR, "MULTI_RELEASE_ENABLED", "Z")?
            .z()?;
        let forced = env
            .get_static_field(JAR, "MULTI_RELEASE_FORCED", "Z")?
            .z()?;
        let mut key = [0; 6];
        key[..4].copy_from_slice(&feature.to_be_bytes());
        key[4] = u8::from(enabled);
        key[5] = u8::from(forced);
        Ok(key)
    });
    match policy {
        Ok(key) => Some(key),
        Err(_) => {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            None
        }
    }
}

fn has_loader(env: &mut JNIEnv) -> bool {
    let present = env.with_local_frame(4, |env| {
        let loader = env
            .get_static_field(SERVICE, "loader", "Ljava/net/URLClassLoader;")?
            .l()?;
        Ok::<_, jni::errors::Error>(!loader.is_null())
    });
    match present {
        Ok(v) => v,
        Err(_) => {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            false
        }
    }
}

/// The classes the summaries ask for, each read from the mods' jars ([`class_bytes`]) the first
/// time it is asked for and kept for the rest of [`build_or_load`]. One pass over the selection
/// then walks each Mixin's closure once. (Reading the closures round by round, rebuilding the
/// selection after each round, walked every pending closure again per round: 24 rounds, and
/// `mixin_handlers::summarize`'s 4,096-entry cache is smaller than the 198 client's 4,290
/// Mixins, so the client's `open_ms` went from 2.1 s to 38 s.)
struct Classes<'e, 'j> {
    env: RefCell<&'e mut JNIEnv<'j>>,
    /// Never removed from or replaced: a box's contents stay where they are while the map
    /// moves the box itself, so a reference into one is valid for as long as `self` is.
    files: RefCell<BTreeMap<String, Option<Box<ClassFile>>>>,
    read_time: std::cell::Cell<std::time::Duration>,
    error: RefCell<Option<String>>,
}

impl<'e, 'j> Classes<'e, 'j> {
    fn new(env: &'e mut JNIEnv<'j>) -> Self {
        Self {
            env: RefCell::new(env),
            files: RefCell::new(BTreeMap::new()),
            read_time: Default::default(),
            error: RefCell::new(None),
        }
    }

    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        class_bytes(&mut self.env.borrow_mut(), name).unwrap_or_else(|error| {
            self.error.borrow_mut().get_or_insert(error);
            None
        })
    }

    /// `name` (internal), read on first use; `None` when no mod jar has it or its bytes cannot be
    /// parsed: the summaries that asked are then incomplete and their gates stay closed. Transient
    /// JNI errors from [`class_bytes`] are recorded in [`Self::error`] so [`build_or_load`] skips
    /// caching and leaves the host `Pending`.
    fn get(&self, name: &str) -> Option<&ClassFile> {
        if let Some(file) = self.files.borrow().get(name) {
            return self.pin(file);
        }
        let started = std::time::Instant::now();
        let file = self
            .bytes(name)
            .and_then(|data| ClassFile::parse(&data).ok());
        self.read_time.set(self.read_time.get() + started.elapsed());
        let mut files = self.files.borrow_mut();
        let entry = files.entry(name.to_owned()).or_insert(file.map(Box::new));
        self.pin(entry)
    }

    /// A reference to the class in `file`, an entry of `self.files`, that lives as long as
    /// the borrow of `self` rather than the borrow of the map.
    fn pin(&self, file: &Option<Box<ClassFile>>) -> Option<&ClassFile> {
        // SAFETY: `file` is an entry of `self.files`, which only ever gains entries (see the
        // field doc): the box's heap contents are neither moved nor freed until `self` is
        // dropped, and nothing hands out a mutable reference to them. The returned reference
        // borrows `self`, so it cannot outlive the box.
        file.as_deref()
            .map(|file| unsafe { &*(file as *const ClassFile) })
    }
}

/// Load a cached settled [`Selection`] when `cache_root` is enabled and every input matches,
/// else build it fresh from `lookup` and `paths` and publish the cache entry atomically.
/// Answers `(selection, cache_hit)`.
#[allow(clippy::too_many_arguments)]
fn build_or_load<'a>(
    lookup: &(dyn Fn(&str) -> Option<&'a ClassFile> + 'a),
    bytes: &dyn Fn(&str) -> Option<Supplied>,
    evidence: &LaunchEvidence,
    stats: impl FnOnce() -> (usize, std::time::Duration, Option<String>),
    loader_present: bool,
    rows: Vec<SelectedRow>,
    runtime: &BTreeMap<String, BTreeSet<String>>,
    configs: &[MixinConfig],
    paths: &[String],
    cache_root: Option<&Path>,
) -> Result<(Selection, bool), String> {
    let started = std::time::Instant::now();
    let cache_state = cache_root.and_then(|root| {
        let digests_dir = root.join("file-digests");
        let cache_dir = root.join("game-mixins");
        let key = compute_cache_key(
            &digests_dir,
            loader_present,
            &rows,
            runtime,
            configs,
            paths,
            evidence,
        )?;
        Some((cache_dir, key))
    });
    let key_ms = started.elapsed().as_millis();
    if let Some((cache_dir, key)) = &cache_state {
        let load_started = std::time::Instant::now();
        if let Some((selection, edits)) = load_cached(cache_dir, key, paths, bytes) {
            eprintln!(
                "decaf: game mixin gate: cache hit ({} mixins, {} ms: key {} ms, load {} ms)",
                selection.mixin_count(),
                started.elapsed().as_millis(),
                key_ms,
                load_started.elapsed().as_millis()
            );
            report_plugins(&edits);
            return Ok((selection, true));
        }
    }

    let build_started = std::time::Instant::now();
    // A mod class whose Mixins are not all known has no code a handler's walk could read.
    let mut selection = Selection::build(runtime, rows, &|name: &str| {
        lookup(name).filter(|_| !evidence.incomplete.contains(name))
    });
    selection.mark_incomplete(&evidence.incomplete);
    if !selection.unlisted().is_empty() {
        return Err(format!(
            "the index lacks mixins the weaver lists: {:?}",
            selection.unlisted()
        ));
    }
    let accessors = selection.array_accessors();
    // Cover the runtime index and the actual resources selected by Mixin, including
    // parent-loaded configs and resource shadowing. An unread config may govern any target.
    let mut all_configs = configs.to_vec();
    all_configs.extend(evidence.configs.iter().flatten().cloned());
    all_configs.extend(evidence.prepared.iter().flatten().cloned());
    if evidence
        .configs
        .iter()
        .chain(&evidence.prepared)
        .any(Option::is_none)
    {
        return Err("unreadable launch mixin config".into());
    }
    let plugins = selection.plugin_configs(&all_configs, lookup);
    let mut names = NameScan::wanted(GraphPins::committed(), &selection);
    let (scan, manifest_class_paths) = scan_pack(
        &accessors,
        &plugins,
        paths,
        cache_state.is_some(),
        selection.needs_remainder_scan(),
        &mut names,
    );
    let edits = selection.judge_plugins(&plugins, lookup, &scan);
    if !accessors.is_empty() {
        report_arrays(&mut selection, &accessors, &scan);
    }
    if let Err(why) = selection.prove_bootstrap(&scan) {
        eprintln!("decaf: game mixin gate: an earlier bootstrap is not excluded: {why}");
    }
    // Record only names actually consulted, including classes expected to be absent.
    // A parent-only change cannot be detected from the mod jar hashes.
    let answers = RefCell::new(BTreeMap::new());
    let resolve = |name: &str| {
        answers
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| bytes(name))
            .clone()
    };
    judge_graph(&mut selection, evidence, &resolve, names.as_ref());
    selection.resolve_graph_classes(lookup, &resolve);
    selection.resolve_versioned_types(&evidence.versioned, &resolve);
    report_plugins(&edits);
    selection.store_fields(stored_fields(evidence.opened.as_deref(), paths));
    // An unresolved selected class is safe to count for this launch, but a
    // later working loader must have another chance to supply its evidence.
    let resolved = cache_state.is_some()
        && runtime
            .keys()
            .all(|name| lookup(name).is_some_and(|f| f.name == *name));
    let (classes_read, read_time, error) = stats();
    eprintln!(
        "decaf: game mixin gate: {} mixins summarized from {} classes, {} ms ({} ms reading)",
        selection.mixin_count(),
        classes_read,
        build_started.elapsed().as_millis(),
        read_time.as_millis()
    );
    if let Some(error) = error {
        return Err(error);
    }
    if let Some((cache_dir, key)) = &cache_state
        && resolved
        && scan.is_complete()
        && let Some(class_paths) = manifest_class_paths
    {
        let _ = store_cached(
            cache_dir,
            key,
            &class_paths,
            &answers.into_inner(),
            &edits,
            &selection,
        );
    }
    Ok((selection, false))
}

/// Which game fields some class of the launch's jars may store, or `None` when that is not known.
fn stored_fields(opened: Option<&[String]>, paths: &[String]) -> Option<FieldStores> {
    let mut fields: Vec<String> = crate::runtime::storable_fields().collect();
    fields.extend_from_slice(opened?);
    let start = || FieldScan::new(&fields);
    let stored =
        each_pack_class(paths, start, FieldScan::add, FieldScan::merge).and_then(FieldScan::finish);
    match &stored {
        Ok(stored) => eprintln!(
            "decaf: game mixin gate: field scan saw {} exact stores, {} reflective owners, any_reflective={}, any_unsafe={} across {} fields",
            stored.exact_count(),
            stored.reflective_owners.len(),
            stored.any_reflective,
            stored.any_unsafe,
            fields.len(),
        ),
        Err(why) => eprintln!("decaf: game mixin gate: any game field may be stored: {why}"),
    }
    stored.ok()
}

fn hex_digest(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hash_field(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_be_bytes());
    h.update(bytes);
}

fn hash_opt_str(h: &mut Sha256, s: Option<&str>) {
    match s {
        Some(s) => {
            hash_field(h, &[1]);
            hash_field(h, s.as_bytes());
        }
        None => hash_field(h, &[0]),
    }
}

fn hash_opt_i32(h: &mut Sha256, v: Option<i32>) {
    match v {
        Some(v) => {
            hash_field(h, &[1]);
            hash_field(h, &v.to_be_bytes());
        }
        None => hash_field(h, &[0]),
    }
}

/// Content SHA-256 of every jar in `paths`, in exact classpath order, using
/// [`crate::hotspot::file_digest::cached`] across worker threads.
fn hash_paths(digests_dir: &Path, paths: &[String]) -> Option<Vec<[u8; 32]>> {
    if paths.is_empty() {
        return Some(Vec::new());
    }
    let workers = crate::hotspot::loader::fabric::resolve_worker_count(paths.len());
    if workers <= 1 || paths.len() < 4 {
        return paths
            .iter()
            .map(|p| crate::hotspot::file_digest::cached(digests_dir, Path::new(p)).ok())
            .collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<[u8; 32]>>> = (0..paths.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let failed = std::sync::atomic::AtomicBool::new(false);
    let worker = || {
        while !failed.load(std::sync::atomic::Ordering::Relaxed) {
            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(path) = paths.get(idx) else {
                break;
            };
            match crate::hotspot::file_digest::cached(digests_dir, Path::new(path)) {
                Ok(digest) => {
                    *results[idx].lock().unwrap_or_else(|p| p.into_inner()) = Some(digest);
                }
                Err(_) => {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    break;
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            let _ = std::thread::Builder::new()
                .name("decaf-mixin-hash".into())
                .spawn_scoped(scope, worker);
        }
        worker();
    });
    if failed.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    results
        .into_iter()
        .map(|slot| slot.into_inner().ok().flatten())
        .collect()
}

/// Cryptographic key covering every input that determines a launch's settled [`Selection`]:
/// binary digest, gate schema/captured tables, loader presence, ordered jar SHA-256 digests,
/// weaver rows, runtime selection, and loaded Mixin configs.
fn compute_cache_key(
    digests_dir: &Path,
    loader_present: bool,
    rows: &[SelectedRow],
    runtime: &BTreeMap<String, BTreeSet<String>>,
    configs: &[MixinConfig],
    paths: &[String],
    evidence: &LaunchEvidence,
) -> Option<[u8; 32]> {
    if !loader_present
        || evidence
            .configs
            .iter()
            .chain(&evidence.prepared)
            .any(Option::is_none)
    {
        return None;
    }
    let policy = evidence.jar_policy?;
    std::fs::create_dir_all(digests_dir).ok()?;
    let exe = std::env::current_exe().ok()?;
    let exe_digest = crate::hotspot::file_digest::cached(digests_dir, &exe).ok()?;
    let jar_digests = hash_paths(digests_dir, paths)?;

    let mut h = Sha256::new();
    hash_field(&mut h, b"decaf-game-mixin-cache-v18");
    hash_field(&mut h, &exe_digest);
    hash_field(&mut h, &policy);
    hash_field(&mut h, &evidence.digest);
    hash_field(&mut h, &(evidence.versioned.len() as u64).to_be_bytes());
    for name in &evidence.versioned {
        hash_field(&mut h, name.as_bytes());
    }
    hash_field(&mut h, &(evidence.incomplete.len() as u64).to_be_bytes());
    for target in &evidence.incomplete {
        hash_field(&mut h, target.as_bytes());
    }
    hash_field(&mut h, &(evidence.certain.len() as u64).to_be_bytes());
    for (target, mixin) in &evidence.certain {
        hash_field(&mut h, target.as_bytes());
        hash_field(&mut h, mixin.as_bytes());
    }
    hash_field(&mut h, &(evidence.refmaps.len() as u64).to_be_bytes());
    match &evidence.opened {
        None => hash_field(&mut h, &[0]),
        Some(fields) => {
            hash_field(&mut h, &(fields.len() as u64 + 1).to_be_bytes());
            for field in fields {
                hash_field(&mut h, field.as_bytes());
            }
        }
    }
    for (config, digest) in &evidence.refmaps {
        hash_field(&mut h, config.as_bytes());
        hash_field(&mut h, digest);
    }
    Selection::feed_cache_schema(|chunk| hash_field(&mut h, chunk));
    hash_field(&mut h, &[u8::from(loader_present)]);

    hash_field(&mut h, &(jar_digests.len() as u64).to_be_bytes());
    for (path, digest) in paths.iter().zip(&jar_digests) {
        // The six optional files omitted from the pinned manifest must still be absent
        // here, including after relocating an otherwise byte-identical pack.
        if hex_digest(digest) == WORLD_EDIT && !optional_dependencies_absent(Path::new(path)) {
            return None;
        }
        hash_field(&mut h, digest);
    }

    hash_field(&mut h, &(rows.len() as u64).to_be_bytes());
    for row in rows {
        hash_field(&mut h, row.mod_id.as_bytes());
        hash_field(&mut h, row.mixin.as_bytes());
        hash_field(&mut h, &(row.targets.len() as u64).to_be_bytes());
        for target in &row.targets {
            hash_field(&mut h, target.as_bytes());
        }
    }

    hash_field(&mut h, &(runtime.len() as u64).to_be_bytes());
    for (mixin, targets) in runtime {
        hash_field(&mut h, mixin.as_bytes());
        hash_field(&mut h, &(targets.len() as u64).to_be_bytes());
        for target in targets {
            hash_field(&mut h, target.as_bytes());
        }
    }

    hash_field(&mut h, &(configs.len() as u64).to_be_bytes());
    hash_field(&mut h, &(evidence.prepared.len() as u64).to_be_bytes());
    for cfg in configs.iter().chain(evidence.prepared.iter().flatten()) {
        hash_field(&mut h, cfg.path.as_bytes());
        hash_opt_str(&mut h, cfg.package.as_deref());
        for list in [&cfg.mixins, &cfg.client, &cfg.server] {
            hash_field(&mut h, &(list.len() as u64).to_be_bytes());
            for item in list {
                hash_field(&mut h, item.as_bytes());
            }
        }
        hash_field(&mut h, &[u8::from(cfg.required)]);
        hash_opt_i32(&mut h, cfg.priority);
        hash_opt_i32(&mut h, cfg.mixin_priority);
        hash_opt_str(&mut h, cfg.plugin.as_deref());
        hash_opt_str(&mut h, cfg.refmap.as_deref());
        hash_opt_str(&mut h, cfg.parent.as_deref());
    }
    Some(h.finalize().into())
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, u32::try_from(s.len()).expect("string overflow"));
    out.extend_from_slice(s.as_bytes());
}

fn read_slice<'a>(bytes: &'a [u8], pos: &mut usize, len: usize) -> Option<&'a [u8]> {
    let end = pos.checked_add(len)?;
    let slice = bytes.get(*pos..end)?;
    *pos = end;
    Some(slice)
}

fn read_u32(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        read_slice(bytes, pos, 4)?.try_into().ok()?,
    ))
}

fn read_str(bytes: &[u8], pos: &mut usize) -> Option<String> {
    let len = usize::try_from(read_u32(bytes, pos)?).ok()?;
    let raw = read_slice(bytes, pos, len)?;
    std::str::from_utf8(raw).ok().map(str::to_owned)
}

/// The source tag matters even when both loaders have byte-identical copies.
/// Keep unknown answers distinct from absence and from either kind of file.
fn answer_digest(answer: Option<&Supplied>) -> [u8; 32] {
    let mut h = Sha256::new();
    let (tag, data): (u8, &[u8]) = match answer {
        None => (0, &[]),
        Some(Supplied::Mod(bytes)) => (b'M', bytes),
        Some(Supplied::Parent(bytes)) => (b'P', bytes),
        Some(Supplied::BlockShim(bytes)) => (b'S', bytes),
        Some(Supplied::Unknown(why)) => (b'?', why.as_bytes()),
    };
    h.update([tag]);
    h.update(data);
    h.finalize().into()
}

fn load_cached(
    cache_dir: &Path,
    key: &[u8; 32],
    paths: &[String],
    supplied: &dyn Fn(&str) -> Option<Supplied>,
) -> Option<(Selection, Vec<PluginEdit>)> {
    let path = cache_dir.join(format!("{}.bin", hex_digest(key)));
    let bytes = std::fs::read(path).ok()?;
    // Minimum size: magic(8) + key(32) + cp_len(4) + answers_len(4) + edits_len(4) + payload_len(4) + sha256(32)
    if bytes.len() < 88 || &bytes[..8] != CACHE_MAGIC {
        return None;
    }
    let body = &bytes[..bytes.len() - 32];
    let checksum = &bytes[bytes.len() - 32..];
    if Sha256::digest(body).as_slice() != checksum {
        return None;
    }
    if &body[8..40] != key {
        return None;
    }
    let mut pos = 40;
    let cp_len = usize::try_from(read_u32(body, &mut pos)?).ok()?;
    if cp_len > body.len().saturating_sub(pos) / 9 {
        return None;
    }
    for _ in 0..cp_len {
        let jar_idx = usize::try_from(read_u32(body, &mut pos)?).ok()?;
        let entry = read_str(body, &mut pos)?;
        let resolved_idx = match read_slice(body, &mut pos, 1)?[0] {
            0 => None,
            1 => Some(usize::try_from(read_u32(body, &mut pos)?).ok()?),
            _ => return None,
        };
        let jar_path = paths.get(jar_idx)?;
        if scanned(jar_path, &entry, paths).ok()? != resolved_idx {
            return None;
        }
    }
    for _ in 0..read_u32(body, &mut pos)? {
        let name = read_str(body, &mut pos)?;
        let expected = read_slice(body, &mut pos, 32)?;
        if expected != answer_digest(supplied(&name).as_ref()) {
            return None;
        }
    }
    let edits_len = usize::try_from(read_u32(body, &mut pos)?).ok()?;
    if edits_len > body.len().saturating_sub(pos) / 13 {
        return None;
    }
    let mut edits = Vec::with_capacity(edits_len);
    for _ in 0..edits_len {
        let has_plugin = read_slice(body, &mut pos, 1)?[0];
        let plugin = match has_plugin {
            0 => None,
            1 => Some(read_str(body, &mut pos)?),
            _ => return None,
        };
        let mixin = read_str(body, &mut pos)?;
        let target = read_str(body, &mut pos)?;
        let why = read_str(body, &mut pos)?;
        edits.push(PluginEdit {
            plugin,
            mixin,
            target,
            why,
        });
    }
    let payload_len = usize::try_from(read_u32(body, &mut pos)?).ok()?;
    let payload = read_slice(body, &mut pos, payload_len)?;
    if pos != body.len() {
        return None;
    }
    let selection = Selection::from_bytes(payload)?;
    selection
        .unlisted()
        .is_empty()
        .then_some((selection, edits))
}

fn store_cached(
    cache_dir: &Path,
    key: &[u8; 32],
    manifest_class_paths: &[ManifestClassPath],
    answers: &BTreeMap<String, Option<Supplied>>,
    edits: &[PluginEdit],
    selection: &Selection,
) -> std::io::Result<()> {
    std::fs::create_dir_all(cache_dir)?;
    let payload = selection.to_bytes();
    let mut buf = Vec::with_capacity(88 + payload.len());
    buf.extend_from_slice(CACHE_MAGIC);
    buf.extend_from_slice(key);
    put_u32(
        &mut buf,
        u32::try_from(manifest_class_paths.len()).map_err(std::io::Error::other)?,
    );
    for (jar_idx, entry, resolved_idx) in manifest_class_paths {
        put_u32(&mut buf, *jar_idx);
        put_str(&mut buf, entry);
        match resolved_idx {
            None => buf.push(0),
            Some(idx) => {
                buf.push(1);
                put_u32(&mut buf, *idx);
            }
        }
    }
    put_u32(
        &mut buf,
        u32::try_from(answers.len()).map_err(std::io::Error::other)?,
    );
    for (name, answer) in answers {
        put_str(&mut buf, name);
        buf.extend_from_slice(&answer_digest(answer.as_ref()));
    }
    put_u32(
        &mut buf,
        u32::try_from(edits.len()).map_err(std::io::Error::other)?,
    );
    for edit in edits {
        match &edit.plugin {
            Some(plugin) => {
                buf.push(1);
                put_str(&mut buf, plugin);
            }
            None => buf.push(0),
        }
        put_str(&mut buf, &edit.mixin);
        put_str(&mut buf, &edit.target);
        put_str(&mut buf, &edit.why);
    }
    put_u32(
        &mut buf,
        u32::try_from(payload.len()).map_err(std::io::Error::other)?,
    );
    buf.extend_from_slice(&payload);
    let checksum = Sha256::digest(&buf);
    buf.extend_from_slice(&checksum);

    let dest = cache_dir.join(format!("{}.bin", hex_digest(key)));
    let mut stage = tempfile::NamedTempFile::new_in(cache_dir)?;
    stage.write_all(&buf)?;
    stage.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

/// Every class of every jar in `paths` that can name an array one of `accessors` hands out or a
/// method the `plugins` pass a target to, a class the graph proof names, or a possible potion remainder
/// writer. If none need a scan, only read manifests when checking cache eligibility.
fn scan_pack(
    accessors: &[ArrayAccessor],
    plugins: &PluginConfigs,
    paths: &[String],
    need_manifests: bool,
    need_remainder: bool,
    names: &mut Option<NameScan>,
) -> (PackScan, Option<Vec<ManifestClassPath>>) {
    let started = std::time::Instant::now();
    let arrays: BTreeSet<String> = accessors
        .iter()
        .filter_map(|a| a.array().map(str::to_owned))
        .collect();
    let empty = || PackScan::new(arrays.iter().cloned()).watch(plugins.watched());
    if !need_remainder
        && names.is_none()
        && accessors.is_empty()
        && plugins.watched().next().is_none()
    {
        let manifests = need_manifests
            .then(|| collect_manifest_class_paths(paths))
            .flatten();
        return (empty(), manifests);
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let whole = std::sync::Mutex::new((empty(), names.clone()));
    let manifests_all = std::sync::Mutex::new(Some(Vec::<ManifestClassPath>::new()));
    let worker = || {
        let mut scan = empty();
        let mut local_names = names.clone();
        let mut local_manifests = Vec::new();
        let mut cacheable = true;
        while let Some(path) = {
            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            paths.get(idx).map(|p| (idx, p))
        } {
            let (idx, path) = path;
            match scan_jar(&mut scan, path, paths, local_names.as_mut()) {
                Ok(entries) => {
                    for (entry, resolved) in entries {
                        let resolved_u32 = match resolved {
                            None => Some(None),
                            Some(r) => u32::try_from(r).ok().map(Some),
                        };
                        if let (Ok(i), Some(r)) = (u32::try_from(idx), resolved_u32) {
                            local_manifests.push((i, entry, r));
                        } else {
                            cacheable = false;
                        }
                    }
                }
                Err(error) => {
                    cacheable = false;
                    if let Some(n) = &mut local_names {
                        n.fail(format!("{path}: {error}"));
                    }
                    scan.fail(format!("{path}: {error}"));
                }
            }
        }
        let mut all = whole.lock().unwrap_or_else(|p| p.into_inner());
        all.0.merge(scan);
        if let (Some(all), Some(local)) = (&mut all.1, local_names) {
            all.merge(local);
        }
        drop(all);
        let mut guard = manifests_all.lock().unwrap_or_else(|p| p.into_inner());
        if !cacheable {
            *guard = None;
        } else if let Some(all) = guard.as_mut() {
            all.extend(local_manifests);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..crate::hotspot::loader::fabric::resolve_worker_count(paths.len()) {
            // As the loader's parse workers: class parsing recurses through annotation values.
            // A worker that cannot start leaves its share to the others.
            let _ = std::thread::Builder::new()
                .name("decaf-classes".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, worker);
        }
        worker();
    });
    let (whole, merged) = whole.into_inner().unwrap_or_else(|p| p.into_inner());
    *names = merged;
    let mut manifests = manifests_all
        .into_inner()
        .unwrap_or_else(|p| p.into_inner());
    if !whole.is_complete() {
        manifests = None;
    } else if let Some(list) = manifests.as_mut() {
        list.sort();
        list.dedup();
    }
    eprintln!(
        "decaf: game mixin gate: {} classes scanned, {} ms",
        whole.classes_seen(),
        started.elapsed().as_millis()
    );
    (whole, manifests)
}

/// Read only `META-INF/MANIFEST.MF` from every jar in `paths` when full class scanning was not
/// needed, collecting all `Class-Path` entries (both absent and resolved-in-`paths`) for cache
/// validation. Returns `None` if any jar fails to read, uses a URL scheme/escape, or names an
/// existing sibling jar outside `paths` (uncacheable).
fn collect_manifest_class_paths(paths: &[String]) -> Option<Vec<ManifestClassPath>> {
    use std::io::Read as _;
    let per_jar = |idx: usize| -> Option<Vec<ManifestClassPath>> {
        let path = &paths[idx];
        let jar_idx = u32::try_from(idx).ok()?;
        let file = std::fs::File::open(path).ok()?;
        let mut jar = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
        let mut manifest_indices = Vec::new();
        for i in 0..jar.len() {
            let name = jar.name_for_index(i)?.ok()?;
            if name.eq_ignore_ascii_case("META-INF/MANIFEST.MF") {
                manifest_indices.push(i);
            }
        }
        let mut entries = Vec::new();
        let mut bytes = Vec::new();
        for i in manifest_indices {
            bytes.clear();
            let mut entry = jar.by_index(i).ok()?;
            entry.read_to_end(&mut bytes).ok()?;
            for other in manifest_dependencies(path, &bytes).ok()? {
                let resolved = scanned(path, &other, paths)
                    .ok()?
                    .map(u32::try_from)
                    .transpose()
                    .ok()?;
                entries.push((jar_idx, other, resolved));
            }
        }
        Some(entries)
    };
    let workers = crate::hotspot::loader::fabric::resolve_worker_count(paths.len());
    let mut out = Vec::new();
    if workers <= 1 || paths.len() < 4 {
        for idx in 0..paths.len() {
            out.extend(per_jar(idx)?);
        }
    } else {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let failed = std::sync::atomic::AtomicBool::new(false);
        let merged = std::sync::Mutex::new(Vec::new());
        let worker = || {
            let mut local = Vec::new();
            while !failed.load(std::sync::atomic::Ordering::Relaxed) {
                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if idx >= paths.len() {
                    break;
                }
                match per_jar(idx) {
                    Some(items) => local.extend(items),
                    None => {
                        failed.store(true, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                }
            }
            merged
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .extend(local);
        };
        std::thread::scope(|scope| {
            for _ in 1..workers {
                let _ = std::thread::Builder::new()
                    .name("decaf-manifests".into())
                    .spawn_scoped(scope, worker);
            }
            worker();
        });
        if failed.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        out = merged.into_inner().unwrap_or_else(|p| p.into_inner());
    }
    out.sort();
    out.dedup();
    Some(out)
}

/// Prove that nothing in the launch stores into the arrays the selected state-graph accessors
/// hand out (`crate::runtime::array_alias`). An accessor it cannot prove keeps every block's
/// graph counted. One line says how many are proved, and one why each other one is not.
fn report_arrays(selection: &mut Selection, accessors: &[ArrayAccessor], scan: &PackScan) {
    let unproved = selection.prove_arrays(scan);
    eprintln!(
        "decaf: game mixin gate: {} of {} state arrays accessors hand out are never stored into",
        accessors.len() - unproved.len(),
        accessors.len()
    );
    for (accessor, why) in unproved {
        eprintln!(
            "decaf: game mixin gate: {}.{} may be stored into: {why}",
            accessor.mixin, accessor.name
        );
    }
}

/// One line per config plugin that may change a target itself, with the first Mixin it does it
/// under and why.
fn report_plugins(edits: &[PluginEdit]) {
    let mut seen: BTreeMap<&Option<String>, (usize, &PluginEdit)> = BTreeMap::new();
    for edit in edits {
        seen.entry(&edit.plugin).or_insert((0, edit)).0 += 1;
    }
    for (plugin, (count, first)) in seen {
        eprintln!(
            "decaf: game mixin gate: {} may change {count} game targets itself, first {} under {}: \
             {}",
            plugin.as_deref().unwrap_or("an unknown config's plugin"),
            first.target,
            first.mixin,
            first.why
        );
    }
}

/// Add every class of the jar at `path` to `scan`. A jar its manifest's `Class-Path` names is one
/// the loader also reads classes from (`JarIndex`): a non-UTF-8 manifest, a token that uses URL
/// or non-lexical traversal syntax ([`resolve_class_path_target`]), or a target that exists
/// outside `paths` is an error, since nothing scans it. Returns each dependency and its index
/// in `paths` (or `None` when absent). The pinned optional files checked directly in
/// [`compute_cache_key`] are never used as class paths.
fn scan_jar(
    scan: &mut PackScan,
    path: &str,
    paths: &[String],
    mut names: Option<&mut NameScan>,
) -> Result<Vec<(String, Option<usize>)>, String> {
    each_class(path, paths, &mut |name, bytes| {
        scan.add(name, bytes);
        if let Some(names) = &mut names {
            names.add(name, bytes);
        }
    })
}

/// [`scan_jar`]'s walk: hand `class` every class entry of the jar at `path`, by its entry name.
fn each_class(
    path: &str,
    paths: &[String],
    class: &mut dyn FnMut(&str, &[u8]),
) -> Result<Vec<(String, Option<usize>)>, String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut jar = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let mut entries = Vec::new();
    for index in 0..jar.len() {
        let mut entry = jar.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if name.eq_ignore_ascii_case("META-INF/MANIFEST.MF") {
            bytes.clear();
            entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            for other in manifest_dependencies(path, &bytes)? {
                let resolved = scanned(path, &other, paths)?;
                entries.push((other, resolved));
            }
            continue;
        }
        if !name.ends_with(".class") {
            continue;
        }
        bytes.clear();
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        class(&name, &bytes);
    }
    Ok(entries)
}

/// The classes of the launch's jars whose static initializer clears
/// `SharedConstants.CHECK_DATA_FIXER_SCHEMA` and puts back what it found
/// (`crate::runtime::SchemaScan`), or why the pack's use of the field is not known. Called
/// at most once per session, and only by a pack that touches the field (`bridge::schema_flag`).
pub(crate) fn schema_initializers(paths: &[String]) -> Result<BTreeSet<String>, String> {
    let scan = each_pack_class(
        paths,
        SchemaScan::default,
        SchemaScan::add,
        SchemaScan::merge,
    )?
    .finish()?;
    if scan.is_empty() {
        return Ok(BTreeSet::new());
    }
    each_pack_class(
        paths,
        || scan.clone(),
        |scan, name, bytes| scan.add(name, bytes),
        |scan, part| scan.merge(part),
    )?
    .finish()
}

/// Hand every class of every jar in `paths` to a scan: one part per worker, joined at the end.
/// A jar that cannot be read, or that nothing got to, is an error.
fn each_pack_class<T: Send>(
    paths: &[String],
    start: impl Fn() -> T + Sync,
    add: impl Fn(&mut T, &str, &[u8]) + Sync,
    merge: impl Fn(&mut T, T) + Sync,
) -> Result<T, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let whole = std::sync::Mutex::new((start(), 0, None::<String>));
    let worker = || {
        let (mut part, mut read, mut failed) = (start(), 0, None);
        while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Err(error) =
                each_class(path, paths, &mut |name, bytes| add(&mut part, name, bytes))
            {
                failed = Some(format!("{path}: {error}"));
                break;
            }
            read += 1;
        }
        let mut whole = whole.lock().unwrap_or_else(|p| p.into_inner());
        merge(&mut whole.0, part);
        whole.1 += read;
        if whole.2.is_none() {
            whole.2 = failed;
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..crate::hotspot::loader::fabric::resolve_worker_count(paths.len()) {
            // As in `scan_pack`: class parsing recurses through annotation values. The caller
            // is a thread of the JVM, whose stack may be small, so it takes no share.
            let _ = std::thread::Builder::new()
                .name("decaf-classes".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, worker);
        }
    });
    let (whole, read, failed) = whole.into_inner().unwrap_or_else(|p| p.into_inner());
    match failed {
        Some(error) => Err(error),
        None if read != paths.len() => Err("not every jar was read".into()),
        None => Ok(whole),
    }
}

/// WorldEdit 7.4.6 ships six optional parent-directory probes in the settled Fabric pack.
/// Never resolve a parent token as a class path. For this exact jar we can instead prove
/// independently that none of the six files exists. Recheck before every cache lookup.
const WORLD_EDIT: &str = "24f2338ac9d5e7205f15cdb4a118924c5d9cbd48ab0cabf8ba36b07b7d64c22b";
const OPTIONAL_FILES: [&str; 6] = [
    "truezip.jar",
    "WorldEdit/truezip.jar",
    "truevfs.jar",
    "WorldEdit/truevfs.jar",
    "js.jar",
    "WorldEdit/js.jar",
];

fn optional_dependencies_absent(jar: &Path) -> bool {
    // Require an absolute, canonical base so the JDK and filesystem agree on its parent.
    if !jar.is_absolute() || jar.canonicalize().as_deref().ok() != Some(jar) {
        return false;
    }
    let Some(parent) = jar.parent().and_then(Path::parent) else {
        return false;
    };
    OPTIONAL_FILES
        .iter()
        .all(|file| matches!(parent.join(file).try_exists(), Ok(false)))
}

fn manifest_dependencies(path: &str, manifest: &[u8]) -> Result<Vec<String>, String> {
    let mut entries = class_path(manifest)?;
    if entries.iter().any(|e| e.starts_with("../"))
        && optional_dependencies_absent(Path::new(path))
        && std::fs::File::open(path)
            .and_then(crate::hotspot::file_digest::hash)
            .is_ok_and(|hash| hex_digest(&hash) == WORLD_EDIT)
    {
        entries.retain(|token| {
            !token
                .strip_prefix("../")
                .is_some_and(|f| OPTIONAL_FILES.contains(&f))
        });
    }
    Ok(entries)
}

/// Only plain relative segments resolve the same way under JDK URL resolution and
/// `with_file_name`. In particular, the JDK collapses `missing/../` before opening a file.
fn resolve_class_path_target(jar_path: &str, token: &str) -> Result<PathBuf, String> {
    // JDK 25 resolves sibling URLs against the launch spelling. Opening
    // "link/../root.jar" may traverse a symlink that URL resolution
    // removes from the base.
    let jar = Path::new(jar_path);
    if jar
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(format!("ambiguous manifest base path {jar_path:?}"));
    }
    if token.split('/').any(|part| matches!(part, "" | "." | ".."))
        || token
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b':' | b'%' | b'#' | b'?' | b'\\'))
    {
        return Err(format!(
            "class path entry {token:?} uses disallowed URL or path syntax"
        ));
    }
    Ok(jar.with_file_name(token))
}

/// The entries of a manifest's `Class-Path`, its continuation lines joined (JAR File
/// Specification: CR, LF, or CRLF line terminators, with a line over 72 bytes continuing on the
/// next line after a leading space). Fails closed on non-UTF-8 manifests.
fn class_path(manifest: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(manifest)
        .map_err(|e| format!("manifest is not valid UTF-8: {e}"))?
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\n ", "");
    Ok(text
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("Class-Path"))
        .flat_map(|(_, value)| {
            value
                .split([' ', '\t', '\n', '\r', '\x0c'])
                .filter(|s| !s.is_empty())
        })
        .map(str::to_owned)
        .collect())
}

/// Whether the `Class-Path` entry `other` of the jar at `path` adds no class [`scan_pack`]
/// misses: no file is there (most are a build's leftovers), or it is one of `paths`. An entry is a
/// URL, so one this would read differently as a path is an error.
fn scanned(path: &str, other: &str, paths: &[String]) -> Result<Option<usize>, String> {
    use std::io::ErrorKind;
    let target = resolve_class_path_target(path, other)?;
    match std::fs::metadata(&target) {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(e) => return Err(format!("class path jar {}: {e}", target.display())),
    }
    // Even if two URLs open the same file, that file's own manifest can
    // name different sibling jars relative to each URL.
    paths
        .iter()
        .position(|p| Path::new(p) == target)
        .map(Some)
        .ok_or_else(|| format!("class path jar {} is not scanned", target.display()))
}

/// Snapshot exactly the evidence used by the graph judge, before considering a hit.
/// Raw contents matter even when the parsed config omits an option. The source row
/// distinguishes the parent loader from a mod with an identically named resource.
struct LaunchEvidence {
    versioned: BTreeSet<String>,
    incomplete: BTreeSet<String>,
    /// Real Mixin's ordered, effective ownership and mapping decisions.
    prepared: Vec<Option<MixinConfig>>,
    /// The fields the launch's class tweakers make `mutable`, if the loader said.
    opened: Option<Vec<String>>,
    /// What Mixin read as each prepared config's refmap ([`refmaps`]).
    refmaps: BTreeMap<String, [u8; 32]>,
    configs: Vec<Option<MixinConfig>>,
    certain: BTreeSet<(String, String)>,
    digest: [u8; 32],
    jar_policy: Option<[u8; 6]>,
}

impl LaunchEvidence {
    fn read(
        rows: &[String],
        prepared: Vec<Option<MixinConfig>>,
        certain: BTreeSet<(String, String)>,
        jar_policy: Option<[u8; 6]>,
        mut read: impl FnMut(&[String]) -> Option<Vec<u8>>,
    ) -> Self {
        let mut h = Sha256::new();
        let configs = rows
            .chunks(4)
            .map(|row| {
                for field in row {
                    hash_field(&mut h, field.as_bytes());
                }
                let bytes = (row.len() == 4).then(|| read(row)).flatten();
                let config = bytes
                    .as_ref()
                    .and_then(|data| MixinConfig::read(&row[1], data));
                hash_field(
                    &mut h,
                    &[u8::from(bytes.is_some()), u8::from(config.is_some())],
                );
                if let Some(data) = bytes {
                    hash_field(&mut h, &data);
                }
                if config.is_none() {
                    eprintln!("decaf: game mixin gate: config unreadable: {row:?}");
                }
                config
            })
            .collect();
        Self {
            prepared,
            refmaps: Default::default(),
            opened: None,
            configs,
            certain,
            versioned: Default::default(),
            incomplete: Default::default(),
            digest: h.finalize().into(),
            jar_policy,
        }
    }
}

fn judge_graph(
    selection: &mut Selection,
    evidence: &LaunchEvidence,
    bytes: &dyn Fn(&str) -> Option<Supplied>,
    names: Option<&NameScan>,
) {
    let started = std::time::Instant::now();
    let configs = &evidence.prepared;
    let refused = selection.judge_graph(
        GraphPins::committed(),
        &GraphEvidence {
            configs,
            refmaps: &evidence.refmaps,
            bytes,
            certain: &|target, mixin| {
                !evidence.incomplete.contains(target)
                    && evidence.certain.contains(&(target.into(), mixin.into()))
            },
            names,
        },
    );
    eprintln!(
        "decaf: game mixin gate: {} mixins on the state graph proven to change no answer ({} \
         configs, {} ms)",
        selection.graph_proven(),
        configs.len(),
        started.elapsed().as_millis()
    );
    if selection.shapes_proven() > 0 {
        eprintln!(
            "decaf: game mixin gate: {} mixins on the shape classes proven to change no answered \
             shape call",
            selection.shapes_proven()
        );
    }
    if selection.versions_proven() > 0 {
        eprintln!(
            "decaf: game mixin gate: {} mixins on SharedConstants proven to keep the version \
             answers",
            selection.versions_proven()
        );
    }
    for why in refused {
        eprintln!("decaf: game mixin gate: state graph mixins not proven: {why}");
    }
}

/// The class `name` (internal) this launch and real Fabric both load, from the mods or the parent
/// (`Service.supplied`). A proof asks this, not [`class_bytes`]: it needs a class that is nowhere
/// told apart from one that could not be read or that the two would load differently.
fn supplied(env: &mut JNIEnv, name: &str) -> Option<Supplied> {
    let read = env.with_local_frame(8, |env| -> jni::errors::Result<Option<Vec<u8>>> {
        let name = env.new_string(name)?;
        let file = env
            .call_static_method(
                SERVICE,
                "supplied",
                "(Ljava/lang/String;)[B",
                &[JValue::Object(&name)],
            )?
            .l()?;
        if file.is_null() {
            return Ok(None);
        }
        env.convert_byte_array(JByteArray::from(file)).map(Some)
    });
    match read {
        Ok(file) => file.map(|file| tagged(&file)),
        Err(error) => {
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            Some(Supplied::Unknown(format!(
                "the loader did not say: {error}"
            )))
        }
    }
}

/// `Service.supplied`'s answer: a tag byte, then the class file or why it is not known.
fn tagged(answer: &[u8]) -> Supplied {
    match answer.split_first() {
        Some((b'M', file)) => Supplied::Mod(file.to_vec()),
        Some((b'P', file)) => Supplied::Parent(file.to_vec()),
        Some((b'S', file)) => Supplied::BlockShim(file.to_vec()),
        Some((_, why)) => Supplied::Unknown(String::from_utf8_lossy(why).into_owned()),
        None => Supplied::Unknown("the loader gave no answer".into()),
    }
}

/// The bytes of `name` (internal) in the mods' own jars; `None` when no mod jar has it.
///
/// Mixin's service (`Service.classBytes`) reads the loader's resource, and the loader's parent
/// is Decaf's shim jar: for a Fabric API class the shim jar holds shimgen's rewrite (field access
/// through `decaf/rt/Bridge`, a `Marker` constructor), which is Decaf's surrogate, not the
/// Mixin real Fabric weaves, and which no summary can follow (the 198 pack at `e8a4a8d8b`:
/// fabric-item-api's and fabric-block-api's Properties Mixins counted every builder setter).
/// [`loader_resource`] asks only the loader's own jars.
/// Decaf's own runtime names are never asked for: a closure reaching one stays incomplete.
fn class_bytes(env: &mut JNIEnv, name: &str) -> Result<Option<Vec<u8>>, String> {
    if name.starts_with("decaf/")
        || name.ends_with("/MixinServiceKnot")
        || name.ends_with("/MixinLogger")
    {
        return Ok(None);
    }
    loader_resource(env, &format!("{name}.class"), false)
}

/// The SHA-256, in hex, of `name`'s class file as the launch's own jars hold it, for a rule that
/// rests on a Mixin somebody read (`bridge/placement.rs`). `None` when there is none to read.
pub(crate) fn launch_class_sha256(env: &mut JNIEnv, name: &str) -> Option<String> {
    let bytes = class_bytes(env, name).ok().flatten()?;
    Some(
        Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// A mod class's static `boolean`, read through the launch's class loader. This initializes the
/// class, as the mod's own read would. `None` on any failure, whose exception is cleared.
pub(crate) fn launch_static_boolean(env: &mut JNIEnv, class: &str, field: &str) -> Option<bool> {
    let read = env.with_local_frame(8, |env| -> jni::errors::Result<Option<bool>> {
        let loader = env
            .get_static_field(SERVICE, "loader", "Ljava/net/URLClassLoader;")?
            .l()?;
        if loader.is_null() {
            return Ok(None);
        }
        let name = env.new_string(class.replace('/', "."))?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        env.get_static_field(JClass::from(class), field, "Z")?
            .z()
            .map(Some)
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    read.ok().flatten()
}

fn loader_resource(env: &mut JNIEnv, path: &str, parent: bool) -> Result<Option<Vec<u8>>, String> {
    let read = env.with_local_frame(8, |env| -> jni::errors::Result<Option<Vec<u8>>> {
        let loader = env
            .get_static_field(SERVICE, "loader", "Ljava/net/URLClassLoader;")?
            .l()?;
        if loader.is_null() {
            return Ok(None);
        }
        let path = env.new_string(path)?;
        let url = if parent {
            let parent = env
                .call_method(&loader, "getParent", "()Ljava/lang/ClassLoader;", &[])?
                .l()?;
            if parent.is_null() {
                return Ok(None);
            }
            env.call_method(
                &parent,
                "getResource",
                "(Ljava/lang/String;)Ljava/net/URL;",
                &[JValue::Object(&path)],
            )?
            .l()?
        } else {
            env.call_method(
                &loader,
                "findResource",
                "(Ljava/lang/String;)Ljava/net/URL;",
                &[JValue::Object(&path)],
            )?
            .l()?
        };
        if url.is_null() {
            return Ok(None);
        }
        // The stream the service opens for its own reads (the loader's jar pool).
        let stream = env
            .call_static_method(
                SERVICE,
                "open",
                "(Ljava/net/URL;)Ljava/io/InputStream;",
                &[JValue::Object(&url)],
            )?
            .l()?;
        let bytes = env.call_method(&stream, "readAllBytes", "()[B", &[])?.l();
        let closed = env.call_method(&stream, "close", "()V", &[]);
        let array = JByteArray::from(bytes?);
        closed?;
        Ok(Some(env.convert_byte_array(&array)?))
    });
    match read {
        Ok(data) => Ok(data),
        Err(error) => {
            // A transient JNI failure must not be cached as an absent/opaque class: surface the
            // error so `build_or_load` skips caching and leaves the host `Pending`.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            Err(format!("reading {path} from loader: {error}"))
        }
    }
}
