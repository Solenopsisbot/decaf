//! The launch's selected game-target Mixins, handed to the host's answer gates
//! (w1220-p1b, review P2-1; `horizon_native_java::game_mixin_gate`).
//!
//! Game targets are never woven on HotSpot (`mixin/mod.rs`), so the host must know which
//! selected handlers the real game would run before it answers about a game class.
//! `loader::fabric::Plan::open` calls:
//!
//! * [`pend`] before the loader opens: until the selection is read, every gated answer counts;
//! * [`install`] once `Entrypoints.open` has run Mixin's selection (every config plugin's
//!   `onLoad` and `getMixins`; `MixinWeaver.start`): the weaver's `filtered_game_mixins` (mod →
//!   mixin → game targets, the rows `Configs.gameTarget` records for left-out and plugin-added
//!   mixins alike) together with the session runtime's own selection (w1220-p3's
//!   `selected_mixins_targeting` over every jar's configs, the index P3's block proofs read). A
//!   Mixin either one selects is gated on. The weaver's rows are taken before any plugin's
//!   `shouldApplyMixin`, so they hold at least what real Mixin applies, what the runtime index
//!   misses included (linked Mixins, P3 review P1-3; plugin-added ones). Each is summarized from
//!   the mods' own jar bytes, never from Decaf's shim rewrite of a Fabric API class
//!   ([`class_file`]).
//!
//! Two questions need every class of the launch, not only the Mixins: whether anything stores into
//! the array a selected accessor hands out (ferritecore's `StateHolderAccess`), and whether a
//! config plugin's `preApply` or `postApply` changes a target itself
//! (`horizon_native_java::Selection::judge_plugins`), when it passes the target to an
//! overridable method. [`scan_pack`] reads the classes once for both, and only when one is asked.
//!
//! Warm launches reuse a settled [`Selection`] from `<cache>/game-mixins/<sha256>.bin` (unless
//! `DECAF_GAME_MIXIN_CACHE=off`), keyed by the SHA-256 of the running binary, every captured table
//! and gate policy constant (`Selection::feed_cache_schema`), whether the mod class loader is
//! present, the content SHA-256 of every jar in `paths` in classpath order (`file_digest::cached`,
//! with its racy-git rule), the weaver rows, the runtime selection and every loaded `MixinConfig`.
//! Every manifest `Class-Path` entry (both absent and resolved-in-`paths`) is re-checked on hit,
//! and any corrupt or mismatched cache file is ignored and rebuilt.
//!
//! The report reads the summary again at the end ([`check_late`] from `mixin::summary`): a
//! selection that grew after [`install`] (a config added late) is one counted call, since
//! earlier answers were given without it.
//!
//! A failure to read or install leaves the host `Pending`, so the gated answers stay counted:
//! the launch does not fail over it.
use horizon_native_java::{
    ArrayAccessor, ClassFile, GameMixins, MixinConfig, PackScan, PluginConfigs, PluginEdit,
    SelectedRow, Selection,
};
use jni::JNIEnv;
use jni::objects::{JByteArray, JValue};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SERVICE: &str = "decaf/rt/mixin/impl/Service";
const CACHE_MAGIC: &[u8; 8] = b"DCGC0003";

/// One manifest `Class-Path` token recorded for cache validation: `(jar_idx, token,
/// resolved_path_idx)` where `resolved_path_idx` is `None` if the sibling file was absent during
/// the build, or `Some(idx)` if it existed and matched `paths[idx]`.
type ManifestClassPath = (u32, String, Option<u32>);

/// Mark the selection unknown: every gated answer counts until [`install`].
pub(crate) fn pend() -> Result<(), String> {
    crate::bridge::try_with(|s| s.backend.host().install_game_mixins(GameMixins::Pending))
        .map_err(|e| format!("pending game mixins: {e:?}"))
}

