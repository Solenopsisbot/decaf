//! The jar Decaf's interpreter model reads on a Fabric launch (H10 in-game review r4, B5).
//!
//! Fabric Loader reads a mod's Mixin configs from `fabric.mod.json` and nowhere else. A
//! dual-loader jar (FallingTree, Collective, Distant Horizons, Emotecraft: one jar for Fabric
//! and NeoForge) also names configs for NeoForge in `META-INF/neoforge.mods.toml` (`[[mixins]]`),
//! for Forge in `META-INF/mods.toml`, or in the manifest's `MixinConfigs` attribute (Serilum's
//! `*_forge.mixins.json`). Real Fabric never applies those.
//!
//! `crate::runtime::NativeJar` reads all four places, in every one of its Mixin paths
//! (`mixin_configs`, the load-time weave, config sides, the entrypoint package check, the
//! bootstrap injectors, the config plugins). That crate is frozen, and its scan is private, so
//! the filter sits here, in the bytes: on a Fabric launch the model of such a jar is built from
//! [`fabric_view`], the same jar with exactly the lines that scan would read as a non-Fabric
//! Mixin declaration taken out. Every other entry is copied raw, byte for byte.
//!
//! Only Decaf's interpreter-side model is built from the view. The JVM loads classes from the
//! jar on disk.
//!
//! Resources are another matter. hnj answers resource reads from the same model: the
//! interpreter's directly, and the JVM's too, because the sandbox models `Class.getResource*`
//! and `ClassLoader.getResource*` on the host (`sandbox/Policy.java`). So without more, every mod
//! would read the view's copy of those two or three metadata files (r5 did: the r5 re-review).
//! `loader::fabric::real_metadata` seeds the host's own resource table with their real bytes
//! ([`real_entries_of_path`]); that table answers ahead of the jars'. So every read, on the
//! interpreter or the JVM, gets the jar's real bytes; only hnj's Mixin scan sees the view.

use std::borrow::Cow;
use std::io::{Cursor, Read, Seek, Write};

/// The NeoForge and Forge metadata files whose Mixin declarations Fabric never reads.
pub const TOML_METADATA: [&str; 2] = ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"];

/// The jar manifest, whose `MixinConfigs` attribute legacy Forge (and Serilum's dual-loader
/// jars) use to name configs. Fabric never reads it.
pub const MANIFEST: &str = "META-INF/MANIFEST.MF";

/// The bytes of the jar at `path` as a Fabric launch's model should read them: `None` when the
/// jar on disk already is that (the common case: no non-Fabric Mixin declaration), else the
/// rewritten jar ([`fabric_view`]).
pub fn fabric_view_of_path(path: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    fabric_view_of(std::io::BufReader::new(file)).map_err(|e| format!("{}: {e}", path.display()))
}

/// [`fabric_view_of_path`] for a jar in memory.
pub fn fabric_view(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    fabric_view_of(Cursor::new(bytes))
}

/// The entries of the jar at `path` that its Fabric view rewrites, with the bytes the jar
/// really holds: empty when the view is the jar itself.
///
/// Review of r5 (B5): the view is for hnj's Mixin scan only, but hnj answers the interpreter's
/// `getResource` and `getResourceAsStream` from the same jar model. So code the interpreter runs
/// before the launch (a config plugin's first run, a bootstrap injector) would read the view's
/// copy of these files. `loader::fabric` seeds the host with these real bytes instead, so every
/// mod reads the jar as it is, on the interpreter as on the JVM.
pub fn real_entries_of_path(path: &std::path::Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(rewrites(&mut zip)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .into_iter()
        .map(|rewrite| (rewrite.name, rewrite.real))
        .collect())
}

/// The bytes of the entry `name` of the jar at `path`, `None` when they cannot be read.
pub fn entry_of_path(path: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    /// Of a small data file. A jar states an entry's size itself.
    const LIMIT: u64 = 4 * 1024 * 1024;
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let mut bytes = Vec::new();
    let entry = zip.by_name(name).ok()?;
    entry.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then_some(bytes)
}

/// One metadata entry a Fabric view rewrites.
struct Rewrite {
    name: String,
    /// The bytes the jar holds.
    real: Vec<u8>,
    /// The bytes the view holds: the same, without the Mixin declarations Fabric never reads.
    view: Vec<u8>,
}

