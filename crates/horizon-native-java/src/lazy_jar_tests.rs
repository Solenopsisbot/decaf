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
    assert!(NativeJar::from_bytes_on_disk(&bytes, &wrong).is_err());
    let longer = write(&dir, "longer.jar", &[&bytes[..], b"!"].concat());
    assert!(NativeJar::from_bytes_on_disk(&bytes, &longer).is_err());

    // Identified by its bytes exactly as `from_bytes` identifies it.
    let copy = write(&dir, "nested.jar", &bytes);
    let lazy = NativeJar::from_bytes_on_disk(&bytes, &copy).unwrap();
    assert_eq!(lazy.source_hash, eager.source_hash);
    assert_eq!(lazy.source_path, None);
    assert_eq!(disk_backed(&lazy), 6);
    assert_eq!(whole(&lazy), whole(&eager));

    // The launcher deletes the copies' directory when its plan drops. Every jar still alive
    // then reads its entries from the handle it holds (Unix).
    #[cfg(unix)]
    {
        let lazy = NativeJar::from_bytes_on_disk(&bytes, &copy).unwrap();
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
