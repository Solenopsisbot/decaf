//! lazyjars: a jar read with [`NativeJar::from_path_lazy`] (or a nested copy read with
//! [`NativeJar::from_bytes_on_disk`]) answers exactly what [`NativeJar::from_path`] answers,
//! refuses (never re-reads as if unchanged) a jar that changed on disk, keeps a deleted nested
//! copy readable, and reports the same parse error first.

use super::*;
use std::io::Write;
use zip::write::SimpleFileOptions;

/// A scratch directory unique to one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "horizon-native-java-lazy-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A valid class file named `name` whose constant pool carries `padding` (so it is large and
/// compresses, and is kept on disk rather than in memory).
fn class_bytes(name: &str, padding: &str) -> Vec<u8> {
    fn utf8(out: &mut Vec<u8>, value: &str) {
        out.push(1);
        out.extend_from_slice(&(value.len() as u16).to_be_bytes());
        out.extend_from_slice(value.as_bytes());
    }
    let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
    out.extend_from_slice(&6u16.to_be_bytes());
    utf8(&mut out, name); // 1
    out.extend_from_slice(&[7, 0, 1]); // 2: Class 1
    utf8(&mut out, "java/lang/Object"); // 3
    out.extend_from_slice(&[7, 0, 3]); // 4: Class 3
    utf8(&mut out, padding); // 5
    out.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0]);
    out
}

/// What one entry of a test jar is and how it is stored.
struct Entry {
    name: &'static str,
    bytes: Vec<u8>,
    deflated: bool,
}

fn entry(name: &'static str, bytes: Vec<u8>, deflated: bool) -> Entry {
    Entry {
        name,
        bytes,
        deflated,
    }
}

/// A jar of `entries`, preceded by `prefix` (a launcher stub: zip readers allow it, and
/// it moves every offset).
fn jar(prefix: &[u8], entries: &[Entry]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for e in entries {
        let method = if e.deflated {
            zip::CompressionMethod::Deflated
        } else {
            zip::CompressionMethod::Stored
        };
        zip.start_file(
            e.name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(&e.bytes).unwrap();
    }
    let body = zip.finish().unwrap().into_inner();
    if prefix.is_empty() {
        return body;
    }
    // Re-read the archive behind the prefix the way a reader does: the central directory's
    // offsets stay relative to the archive, and zip readers find the shift themselves.
    let mut out = prefix.to_vec();
    out.extend_from_slice(&body);
    out
}

/// A Fabric mod jar with classes and resources of every kind lazyjars has to keep exact:
/// deflated and stored, large and tiny, `assets/` (client textures a server mod may still
/// read through `getResource`), `data/` and a service file.
fn mod_entries() -> Vec<Entry> {
    let pad = "lazyjars-".repeat(200);
    let noise: Vec<u8> = {
        let mut seed = 0x2545_f491_u32;
        (0..3000)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (seed >> 24) as u8
            })
            .collect()
    };
    vec![
        entry(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"lazydemo","version":"1.0.0","entrypoints":{"main":["demo/Main"]}}"#.to_vec(),
            true,
        ),
        entry("demo/Main.class", class_bytes("demo/Main", &pad), true),
        entry("demo/Stored.class", class_bytes("demo/Stored", &pad), false),
        entry("demo/Tiny.class", class_bytes("demo/Tiny", "t"), true),
        entry("assets/lazydemo/textures/a.png", noise.clone(), false),
        entry(
            "assets/lazydemo/lang/en_us.json",
            format!("{{\"k\":\"{pad}\"}}").into_bytes(),
            true,
        ),
        entry("assets/lazydemo/noise.bin", noise, true),
        entry(
            "data/lazydemo/recipe/x.json",
            format!("{{\"type\":\"{pad}\"}}").into_bytes(),
            true,
        ),
        entry(
            "META-INF/services/demo.Service",
            b"demo.Impl\n".to_vec(),
            true,
        ),
        entry("tiny.txt", b"x".to_vec(), true),
    ]
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Every class's parsed form and bytes, every resource and every other field: what an eager
/// read gives. Reading the lazy jar this way reads every entry back from disk.
fn whole(jar: &NativeJar) -> String {
    let classes: Vec<_> = jar
        .classes
        .values()
        .map(|class| (format!("{class:?}"), class.raw.bytes().to_vec()))
        .collect();
    format!("{jar:?}\n{classes:?}")
}

fn disk_backed(jar: &NativeJar) -> usize {
    jar.classes
        .values()
        .filter(|class| class.raw.is_disk_backed())
        .count()
        + jar
            .resource_bytes
            .values()
            .filter(|bytes| bytes.is_disk_backed())
            .count()
}

