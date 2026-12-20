//! `DateTimeFormatter.ofPattern(String, Locale)` and `ofPattern(String)` answer what Java 25
//! answers: the captured rows in `fixtures/datetime_formatter/java25.txt` (every letter repeated
//! 1 to 25 times, real and odd patterns in seven locales, every two and three pieces of pattern,
//! `null` arguments, identity and the locale calls). What the model has no row for is counted,
//! never an interpreter error (`fixture_datetime_formatter_counted.rs`).

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

const ORACLE: &str = include_str!("fixtures/datetime_formatter/java25.txt");
const PROBE: &str = include_str!("fixtures/datetime_formatter/demo/Probe.java");

#[test]
fn datetime_formatter_matches_java25() {
    let fixture =
        javac_fixture::Fixture::build("datetime_formatter", &[("demo/Probe.java", PROBE)]);
    let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
    let call = |host: &mut horizon_native_java::StdHost,
                name: &str,
                descriptor: &str,
                args: &[horizon_native_java::Value]| {
        match fixture
            .jar
            .invoke_method_with_args("demo/Probe", name, descriptor, None, args, host)
            .unwrap()
        {
            horizon_native_java::Value::Ref(Some(text)) => text,
            other => panic!("{other:?}"),
        }
    };
    let sections = match fixture
        .jar
        .invoke_method_with_args("demo/Probe", "sections", "()I", None, &[], &mut host)
        .unwrap()
    {
        horizon_native_java::Value::Int(count) => count,
        other => panic!("{other:?}"),
    };
    // One section at a time: a section is a few kilobytes, which keeps the run linear.
    let mut text = String::new();
    for section in 0..sections {
        text += &call(
            &mut host,
            "section",
            "(I)Ljava/lang/String;",
            &[horizon_native_java::Value::Int(section)],
        );
    }
    let mut rows = 0;
    for (row, (ours, java)) in text.lines().zip(ORACLE.lines()).enumerate() {
        assert_eq!(ours, java, "row {row}");
        rows += 1;
    }
    assert_eq!(text.lines().count(), ORACLE.lines().count());
    assert_eq!(text, ORACLE);
    assert!(rows > 8000, "{rows} rows");
    assert!(
        host.unknown_host_calls().is_empty(),
        "{:?}",
        &host.unknown_host_calls()[..host.unknown_host_calls().len().min(10)]
    );
}
