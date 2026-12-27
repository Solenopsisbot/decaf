//! Regression guard: heap a pack keeps per additional jar.
//!
//! A giant modpack loads hundreds of jars into one host, so what each extra
//! jar keeps alive after loading is what decides whether the pack fits on
//! low-end hardware (`docs/pack-memory.md`). This test loads a fixed synthetic
//! jar `SLOTS` times into one shared host, the way the pack harness
//! (`tools/pack-memory-slope`) does (the first seeds the host, the rest
//! `link_jar`), counts live heap bytes with a counting global allocator, and
//! bounds the bytes retained per added jar between `WARM` and `SLOTS` jars.
//!
//! The jar is javac-compiled from generated sources (many methods, string
//! constants and descriptors) and carries `data/` and asset resources, so it
//! exercises the decoded constant pools, raw class bytes, method bytecode and
//! the resource tables that dominated the pack profile. Every copy has its own
//! mod id, as the pack harness's replicas do.
//!
//! This binary holds one test only: the allocator counts the whole process,
//! and a second test running on another thread would pollute the count.

use horizon_native_java::{NativeJar, StdHost};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use zip::write::SimpleFileOptions;

/// Net live bytes requested from the system allocator by this process.
struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let grown = unsafe { System.realloc(ptr, layout, new_size) };
        if !grown.is_null() {
            LIVE.fetch_add(
                new_size as isize - layout.size() as isize,
                Ordering::Relaxed,
            );
        }
        grown
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Jars loaded before the first reading, so one-time host state (seeding,
/// first-wins linked classes and resources) is outside the measured slope.
const WARM: usize = 4;
/// Jars loaded at the second reading.
const SLOTS: usize = 16;
/// Bytes one added jar may keep alive.
///
/// Measured on this fixture (debug build, deterministic across runs): 256,698
/// bytes per added jar on `3d378e6b8`, `main` before the pack-memory work,
/// and 119,616 after it. The bound leaves about 13% for allocator and
/// toolchain drift. Undoing even the smallest of the pack-memory steps fails
/// it: with method and field names back to owned strings it reads 146,328. So
/// does bringing back any per-jar copy of pools, strings, bytecode or resource
/// payloads.
const MAX_BYTES_PER_JAR: isize = 135_000;

/// Generated Java sources: `CLASSES` classes with `METHODS` methods each, every
/// method with its own string constant, descriptor and a little arithmetic.
fn sources() -> Vec<(String, String)> {
    const CLASSES: usize = 12;
    const METHODS: usize = 24;
    (0..CLASSES)
        .map(|class| {
            let mut body = String::new();
            for method in 0..METHODS {
                body.push_str(&format!(
                    "    public static String m{method}(int a, long b, String c) {{\n\
                     \x20       int x = a * {method} + (int) (b % 97);\n\
                     \x20       return \"guard/C{class}#m{method}:\" + c + x + C{next}.TAG;\n\
                     \x20   }}\n",
                    next = (class + 1) % CLASSES,
                ));
            }
            (
                format!("guard/C{class}.java"),
                format!(
                    "package guard;\npublic final class C{class} {{\n\
                     \x20   public static final String TAG = \"tag-{class}\";\n{body}}}\n"
                ),
            )
        })
        .collect()
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// Compile [`sources`] once; the `(entry, bytes)` class files in name order.
fn compiled_classes() -> Vec<(String, Vec<u8>)> {
    let root = std::env::temp_dir().join(format!(
        "horizon-native-java-pack-memory-guard-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let classes = root.join("classes");
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let mut command = Command::new(javac);
    command.args(["--release", "21", "-d"]).arg(&classes);
    for (path, source) in sources() {
        let file = root.join("src").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, source).unwrap();
        command.arg(file);
    }
    assert!(command.status().unwrap().success(), "javac failed");
    let mut files = Vec::new();
    files_under(&classes, &mut files);
    let out = files
        .iter()
        .map(|file| {
            let entry = file.strip_prefix(&classes).unwrap().to_string_lossy();
            (entry.replace('\\', "/"), std::fs::read(file).unwrap())
        })
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    out
}

/// One jar slot: the classes, a mod id of its own, and resources.
fn jar_bytes(slot: usize, classes: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        format!(r#"{{"schemaVersion":1,"id":"guard_{slot}","version":"1.0"}}"#).as_bytes(),
    )
    .unwrap();
    for (entry, bytes) in classes {
        zip.start_file(entry.as_str(), options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    for recipe in 0..24 {
        zip.start_file(format!("data/guard/recipe/r{recipe}.json"), options)
            .unwrap();
        let pattern = "#".repeat(64);
        zip.write_all(
            format!(
                r#"{{"type":"minecraft:crafting_shaped","pattern":["{pattern}"],"key":{{}},"result":{{"id":"guard:item_{recipe}"}}}}"#
            )
            .as_bytes(),
        )
        .unwrap();
    }
    for model in 0..24 {
        zip.start_file(format!("assets/guard/models/item/m{model}.json"), options)
            .unwrap();
        zip.write_all(
            format!(r#"{{"parent":"item/generated","textures":{{"layer0":"guard:item/m{model}"}},"pad":"{}"}}"#, "x".repeat(512))
                .as_bytes(),
        )
        .unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn live() -> isize {
    LIVE.load(Ordering::SeqCst)
}

#[test]
fn each_added_jar_keeps_a_bounded_amount_of_heap() {
    let classes = compiled_classes();
    let mut host = StdHost::new()
        .with_environment_type("SERVER")
        .with_game_version("26.3");
    let mut jars: Vec<NativeJar> = Vec::with_capacity(SLOTS);
    let mut warm = None;
    // Bytes the measured slots kept in their own jars versus in the host.
    let (mut in_jars, mut in_host) = (0, 0);
    for slot in 0..SLOTS {
        if slot == WARM {
            warm = Some(live());
        }
        let bytes = jar_bytes(slot, &classes);
        let before = live();
        let jar = NativeJar::from_bytes(&bytes).unwrap();
        let parsed = live();
        if slot == 0 {
            host = jar.try_seed_host(host).unwrap();
        } else {
            host.link_jar(format!("guard-{slot}.jar"), &jar).unwrap();
        }
        if slot >= WARM {
            in_jars += parsed - before;
            in_host += live() - parsed;
        }
        jars.push(jar);
        drop(bytes);
    }
    let measured = (SLOTS - WARM) as isize;
    let per_jar = (live() - warm.unwrap()) / measured;
    eprintln!(
        "pack memory guard: {per_jar} bytes retained per added jar ({} in the jar, {} in the \
         host; {} classes, {} jars)",
        in_jars / measured,
        in_host / measured,
        classes.len(),
        jars.len()
    );
    assert_eq!(jars.len(), SLOTS);
    assert_eq!(
        host.linked_classes().class_count(),
        classes.len(),
        "every copy links the same class names, first wins"
    );
    assert!(
        per_jar <= MAX_BYTES_PER_JAR,
        "each added jar keeps {per_jar} bytes; the bound is {MAX_BYTES_PER_JAR}"
    );
}
