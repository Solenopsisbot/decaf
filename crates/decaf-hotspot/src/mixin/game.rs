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
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const SERVICE: &str = "decaf/rt/mixin/impl/Service";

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
        build(env, rows, &runtime, &configs, paths)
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

/// The classes the summaries ask for, each read from the mods' jars ([`class_file`]) the first
/// time it is asked for and kept for the rest of [`build`]. One pass over the selection then
/// walks each Mixin's closure once. (Reading the closures round by round, rebuilding the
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
    /// ([`class_file`] has no error of its own today; one would fail [`build`] through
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

/// Summarize `rows` and the `runtime` selection, reading every class the summaries ask for
/// from the mods' own jars ([`class_file`]): the bytes real Fabric weaves and runs. Neither the
/// session runtime's copy nor the loader's resource (both can be Decaf's shim rewrite). A
/// class no mod jar has stays unresolved, and the gates on it stay closed. Then settle the two
/// questions that need the whole pack (module docs), each Mixin's config plugins from `configs`.
/// One line reports the work, for the launch timing.
fn build(
    env: &mut JNIEnv,
    rows: Vec<SelectedRow>,
    runtime: &BTreeMap<String, BTreeSet<String>>,
    configs: &[MixinConfig],
    paths: &[String],
) -> Result<Selection, String> {
    let started = std::time::Instant::now();
    let classes = Classes::new(env);
    let lookup = |name: &str| classes.get(name);
    let mut selection = Selection::build(rows, runtime, &lookup);
    eprintln!(
        "decaf: game mixin gate: {} mixins summarized from {} classes, {} ms ({} ms reading)",
        selection.mixin_count(),
        classes.files.borrow().len(),
        started.elapsed().as_millis(),
        classes.read_time.get().as_millis()
    );
    let accessors = selection.array_accessors();
    let plugins = selection.plugin_configs(configs, &lookup);
    let scan = scan_pack(&accessors, &plugins, paths);
    if !accessors.is_empty() {
        report_arrays(&mut selection, &accessors, &scan);
    }
    report_plugins(&selection.judge_plugins(&plugins, &lookup, &scan));
    if let Some(error) = classes.error.borrow_mut().take() {
        return Err(error);
    }
    Ok(selection)
}

/// Every class of every jar in `paths` that can name an array one of `accessors` hands out or a
/// method the `plugins` pass a target to: the jars the loader reads mod classes from, Fabric
/// API's and the libraries' included, so no package is left out. Reads nothing when neither
/// asks. One line reports the work.
fn scan_pack(accessors: &[ArrayAccessor], plugins: &PluginConfigs, paths: &[String]) -> PackScan {
    let started = std::time::Instant::now();
    let arrays: BTreeSet<String> = accessors
        .iter()
        .filter_map(|a| a.array().map(str::to_owned))
        .collect();
    let empty = || PackScan::new(arrays.iter().cloned()).watch(plugins.watched());
    if accessors.is_empty() && plugins.watched().next().is_none() {
        return empty();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let whole = std::sync::Mutex::new(empty());
    let worker = || {
        let mut scan = empty();
        while let Some(path) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            if let Err(error) = scan_jar(&mut scan, path, paths) {
                scan.fail(format!("{path}: {error}"));
            }
        }
        whole.lock().unwrap_or_else(|p| p.into_inner()).merge(scan);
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
    eprintln!(
        "decaf: game mixin gate: {} classes scanned, {} ms",
        whole.classes_seen(),
        started.elapsed().as_millis()
    );
    whole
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
/// the loader also reads classes from (`JarIndex`): one that exists and is not in `paths` is an
/// error, since nothing scans it.
fn scan_jar(scan: &mut PackScan, path: &str, paths: &[String]) -> Result<(), String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut jar = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    for index in 0..jar.len() {
        let mut entry = jar.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if name.eq_ignore_ascii_case("META-INF/MANIFEST.MF") {
            bytes.clear();
            entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            for other in class_path(&bytes) {
                let other = std::path::Path::new(path).with_file_name(&other);
                if other.exists() && !paths.iter().any(|p| std::path::Path::new(p) == other) {
                    return Err(format!("class path jar {} is not scanned", other.display()));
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
    Ok(())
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
        Err(_) => {
            // An unreadable resource: no class.
            if env.exception_check().unwrap_or(false) {
                let _ = env.exception_clear();
            }
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{class_path, rows, scan_jar};
    use horizon_native_java::PackScan;
    use serde_json::json;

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
        use std::io::Write as _;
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
        assert_eq!(scan(std::slice::from_ref(&path)), Ok(()));
        std::fs::write(&helper, b"").unwrap();
        let error = scan(std::slice::from_ref(&path)).unwrap_err();
        assert!(error.contains("helper.jar is not scanned"), "{error}");
        let both = [path.clone(), helper.to_str().unwrap().to_owned()];
        assert_eq!(scan(&both), Ok(()));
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
}
