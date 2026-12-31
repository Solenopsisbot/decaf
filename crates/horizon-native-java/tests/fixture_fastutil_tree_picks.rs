//! A fastutil RB or AVL tree in natural order answers its first and last key.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const PROBE: &str = include_str!("fixtures/fastutil_tree_picks/demo/Probe.java");
const JAVA25: &str = include_str!("fixtures/fastutil_tree_picks/java25.txt");
const COUNTED: &str = include_str!("fixtures/fastutil_tree_picks/counted.txt");

macro_rules! stub {
    ($path:literal, $file:literal) => {
        (
            concat!("it/unimi/dsi/fastutil/", $path, ".java"),
            include_str!(concat!(
                "fixtures/fastutil_tree_picks/platform/",
                $file,
                ".java"
            )),
        )
    };
}

const STUBS: [(&str, &str); 23] = [
    stub!("bytes/Byte2IntRBTreeMap", "Byte2IntRBTreeMap"),
    stub!("bytes/ByteRBTreeSet", "ByteRBTreeSet"),
    stub!("chars/Char2IntAVLTreeMap", "Char2IntAVLTreeMap"),
    stub!("chars/CharRBTreeSet", "CharRBTreeSet"),
    stub!("doubles/Double2IntAVLTreeMap", "Double2IntAVLTreeMap"),
    stub!("doubles/DoubleRBTreeSet", "DoubleRBTreeSet"),
    stub!("floats/Float2IntRBTreeMap", "Float2IntRBTreeMap"),
    stub!("floats/FloatAVLTreeSet", "FloatAVLTreeSet"),
    stub!("ints/Int2IntRBTreeMap", "Int2IntRBTreeMap"),
    stub!("ints/Int2ObjectRBTreeMap", "Int2ObjectRBTreeMap"),
    stub!("ints/IntAVLTreeSet", "IntAVLTreeSet"),
    stub!("ints/IntRBTreeSet", "IntRBTreeSet"),
    stub!("ints/IntSortedSet", "IntSortedSet"),
    stub!("longs/Long2IntAVLTreeMap", "Long2IntAVLTreeMap"),
    stub!("longs/LongRBTreeSet", "LongRBTreeSet"),
    stub!(
        "objects/Object2BooleanAVLTreeMap",
        "Object2BooleanAVLTreeMap"
    ),
    stub!("objects/Object2IntRBTreeMap", "Object2IntRBTreeMap"),
    stub!("objects/Object2ObjectAVLTreeMap", "Object2ObjectAVLTreeMap"),
    stub!(
        "objects/Object2ReferenceRBTreeMap",
        "Object2ReferenceRBTreeMap"
    ),
    stub!("objects/ObjectAVLTreeSet", "ObjectAVLTreeSet"),
    stub!("objects/ObjectRBTreeSet", "ObjectRBTreeSet"),
    stub!("shorts/Short2IntRBTreeMap", "Short2IntRBTreeMap"),
    stub!("shorts/ShortAVLTreeSet", "ShortAVLTreeSet"),
];

/// Reads of a set nothing was added to: the host holds no list for it.
const REFUSED: [&str; 3] = ["emptySet", "freshEquals", "freshText"];

/// A row named in `counted.txt` is counted and one in `REFUSED` fails; every
/// other one answers as Java does with no count.
fn check(fixture: &javac_fixture::Fixture) {
    let mut failures = Vec::new();
    for (name, expected) in JAVA25.lines().map(|line| line.split_once('=').unwrap()) {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let answer = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            name,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        if REFUSED.contains(&name) {
            if answer.is_ok() {
                failures.push(format!("{name}: not refused, answered {answer:?}"));
            }
        } else if COUNTED.lines().any(|counted| counted == name) {
            if calls.is_empty() {
                failures.push(format!("{name}: not counted, answered {answer:?}"));
            }
        } else if !matches!(&answer, Ok(Value::Ref(Some(text))) if text == expected)
            || !calls.is_empty()
        {
            failures.push(format!(
                "{name}: {answer:?}, expected {expected}; {calls:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_natural_fastutil_tree_answers_its_first_and_last_key() {
    let mut sources = vec![("demo/Probe.java", PROBE)];
    sources.extend(STUBS);
    let fixture = javac_fixture::Fixture::build("fastutil-tree-picks", &sources);
    check(&fixture);
}

#[test]
#[ignore = "requires the real fastutil 8.5.18 jar in FASTUTIL_JAR"]
fn a_real_natural_fastutil_tree_answers_its_first_and_last_key() {
    let fixture = javac_fixture::Fixture::build_with_classpath(
        "fastutil-tree-picks-real",
        &[("demo/Probe.java", PROBE)],
        javac_fixture::required_real_jar(&["FASTUTIL_JAR"]),
    );
    check(&fixture);
}
