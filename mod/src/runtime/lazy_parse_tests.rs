//! lazyparse: a jar read with its bytes on disk keeps each class's summary and bytes instead
//! of its parse. These tests check that the summary is exactly what the parse gives, that a
//! class is parsed again on demand (once, shared with the linked table it was linked into),
//! and that a re-parse of a jar changed on disk is refused and counted, never answered.

use super::*;
use std::io::Write;
use zip::write::SimpleFileOptions;

/// A scratch directory unique to one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "horizon-native-java-lazyparse-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One class to build: its name, superclass, interfaces, access flags, class annotations
/// (runtime-visible and -invisible, by descriptor) and a pool entry that pads it (so it is
/// large, compresses and is kept on disk).
struct Spec {
    name: &'static str,
    super_name: &'static str,
    interfaces: &'static [&'static str],
    access: u16,
    visible: &'static [&'static str],
    invisible: &'static [&'static str],
    padding: String,
    /// Cut the class file short by its last byte, so it does not parse.
    truncated: bool,
}

fn spec(name: &'static str) -> Spec {
    Spec {
        name,
        super_name: "java/lang/Object",
        interfaces: &[],
        access: 0x0021,
        visible: &[],
        invisible: &[],
        padding: format!("lazyparse {name} ").repeat(30),
        truncated: false,
    }
}

/// The class file `spec` describes: no fields or methods, its annotations as class
/// attributes.
fn class_bytes(spec: &Spec) -> Vec<u8> {
    struct Pool(Vec<u8>, u16);
    impl Pool {
        fn utf8(&mut self, text: &str) -> u16 {
            self.0.push(1);
            self.0.extend_from_slice(&(text.len() as u16).to_be_bytes());
            self.0.extend_from_slice(text.as_bytes());
            self.1 += 1;
            self.1
        }
        fn class(&mut self, name: &str) -> u16 {
            let utf8 = self.utf8(name);
            self.0.push(7);
            self.0.extend_from_slice(&utf8.to_be_bytes());
            self.1 += 1;
            self.1
        }
    }
    let mut pool = Pool(Vec::new(), 0);
    let this = pool.class(spec.name);
    let super_class = pool.class(spec.super_name);
    let interfaces: Vec<u16> = spec.interfaces.iter().map(|i| pool.class(i)).collect();
    pool.utf8(&spec.padding);
    let mut attributes = Vec::new();
    for (kind, descriptors) in [
        ("RuntimeVisibleAnnotations", spec.visible),
        ("RuntimeInvisibleAnnotations", spec.invisible),
    ] {
        if descriptors.is_empty() {
            continue;
        }
        let name = pool.utf8(kind);
        let types: Vec<u16> = descriptors.iter().map(|d| pool.utf8(d)).collect();
        let mut body = (types.len() as u16).to_be_bytes().to_vec();
        for ty in types {
            body.extend_from_slice(&ty.to_be_bytes());
            body.extend_from_slice(&0u16.to_be_bytes());
        }
        attributes.push((name, body));
    }
    let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 52];
    out.extend_from_slice(&(pool.1 + 1).to_be_bytes());
    out.extend_from_slice(&pool.0);
    out.extend_from_slice(&spec.access.to_be_bytes());
    out.extend_from_slice(&this.to_be_bytes());
    out.extend_from_slice(&super_class.to_be_bytes());
    out.extend_from_slice(&(interfaces.len() as u16).to_be_bytes());
    for i in interfaces {
        out.extend_from_slice(&i.to_be_bytes());
    }
    out.extend_from_slice(&[0, 0, 0, 0]); // fields, methods
    out.extend_from_slice(&(attributes.len() as u16).to_be_bytes());
    for (name, body) in attributes {
        out.extend_from_slice(&name.to_be_bytes());
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
    }
    if spec.truncated {
        out.pop();
    }
    out
}