#[test]
fn lazy_reads_give_the_bytes_an_eager_read_gives() {
    let dir = scratch("same-bytes");
    for (label, prefix) in [("plain", &b""[..]), ("prefixed", &[0x7fu8; 333][..])] {
        let path = write(&dir, &format!("{label}.jar"), &jar(prefix, &mod_entries()));
        let eager = NativeJar::from_path(&path).unwrap();
        let lazy = NativeJar::from_path_lazy(&path).unwrap();
        // Not vacuous: both large classes and every large resource live on disk, and the
        // loader metadata and the tiny entries stay in memory.
        assert_eq!(disk_backed(&eager), 0, "{label}");
        assert_eq!(disk_backed(&lazy), 6, "{label}");
        assert!(!lazy.resource_bytes["fabric.mod.json"].is_disk_backed());
        assert!(!lazy.classes["demo/Tiny"].raw.is_disk_backed());
        // `assets/` is never skipped: present, and byte-identical on read.
        for name in [
            "assets/lazydemo/textures/a.png",
            "assets/lazydemo/lang/en_us.json",
            "assets/lazydemo/noise.bin",
        ] {
            assert_eq!(
                lazy.resource_bytes[name].as_slice(),
                eager.resource_bytes[name].as_slice(),
                "{label} {name}"
            );
        }
        assert_eq!(whole(&lazy), whole(&eager), "{label}");
        // A dormant class revives from disk to the same class.
        let mut table = LinkedClassTable::default();
        table.link_jar("lazy", &lazy).unwrap();
        assert_eq!(table.make_dormant(), 3);
        assert_eq!(
            format!("{:?}", table.get("demo/Main").unwrap()),
            format!("{:?}", eager.classes["demo/Main"])
        );
    }
    // With `DECAF_LAZY_CORPUS` naming a directory of real mod jars, every one of them too.
    if let Some(corpus) = std::env::var_os("DECAF_LAZY_CORPUS") {
        let mut checked = 0;
        for path in std::fs::read_dir(corpus).unwrap() {
            let path = path.unwrap().path();
            if path.extension().is_none_or(|e| e != "jar") {
                continue;
            }
            let eager = NativeJar::from_path(&path);
            let lazy = NativeJar::from_path_lazy(&path);
            match (eager, lazy) {
                (Ok(eager), Ok(lazy)) => {
                    assert_eq!(whole(&lazy), whole(&eager), "{}", path.display());
                    checked += 1;
                }
                (eager, lazy) => assert_eq!(
                    format!("{:?}", lazy.err()),
                    format!("{:?}", eager.err()),
                    "{}",
                    path.display()
                ),
            }
        }
        eprintln!("lazyjars corpus: {checked} jars identical");
    } else {
        eprintln!("DECAF_LAZY_CORPUS unset: corpus comparison skipped");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where entry `name`'s stored data is in the jar `bytes`: `(start, length)`.
fn data_range(bytes: &[u8], name: &str) -> (usize, usize) {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let entry = zip.by_name(name).unwrap();
    (
        entry.data_start().unwrap() as usize,
        entry.compressed_size() as usize,
    )
}

/// Run `read`, answering whether it was refused (panicked) and how many refusals it counted.
fn refused(read: impl FnOnce() -> Vec<u8>) -> (Result<Vec<u8>, ()>, u64) {
    let before = jar_source_refusals();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).map_err(|_| ());
    (result, jar_source_refusals() - before)
}

#[test]
fn a_jar_changed_on_disk_after_it_was_read_is_refused_not_read() {
    let dir = scratch("changed");
    let entries = mod_entries();
    let original = jar(b"", &entries);
    let lang = "assets/lazydemo/lang/en_us.json";
    let expected = entries
        .iter()
        .find(|e| e.name == lang)
        .unwrap()
        .bytes
        .clone();

    // Rewritten in place, at the same length, with other bytes in the entries read below:
    // whether or not the write moved the file's timestamps (they tick coarsely), the read
    // must refuse.
    let path = write(&dir, "inplace.jar", &original);
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    let mut changed = original.clone();
    for name in [lang, "demo/Main.class", "demo/Stored.class"] {
        let (start, len) = data_range(&original, name);
        changed[start + len / 2] ^= 0xff;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(&changed)
        .unwrap();
    let (result, counted) = refused(|| lazy.resource_bytes[lang].to_vec());
    assert!(result.is_err(), "a rewritten jar is not read");
    assert!(counted >= 1, "and the refusal is counted");
    let (result, _) = refused(|| lazy.classes["demo/Main"].raw.bytes().to_vec());
    assert!(result.is_err(), "nor are its classes");
    // A dormant linked class revives from the jar: refused too.
    let mut table = LinkedClassTable::default();
    table.link_jar("inplace", &lazy).unwrap();
    table.make_dormant();
    let (result, _) = refused(|| table.get("demo/Stored").unwrap().raw.bytes().to_vec());
    assert!(
        result.is_err(),
        "a dormant class does not revive from a changed jar"
    );

    // Only its modification time moved: the content may have changed, so refuse.
    let path = write(&dir, "touched.jar", &original);
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(7))
        .unwrap();
    let (result, counted) = refused(|| lazy.resource_bytes[lang].to_vec());
    assert!(result.is_err() && counted >= 1, "a touched jar is refused");

    // Truncated: refused, never a short read.
    let path = write(&dir, "truncated.jar", &original);
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(10)
        .unwrap();
    let (result, _) = refused(|| lazy.resource_bytes[lang].to_vec());
    assert!(result.is_err(), "a truncated jar is refused");

    // A read cached before the change keeps answering the bytes the jar held.
    let path = write(&dir, "cached.jar", &original);
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    assert_eq!(lazy.resource_bytes[lang].as_slice(), expected.as_slice());
    std::fs::write(&path, &changed).unwrap();
    assert_eq!(lazy.resource_bytes[lang].as_slice(), expected.as_slice());

    // Replaced by rename, or deleted: the open handle still reads the file that was read,
    // so the answer is the original bytes (Unix; Windows refuses the rename itself).
    #[cfg(unix)]
    {
        let path = write(&dir, "renamed.jar", &original);
        let lazy = NativeJar::from_path_lazy(&path).unwrap();
        let other = write(&dir, "other.jar", &changed);
        std::fs::rename(&other, &path).unwrap();
        let (result, counted) = refused(|| lazy.resource_bytes[lang].to_vec());
        assert_eq!(
            result,
            Ok(expected.clone()),
            "the replaced inode's own bytes"
        );
        assert_eq!(counted, 0);

        let path = write(&dir, "deleted.jar", &original);
        let lazy = NativeJar::from_path_lazy(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(lazy.resource_bytes[lang].as_slice(), expected.as_slice());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_nested_copy_stays_readable_for_as_long_as_its_jar_lives() {
    let dir = scratch("nested");
    let bytes = jar(b"", &mod_entries());
    let lang = "assets/lazydemo/lang/en_us.json";
    let eager = NativeJar::from_bytes(&bytes).unwrap();

    // The private copy must hold exactly the bytes, or nothing is read from it.
    let wrong = write(&dir, "wrong.jar", &bytes[..bytes.len() - 1]);
    assert!(NativeJar::from_bytes_on_disk(&bytes, &wrong, None).is_err());
    let longer = write(&dir, "longer.jar", &[&bytes[..], b"!"].concat());
    assert!(NativeJar::from_bytes_on_disk(&bytes, &longer, None).is_err());

    // Identified by its bytes exactly as `from_bytes` identifies it.
    let copy = write(&dir, "nested.jar", &bytes);
    let lazy = NativeJar::from_bytes_on_disk(&bytes, &copy, None).unwrap();
    assert_eq!(lazy.source_hash, eager.source_hash);
    assert_eq!(lazy.source_path, None);
    assert_eq!(disk_backed(&lazy), 6);
    assert_eq!(whole(&lazy), whole(&eager));

    // The launcher deletes the copies' directory when its plan drops. Every jar still alive
    // then reads its entries from the handle it holds (Unix).
    #[cfg(unix)]
    {
        let lazy = NativeJar::from_bytes_on_disk(&bytes, &copy, None).unwrap();
        let mut table = LinkedClassTable::default();
        table.link_jar("nested", &lazy).unwrap();
        table.make_dormant();
        drop(lazy);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            format!("{:?}", table.get("demo/Main").unwrap()),
            format!("{:?}", eager.classes["demo/Main"])
        );
        assert_eq!(
            table.resources[lang].1.as_slice(),
            eager.resource_bytes[lang].as_slice()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lazy_read_reports_the_parse_error_an_eager_read_reports_first() {
    let dir = scratch("errors");
    let pad = "p".repeat(500);
    let mut bad_magic = class_bytes("demo/A", &pad);
    bad_magic[0] = 0;
    let mut bad_super = class_bytes("demo/B", &pad);
    let len = bad_super.len();
    bad_super[len - 10..len - 8].copy_from_slice(&[0, 0]); // super_class 0 on a non-Object
    let good = || entry("demo/Good.class", class_bytes("demo/Good", &pad), true);
    let meta = || {
        entry(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"x","version":"1"}"#.to_vec(),
            false,
        )
    };
    let packs: Vec<(&str, Vec<Entry>)> = vec![
        (
            "magic-then-super",
            vec![
                meta(),
                good(),
                entry("demo/A.class", bad_magic.clone(), true),
                entry("demo/B.class", bad_super.clone(), true),
            ],
        ),
        (
            "super-then-magic",
            vec![
                meta(),
                entry("demo/B.class", bad_super.clone(), false),
                good(),
                entry("demo/A.class", bad_magic.clone(), true),
            ],
        ),
        (
            "truncated-class",
            vec![
                meta(),
                entry(
                    "demo/T.class",
                    class_bytes("demo/T", &pad)[..9].to_vec(),
                    true,
                ),
                entry("demo/A.class", bad_magic.clone(), true),
            ],
        ),
    ];
    for (label, entries) in packs {
        let path = write(&dir, &format!("{label}.jar"), &jar(b"", &entries));
        let eager = NativeJar::from_path(&path).map(|_| ()).unwrap_err();
        let lazy = NativeJar::from_path_lazy(&path).map(|_| ()).unwrap_err();
        assert_eq!(format!("{lazy:?}"), format!("{eager:?}"), "{label}");
    }

    // A resource whose stored bytes no longer match its CRC-32 fails the whole jar at load,
    // before a later class's parse error, lazily or not: the read still inflates and checks
    // every entry.
    let entries = vec![
        meta(),
        entry("assets/x/blob.txt", vec![b'z'; 400], false),
        entry("demo/A.class", bad_magic, true),
    ];
    let mut bytes = jar(b"", &entries);
    let at = bytes.windows(8).position(|w| w == b"zzzzzzzz").unwrap();
    bytes[at] = b'y';
    let path = write(&dir, "crc.jar", &bytes);
    let eager = NativeJar::from_path(&path).map(|_| ()).unwrap_err();
    let lazy = NativeJar::from_path_lazy(&path).map(|_| ()).unwrap_err();
    assert!(matches!(eager, NativeError::Zip(_)), "{eager:?}");
    assert_eq!(format!("{lazy:?}"), format!("{eager:?}"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Set the central directory's `compressed_size` of entry `name` in the jar `bytes` to `size`.
/// The local header keeps the true size; zip's reader takes the central directory's.
fn overstate_stored_size(bytes: &mut [u8], name: &str, size: u32) {
    let mut at = 0;
    while let Some(found) = bytes[at..].windows(4).position(|w| w == b"PK\x01\x02") {
        let record = at + found;
        let name_len = u16::from_le_bytes([bytes[record + 28], bytes[record + 29]]) as usize;
        if &bytes[record + 46..record + 46 + name_len] == name.as_bytes() {
            bytes[record + 20..record + 24].copy_from_slice(&size.to_le_bytes());
            return;
        }
        at = record + 4;
    }
    panic!("no central directory record for {name}");
}

/// A central directory may overstate a deflated entry's stored size, even past the end of the
/// file: zip's read stops at the end of the deflate stream and the jar is valid. Such an entry
/// must not be kept as a slice that cannot be read back (it used to be, then panicked in a
/// debug build and was refused in a release one); it stays in memory, and reads exactly.
#[test]
fn an_entry_whose_stored_size_runs_past_the_file_stays_in_memory() {
    let dir = scratch("past-eof");
    let pad = "overstated-".repeat(100);
    let entries = vec![
        entry(
            "assets/x/first.json",
            format!("{{\"a\":\"{pad}\"}}").into_bytes(),
            true,
        ),
        entry(
            "assets/x/middle.json",
            format!("{{\"b\":\"{pad}\"}}").into_bytes(),
            true,
        ),
        entry(
            "assets/x/last.json",
            format!("{{\"c\":\"{pad}\"}}").into_bytes(),
            true,
        ),
    ];
    let mut bytes = jar(b"", &entries);
    let file_len = bytes.len() as u32;
    // The last entry's data runs far past the end of the file; the middle one's into the next
    // entry's local header, still inside the file.
    overstate_stored_size(&mut bytes, "assets/x/last.json", file_len + 4096);
    let (_, middle) = data_range(&bytes, "assets/x/middle.json");
    overstate_stored_size(&mut bytes, "assets/x/middle.json", middle as u32 + 16);
    let path = write(&dir, "overstated.jar", &bytes);

    let eager = NativeJar::from_path(&path).expect("zip reads the overstated jar");
    let lazy = NativeJar::from_path_lazy(&path).expect("and so does a lazy read");
    for e in &entries {
        assert_eq!(
            lazy.resource_bytes[e.name].as_slice(),
            e.bytes.as_slice(),
            "{}",
            e.name
        );
        assert_eq!(
            eager.resource_bytes[e.name].as_slice(),
            e.bytes.as_slice(),
            "{}",
            e.name
        );
    }
    assert!(
        !lazy.resource_bytes["assets/x/last.json"].is_disk_backed(),
        "a slice past the end of the file is never kept"
    );
    assert!(lazy.resource_bytes["assets/x/first.json"].is_disk_backed());
    assert_eq!(whole(&lazy), whole(&eager));

    // A nested copy read from its bytes is held to the same rule.
    let copy = write(&dir, "nested.jar", &bytes);
    let nested = NativeJar::from_bytes_on_disk(&bytes, &copy, None).unwrap();
    assert!(!nested.resource_bytes["assets/x/last.json"].is_disk_backed());
    // Identified by its bytes, as `from_bytes` identifies it.
    assert_eq!(
        whole(&nested),
        whole(&NativeJar::from_bytes(&bytes).unwrap())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `getResource` and a stream's existence check answer a marker: they must not read a
/// disk-backed payload of a linked jar back from its file (nor keep the copy).
#[test]
fn a_linked_resource_lookup_does_not_read_the_payload() {
    let dir = scratch("marker");
    let path = write(&dir, "linked.jar", &jar(b"", &mod_entries()));
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    let mut table = LinkedClassTable::default();
    table.link_jar("linked", &lazy).unwrap();
    let lang = "assets/lazydemo/lang/en_us.json";
    assert_eq!(
        table.resource_marker(lang),
        Some(format!("resource-bytes/{lang}").as_str())
    );
    let payload = table.resource_payload(lang).unwrap();
    assert!(payload.is_disk_backed());
    assert!(!payload.is_read_back(), "a marker lookup reads nothing");
    // A read does read it back.
    assert!(!payload.as_slice().is_empty());
    assert!(payload.is_read_back());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `javac` the `(path, source)` pairs and give each class file as `(entry name, bytes)`.
fn compile(tag: &str, sources: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    let dir = scratch(&format!("javac-{tag}"));
    let (src, out) = (dir.join("src"), dir.join("classes"));
    let mut paths = Vec::new();
    for (rel, body) in sources {
        let path = src.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        paths.push(path);
    }
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| std::path::PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let status = std::process::Command::new(javac)
        .args(["--release", "21", "-nowarn", "-d"])
        .arg(&out)
        .args(&paths)
        .status()
        .expect("javac runs");
    assert!(status.success(), "javac failed for {tag}");
    let mut classes = Vec::new();
    for (rel, _) in sources {
        let name = rel.trim_end_matches(".java");
        classes.push((
            format!("{name}.class"),
            std::fs::read(out.join(format!("{name}.class"))).unwrap(),
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    classes
}

/// A zip of `entries` (deflated), with a `fabric.mod.json` named `id`.
fn class_jar(id: &str, entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let meta = format!(r#"{{"schemaVersion":1,"id":"{id}","version":"1"}}"#);
    let mut all = vec![("fabric.mod.json".to_owned(), meta.into_bytes())];
    all.extend(entries.iter().cloned());
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in &all {
        zip.start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The reviewer's scenario for a refused read inside the model (lazyjars fix round, #2).
/// `demo/Holder`'s initialiser calls `lib/Helper`, a dormant class of a lazy linked jar that
/// was truncated after it was read. The first `Holder.getX()` revives `Helper` from the
/// truncated jar: the read is refused (a counted panic). That unwind skips the interpreter's
/// rollback of `Holder`'s initialisation, so before the fix the session's next `getX()`
/// silently answered `0`. Now the first call poisons the session and every later call is
/// refused, never answered.
#[test]
fn a_refused_read_inside_the_model_poisons_its_session() {
    use crate::runtime::hotspot_api::{Access, HostSession, Routes};
    let dir = scratch("poison");
    let pad = "helper-padding-".repeat(40);
    let classes = compile(
        "poison",
        &[
            (
                "demo/Holder.java",
                "package demo; public class Holder {\n\
                 static final int X = lib.Helper.value();\n\
                 public static int getX() { return X; }\n}",
            ),
            (
                "lib/Helper.java",
                &format!(
                    "package lib; public class Helper {{\n\
                     static final String PAD = \"{pad}\";\n\
                     public static int value() {{ return PAD.length() > 0 ? 42 : 7; }}\n}}"
                ),
            ),
        ],
    );
    let (holder, helper): (Vec<_>, Vec<_>) = classes
        .into_iter()
        .partition(|(n, _)| n.starts_with("demo/"));
    let holder_jar = write(&dir, "holder.jar", &class_jar("holder", &holder));
    let helper_bytes = class_jar("helper", &helper);
    let get_x = MethodRef {
        owner: "demo/Holder".into(),
        name: "getX".into(),
        descriptor: "()I".into(),
    };
    // One session over `holder.jar`, with `helper` linked from its own lazy jar and dormant.
    let session = |helper_path: &Path| {
        let helper = NativeJar::from_path_lazy(helper_path).unwrap();
        assert!(helper.classes["lib/Helper"].raw.is_disk_backed());
        let mut host = StdHost::new();
        host.link_jar("helper", &helper).unwrap();
        assert!(host.make_linked_classes_dormant() >= 1);
        let mut routes = Routes::default();
        let id = routes.bind(Access::Static, get_x.clone()).unwrap();
        let primary = NativeJar::from_path(&holder_jar).unwrap();
        (HostSession::new(primary, host, Arc::new(routes)), id)
    };

    // Unchanged, `getX()` revives `Helper` from disk and answers 42, twice.
    let intact = write(&dir, "helper-intact.jar", &helper_bytes);
    let (mut good, id) = session(&intact);
    assert_eq!(good.enter().call(id, None, &[]).unwrap(), Value::Int(42));
    assert_eq!(good.enter().call(id, None, &[]).unwrap(), Value::Int(42));
    assert!(good.poisoned().is_none());

    // Truncated after it was read.
    let truncated = write(&dir, "helper-truncated.jar", &helper_bytes);
    let (mut bad, id) = session(&truncated);
    std::fs::File::options()
        .write(true)
        .open(&truncated)
        .unwrap()
        .set_len(10)
        .unwrap();
    let before = jar_source_refusals();
    let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bad.enter().call(id, None, &[])
    }));
    assert!(
        !matches!(first, Ok(Ok(_))),
        "the first call is refused, not answered: {first:?}"
    );
    assert!(jar_source_refusals() > before, "and the refusal is counted");
    assert!(bad.poisoned().is_some(), "and the session is poisoned");
    for _ in 0..2 {
        let next = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bad.enter().call(id, None, &[])
        }));
        match next {
            Ok(Err(error)) => assert!(format!("{error:?}").contains("poisoned"), "{error:?}"),
            other => panic!("a poisoned session refuses every later call, got {other:?}"),
        }
    }
    assert!(bad.collection_point().is_err());
    assert!(
        bad.finish().is_err(),
        "a poisoned session gives no host back"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn linked_resources_deduplicated_preserve_markers_and_precedence() {
    let dir = scratch("dedup-res");
    let primary_path = write(
        &dir,
        "primary.jar",
        &jar(
            b"primary",
            &[
                entry(
                    "fabric.mod.json",
                    br#"{"schemaVersion":1,"id":"p","version":"1"}"#.to_vec(),
                    true,
                ),
                entry("shared.txt", b"from-primary".to_vec(), true),
                entry("primary_only.txt", b"p".to_vec(), true),
            ],
        ),
    );
    let first_path = write(
        &dir,
        "first.jar",
        &jar(
            b"first",
            &[
                entry("shared.txt", b"from-first".to_vec(), true),
                entry("linked_shared.txt", b"first-wins".to_vec(), true),
                entry("module-info.class", Vec::new(), true),
            ],
        ),
    );
    let second_path = write(
        &dir,
        "second.jar",
        &jar(
            b"second",
            &[
                entry("linked_shared.txt", b"second-loses".to_vec(), true),
                entry("second_only.txt", b"s2".to_vec(), true),
            ],
        ),
    );
    let primary = NativeJar::from_path_lazy(&primary_path).unwrap();
    let first = NativeJar::from_path_lazy(&first_path).unwrap();
    let second = NativeJar::from_path_lazy(&second_path).unwrap();

    let mut host = primary.seed_host(StdHost::default());
    host.link_jar("first", &first).unwrap();
    host.link_jar("second", &second).unwrap();

    // Exact jar-resource markers are preserved without duplicating into host.resources.
    assert_eq!(host.resource("shared.txt"), Some("jar-resource/shared.txt"));
    assert_eq!(
        host.resource("linked_shared.txt"),
        Some("jar-resource/linked_shared.txt")
    );
    assert_eq!(
        host.resource("second_only.txt"),
        Some("jar-resource/second_only.txt")
    );
    assert!(
        !host.resources.contains_key("linked_shared.txt"),
        "linked resources should live once in linked_classes"
    );
    assert!(
        !host.resource_bytes.contains_key("second_only.txt"),
        "linked resource bytes should live once in linked_classes"
    );
    // Precedence: primary beats first, first beats second.
    assert_eq!(
        host.linked_classes
            .resource_payload("linked_shared.txt")
            .unwrap()
            .as_slice(),
        b"first-wins"
    );
    assert_eq!(
        host.linked_classes
            .resource_payload("second_only.txt")
            .unwrap()
            .as_slice(),
        b"s2"
    );
    assert_eq!(host.jar_module_descriptor(), Some(true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rehome_after_resolve_preserves_dormant_classes_and_resources() {
    let dir = scratch("rehome");
    let root_path = write(&dir, "root.jar", &jar(b"root", &mod_entries()));
    let dep_entries = vec![
        entry(
            "fabric.mod.json",
            br#"{"schemaVersion":1,"id":"lazydemo_dep","version":"1.0"}"#.to_vec(),
            true,
        ),
        entry(
            "dep/Helper.class",
            class_bytes("dep/Helper", &"x".repeat(4096)),
            true,
        ),
        entry(
            "assets/lazydemo_dep/lang/en_us.json",
            br#"{"key":"value"}"#.to_vec(),
            true,
        ),
    ];
    let dep_path = write(&dir, "dep.jar", &jar(b"dep", &dep_entries));
    let (mut root, mut host) = std::thread::spawn(move || {
        let mut root = NativeJar::from_path_lazy(&root_path).unwrap();
        let dep = NativeJar::from_path_lazy(&dep_path).unwrap();
        let mut host = root.seed_host(StdHost::default());
        host.link_jar("dep", &dep).unwrap();
        host.make_linked_classes_dormant();
        root.make_classes_dormant();
        (root, host)
    })
    .join()
    .unwrap();

    let lang = "assets/lazydemo_dep/lang/en_us.json";
    let expected_root_classes: Vec<_> = root.classes.keys().map(|k| k.to_string()).collect();
    let expected_linked_classes: Vec<_> = host
        .linked_classes
        .class_names()
        .map(str::to_owned)
        .collect();
    let expected_marker = host.resource(lang).map(str::to_owned);
    let expected_payload = host
        .linked_classes
        .resource_payload(lang)
        .unwrap()
        .as_slice()
        .to_vec();

    rehome_after_resolve(&mut root, &mut host);

    // Disk-backed dormant classes and standard-marker resources moved into compact tables.
    assert!(host.linked_classes.classes.is_empty());
    assert!(host.linked_classes.compact_classes.is_some());
    assert!(host.linked_classes.resources.is_empty());
    assert!(host.linked_classes.compact_resources.is_some());

    let after_root_classes: Vec<_> = root.classes.keys().map(|k| k.to_string()).collect();
    let after_linked_classes: Vec<_> = host
        .linked_classes
        .class_names()
        .map(str::to_owned)
        .collect();
    assert_eq!(after_root_classes, expected_root_classes);
    assert_eq!(after_linked_classes, expected_linked_classes);
    assert_eq!(
        host.linked_classes.class_count(),
        expected_linked_classes.len()
    );
    assert_eq!(host.resource(lang), expected_marker.as_deref());
    assert_eq!(
        host.linked_classes
            .resource_payload(lang)
            .unwrap()
            .as_slice(),
        expected_payload.as_slice()
    );
    // Reviving a dormant linked class still parses identically from its rehomed JarSource,
    // and `slot()` metadata helpers (`header`, `has_annotation`) work after compact rehome.
    for name in &after_linked_classes {
        let slot = host.linked_classes.slot(name).unwrap();
        assert_eq!(slot.header().super_name, "java/lang/Object");
        assert!(!slot.has_annotation("Lorg/spongepowered/asm/mixin/Mixin;"));
        let cf = host.linked_classes.get(name).unwrap();
        assert_eq!(cf.name, *name);
    }

    // Second rehome is idempotent over already-compacted tables.
    rehome_after_resolve(&mut root, &mut host);
    assert!(host.linked_classes.classes.is_empty());
    assert!(host.linked_classes.compact_classes.is_some());
    assert_eq!(
        host.linked_classes.class_count(),
        expected_linked_classes.len()
    );
    assert_eq!(host.resource(lang), expected_marker.as_deref());
    assert_eq!(
        host.linked_classes
            .resource_payload(lang)
            .unwrap()
            .as_slice(),
        expected_payload.as_slice()
    );
    for name in &after_linked_classes {
        let cf = host.linked_classes.get(name).unwrap();
        assert_eq!(cf.name, *name);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compact_linked_rehome_refuses_tampered_jar_and_preserves_first_wins() {
    let dir = scratch("rehome_tamper");
    let root_path = write(&dir, "root.jar", &jar(b"root", &mod_entries()));
    let dep_path = write(
        &dir,
        "dep.jar",
        &jar(
            b"dep",
            &[
                entry(
                    "dep/Helper.class",
                    class_bytes("dep/Helper", &"a".repeat(4096)),
                    true,
                ),
                entry(
                    "assets/dep/data.txt",
                    "original-payload-".repeat(256).into_bytes(),
                    true,
                ),
                entry("assets/dep/tiny.txt", b"tiny".to_vec(), true),
            ],
        ),
    );
    let dep2_path = write(
        &dir,
        "dep2.jar",
        &jar(
            b"dep2",
            &[entry(
                "dep/Helper.class",
                class_bytes("dep/Helper", &"b".repeat(4096)),
                true,
            )],
        ),
    );

    let mut root = NativeJar::from_path_lazy(&root_path).unwrap();
    let dep = NativeJar::from_path_lazy(&dep_path).unwrap();
    let dep2 = NativeJar::from_path_lazy(&dep2_path).unwrap();
    let mut host = root.seed_host(StdHost::default());
    host.link_jar("dep", &dep).unwrap();
    host.make_linked_classes_dormant();
    root.make_classes_dormant();
    rehome_after_resolve(&mut root, &mut host);

    // Linking a later jar with a colliding class name must preserve first-wins precedence
    // against the compact table.
    let added = host.link_jar("dep2", &dep2).unwrap();
    assert_eq!(added, 0);
    assert_eq!(host.linked_classes.class_count(), 1);
    assert!(host.linked_classes.resources.is_empty());
    assert!(host.linked_classes.compact_resources.is_some());
    assert_eq!(
        host.linked_classes
            .resource_payload("assets/dep/tiny.txt")
            .unwrap()
            .as_slice(),
        b"tiny"
    );

    // Rewriting `dep.jar` on disk after compact rehome must still be refused on revival.
    std::fs::write(
        &dep_path,
        jar(
            b"tampered",
            &[entry(
                "dep/Helper.class",
                class_bytes("dep/Helper", &"z".repeat(4096)),
                true,
            )],
        ),
    )
    .unwrap();
    let (revived, _) = refused(|| {
        host.linked_classes
            .get("dep/Helper")
            .unwrap()
            .name
            .as_bytes()
            .to_vec()
    });
    assert!(
        revived.is_err(),
        "tampered jar must be refused on compact class revival"
    );
    let (res_read, _) = refused(|| {
        host.linked_classes
            .resource_payload("assets/dep/data.txt")
            .unwrap()
            .as_slice()
            .to_vec()
    });
    assert!(
        res_read.is_err(),
        "tampered jar must be refused on compact resource read"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compact_data_layers_survive_double_rehome_and_refuse_tampered_jar() {
    let dir = scratch("rehome_data_layers");
    let root_path = write(&dir, "root.jar", &jar(b"root", &mod_entries()));
    let big_recipe = format!(
        "{{\"type\":\"minecraft:crafting_shapeless\",\"pad\":\"{}\"}}",
        "x".repeat(512)
    );
    let tiny_tag = b"{\"values\":[\"minecraft:stone\"]}".to_vec();
    let fabric_json = br#"{"schemaVersion":1,"id":"datapack_mod","version":"1.0.0"}"#.to_vec();
    let dep_path = write(
        &dir,
        "dep.jar",
        &jar(
            b"dep",
            &[
                entry("fabric.mod.json", fabric_json, true),
                entry(
                    "data/datapack_mod/recipe/big.json",
                    big_recipe.as_bytes().to_vec(),
                    true,
                ),
                entry(
                    "data/datapack_mod/tags/item/small.json",
                    tiny_tag.clone(),
                    true,
                ),
            ],
        ),
    );

    let mut root = NativeJar::from_path_lazy(&root_path).unwrap();
    let dep = NativeJar::from_path_lazy(&dep_path).unwrap();
    let mut host = root.seed_host(StdHost::default());
    host.link_jar("dep", &dep).unwrap();
    let count_before = host.linked_classes.data_layer_entry_count();
    assert_eq!(host.linked_classes.data_layers().len(), 1);
    assert!(!host.linked_classes.data_layers()[0].resources.is_compact());

    host.make_linked_classes_dormant();
    root.make_classes_dormant();
    rehome_after_resolve(&mut root, &mut host);

    assert_eq!(host.linked_classes.data_layer_entry_count(), count_before);
    assert!(host.linked_classes.data_layers()[0].resources.is_compact());

    // Second rehome over already-compacted data layers must stay compact and lossless.
    rehome_after_resolve(&mut root, &mut host);
    assert_eq!(host.linked_classes.data_layer_entry_count(), count_before);
    assert!(host.linked_classes.data_layers()[0].resources.is_compact());

    let layers = host.ordered_data_layers();
    let (_, dep_layer) = layers
        .iter()
        .find(|(id, _)| *id == "datapack_mod")
        .copied()
        .expect("datapack_mod layer present");
    assert_eq!(
        dep_layer
            .get("data/datapack_mod/recipe/big.json")
            .unwrap()
            .as_slice(),
        big_recipe.as_bytes()
    );
    assert_eq!(
        dep_layer
            .get("data/datapack_mod/tags/item/small.json")
            .unwrap()
            .as_slice(),
        tiny_tag.as_slice()
    );

    let mut visited = Vec::new();
    dep_layer.visit_filtered(
        |path| Some(path.to_owned()),
        |path, bytes| visited.push((path, bytes.to_vec())),
    );
    assert_eq!(
        visited,
        vec![
            (
                "data/datapack_mod/recipe/big.json".to_owned(),
                big_recipe.as_bytes().to_vec(),
            ),
            (
                "data/datapack_mod/tags/item/small.json".to_owned(),
                tiny_tag,
            ),
        ]
    );

    // Rewriting `dep.jar` on disk after compacting data_layers must still be refused on read.
    std::fs::write(
        &dep_path,
        jar(
            b"tampered",
            &[entry(
                "data/datapack_mod/recipe/big.json",
                b"{\"tampered\":true}".to_vec(),
                true,
            )],
        ),
    )
    .unwrap();
    let (data_read, _) = refused(|| {
        let layers = host.ordered_data_layers();
        let (_, dep_layer) = layers
            .iter()
            .find(|(id, _)| *id == "datapack_mod")
            .copied()
            .unwrap();
        dep_layer
            .get("data/datapack_mod/recipe/big.json")
            .unwrap()
            .as_slice()
            .to_vec()
    });
    assert!(
        data_read.is_err(),
        "tampered jar must be refused on compact data layer read"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
