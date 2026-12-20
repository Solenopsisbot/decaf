//! The launch's selected game-target Mixins, handed to the host's answer gates
//! (w1220-p1b, review P2-1; `horizon_native_java::game_mixin_gate`).
//!
//! Game targets are never woven on HotSpot (`mixin/mod.rs`), so the host must know which
//! selected handlers the real game would run before it answers about a game class.
//! `loader::fabric::Plan::open` calls:
//!
//! * [`pend`] before the loader opens: until the selection is read, every gated answer counts;
//! * [`install`] once `Entrypoints.open` has run Mixin's selection (every config plugin's
//!   `onLoad`, `getMixins` and `shouldApplyMixin`; `MixinWeaver.start`): the weaver's
//!   `filtered_game_mixins` (mod → mixin → game targets, the rows `Configs.gameTarget` records
//!   for left-out and plugin-selected mixins alike) together with the session runtime's own
//!   selection (w1220-p3's `selected_mixins_targeting` over every jar's configs, the index
//!   P3's block proofs read). A Mixin either one selects is gated on. The weaver's rows are
//!   real Mixin's own decision, so they also cover what the runtime index misses (linked
//!   Mixins, P3 review P1-3; plugin-added ones). Each is summarized from the mods' own jar
//!   bytes, never from Decaf's shim rewrite of a Fabric API class ([`class_file`]).
//!
//! The report reads the summary again at the end ([`check_late`] from `mixin::summary`): a
//! selection that grew after [`install`] (a config added late) is one counted call, since
//! earlier answers were given without it.
//!
//! A failure to read or install leaves the host `Pending`, so the gated answers stay counted:
//! the launch does not fail over it.
use horizon_native_java::mixin_handlers::{self, MixinSummary};
use horizon_native_java::{ClassFile, GameMixins, SelectedRow, Selection};
use jni::JNIEnv;
use jni::objects::{JByteArray, JValue};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Rounds of class fetching while summaries ask for classes not yet read (each round reads
/// one more level of a handler's closure).
const MAX_ROUNDS: usize = 64;

const SERVICE: &str = "decaf/rt/mixin/impl/Service";

/// Mark the selection unknown: every gated answer counts until [`install`].
pub(crate) fn pend() -> Result<(), String> {
    crate::bridge::try_with(|s| s.backend.host().install_game_mixins(GameMixins::Pending))
        .map_err(|e| format!("pending game mixins: {e:?}"))
}

/// Read the weaver's selection and install it in the host. On any error the host stays
/// `Pending` and the reason goes to stderr.
pub(crate) fn install(env: &mut JNIEnv) {
    let selection = (|| -> Result<Selection, String> {
        let rows = match super::summary_value(env)? {
            Some(summary) => rows(&summary)?,
            // No real Mixin in this launch (no config rows): nothing is selected.
            None => Vec::new(),
        };
        let runtime = crate::bridge::try_with(|s| s.backend.model_context().selected_game_mixins())
            .map_err(|e| format!("runtime selection: {e:?}"))?;
        build(env, rows, &runtime)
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

/// A lookup over the classes read so far; a name not read yet is noted in `misses`.
fn lookup_in<'a>(
    classes: &'a BTreeMap<String, Option<ClassFile>>,
    misses: &'a RefCell<BTreeSet<String>>,
) -> impl Fn(&str) -> Option<&'a ClassFile> + 'a {
    move |name| match classes.get(name) {
        Some(file) => file.as_ref(),
        None => {
            misses.borrow_mut().insert(name.to_owned());
            None
        }
    }
}

/// Summarize `rows` and the `runtime` selection, reading every class the summaries ask for
/// from the mods' own jars ([`class_file`]): the bytes real Fabric weaves and runs. Neither the
/// session runtime's copy nor the loader's resource (both can be Decaf's shim rewrite). A
/// class no mod jar has stays unresolved, and the gates on it stay closed.
///
/// Round by round, each Mixin whose summary still asked for a class not read yet is summarized
/// again once those classes are read; a summary that asked for nothing missing is final (it
/// depends only on the classes it asked for, which are all read). The selection is then built
/// once from the final summaries, and again only while that build asks for more classes (the
/// Mixin classes' own annotations and added interfaces, all read by then in practice). One
/// line reports the work, for the launch timing.
fn build(
    env: &mut JNIEnv,
    rows: Vec<SelectedRow>,
    runtime: &BTreeMap<String, BTreeSet<String>>,
) -> Result<Selection, String> {
    let started = std::time::Instant::now();
    let mut read_time = std::time::Duration::ZERO;
    let mut classes: BTreeMap<String, Option<ClassFile>> = BTreeMap::new();
    let mixins: BTreeSet<String> = rows
        .iter()
        .map(|r| r.mixin.clone())
        .chain(runtime.keys().cloned())
        .collect();
    let mut summaries: BTreeMap<String, Arc<MixinSummary>> = BTreeMap::new();
    let mut pending = mixins.clone();
    let mut wanted = mixins;
    let mut rounds = 0;
    while !pending.is_empty() {
        rounds += 1;
        if rounds > MAX_ROUNDS {
            return Err("selected mixin closures did not settle".into());
        }
        read_time += read(env, &mut classes, std::mem::take(&mut wanted))?;
        let mut still = BTreeSet::new();
        for mixin in pending {
            let misses = RefCell::new(BTreeSet::new());
            let summary = mixin_handlers::summarize(&mixin, &lookup_in(&classes, &misses));
            let misses = misses.into_inner();
            if misses.is_empty() {
                summaries.insert(mixin, summary);
            } else {
                wanted.extend(misses);
                still.insert(mixin);
            }
        }
        pending = still;
    }
    loop {
        rounds += 1;
        if rounds > MAX_ROUNDS {
            return Err("selected mixin closures did not settle".into());
        }
        let misses = RefCell::new(BTreeSet::new());
        let selection = {
            let lookup = lookup_in(&classes, &misses);
            Selection::build_with(rows.clone(), runtime, &lookup, &|mixin| {
                summaries
                    .get(mixin)
                    .cloned()
                    .unwrap_or_else(|| mixin_handlers::summarize(mixin, &lookup))
            })
        };
        let misses = misses.into_inner();
        if misses.is_empty() {
            eprintln!(
                "decaf: game mixin gate: {} mixins summarized from {} classes in {rounds} rounds, \
                 {} ms ({} ms reading)",
                summaries.len(),
                classes.len(),
                started.elapsed().as_millis(),
                read_time.as_millis()
            );
            return Ok(selection);
        }
        read_time += read(env, &mut classes, misses)?;
    }
}

/// Read each of `wanted` not read yet into `classes` ([`class_file`]); the time it took.
fn read(
    env: &mut JNIEnv,
    classes: &mut BTreeMap<String, Option<ClassFile>>,
    wanted: BTreeSet<String>,
) -> Result<std::time::Duration, String> {
    let started = std::time::Instant::now();
    for name in wanted {
        if !classes.contains_key(&name) {
            let file = class_file(env, &name)?;
            classes.insert(name, file);
        }
    }
    Ok(started.elapsed())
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
