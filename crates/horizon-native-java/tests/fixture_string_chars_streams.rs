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
        // The JDK's `forEachRemaining` of an iterator that has not pulled yet
        // pushes the whole pipeline into the action in one go; of a stage-less
        // collection it runs the source's bulk loop (`modCount` checked once).
        (
            "countedForEachRemainingFresh",
            "java/util/Iterator#forEachRemaining(Ljava/util/function/Consumer;)V",
        ),
        (
            "countedForEachRemainingListChangedByAction",
            "java/util/Iterator#forEachRemaining(Ljava/util/function/Consumer;)V",
        ),
        (
            "countedForEachRemainingStageless",
            "java/util/Iterator#forEachRemaining(Ljava/util/function/Consumer;)V",
        ),
        // A `sorted` that threw keeps its elements in the JDK's sink.
        (
            "countedSortedRetryAfterThrow",
            "java/util/Iterator#hasNext()Z",
        ),
        // `sorted` does not pass `begin(size)` on: the generator's array is
        // checked when the sort ends, after the upstream lambdas ran.
        (
            "countedSortedToArrayWrongSize",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        (
            "countedSortedToArrayNull",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        // A stage that threw after the push buffered elements: the JDK's next
        // pull drops that partial buffer (or skips its first slot).
        (
            "countedIteratorStalePartialBuffer",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIteratorStalePartialBufferFirstPull",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIteratorStalePartialBufferMap",
            "java/util/Iterator#hasNext()Z",
        ),
        // A `forEachRemaining` action that calls the iterator it runs for
        // shares the adapter's lookahead with the loop.
        (
            "countedForEachRemainingActionHasNext",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedForEachRemainingActionNext",
            "java/util/Iterator#next()Ljava/lang/Object;",
        ),
        (
            "countedForEachRemainingActionNested",
            "java/util/Iterator#forEachRemaining(Ljava/util/function/Consumer;)V",
        ),
        // A raw generator's array reaches the JDK's erased `Object[]` cast:
        // a primitive array or a non-array is a ClassCastException.
        (
            "countedToArrayRawPrimitiveUnsized",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        (
            "countedToArrayRawPrimitiveSized",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        (
            "countedToArrayRawPrimitiveEmpty",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        (
            "countedToArrayRawNonArrayUnsized",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        (
            "countedToArrayRawNonArraySized",
            "java/util/stream/Stream#toArray(Ljava/util/function/IntFunction;)[Ljava/lang/Object;",
        ),
        // `Arrays.stream(array, from, to)`: the primitive overloads are not
        // modelled, and a slice outside the array is an
        // `ArrayIndexOutOfBoundsException` this model does not word.
        (
            "countedArraySlicePrimitive",
            "java/util/Arrays#stream([III)Ljava/util/stream/IntStream;",
        ),
        (
            "countedArraySlicePrimitiveLong",
            "java/util/Arrays#stream([JII)Ljava/util/stream/LongStream;",
        ),
        (
            "countedArraySliceTooLong",
            "java/util/Arrays#stream([Ljava/lang/Object;II)Ljava/util/stream/Stream;",
        ),
        (
            "countedArraySliceNegative",
            "java/util/Arrays#stream([Ljava/lang/Object;II)Ljava/util/stream/Stream;",
        ),
        (
            "countedArraySliceInverted",
            "java/util/Arrays#stream([Ljava/lang/Object;II)Ljava/util/stream/Stream;",
        ),
        (
            "countedArraySliceNull",
            "java/util/Arrays#stream([Ljava/lang/Object;II)Ljava/util/stream/Stream;",
        ),
        // `Stream.of((T[]) null)` is `Arrays.stream(null)`.
        (
            "countedOfNullVarargs",
            "java/util/stream/Stream#of([Ljava/lang/Object;)Ljava/util/stream/Stream;",
        ),
        // The spliterator's `modCount` check threw after the push buffered an
        // element (a `peek`, `map`, `filter` or `flatMap` that changed the list,
        // or a `filter` that dropped the element of a longer list): the next
        // pull drops or skips that buffer.
        ("countedIterCmeAfterPush", "java/util/Iterator#hasNext()Z"),
        (
            "countedIterCmeAfterPushTwo",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIterCmeAfterPushMap",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIterCmeAfterPushFilter",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIterCmeAfterPushFlatmap",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIterCmeAfterPushRemove",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedIterCmeAfterPushFilterOutTwo",
            "java/util/Iterator#hasNext()Z",
        ),
        // An unmodifiable view's stream is its backing list's: a lambda that
        // changed the list leaves the same partial push as an `ArrayList`'s.
        (
            "countedUnmodifiableIterPeekAdd",
            "java/util/Iterator#hasNext()Z",
        ),
        // An `Arrays.asList` view whose array a lambda wrote: the contents
        // moved under the traversal, which a copy cannot follow.
        (
            "countedAsListIterPeekWrite",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedAsListToListPeekWrite",
            "java/util/Arrays$ArrayList#spliterator()Ljava/util/Spliterator;",
        ),
        (
            "countedAsListWindowIterMidPullWrite",
            "java/util/Iterator#hasNext()Z",
        ),
        // A `Vector`/`Stack` counts a removal of an absent element as a
        // structural change: the partial push after the check threw, and a
        // change between two pulls, are counted as an `ArrayList`'s are.
        (
            "countedVectorIterPeekRemoveAbsent",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedStackIterPeekRemoveAbsent",
            "java/util/Iterator#hasNext()Z",
        ),
        (
            "countedVectorIterBetweenPullsRemoveAbsent",
            "java/util/Iterator#hasNext()Z",
        ),
        // `DoubleStream.sum()` adds with compensation (ten `0.1`s are `1.0`).
        (
            "countedDoubleSumCompensated",
            "java/util/stream/DoubleStream#sum()D",
        ),
    ] {
        let (stopped, calls) = counted(&fixture, method);
        assert!(
            calls.iter().any(|(counted, _)| counted == call),
            "{method} did not count {call}: {calls:?} ({stopped})"
        );
    }
}

/// A handle a run left in a static field is not an iterator of a later run:
/// the later run's own first iterator must not answer to it.
#[test]
fn a_kept_iterator_handle_does_not_alias_a_later_runs_iterator() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let kept = fixture.jar.invoke_method(
        "demo/Probe",
        "keepIterator",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    assert!(
        matches!(kept, Ok(Value::Ref(Some(ref text))) if text == "kept"),
        "{kept:?}"
    );
    let later = fixture.jar.invoke_method(
        "demo/Probe",
        "useKeptIterator",
        "()Ljava/lang/String;",
        None,
        &mut host,
    );
    // The kept iterator's `next()` is counted, never `7`'s neighbour.
    let calls = host.unknown_host_calls();
    assert!(
        calls
            .iter()
            .any(|(call, _)| call == "java/util/Iterator#next()Ljava/lang/Object;"),
        "the kept iterator's next() was answered: {later:?} {calls:?}"
    );
}
