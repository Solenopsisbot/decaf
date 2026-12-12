//! `String.chars()`/`codePoints()` as an `IntStream`, `Stream.iterator()` and
//! `Stream.toArray(IntFunction)` answer exactly what JDK 25 prints for the same
//! probe (`fixtures/string_chars_streams/java25.txt`), and the shapes the model
//! does not reproduce stay counted.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const ORACLE: &str = include_str!("fixtures/string_chars_streams/java25.txt");
const PROBE: &str = include_str!("fixtures/string_chars_streams/demo/Probe.java");

fn fixture() -> javac_fixture::Fixture {
    javac_fixture::Fixture::build("string-chars-streams", &[("demo/Probe.java", PROBE)])
}

/// What the probe's row `index` prints here, with the host calls it counted;
/// a run the runtime stopped (a counted value was used) prints why.
fn row_here(fixture: &javac_fixture::Fixture, index: i32) -> (String, Vec<(String, usize)>) {
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "one",
        "(I)Ljava/lang/String;",
        None,
        &[Value::Int(index)],
        &mut host,
    );
    let text = match answer {
        Ok(Value::Ref(Some(text))) => text,
        other => format!("<stopped: {other:?}>"),
    };
    (text, host.unknown_host_calls())
}

#[test]
fn every_row_matches_java25() {
    let fixture = fixture();
    let expected: Vec<&str> = ORACLE.lines().collect();
    let mut wrong = Vec::new();
    for (index, java) in expected.iter().enumerate() {
        let (here, counted) = row_here(&fixture, index as i32);
        let here = here.trim_end_matches('\n');
        if here != *java || !counted.is_empty() {
            wrong.push(format!(
                "{}\n  java:    {java}\n  here:    {here}\n  counted: {counted:?}",
                java.split('=').next().unwrap_or("")
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} rows differ from java25.txt:\n{}",
        wrong.len(),
        expected.len(),
        wrong.join("\n")
    );
}

#[test]
fn the_whole_probe_matches_java25_byte_for_byte() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let text = fixture.text_on(&mut host, "rows");
    assert_eq!(text, ORACLE);
    assert_eq!(
        host.unknown_host_calls(),
        Vec::<(String, usize)>::new(),
        "an answered row counted an unknown host call"
    );
}

/// Run probe method `method` and answer how it ended (the runtime stops a
/// run that uses a counted value) with the host calls it counted.
fn counted(fixture: &javac_fixture::Fixture, method: &str) -> (String, Vec<(String, usize)>) {
    let mut host = fixture.jar.seed_host(StdHost::new());
    let answer = fixture.jar.invoke_method(
        "demo/Probe",
        method,
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    let stopped = match answer {
        Err(error) => error.to_string(),
        Ok(value) => format!("answered {value:?}"),
    };
    (stopped, host.unknown_host_calls())
}

#[test]
fn the_shapes_not_modelled_stay_counted() {
    let fixture = fixture();
    for (method, call) in [
        // `Stream.concat`'s and a spliterator's pull is not modelled.
        (
            "countedConcatIterator",
            "java/util/stream/Stream#iterator()Ljava/util/Iterator;",
        ),
        // `PrimitiveIterator`s are other classes.
        (
            "countedPrimitiveIterator",
            "java/util/stream/IntStream#iterator()Ljava/util/PrimitiveIterator$OfInt;",
        ),
        // A parallel pipeline's iterator is not pulled here.
        (
            "countedParallelIterator",
            "java/util/stream/Stream#iterator()Ljava/util/Iterator;",
        ),
        (
            "countedSummaryStatistics",
            "java/util/stream/IntStream#summaryStatistics()Ljava/util/IntSummaryStatistics;",
        ),
        // `DoubleStream.max` is `Math.max`'s `NaN`/`-0.0` rules.
        (
            "countedDoubleMax",
            "java/util/stream/DoubleStream#max()Ljava/util/OptionalDouble;",
        ),
        // `StringBuilder.chars()` is `AbstractStringBuilder`'s own (late-binding).
        (
            "countedBuilderChars",
            "java/lang/StringBuilder#chars()Ljava/util/stream/IntStream;",
        ),
        // The JDK reads what the list holds after a structural change from
        // its internals.
        (
            "countedListChangedBetweenPulls",
            "java/util/Iterator#next()Ljava/lang/Object;",
        ),
    ] {
        let (stopped, calls) = counted(&fixture, method);
        assert!(
            calls.iter().any(|(counted, _)| counted == call),
            "{method} did not count {call}: {calls:?} ({stopped})"
        );
    }
}
