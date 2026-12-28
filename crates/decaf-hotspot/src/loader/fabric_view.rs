//! The jar Decaf's interpreter model reads on a Fabric launch (H10 in-game review r4, B5).
//!
//! Fabric Loader reads a mod's Mixin configs from `fabric.mod.json` and nowhere else. A
//! dual-loader jar (FallingTree, Collective, Distant Horizons, Emotecraft: one jar for Fabric
//! and NeoForge) also names configs for NeoForge in `META-INF/neoforge.mods.toml` (`[[mixins]]`),
//! for Forge in `META-INF/mods.toml`, or in the manifest's `MixinConfigs` attribute (Serilum's
//! `*_forge.mixins.json`). Real Fabric never applies those.
//!
//! `horizon_native_java::NativeJar` reads all four places, in every one of its Mixin paths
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

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_native_java::NativeJar;

    /// A jar of `entries`, deflated, in order.
    fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn an_entry_is_read_from_the_jar_or_not_at_all() {
        let folder = std::env::temp_dir().join(format!("decaf-entry-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("tags.jar");
        let long = vec![b' '; 4 * 1024 * 1024 + 1];
        std::fs::write(&path, jar(&[("a.json", b"{}"), ("long.json", &long)])).unwrap();
        assert_eq!(entry_of_path(&path, "a.json"), Some(b"{}".to_vec()));
        assert_eq!(entry_of_path(&path, "long.json"), None);
        assert_eq!(entry_of_path(&path, "b.json"), None);
        assert_eq!(entry_of_path(&folder.join("none.jar"), "a.json"), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    fn config(package: &str) -> Vec<u8> {
        format!(
            r#"{{"required":true,"package":"{package}","compatibilityLevel":"JAVA_21","mixins":[]}}"#
        )
        .into_bytes()
    }

    fn paths(jar: &NativeJar) -> Vec<String> {
        jar.mixin_configs()
            .into_iter()
            .map(|config| config.path)
            .collect()
    }

    /// B5: a dual-loader jar's model on a Fabric launch has the configs `fabric.mod.json` names,
    /// and none that `neoforge.mods.toml`, `mods.toml` or the manifest name for another loader.
    /// The jar as it is (what hnj reads unfiltered) has all five, so the test fails if the view
    /// ever leaves one in.
    #[test]
    fn a_dual_loader_jar_on_fabric_keeps_only_fabric_mixin_configs() {
        let neoforge =
            b"modLoader=\"javafml\" # NeoForge\nloaderVersion=\"[1,)\"\r\nlicense=\"MIT\"\n\
            [[mods]]\nmodId=\"dual\"\n\n[[mixins]]\nconfig=\"dual.neoforge.mixins.json\"\n\
            [[mixins]]\n  config = \"dual.common.mixins.json\" # shared\n  environment=\"client\"\n\
            [[dependencies.dual]]\nmodId=\"neoforge\"\n";
        let forge = b"modLoader=\"javafml\"\nMixinConfigs=\"dual.forge.mixins.json\"\n[[mods]]\nmodId=\"dual\"\n";
        let manifest = b"Manifest-Version: 1.0\r\nmixinconfigs: dual.manifest.mixins.json,dual.mani\r\n fest2.mixins.json\r\nImplementation-Version: 7\r\n\r\n";
        let fabric = br#"{"schemaVersion":1,"id":"dual","version":"1","mixins":["dual.common.mixins.json",{"config":"dual.fabric.mixins.json","environment":"*"}]}"#;
        let entries: Vec<(&str, Vec<u8>)> = vec![
            (MANIFEST, manifest.to_vec()),
            ("fabric.mod.json", fabric.to_vec()),
            (TOML_METADATA[0], neoforge.to_vec()),
            (TOML_METADATA[1], forge.to_vec()),
            ("dual.common.mixins.json", config("dual.common")),
            ("dual.fabric.mixins.json", config("dual.fabric")),
            ("dual.neoforge.mixins.json", config("dual.neoforge")),
            ("dual.forge.mixins.json", config("dual.forge")),
            ("dual.manifest.mixins.json", config("dual.manifest")),
            ("dual.manifest2.mixins.json", config("dual.manifest2")),
            ("dual/readme.txt", b"not metadata: copied raw".to_vec()),
        ];
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        let original = jar(&refs);
        // What the frozen hnj reads from the jar as it is: every loader's configs.
        let unfiltered = NativeJar::from_bytes(&original).unwrap();
        assert_eq!(paths(&unfiltered).len(), 6, "{:?}", paths(&unfiltered));

        // The model a Fabric launch builds: from the view, or from the jar when there is none.
        let view = fabric_view(&original).unwrap();
        let model = NativeJar::from_bytes(view.as_deref().unwrap_or(&original)).unwrap();
        assert_eq!(
            paths(&model),
            ["dual.common.mixins.json", "dual.fabric.mixins.json"]
        );
        let view = view.expect("the jar declares NeoForge configs");

        // Nothing else moved: same entries in the same order, every other entry byte for byte,
        // and the metadata files keep every line that is not a Mixin declaration.
        let mut a = zip::ZipArchive::new(Cursor::new(&original)).unwrap();
        let mut b = zip::ZipArchive::new(Cursor::new(&view)).unwrap();
        assert_eq!(a.len(), b.len());
        for i in 0..a.len() {
            let mut x = Vec::new();
            let mut y = Vec::new();
            let name = a.by_index(i).unwrap().name().unwrap().into_owned();
            a.by_index(i).unwrap().read_to_end(&mut x).unwrap();
            let mut entry = b.by_index(i).unwrap();
            assert_eq!(entry.name().unwrap(), name);
            entry.read_to_end(&mut y).unwrap();
            let expected: Vec<u8> = match name.as_str() {
                MANIFEST => b"Manifest-Version: 1.0\r\nImplementation-Version: 7\r\n\r\n".to_vec(),
                n if n == TOML_METADATA[0] => {
                    b"modLoader=\"javafml\" # NeoForge\nloaderVersion=\"[1,)\"\r\nlicense=\"MIT\"\n\
                    [[mods]]\nmodId=\"dual\"\n\n[[dependencies.dual]]\nmodId=\"neoforge\"\n"
                        .to_vec()
                }
                n if n == TOML_METADATA[1] => {
                    b"modLoader=\"javafml\"\n[[mods]]\nmodId=\"dual\"\n".to_vec()
                }
                _ => x.clone(),
            };
            assert_eq!(
                String::from_utf8_lossy(&y),
                String::from_utf8_lossy(&expected),
                "{name}"
            );
        }
    }

    /// A Fabric jar whose metadata declares no other loader's configs (nearly all of them) is
    /// read as it is: no rewrite, no copy.
    #[test]
    fn a_jar_with_only_fabric_mixin_declarations_is_read_as_it_is() {
        let plain = jar(&[
            (
                MANIFEST,
                b"Manifest-Version: 1.0\nImplementation-Version: 7\n",
            ),
            (
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"p","version":"1","mixins":["p.mixins.json"]}"#,
            ),
            (
                TOML_METADATA[0],
                b"modLoader=\"javafml\"\n[[mods]]\nmodId=\"p\"\n",
            ),
        ]);
        assert_eq!(fabric_view(&plain).unwrap(), None);
        // Not a Fabric jar: not this module's to filter.
        let neoforge_only = jar(&[(TOML_METADATA[0], b"[[mixins]]\nconfig=\"n.mixins.json\"\n")]);
        assert_eq!(fabric_view(&neoforge_only).unwrap(), None);
    }
}