/// A Fabric jar of `classes`, each deflated or stored as given.
fn jar(classes: &[(&Spec, bool)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"{"schemaVersion":1,"id":"lazyparse","version":"1.0.0"}"#)
        .unwrap();
    for (spec, deflated) in classes {
        let method = if *deflated {
            zip::CompressionMethod::Deflated
        } else {
            zip::CompressionMethod::Stored
        };
        zip.start_file(
            format!("{}.class", spec.name),
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(&class_bytes(spec)).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const MIXIN: &str = MIXIN_ANNOTATION_DESCRIPTOR;

/// Every shape the summary has to answer for: a plain class, a stored one, a tiny one (kept
/// in memory, still dropped), an interface with superinterfaces, classes with visible and
/// invisible annotations, and `@Mixin` classes either way (kept parsed).
fn specs() -> Vec<(Spec, bool)> {
    vec![
        (spec("demo/Plain"), true),
        (spec("demo/Stored"), false),
        (
            Spec {
                padding: "t".into(),
                ..spec("demo/Tiny")
            },
            true,
        ),
        (
            Spec {
                access: 0x0601,
                interfaces: &["demo/Api", "java/lang/Runnable"],
                ..spec("demo/Iface")
            },
            true,
        ),
        (
            Spec {
                super_name: "demo/Plain",
                interfaces: &["demo/Iface"],
                visible: &["Ldemo/Visible;", "Lkotlin/Metadata;"],
                invisible: &["Ldemo/Hidden;"],
                ..spec("demo/Annotated")
            },
            true,
        ),
        (
            Spec {
                invisible: &[MIXIN],
                ..spec("demo/mixin/InvisibleMixin")
            },
            true,
        ),
        (
            Spec {
                visible: &["Ldemo/Visible;", MIXIN],
                ..spec("demo/mixin/VisibleMixin")
            },
            false,
        ),
    ]
}

fn write(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The equivalence test: every summary and header is what the full parse gives, every
/// annotation answers the same, and every dropped class parsed again is the eager class.
#[test]
fn a_summary_answers_what_the_full_parse_answers() {
    let dir = scratch("equivalence");
    let specs = specs();
    let refs: Vec<(&Spec, bool)> = specs.iter().map(|(s, d)| (s, *d)).collect();
    let path = write(&dir, "pack.jar", &jar(&refs));
    let check = lazy_parse_equivalence(&path).unwrap();
    assert_eq!(
        check,
        LazyParseCheck {
            classes: 7,
            dropped: 5,
            kept_parsed: 2,
            error: None,
        }
    );

    // The Mixin scans walk exactly the `@Mixin` classes, visible or invisible, and parse
    // nothing else.
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    let mixins: Vec<_> = lazy
        .classes
        .annotated(MIXIN)
        .map(|class| class.name.clone())
        .collect();
    assert_eq!(
        mixins,
        ["demo/mixin/InvisibleMixin", "demo/mixin/VisibleMixin"]
    );
    let parsed: Vec<_> = lazy
        .classes
        .slots()
        .filter(|(_, slot)| slot.peek().is_some())
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(parsed, mixins, "only the kept `@Mixin` classes are parsed");

    // A jar that does not read gives the eager read's first error.
    let bad = write(
        &dir,
        "bad.jar",
        &jar(&[
            (&spec("demo/A"), true),
            (
                &Spec {
                    truncated: true,
                    ..spec("demo/B")
                },
                true,
            ),
        ]),
    );
    let check = lazy_parse_equivalence(&bad).unwrap();
    assert!(check.error.is_some(), "{check:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dropped class is parsed again the first time something needs all of it, once, and the
/// parse is shared with the linked table the jar was linked into. Header, annotation and
/// link reads never parse it. A dormant table's read is a revival; the jar's own parse can
/// be dropped again and comes back the same.
#[test]
fn a_dropped_class_is_parsed_again_on_demand_and_shared() {
    let dir = scratch("on-demand");
    let specs = specs();
    let refs: Vec<(&Spec, bool)> = specs.iter().map(|(s, d)| (s, *d)).collect();
    let path = write(&dir, "pack.jar", &jar(&refs));
    let eager = NativeJar::from_path(&path).unwrap();
    let mut lazy = NativeJar::from_path_lazy(&path).unwrap();
    let slot = |jar: &NativeJar, name: &str| jar.classes.slot(name).unwrap().clone();

    let annotated = slot(&lazy, "demo/Annotated");
    assert!(annotated.peek().is_none());
    assert_eq!(annotated.header().super_name, "demo/Plain");
    assert_eq!(annotated.header().interfaces, ["demo/Iface"]);
    assert!(annotated.has_annotation("Ldemo/Visible;"));
    // The parser keeps an invisible annotation only when it is `@Mixin`, so the summary,
    // like the full parse, does not answer for `Hidden`.
    assert!(!annotated.has_annotation("Ldemo/Hidden;"));
    assert!(!annotated.has_annotation(MIXIN));
    assert_eq!(
        slot(&lazy, "demo/Iface").header().access_flags,
        Some(0x0601)
    );
    assert!(lazy.contains_class("demo/Annotated"));
    let mut table = LinkedClassTable::default();
    table.link_jar("pack", &lazy).unwrap();
    assert!(
        annotated.peek().is_none(),
        "reads and linking parse nothing"
    );

    // The table's read parses the class once, for the jar too.
    let before = jar_class_reparses();
    let from_table = table.get("demo/Annotated").unwrap();
    assert!(jar_class_reparses() > before);
    assert_eq!(
        format!("{from_table:?}"),
        format!("{:?}", eager.classes["demo/Annotated"])
    );
    assert!(
        annotated.peek().is_some(),
        "the jar shares the table's parse"
    );
    assert!(std::ptr::eq(
        lazy.classes.get("demo/Annotated").unwrap(),
        from_table
    ));

    // Dormant again: the table's next read is a revival, and gives the same class.
    let revivals = linked_class_revivals();
    assert_eq!(table.make_dormant(), 7);
    let revived = table.get("demo/Annotated").unwrap();
    assert!(linked_class_revivals() > revivals);
    assert_eq!(
        format!("{revived:?}"),
        format!("{:?}", eager.classes["demo/Annotated"])
    );

    // The jar's own parses go too, and come back the same.
    assert!(lazy.make_classes_dormant() >= 1);
    let again = slot(&lazy, "demo/Annotated");
    assert!(again.peek().is_none());
    for (name, class) in eager.classes.iter() {
        assert_eq!(
            format!("{:?}", lazy.classes.get(name).unwrap()),
            format!("{class:?}"),
            "{name}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dropped class whose jar changed on disk is refused when it is parsed again: counted,
/// a jar-source refusal panic, and never parsed from the new bytes, however often asked.
#[test]
fn a_reparse_of_a_jar_changed_on_disk_is_refused_and_counted() {
    let dir = scratch("changed");
    let specs = specs();
    let refs: Vec<(&Spec, bool)> = specs.iter().map(|(s, d)| (s, *d)).collect();
    let path = write(&dir, "pack.jar", &jar(&refs));
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    let plain = lazy.classes.slot("demo/Plain").unwrap().clone();
    assert!(plain.peek().is_none());

    // The same jar with other padding: the same names, other bytes.
    let changed: Vec<(Spec, bool)> = specs
        .into_iter()
        .map(|(s, d)| {
            (
                Spec {
                    padding: s.padding.replace("lazyparse", "LAZYPARSE"),
                    ..s
                },
                d,
            )
        })
        .collect();
    let refs: Vec<(&Spec, bool)> = changed.iter().map(|(s, d)| (s, *d)).collect();
    std::fs::write(&path, jar(&refs)).unwrap();

    for _ in 0..2 {
        let refusals = jar_source_refusals();
        let counted = std::sync::atomic::AtomicUsize::new(0);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            plain
                .get_counting(std::panic::Location::caller(), || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                })
                .name
                .clone()
        }));
        // A refused re-parse is no re-parse: the caller's count (a linked table's revivals)
        // does not move.
        assert_eq!(counted.load(std::sync::atomic::Ordering::Relaxed), 0);
        let payload = caught.expect_err("a changed jar is never parsed again");
        assert!(is_jar_source_refusal(&*payload));
        assert!(jar_source_refusals() > refusals, "the refusal is counted");
        assert!(
            plain.peek().is_none(),
            "nothing was parsed from the new bytes"
        );
    }
    // Summaries were taken at load, so they still answer what the jar held then.
    assert_eq!(plain.header().super_name, "java/lang/Object");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Threads that race to read the same dropped class parse it once between them, all get that
/// one parse, and the caller's count (a linked table's revivals) moves by one.
#[test]
fn racing_reads_of_a_dropped_class_parse_and_count_it_once() {
    let dir = scratch("racing");
    let specs = specs();
    let refs: Vec<(&Spec, bool)> = specs.iter().map(|(s, d)| (s, *d)).collect();
    let path = write(&dir, "pack.jar", &jar(&refs));
    let lazy = NativeJar::from_path_lazy(&path).unwrap();
    let plain = lazy.classes.slot("demo/Plain").unwrap().clone();
    assert!(plain.peek().is_none());
    let counted = std::sync::atomic::AtomicUsize::new(0);
    let barrier = std::sync::Barrier::new(8);
    let parses: Vec<usize> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    let class = plain.get_counting(std::panic::Location::caller(), || {
                        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    });
                    std::ptr::from_ref(class) as usize
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(parses.windows(2).all(|w| w[0] == w[1]), "one shared parse");
    assert_eq!(counted.load(std::sync::atomic::Ordering::Relaxed), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