/// The entries of `zip` whose Fabric view differs from the jar, in [`TOML_METADATA`] then
/// [`MANIFEST`] order. None for a jar without `fabric.mod.json`: that is not a Fabric mod, and
/// its callers refuse it from the jar as it is.
fn rewrites<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Result<Vec<Rewrite>, String> {
    let mut changed = Vec::new();
    if zip.index_for_name("fabric.mod.json").is_none() {
        return Ok(changed);
    }
    for name in TOML_METADATA.iter().chain([&MANIFEST]) {
        let Some(index) = zip.index_for_name(name) else {
            continue;
        };
        let mut real = Vec::new();
        zip.by_index(index)
            .and_then(|mut entry| entry.read_to_end(&mut real).map_err(Into::into))
            .map_err(|e| format!("{name}: {e}"))?;
        // hnj reads these files only as UTF-8 text; any other bytes declare nothing to it.
        let Ok(text) = std::str::from_utf8(&real) else {
            continue;
        };
        let stripped = if *name == MANIFEST {
            strip_manifest_mixin_configs(text)
        } else {
            strip_toml_mixins(text)
        };
        if let Cow::Owned(view) = stripped {
            changed.push(Rewrite {
                name: (*name).to_owned(),
                real,
                view: view.into_bytes(),
            });
        }
    }
    Ok(changed)
}

fn fabric_view_of<R: Read + Seek>(reader: R) -> Result<Option<Vec<u8>>, String> {
    let mut zip = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
    let changed: Vec<(String, Vec<u8>)> = rewrites(&mut zip)?
        .into_iter()
        .map(|rewrite| (rewrite.name, rewrite.view))
        .collect();
    if changed.is_empty() {
        return Ok(None);
    }
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let Some((_, bytes)) = changed.iter().find(|(changed, _)| *changed == name) else {
            // Everything else, the classes and the Mixin configs themselves, unchanged.
            out.raw_copy_file(entry)
                .map_err(|e| format!("{name}: {e}"))?;
            continue;
        };
        let method = match entry.compression() {
            zip::CompressionMethod::Stored => zip::CompressionMethod::Stored,
            _ => zip::CompressionMethod::Deflated,
        };
        let mut options = zip::write::SimpleFileOptions::default().compression_method(method);
        if let Some(time) = entry.last_modified() {
            options = options.last_modified_time(time);
        }
        drop(entry);
        out.start_file(name.as_str(), options)
            .and_then(|()| out.write_all(bytes).map_err(Into::into))
            .map_err(|e| format!("{name}: {e}"))?;
    }
    let out = out.finish().map_err(|e| e.to_string())?;
    Ok(Some(out.into_inner()))
}

/// `text` (a `mods.toml` or `neoforge.mods.toml`) without its Mixin declarations: every
/// `[[mixins]]` table, and every `MixinConfigs = "..."` key (legacy Forge). Borrowed when there
/// is none.
///
/// The lines are classified exactly as hnj's `toml_mixin_config_entries` reads them (its line
/// model, not full TOML): a line's text is what precedes the first `#`, trimmed; a line starting
/// `[` opens a table, a `[[mixins]]` one when it starts so; inside such a table every key line
/// belongs to it. So what hnj reads from the result is no Mixin config at all, and every other
/// line (the mod list, dependencies, comments) stays byte for byte, line endings included.
pub fn strip_toml_mixins(text: &str) -> Cow<'_, str> {
    let mut out = String::with_capacity(text.len());
    let mut in_mixins = false;
    let mut dropped = false;
    for raw in text.split_inclusive('\n') {
        let line = raw.split('#').next().unwrap_or_default().trim();
        let drop = if line.is_empty() {
            false
        } else if line.starts_with('[') {
            in_mixins = line.starts_with("[[mixins]]");
            in_mixins
        } else if in_mixins {
            true
        } else {
            line.split_once('=')
                .is_some_and(|(key, _)| key.trim() == "MixinConfigs")
        };
        if drop {
            dropped = true;
        } else {
            out.push_str(raw);
        }
    }
    if dropped {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

/// `text` (a jar manifest) without its `MixinConfigs` attribute, continuation lines included.
/// Borrowed when there is none.
///
/// As hnj's `manifest_mixin_config_paths` reads it: a line starting with one space continues
/// the line before it, and the attribute name matches without regard to case. Every other
/// attribute (`Implementation-Version`, which `Package` answers from) stays byte for byte.
pub fn strip_manifest_mixin_configs(text: &str) -> Cow<'_, str> {
    let mut out = String::with_capacity(text.len());
    let mut dropping = false;
    let mut dropped = false;
    for raw in text.split_inclusive('\n') {
        if raw.starts_with(' ') {
            // A continuation belongs to the attribute before it.
            if !dropping {
                out.push_str(raw);
            }
            continue;
        }
        let line = raw.trim_end_matches(['\n', '\r']);
        dropping = line
            .split_once(':')
            .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case("MixinConfigs"));
        if dropping {
            dropped = true;
        } else {
            out.push_str(raw);
        }
    }
    if dropped {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}