/// Read the weaver's selection and install it in the host. On any error the host stays
/// `Pending` and the reason goes to stderr. `paths` are the launch's jars, nested ones included.
pub(crate) fn install(env: &mut JNIEnv, paths: &[String]) {
    let selection = (|| -> Result<Selection, String> {
        let rows = match super::summary_value(env)? {
            Some(summary) => rows(&summary)?,
            // No real Mixin in this launch (no config rows): nothing is selected.
            None => Vec::new(),
        };
        let (runtime, configs) = crate::bridge::try_with(|s| {
            let context = s.backend.model_context();
            (context.selected_game_mixins(), context.mixin_configs())
        })
        .map_err(|e| format!("runtime selection: {e:?}"))?;
        let loader_present = has_loader(env);
        let classes = Classes::new(env);
        let lookup = |name: &str| classes.get(name);
        let cache = cache_root();
        let (selection, _) = build_or_load(
            &lookup,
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
        Ok(selection)
    })();
    let result = selection.and_then(|selection| {
        crate::bridge::try_with(|s| {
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

/// The weaver's summary, read again for the report: count a selection that changed since
/// [`install`] (`StdHost::note_game_mixin_rows`).
pub(crate) fn check_late(summary: &Value) {
    let Ok(rows) = rows(summary) else {
        return;
    };
    let _ = crate::bridge::try_with(|s| s.backend.host().note_game_mixin_rows(&rows));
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

/// The classes the summaries ask for, each read from the mods' jars ([`class_file`]) the first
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

    /// `name` (internal), read on first use; `None` when no mod jar has it or its bytes cannot be
    /// read or parsed: the summaries that asked are then incomplete and their gates stay closed.
    /// ([`class_file`] has no error of its own today; one would fail [`build_or_load`] through
    /// [`Self::error`].)
    fn get(&self, name: &str) -> Option<&ClassFile> {
        if let Some(file) = self.files.borrow().get(name) {
            return self.pin(file);
        }
        let started = std::time::Instant::now();
        let file = match class_file(&mut self.env.borrow_mut(), name) {
            Ok(file) => file,
            Err(error) => {
                self.error.borrow_mut().get_or_insert(error);
                None
            }
        };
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
        let key = compute_cache_key(&digests_dir, loader_present, &rows, runtime, configs, paths)?;
        Some((cache_dir, key))
    });
    let key_ms = started.elapsed().as_millis();
    if let Some((cache_dir, key)) = &cache_state {
        let load_started = std::time::Instant::now();
        if let Some((selection, edits)) = load_cached(cache_dir, key, paths) {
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
    let mut selection = Selection::build(rows, runtime, lookup);
    let accessors = selection.array_accessors();
    let plugins = selection.plugin_configs(configs, lookup);
    let (scan, manifest_class_paths) =
        scan_pack(&accessors, &plugins, paths, cache_state.is_some());
    if !accessors.is_empty() {
        report_arrays(&mut selection, &accessors, &scan);
    }
    let edits = selection.judge_plugins(&plugins, lookup, &scan);
    report_plugins(&edits);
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
        && scan.is_complete()
        && let Some(class_paths) = manifest_class_paths
    {
        let _ = store_cached(cache_dir, key, &class_paths, &edits, &selection);
    }
    Ok((selection, false))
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
/// [`crate::file_digest::cached`] across worker threads.
fn hash_paths(digests_dir: &Path, paths: &[String]) -> Option<Vec<[u8; 32]>> {
    if paths.is_empty() {
        return Some(Vec::new());
    }
    let workers = crate::loader::fabric::resolve_worker_count(paths.len());
    if workers <= 1 || paths.len() < 4 {
        return paths
            .iter()
            .map(|p| crate::file_digest::cached(digests_dir, Path::new(p)).ok())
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
            match crate::file_digest::cached(digests_dir, Path::new(path)) {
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
) -> Option<[u8; 32]> {
    std::fs::create_dir_all(digests_dir).ok()?;
    let exe = std::env::current_exe().ok()?;
    let exe_digest = crate::file_digest::cached(digests_dir, &exe).ok()?;
    let jar_digests = hash_paths(digests_dir, paths)?;

    let mut h = Sha256::new();
    hash_field(&mut h, b"decaf-game-mixin-cache-v2");
    hash_field(&mut h, &exe_digest);
    Selection::feed_cache_schema(|chunk| hash_field(&mut h, chunk));
    hash_field(&mut h, &[u8::from(loader_present)]);

    hash_field(&mut h, &(jar_digests.len() as u64).to_be_bytes());
    for digest in &jar_digests {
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
    for cfg in configs {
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

fn load_cached(
    cache_dir: &Path,
    key: &[u8; 32],
    paths: &[String],
) -> Option<(Selection, Vec<PluginEdit>)> {
    let path = cache_dir.join(format!("{}.bin", hex_digest(key)));
    let bytes = std::fs::read(path).ok()?;
    // Minimum size: magic(8) + key(32) + absent_len(4) + edits_len(4) + payload_len(4) + sha256(32)
    if bytes.len() < 84 || &bytes[..8] != CACHE_MAGIC {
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
        if entry.contains(':') || entry.contains('%') {
            return None;
        }
        let target = Path::new(jar_path).with_file_name(&entry);
        match resolved_idx {
            None => {
                if target.exists() {
                    return None;
                }
            }
            Some(idx) => {
                let expected = paths.get(idx)?;
                if !target.exists() || Path::new(expected) != target {
                    return None;
                }
            }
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
    Some((selection, edits))
}

fn store_cached(
    cache_dir: &Path,
    key: &[u8; 32],
    manifest_class_paths: &[ManifestClassPath],
    edits: &[PluginEdit],
    selection: &Selection,
) -> std::io::Result<()> {
    std::fs::create_dir_all(cache_dir)?;
    let payload = selection.to_bytes();
    let mut buf = Vec::with_capacity(84 + payload.len());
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
/// method the `plugins` pass a target to: the jars the loader reads mod classes from, Fabric
/// API's and the libraries' included, so no package is left out. Reads nothing when neither
/// asks (unless `need_manifests` asks for `Class-Path` tokens for caching). One line reports the
/// work.
fn scan_pack(
    accessors: &[ArrayAccessor],
    plugins: &PluginConfigs,
    paths: &[String],
    need_manifests: bool,
) -> (PackScan, Option<Vec<ManifestClassPath>>) {
    let started = std::time::Instant::now();
    let arrays: BTreeSet<String> = accessors
        .iter()
        .filter_map(|a| a.array().map(str::to_owned))
        .collect();
    let empty = || PackScan::new(arrays.iter().cloned()).watch(plugins.watched());
    if accessors.is_empty() && plugins.watched().next().is_none() {
        let manifests = need_manifests
            .then(|| collect_manifest_class_paths(paths))
            .flatten();
        return (empty(), manifests);
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let whole = std::sync::Mutex::new(empty());
    let manifests_all = std::sync::Mutex::new(Some(Vec::<ManifestClassPath>::new()));
    let worker = || {
        let mut scan = empty();
        let mut local_manifests = Vec::new();
        let mut cacheable = true;
        while let Some(path) = {
            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            paths.get(idx).map(|p| (idx, p))
        } {
            let (idx, path) = path;
            match scan_jar(&mut scan, path, paths) {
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
                    scan.fail(format!("{path}: {error}"));
                }
            }
        }
        whole.lock().unwrap_or_else(|p| p.into_inner()).merge(scan);
        let mut guard = manifests_all.lock().unwrap_or_else(|p| p.into_inner());
        if !cacheable {
            *guard = None;
        } else if let Some(all) = guard.as_mut() {
            all.extend(local_manifests);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..crate::loader::fabric::resolve_worker_count(paths.len()) {
            // As the loader's parse workers: class parsing recurses through annotation values.
            // A worker that cannot start leaves its share to the others.
            let _ = std::thread::Builder::new()
                .name("decaf-arrays".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, worker);
        }
        worker();
    });
    let whole = whole.into_inner().unwrap_or_else(|p| p.into_inner());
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
            for other in class_path(&bytes) {
                if other.contains(':') || other.contains('%') {
                    return None;
                }
                let target = Path::new(path).with_file_name(&other);
                if target.exists() {
                    let pos = paths.iter().position(|p| Path::new(p) == target)?;
                    entries.push((jar_idx, other, Some(u32::try_from(pos).ok()?)));
                } else {
                    entries.push((jar_idx, other, None));
                }
            }
        }
        Some(entries)
    };
    let workers = crate::loader::fabric::resolve_worker_count(paths.len());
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
/// hand out (`horizon_native_java::array_alias`). An accessor it cannot prove keeps every block's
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
/// the loader also reads classes from (`JarIndex`): one that uses URL schemes/escapes (`:`/`%`)
/// or exists outside `paths` is an error, since nothing scans it. Returns every `Class-Path`
/// token declared in this jar's manifest together with its resolved index in `paths` (or `None`
/// when absent) for cache validation.
fn scan_jar(
    scan: &mut PackScan,
    path: &str,
    paths: &[String],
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
            for other in class_path(&bytes) {
                if other.contains(':') || other.contains('%') {
                    return Err(format!(
                        "class path entry {other:?} uses a URL scheme or escape"
                    ));
                }
                let target = std::path::Path::new(path).with_file_name(&other);
                if target.exists() {
                    if let Some(pos) = paths.iter().position(|p| std::path::Path::new(p) == target)
                    {
                        entries.push((other, Some(pos)));
                    } else {
                        return Err(format!(
                            "class path jar {} is not scanned",
                            target.display()
                        ));
                    }
                } else {
                    entries.push((other, None));
                }
            }
            continue;
        }
        if !name.ends_with(".class") {
            continue;
        }
        bytes.clear();
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        scan.add(&name, &bytes);
    }
    Ok(entries)
}

/// The entries of a manifest's `Class-Path`, its continuation lines joined (JAR File
/// Specification: a line over 72 bytes goes on in the next one after a space).
fn class_path(manifest: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(manifest)
        .replace("\r\n", "\n")
        .replace("\n ", "");
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("Class-Path"))
        .flat_map(|(_, value)| value.split_whitespace())
        .map(str::to_owned)
        .collect()
}

/// The bytes of `name` (internal) in the mods' own jars, parsed; `None` when no mod jar has it.
///
/// Mixin's service (`Service.classBytes`) reads the loader's resource, and the loader's parent
/// is Decaf's shim jar: for a Fabric API class the shim jar holds shimgen's rewrite (field access
/// through `decaf/rt/Bridge`, a `Marker` constructor), which is Decaf's surrogate, not the
/// Mixin real Fabric weaves, and which no summary can follow (the 198 pack at `e8a4a8d8b`:
/// fabric-item-api's and fabric-block-api's Properties Mixins counted every builder setter).
/// `findResource` asks only the loader's own jars, in class path order, never the parent.
/// Decaf's own runtime names are never asked for: a closure reaching one stays incomplete.
fn class_file(env: &mut JNIEnv, name: &str) -> Result<Option<ClassFile>, String> {
    if name.starts_with("decaf/")
        || name.ends_with("/MixinServiceKnot")
        || name.ends_with("/MixinLogger")
    {
        return Ok(None);
    }
    let read = env.with_local_frame(8, |env| -> jni::errors::Result<Option<Vec<u8>>> {
        let loader = env
            .get_static_field(SERVICE, "loader", "Ljava/net/URLClassLoader;")?
            .l()?;
        if loader.is_null() {
            return Ok(None);
        }
        let path = env.new_string(format!("{name}.class"))?;
        let url = env
            .call_method(
                &loader,
                "findResource",
                "(Ljava/lang/String;)Ljava/net/URL;",
                &[JValue::Object(&path)],
            )?
            .l()?;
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
        Ok(data) => Ok(data.and_then(|data| ClassFile::parse(&data).ok())),
        Err(error) => {
            // A transient JNI failure must not be cached as an absent/opaque class: surface the
            // error so `build_or_load` skips caching and leaves the host `Pending`.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            Err(format!("reading {name}.class from mod loader: {error}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_or_load, class_path, rows, scan_jar};
    use horizon_native_java::{
        ClassFile, GameMixins, Host, MethodRef, MixinConfig, PackScan, SelectedRow, StdHost, Value,
    };
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    const PROPS: &str = "net/minecraft/world/level/block/state/BlockBehaviour$Properties";
    const STATE_HOLDER: &str = "net/minecraft/world/level/block/state/StateHolder";
    const BASE_TARGET: &str = "net/minecraft/world/level/block/Block";

    /// Locate JDK `javac` so cache tests compile real Mixin/plugin classes into jars.
    fn find_javac() -> Option<PathBuf> {
        if let Some(home) = std::env::var_os("JAVA_HOME") {
            let p = PathBuf::from(home).join("bin/javac");
            if p.is_file() {
                return Some(p);
            }
        }
        if let Ok(home) = java_locator::locate_java_home() {
            let p = PathBuf::from(home).join("bin/javac");
            if p.is_file() {
                return Some(p);
            }
        }
        std::process::Command::new("javac")
            .arg("-version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|_| PathBuf::from("javac"))
    }

    const MIXIN_STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
        ),
        (
            "org/spongepowered/asm/mixin/Shadow.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Shadow {}",
        ),
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/gen/Accessor.java",
            "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Accessor { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface At { String value(); String target() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) public @interface Inject { String[] method() default {}; At[] at() default {}; boolean cancellable() default false; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfo.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfo {}",
        ),
        (
            "org/objectweb/asm/tree/ClassNode.java",
            "package org.objectweb.asm.tree; import java.util.*; public class ClassNode { public String name; public List<Object> methods; }",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinInfo.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinInfo {}",
        ),
        (
            "org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin.java",
            "package org.spongepowered.asm.mixin.extensibility; public interface IMixinConfigPlugin { default void preApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} default void postApply(String t, org.objectweb.asm.tree.ClassNode n, String m, IMixinInfo i) {} }",
        ),
        (
            "net/minecraft/world/level/block/state/properties/Property.java",
            "package net.minecraft.world.level.block.state.properties; public class Property {}",
        ),
    ];

    fn compile_classes(sources: &[(&str, &str)]) -> Option<BTreeMap<String, Vec<u8>>> {
        let javac = find_javac()?;
        let tmp = tempfile::tempdir().ok()?;
        let src = tmp.path().join("src");
        let out = tmp.path().join("out");
        std::fs::create_dir_all(&src).ok()?;
        std::fs::create_dir_all(&out).ok()?;
        let mut files = Vec::new();
        for &(rel, body) in MIXIN_STUBS.iter().chain(sources.iter()) {
            let path = src.join(rel);
            std::fs::create_dir_all(path.parent()?).ok()?;
            std::fs::write(&path, body).ok()?;
            files.push(path);
        }
        let status = std::process::Command::new(javac)
            .arg("-d")
            .arg(&out)
            .args(&files)
            .status()
            .ok()?;
        assert!(
            status.success(),
            "javac failed compiling cache test fixture"
        );
        let mut classes = BTreeMap::new();
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    walk(root, &p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("class") {
                    let rel = p.strip_prefix(root).unwrap().to_str().unwrap();
                    let name = rel.strip_suffix(".class").unwrap().replace('\\', "/");
                    out.insert(name, std::fs::read(&p).unwrap());
                }
            }
        }
        walk(&out, &out, &mut classes);
        Some(classes)
    }

    fn write_jar(path: &Path, manifest: Option<&str>, classes: &BTreeMap<String, Vec<u8>>) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        if let Some(m) = manifest {
            zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
            zip.write_all(m.as_bytes()).unwrap();
        }
        for (name, bytes) in classes {
            if name.starts_with("demo/") {
                zip.start_file(format!("{name}.class"), opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
        }
        zip.finish().unwrap();
    }

    fn parse_demo_classes(raw: &BTreeMap<String, Vec<u8>>) -> BTreeMap<String, ClassFile> {
        raw.iter()
            .filter(|(name, _)| name.starts_with("demo/"))
            .map(|(name, bytes)| (name.clone(), ClassFile::parse(bytes).unwrap()))
            .collect()
    }

    fn demo_config(package: &str, plugin: Option<&str>) -> MixinConfig {
        MixinConfig {
            path: "demo.mixins.json".into(),
            package: Some(package.into()),
            mixins: Vec::new(),
            client: Vec::new(),
            server: Vec::new(),
            required: false,
            priority: None,
            mixin_priority: None,
            plugin: plugin.map(str::to_owned),
            refmap: None,
        }
    }

    /// Every `*_26_3` table and pinned reach the host's gated answers read describes one game
    /// version. Launching another needs them recaptured (`CAPTURED_GAME_VERSION`'s docs).
    #[test]
    fn the_captured_tables_are_the_launched_game_versions() {
        assert_eq!(
            horizon_native_java::CAPTURED_GAME_VERSION,
            crate::loader::real::MINECRAFT
        );
    }

    #[test]
    fn class_path_entries_are_read_across_continuation_lines() {
        let manifest = b"Manifest-Version: 1.0\r\nClass-Path: one.jar tw\r\n o.jar\r\n  three.jar\r\nMain-Class: X\r\n";
        assert_eq!(class_path(manifest), ["one.jar", "two.jar", "three.jar"]);
        assert!(class_path(b"Manifest-Version: 1.0\n").is_empty());
    }

    /// The loader reads classes from a jar the manifest names; the pack scan must not miss one.
    /// Most names are a build's leftovers with no file behind them.
    #[test]
    fn a_class_path_jar_nothing_scans_is_an_error() {
        let dir = std::env::temp_dir().join(format!("decaf-class-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mod.jar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file(
            "META-INF/MANIFEST.MF",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"Manifest-Version: 1.0\nClass-Path: gone.jar helper.jar\n")
            .unwrap();
        zip.finish().unwrap();
        let path = path.to_str().unwrap().to_owned();
        let helper = dir.join("helper.jar");
        let scan = |paths: &[String]| scan_jar(&mut PackScan::new([]), &path, paths);
        let _ = std::fs::remove_file(&helper);
        assert_eq!(
            scan(std::slice::from_ref(&path)),
            Ok(vec![("gone.jar".into(), None), ("helper.jar".into(), None)])
        );
        std::fs::write(&helper, b"").unwrap();
        let error = scan(std::slice::from_ref(&path)).unwrap_err();
        assert!(error.contains("helper.jar is not scanned"), "{error}");
        let both = [path.clone(), helper.to_str().unwrap().to_owned()];
        assert_eq!(
            scan(&both),
            Ok(vec![
                ("gone.jar".into(), None),
                ("helper.jar".into(), Some(1))
            ])
        );
        // Review P1-3 (Bug B): percent-encoded or URL-scheme Class-Path entries must fail closed
        // in `scan_jar` because `URLClassLoader`/`JarIndex` decodes them.
        for bad_entry in ["my%20lib.jar", "file:lib.jar"] {
            let bad_jar = dir.join(format!("bad-{}.jar", bad_entry.len()));
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&bad_jar).unwrap());
            zip.start_file(
                "META-INF/MANIFEST.MF",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(format!("Manifest-Version: 1.0\nClass-Path: {bad_entry}\n").as_bytes())
                .unwrap();
            zip.finish().unwrap();
            let bad_path = bad_jar.to_str().unwrap().to_owned();
            let err = scan_jar(
                &mut PackScan::new([]),
                &bad_path,
                std::slice::from_ref(&bad_path),
            )
            .unwrap_err();
            assert!(err.contains("URL scheme or escape"), "{bad_entry}: {err}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_read_the_weavers_game_mixins_with_internal_names() {
        let summary = json!({"filtered_game_mixins": {
            "debugify": {"dev.isxander.debugify.mixins.basic.mc223153.BlocksMixin":
                ["net.minecraft.world.level.block.Blocks"]},
            "a": {"a.M": ["net.minecraft.core.BlockPos", "net.minecraft.core.Vec3i"]},
        }});
        let read = rows(&summary).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].mod_id, "a");
        assert_eq!(read[0].mixin, "a/M");
        assert_eq!(
            read[0].targets,
            ["net/minecraft/core/BlockPos", "net/minecraft/core/Vec3i"]
        );
        assert_eq!(
            read[1].mixin,
            "dev/isxander/debugify/mixins/basic/mc223153/BlocksMixin"
        );
        assert!(rows(&json!({})).unwrap().is_empty());
        assert!(rows(&json!({"filtered_game_mixins": {"m": ["x"]}})).is_err());
    }

    /// Warm launches hit the disk cache without reading any Mixin classes or scanning jars, and
    /// produce identical gate decisions across builder setters, class checks, pack map, and
    /// proved array accessors.
    #[test]
    fn warm_cache_hits_with_identical_gate_decisions() {
        let Some(raw) = compile_classes(&[
            (
                "demo/mixin/PropsMixin.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Unique public int demo$tag() { return 1; } }",
            ),
            (
                "demo/mixin/StateAccess.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*; import net.minecraft.world.level.block.state.properties.Property; @Mixin(targets = \"net.minecraft.world.level.block.state.StateHolder\") public interface StateAccess { @Accessor(\"propertyKeys\") Property[] demo$keys(); }",
            ),
            (
                "demo/ReadOnlyPlugin.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class ReadOnlyPlugin implements IMixinConfigPlugin { public void postApply(String t, ClassNode n, String m, IMixinInfo i) { if (n != null) System.out.println(n.name); } }",
            ),
        ]) else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let jar = tmp.path().join("mod.jar");
        let cache = tmp.path().join("cache");
        write_jar(&jar, Some("Manifest-Version: 1.0\n"), &raw);
        let parsed = parse_demo_classes(&raw);
        let paths = vec![jar.to_str().unwrap().to_owned()];
        let selected_rows = vec![
            SelectedRow {
                mod_id: "demo".into(),
                mixin: "demo/mixin/PropsMixin".into(),
                targets: vec![PROPS.into()],
            },
            SelectedRow {
                mod_id: "demo".into(),
                mixin: "demo/mixin/StateAccess".into(),
                targets: vec![STATE_HOLDER.into()],
            },
        ];
        let runtime = BTreeMap::new();
        let configs = vec![demo_config("demo.mixin", Some("demo.ReadOnlyPlugin"))];

        // Cold build: misses cache, summarizes classes, scans jars, and writes the cache file.
        let cold_reads = std::cell::Cell::new(0usize);
        let lookup = |name: &str| {
            cold_reads.set(cold_reads.get() + 1);
            parsed.get(name)
        };
        let (cold, cold_hit) = build_or_load(
            &lookup,
            || (cold_reads.get(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!cold_hit);
        assert!(cold_reads.get() > 0);
        assert_eq!(
            std::fs::read_dir(cache.join("game-mixins"))
                .unwrap()
                .count(),
            1
        );

        // Warm build: panicking lookup proves zero class reads happen on a cache hit.
        let panic_lookup = |name: &str| -> Option<&ClassFile> {
            panic!("warm cache hit must not read class {name}");
        };
        let (warm, warm_hit) = build_or_load(
            &panic_lookup,
            || (0, Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(warm_hit);
        assert_eq!(warm.mixin_count(), cold.mixin_count());
        assert_eq!(warm.to_bytes(), cold.to_bytes());

        let mut host_cold = StdHost::new();
        host_cold.install_game_mixins(GameMixins::Selected(Arc::new(cold)));
        let mut host_warm = StdHost::new();
        host_warm.install_game_mixins(GameMixins::Selected(Arc::new(warm)));

        let strength = MethodRef {
            owner: PROPS.into(),
            name: "strength".into(),
            descriptor: format!("(F)L{PROPS};"),
        };
        assert!(host_cold.game_builder_exact(&strength));
        assert_eq!(
            host_warm.game_builder_exact(&strength),
            host_cold.game_builder_exact(&strength)
        );
        assert_eq!(
            host_warm.game_class_exact(PROPS),
            host_cold.game_class_exact(PROPS)
        );
        assert_eq!(
            host_warm.game_class_statics_exact(PROPS),
            host_cold.game_class_statics_exact(PROPS)
        );
        assert_eq!(
            host_warm.game_class_statics_exact(STATE_HOLDER),
            host_cold.game_class_statics_exact(STATE_HOLDER)
        );
        assert!(!host_warm.note_game_mixin_rows(&selected_rows));
    }

    /// Modifying a jar's Mixin or config plugin on disk invalidates the cache immediately and
    /// flips the host gate to refuse/count the affected builder call or target class.
    #[test]
    fn modifying_a_jar_or_mixin_invalidates_cache_and_counts_properly() {
        let Some(benign_raw) = compile_classes(&[
            (
                "demo/mixin/PropsMixin.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Unique public int demo$tag() { return 1; } }",
            ),
            (
                "demo/Plugin.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class Plugin implements IMixinConfigPlugin { public void postApply(String t, ClassNode n, String m, IMixinInfo i) {} }",
            ),
        ]) else {
            return;
        };
        let Some(hooked_mixin_raw) = compile_classes(&[
            (
                "demo/mixin/PropsMixin.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*; import org.spongepowered.asm.mixin.injection.callback.CallbackInfo; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Inject(method = \"explosionResistance\", at = @At(\"HEAD\"), cancellable = true) private void hook(CallbackInfo ci) {} }",
            ),
            (
                "demo/Plugin.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class Plugin implements IMixinConfigPlugin { public void postApply(String t, ClassNode n, String m, IMixinInfo i) {} }",
            ),
        ]) else {
            return;
        };
        let Some(mutating_plugin_raw) = compile_classes(&[
            (
                "demo/mixin/PropsMixin.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Unique public int demo$tag() { return 1; } }",
            ),
            (
                "demo/Plugin.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class Plugin implements IMixinConfigPlugin { public void postApply(String t, ClassNode n, String m, IMixinInfo i) { n.methods.clear(); } }",
            ),
        ]) else {
            return;
        };

        let tmp = tempfile::tempdir().unwrap();
        let jar = tmp.path().join("mod.jar");
        let cache = tmp.path().join("cache");
        let paths = vec![jar.to_str().unwrap().to_owned()];
        let selected_rows = vec![SelectedRow {
            mod_id: "demo".into(),
            mixin: "demo/mixin/PropsMixin".into(),
            targets: vec![PROPS.into()],
        }];
        let runtime = BTreeMap::new();
        let configs = vec![demo_config("demo.mixin", Some("demo.Plugin"))];
        let strength = MethodRef {
            owner: PROPS.into(),
            name: "strength".into(),
            descriptor: format!("(F)L{PROPS};"),
        };
        let of_factory = MethodRef {
            owner: PROPS.into(),
            name: "of".into(),
            descriptor: format!("()L{PROPS};"),
        };

        // Phase 1: benign jar -> cold miss, then warm hit; strength(F) answers uncounted.
        write_jar(&jar, Some("Manifest-Version: 1.0\n"), &benign_raw);
        let benign = parse_demo_classes(&benign_raw);
        let (_, hit1) = build_or_load(
            &|name| benign.get(name),
            || (benign.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit1);
        let (sel_warm, hit2) = build_or_load(
            &|name| panic!("unexpected read of {name} on warm hit"),
            || (0, Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(hit2);
        let mut host = StdHost::new();
        host.install_game_mixins(GameMixins::Selected(Arc::new(sel_warm)));
        assert!(host.game_builder_exact(&strength));
        let builder = host.invoke(&of_factory, &[]).unwrap();
        let before = host.unknown_host_call_count();
        host.invoke_instance(&strength, &builder, &[Value::Float(2.0)])
            .unwrap();
        assert_eq!(host.unknown_host_call_count(), before);

        // Phase 2: overwrite the jar with a Mixin hooking `explosionResistance` (nested under
        // `strength(F)`). Must invalidate the cache and count `strength(F)`.
        write_jar(&jar, Some("Manifest-Version: 1.0\n"), &hooked_mixin_raw);
        let hooked = parse_demo_classes(&hooked_mixin_raw);
        let (sel_hooked, hit3) = build_or_load(
            &|name| hooked.get(name),
            || (hooked.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit3, "modified Mixin jar must invalidate cache");
        let mut host_hooked = StdHost::new();
        host_hooked.install_game_mixins(GameMixins::Selected(Arc::new(sel_hooked)));
        assert!(!host_hooked.game_builder_exact(&strength));
        let builder = host_hooked.invoke(&of_factory, &[]).unwrap();
        let before = host_hooked.unknown_host_call_count();
        host_hooked
            .invoke_instance(&strength, &builder, &[Value::Float(2.0)])
            .unwrap();
        assert_eq!(host_hooked.unknown_host_call_count(), before + 1);

        // Phase 3: overwrite the jar with a mutating config plugin (`postApply` clears methods).
        // Must invalidate the cache and mark the target opaque so even `of()` counts.
        write_jar(&jar, Some("Manifest-Version: 1.0\n"), &mutating_plugin_raw);
        let mutating = parse_demo_classes(&mutating_plugin_raw);
        let (sel_plugin, hit4) = build_or_load(
            &|name| mutating.get(name),
            || (mutating.len(), Duration::ZERO, None),
            true,
            selected_rows,
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit4, "modified config plugin jar must invalidate cache");
        let mut host_plugin = StdHost::new();
        host_plugin.install_game_mixins(GameMixins::Selected(Arc::new(sel_plugin)));
        assert!(!host_plugin.game_class_exact(PROPS));
        assert!(!host_plugin.game_builder_exact(&of_factory));
        let before = host_plugin.unknown_host_call_count();
        host_plugin.invoke(&of_factory, &[]).unwrap();
        assert_eq!(host_plugin.unknown_host_call_count(), before + 1);
    }

    /// A sibling jar named in `META-INF/MANIFEST.MF`'s `Class-Path` appearing on disk invalidates
    /// the cache even though the mod jar's bytes never changed; a corrupted cache file falls back
    /// to a fresh build cleanly; changing inputs or jar order misses cleanly.
    #[test]
    fn manifest_class_path_corrupt_cache_and_input_changes_invalidate_cleanly() {
        let Some(raw) = compile_classes(&[(
            "demo/mixin/PropsMixin.java",
            "package demo.mixin; import org.spongepowered.asm.mixin.*; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Unique public int demo$tag() { return 1; } }",
        )]) else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let jar_a = tmp.path().join("mod-a.jar");
        let jar_b = tmp.path().join("mod-b.jar");
        let helper = tmp.path().join("helper.jar");
        let cache = tmp.path().join("cache");
        write_jar(
            &jar_a,
            Some("Manifest-Version: 1.0\nClass-Path: helper.jar\n"),
            &raw,
        );
        write_jar(&jar_b, Some("Manifest-Version: 1.0\n"), &BTreeMap::new());
        let parsed = parse_demo_classes(&raw);
        let paths = vec![
            jar_a.to_str().unwrap().to_owned(),
            jar_b.to_str().unwrap().to_owned(),
        ];
        let selected_rows = vec![SelectedRow {
            mod_id: "demo".into(),
            mixin: "demo/mixin/PropsMixin".into(),
            targets: vec![PROPS.into()],
        }];
        let runtime = BTreeMap::new();
        let configs = vec![demo_config("demo.mixin", None)];

        // Cold build while `helper.jar` is absent -> caches entry.
        let (_, hit1) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit1);

        // Warm hit while `helper.jar` stays absent.
        let (_, hit2) = build_or_load(
            &|n| panic!("unexpected read of {n}"),
            || (0, Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(hit2);

        // Create `helper.jar` next to `mod-a.jar` without touching `mod-a.jar`: must miss!
        std::fs::write(&helper, b"not a zip").unwrap();
        let (_, hit3) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit3, "appearing Class-Path sibling must invalidate cache");
        std::fs::remove_file(&helper).unwrap();

        // Corrupt the cached file on disk: must miss cleanly and rewrite a valid cache entry.
        let entry = std::fs::read_dir(cache.join("game-mixins"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut bad = std::fs::read(&entry).unwrap();
        bad[42] ^= 0xff;
        std::fs::write(&entry, &bad).unwrap();
        let (_, hit4) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit4, "corrupt cache file must fall back cleanly");
        // Now the repaired cache hits again.
        let (_, hit5) = build_or_load(
            &|n| panic!("unexpected read of {n}"),
            || (0, Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(hit5);

        // Swapping jar order in `paths` or changing `rows` must miss.
        let swapped = vec![paths[1].clone(), paths[0].clone()];
        let (_, hit_swap) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &swapped,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit_swap, "jar classpath reorder must invalidate cache");

        let mut extra_rows = selected_rows;
        extra_rows.push(SelectedRow {
            mod_id: "demo".into(),
            mixin: "demo/mixin/PropsMixin".into(),
            targets: vec![BASE_TARGET.into()],
        });
        let (_, hit_rows) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            extra_rows,
            &runtime,
            &configs,
            &paths,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit_rows, "changed weaver rows must invalidate cache");
    }

    /// Review P1-3 (Bug A): when Run 1 has `Class-Path: helper.jar` resolved inside `paths`
    /// (`["dirA/mod-a.jar", "dirA/helper.jar"]`), relocating the exact same jar bytes into
    /// `["dirB/mod-a.jar", "dirB/sub/helper.jar"]` with an unscanned `dirB/helper.jar` on disk
    /// must NOT get a false cache hit and must fail closed on the unscanned sibling.
    #[test]
    fn relocated_present_manifest_class_path_invalidates_cache_and_fails_closed() {
        let Some(raw) = compile_classes(&[
            (
                "demo/mixin/PropsMixin.java",
                "package demo.mixin; import org.spongepowered.asm.mixin.*; @Mixin(targets = \"net.minecraft.world.level.block.state.BlockBehaviour$Properties\") public class PropsMixin { @Unique public int demo$tag() { return 1; } }",
            ),
            (
                "demo/Cleaner.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; public interface Cleaner { void clean(ClassNode n); }",
            ),
            (
                "demo/Plugin.java",
                "package demo; import org.objectweb.asm.tree.ClassNode; import org.spongepowered.asm.mixin.extensibility.*; public class Plugin implements IMixinConfigPlugin { Cleaner c; public void postApply(String t, ClassNode n, String m, IMixinInfo i) { c.clean(n); } }",
            ),
        ]) else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir_a = tmp.path().join("dirA");
        let dir_b = tmp.path().join("dirB");
        let dir_b_sub = dir_b.join("sub");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b_sub).unwrap();
        let cache = tmp.path().join("cache");

        // Run 1: both `mod-a.jar` and its `Class-Path: helper.jar` sit in `dirA` and are in `paths`.
        let a_mod = dir_a.join("mod-a.jar");
        let a_helper = dir_a.join("helper.jar");
        write_jar(
            &a_mod,
            Some("Manifest-Version: 1.0\nClass-Path: helper.jar\n"),
            &raw,
        );
        write_jar(&a_helper, Some("Manifest-Version: 1.0\n"), &BTreeMap::new());
        let parsed = parse_demo_classes(&raw);
        let paths_a = vec![
            a_mod.to_str().unwrap().to_owned(),
            a_helper.to_str().unwrap().to_owned(),
        ];
        let selected_rows = vec![SelectedRow {
            mod_id: "demo".into(),
            mixin: "demo/mixin/PropsMixin".into(),
            targets: vec![PROPS.into()],
        }];
        let runtime = BTreeMap::new();
        let configs = vec![demo_config("demo.mixin", Some("demo.Plugin"))];

        let (sel1, hit1) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths_a,
            Some(&cache),
        )
        .unwrap();
        assert!(!hit1);
        assert!(sel1.plugin_edits_harmless(PROPS, "demo/mixin/PropsMixin"));

        // Warm hit on identical `dirA` layout.
        let (_, hit_a_warm) = build_or_load(
            &|n| panic!("unexpected read of {n}"),
            || (0, Duration::ZERO, None),
            true,
            selected_rows.clone(),
            &runtime,
            &configs,
            &paths_a,
            Some(&cache),
        )
        .unwrap();
        assert!(hit_a_warm);

        // Run 2: copy exact same bytes to `dirB/mod-a.jar` and `dirB/sub/helper.jar`, AND place an
        // unscanned `dirB/helper.jar` next to `dirB/mod-a.jar`. Same ordered jar digests, different
        // manifest `Class-Path` target -> must miss cache and fail closed!
        let b_mod = dir_b.join("mod-a.jar");
        let b_sub_helper = dir_b_sub.join("helper.jar");
        let b_unscanned = dir_b.join("helper.jar");
        std::fs::copy(&a_mod, &b_mod).unwrap();
        std::fs::copy(&a_helper, &b_sub_helper).unwrap();
        std::fs::write(&b_unscanned, b"evil unscanned jar").unwrap();
        let paths_b = vec![
            b_mod.to_str().unwrap().to_owned(),
            b_sub_helper.to_str().unwrap().to_owned(),
        ];

        let (sel2, hit2) = build_or_load(
            &|n| parsed.get(n),
            || (parsed.len(), Duration::ZERO, None),
            true,
            selected_rows,
            &runtime,
            &configs,
            &paths_b,
            Some(&cache),
        )
        .unwrap();
        assert!(
            !hit2,
            "relocated present Class-Path with unscanned sibling must not hit cache"
        );
        assert!(
            sel2.is_opaque(PROPS, "demo/mixin/PropsMixin"),
            "unscanned Class-Path sibling must fail scan closed and mark Mixin opaque"
        );
    }
}
