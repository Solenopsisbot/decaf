//! The launch's selected game-target Mixins, handed to the host's answer gates
//! (w1220-p1b, review P2-1; `horizon_native_java::game_mixin_gate`).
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
//!   API class ([`class_file`]). The weaver's `filtered_game_mixins` (mod → mixin → game
//!   targets, the rows `Configs.gameTarget` records) only check it: a row the index lacks (a
//!   config a plugin added, which no jar declares) leaves the host `Pending`.
//!
//! A selected accessor that hands out a state graph's array (ferritecore's `StateHolderAccess`)
//! also needs a proof over every class of the launch, not only the Mixins: [`scan_classes`] reads
//! them all once, and only when such an accessor is selected. So does a selected Mixin that was
//! shown to leave the state graph's answers alone (`horizon_native_java`'s `graph_mixins`), from
//! the same pass; [`judge_graph`] then checks it against its pinned files.
//!
//! The report reads the summary again at the end ([`check_late`] from `mixin::summary`): a
//! selection that grew after [`install`] (a config added late) is one counted call, since
//! earlier answers were given without it.
//!
//! A failure to read or install leaves the host `Pending`, so the gated answers stay counted:
//! the launch does not fail over it.
use horizon_native_java::{
    ClassFile, GameMixins, GraphEvidence, GraphPins, MixinConfig, NameScan, PackScan, SelectedRow,
    Selection,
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
/// `Pending` and the reason goes to stderr. `paths` are the launch's jars, nested ones included,
/// and `mixin_rows` its config rows (`super::config_rows`).
pub(crate) fn install(env: &mut JNIEnv, paths: &[String], mixin_rows: &[String]) {
    let selection = (|| -> Result<Selection, String> {
        let rows = match super::summary_value(env)? {
            Some(summary) => rows(&summary)?,
            // No real Mixin in this launch (no config rows): no plugin decided anything, and
            // nothing handed that over.
            None => {
                let none = horizon_native_java::LaunchMixinDecisions::default();
                crate::bridge::try_with(|s| s.backend.follow_launch_mixin_decisions(none))
                    .map_err(|e| format!("empty decisions: {e:?}"))?;
                Vec::new()
            }
        };
        let selected = crate::bridge::try_with(|s| {
            let context = s.backend.model_context();
            context
                .launch_mixin_decision_counts()
                .map(|_| context.selected_game_mixins())
        })
        .map_err(|e| format!("runtime selection: {e:?}"))?
        .ok_or("the launch handed over no plugin decisions")?;
        let mut selection = build(env, &selected, rows)?;
        if !selection.unlisted().is_empty() {
            let rows: Vec<String> = selection
                .unlisted()
                .iter()
                .map(|row| format!("{} on {}", row.mixin, row.targets.join(" ")))
                .collect();
            return Err(format!(
                "the index lacks mixins the weaver lists: {}",
                rows.join(", ")
            ));
        }
        let names = scan_classes(&mut selection, paths);
        judge_graph(env, &mut selection, paths, mixin_rows, names.as_ref());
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

    /// `name` (internal), read on first use; `None` when no mod jar has it (or a read
    /// failed, which [`Self::error`] then reports and [`build`] fails on).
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

/// Summarize the `selected` Mixins, reading every class the summaries ask for
/// from the mods' own jars ([`class_file`]): the bytes real Fabric weaves and runs. Neither the
/// session runtime's copy nor the loader's resource (both can be Decaf's shim rewrite). A
/// class no mod jar has stays unresolved, and the gates on it stay closed. One line reports
/// the work, for the launch timing.
fn build(
    env: &mut JNIEnv,
    selected: &BTreeMap<String, BTreeSet<String>>,
    rows: Vec<SelectedRow>,
) -> Result<Selection, String> {
    let started = std::time::Instant::now();
    let classes = Classes::new(env);
    let lookup = |name: &str| classes.get(name);
    let selection = Selection::build(selected, rows, &lookup);
    if let Some(error) = classes.error.borrow_mut().take() {
        return Err(error);
    }
    eprintln!(
        "decaf: game mixin gate: {} mixins summarized from {} classes, {} ms ({} ms reading)",
        selection.mixin_count(),
        classes.files.borrow().len(),
        started.elapsed().as_millis(),
        classes.read_time.get().as_millis()
    );
    Ok(selection)
}

/// Read every class of every jar in `paths` once, for the two proofs that need the whole launch:
/// that nothing stores into the arrays the selected state-graph accessors hand out
/// (`horizon_native_java::array_alias`), and which classes name a graph Mixin's own types
/// ([`NameScan`], returned for [`judge_graph`]). The jars are the ones the loader reads mod
/// classes from, Fabric API's and the libraries' included, so no package is left out. An accessor
/// it cannot prove keeps every block's graph counted. One line reports the work, and why each
/// unproved accessor is.
fn scan_classes(selection: &mut Selection, paths: &[String]) -> Option<NameScan> {
    let accessors = selection.array_accessors();
    let wanted = NameScan::wanted(GraphPins::committed(), selection);
    if accessors.is_empty() && wanted.is_none() {
        return None;
    }
    let started = std::time::Instant::now();
    let arrays: BTreeSet<String> = accessors
        .iter()
        .filter_map(|a| a.array().map(str::to_owned))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let whole = std::sync::Mutex::new((PackScan::new(arrays.iter().cloned()), wanted.clone()));
    let worker = || {
        let mut scan = PackScan::new(arrays.iter().cloned());
        let mut names = wanted.clone();
        while let Some(path) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            if let Err(error) = scan_jar(&mut scan, names.as_mut(), path) {
                let why = format!("{path}: {error}");
                if let Some(names) = &mut names {
                    names.fail(why.clone());
                }
                scan.fail(why);
            }
        }
        let mut whole = whole.lock().unwrap_or_else(|p| p.into_inner());
        whole.0.merge(scan);
        if let (Some(all), Some(names)) = (&mut whole.1, names) {
            all.merge(names);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..crate::loader::fabric::resolve_worker_count(paths.len()) {
            // As the loader's parse workers: class parsing recurses through annotation values.
            // A worker that cannot start leaves its share to the others.
            let _ = std::thread::Builder::new()
                .name("decaf-classes".into())
                .stack_size(32 << 20)
                .spawn_scoped(scope, worker);
        }
        worker();
    });
    let (arrays, names) = whole.into_inner().unwrap_or_else(|p| p.into_inner());
    let unproved = selection.prove_arrays(&arrays);
    eprintln!(
        "decaf: game mixin gate: {} of {} state arrays accessors hand out are never stored into \
         ({} classes, {} ms)",
        accessors.len() - unproved.len(),
        accessors.len(),
        arrays.classes_seen(),
        started.elapsed().as_millis()
    );
    for (accessor, why) in unproved {
        eprintln!(
            "decaf: game mixin gate: {}.{} may be stored into: {why}",
            accessor.mixin, accessor.name
        );
    }
    names
}

/// Add every class of the jar at `path` to `scan` and `names`.
fn scan_jar(
    scan: &mut PackScan,
    mut names: Option<&mut NameScan>,
    path: &str,
) -> Result<(), String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut jar = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    for index in 0..jar.len() {
        let mut entry = jar.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        if !name.ends_with(".class") {
            continue;
        }
        bytes.clear();
        entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        scan.add(&name, &bytes);
        if let Some(names) = &mut names {
            names.add(&name, &bytes);
        }
    }
    Ok(())
}

/// Prove which selected Mixins on the state graph's classes change no answer, and which config
/// plugins edit nothing (`Selection::judge_graph`). A config, plugin or class that cannot be read
/// proves nothing, so those graphs stay counted.
fn judge_graph(
    env: &mut JNIEnv,
    selection: &mut Selection,
    paths: &[String],
    mixin_rows: &[String],
    names: Option<&NameScan>,
) {
    let started = std::time::Instant::now();
    let configs: Vec<Option<MixinConfig>> = mixin_rows
        .chunks(4)
        .map(|row| {
            let path = row.get(1)?;
            // MixinExtras' own config lives on the parent loader (`row[3] == "-1"`). Every other
            // config lives in the mods' own jars (`findResource`, falling back to its jar).
            let bytes = if row.get(3).map(String::as_str) == Some("-1") {
                parent_resource(env, path)
            } else {
                resource(env, path).or_else(|| {
                    use std::io::Read as _;
                    let jar = std::fs::File::open(paths.get(row.get(3)?.parse::<usize>().ok()?)?);
                    let mut jar = zip::ZipArchive::new(std::io::BufReader::new(jar.ok()?)).ok()?;
                    let mut bytes = Vec::new();
                    jar.by_name(path).ok()?.read_to_end(&mut bytes).ok()?;
                    Some(bytes)
                })
            };
            let parsed = bytes.and_then(|bytes| MixinConfig::read(path, &bytes));
            if parsed.is_none() {
                eprintln!("decaf: game mixin gate: config unreadable: {path}");
            }
            parsed
        })
        .collect();
    let env = RefCell::new(env);
    let refused = selection.judge_graph(
        GraphPins::committed(),
        &GraphEvidence {
            configs: &configs,
            bytes: &|name| class_bytes(&mut env.borrow_mut(), name),
            // Real Mixin's own decision, as the launch handed it over (M1).
            certain: &|target, mixin| {
                crate::bridge::try_with(|s| s.backend.model_context().mixin_selection(target))
                    .ok()
                    .flatten()
                    .is_some_and(|rows| rows.iter().any(|row| row.certain && row.name == mixin))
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
    for why in refused {
        eprintln!("decaf: game mixin gate: state graph mixins not proven: {why}");
    }
}

/// The class `name` (internal) in the mods' own jars, parsed; `None` when no mod jar has it.
fn class_file(env: &mut JNIEnv, name: &str) -> Result<Option<ClassFile>, String> {
    Ok(class_bytes(env, name).and_then(|data| ClassFile::parse(&data).ok()))
}

/// The bytes of `name` (internal) in the mods' own jars; `None` when no mod jar has it.
///
/// Mixin's service (`Service.classBytes`) reads the loader's resource, and the loader's parent
/// is Decaf's shim jar: for a Fabric API class the shim jar holds shimgen's rewrite (field access
/// through `decaf/rt/Bridge`, a `Marker` constructor), which is Decaf's surrogate, not the
/// Mixin real Fabric weaves, and which no summary can follow (the 198 pack at `e8a4a8d8b`:
/// fabric-item-api's and fabric-block-api's Properties Mixins counted every builder setter).
/// [`resource`] asks only the loader's own jars.
/// Decaf's own runtime names are never asked for: a closure reaching one stays incomplete.
fn class_bytes(env: &mut JNIEnv, name: &str) -> Option<Vec<u8>> {
    if name.starts_with("decaf/")
        || name.ends_with("/MixinServiceKnot")
        || name.ends_with("/MixinLogger")
    {
        return None;
    }
    resource(env, &format!("{name}.class"))
}

/// The resource `path` of the loader's own jars, in class path order, never the parent's
/// (`findResource`); `None` when no jar has it or it cannot be read.
fn resource(env: &mut JNIEnv, path: &str) -> Option<Vec<u8>> {
    loader_resource(env, path, false)
}

/// The resource `path` of the loader's parent (e.g. parent-loaded `mixinextras.init.mixins.json`).
fn parent_resource(env: &mut JNIEnv, path: &str) -> Option<Vec<u8>> {
    loader_resource(env, path, true)
}

fn loader_resource(env: &mut JNIEnv, path: &str, parent: bool) -> Option<Vec<u8>> {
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
    read.unwrap_or_else(|_| {
        // An unreadable resource: none.
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::rows;
    use serde_json::json;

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
