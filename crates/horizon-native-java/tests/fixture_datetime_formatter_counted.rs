//! What `DateTimeFormatter` has no Java 25 row for stays counted: a pattern outside
//! `datetime_pattern.rs`'s rows, a locale the model does not hold, and every call on a formatter
//! that needs a temporal, a zone or the host's default locale. Each case runs on its own host and
//! must count exactly the call named, never answer it.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

const PROBE: &str = r#"
package demo;

import java.time.LocalDate;
import java.time.format.DateTimeFormatter;
import java.time.format.DateTimeFormatterBuilder;
import java.time.format.FormatStyle;
import java.util.Locale;

public final class Counted {
    public static String ppad() { return String.valueOf(DateTimeFormatter.ofPattern("ppH", Locale.ROOT)); }
    public static String ppadDefault() { return String.valueOf(DateTimeFormatter.ofPattern("ppH")); }
    public static String longRun() { return String.valueOf(DateTimeFormatter.ofPattern("yyyyyyyyyyyyyyyyyyyyyyyyyy", Locale.ROOT)); }
    public static String longRunBad() { return String.valueOf(DateTimeFormatter.ofPattern("SSSSSSSSSSSSSSSSSSSSSSSSSS", Locale.ROOT)); }
    public static String supplementary() { return String.valueOf(DateTimeFormatter.ofPattern("𝄞", Locale.ROOT)); }
    public static String slashed() { return String.valueOf(DateTimeFormatter.ofPattern("dd/MM/yyyy", Locale.ROOT)); }
    public static String hashed() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy#", Locale.ROOT)); }
    public static String jarLocale() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", new Locale("pt", "BR"))); }
    public static String getLocaleOfDefault() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy").getLocale()); }
    public static String withLocaleOfDefault() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy").withLocale(Locale.US)); }
    public static String format() { return DateTimeFormatter.ofPattern("yyyy", Locale.US).format(LocalDate.of(2020, 2, 29)); }
    public static String parse() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", Locale.US).parse("2020")); }
    public static String withZone() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", Locale.US).withZone(null)); }
    public static String resolverStyle() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", Locale.US).getResolverStyle()); }
    public static String decimalStyle() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", Locale.US).getDecimalStyle()); }
    public static String hashCodeOf() { return String.valueOf(DateTimeFormatter.ofPattern("yyyy", Locale.US).hashCode()); }
    public static String localized() { return String.valueOf(DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT)); }
    public static String builder() { return String.valueOf(new DateTimeFormatterBuilder().appendPattern("yyyy").toFormatter()); }
}
"#;

/// The method each case runs and the counted call it must leave (a call whose name holds the text).
const CASES: &[(&str, &str)] = &[
    (
        "ppad",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    (
        "ppadDefault",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;)",
    ),
    (
        "longRun",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    (
        "longRunBad",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    (
        "supplementary",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    // Text shaped like one of the runtime's own markers (`a/b`, `text#`) is not known to be a
    // `String`: the same rule every model of a `String` argument keeps (`value_class.rs`).
    (
        "slashed",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    (
        "hashed",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    (
        "jarLocale",
        "DateTimeFormatter#ofPattern(Ljava/lang/String;Ljava/util/Locale;)",
    ),
    ("getLocaleOfDefault", "DateTimeFormatter#getLocale()"),
    (
        "withLocaleOfDefault",
        "DateTimeFormatter#withLocale(Ljava/util/Locale;)",
    ),
    (
        "format",
        "DateTimeFormatter#format(Ljava/time/temporal/TemporalAccessor;)",
    ),
    ("parse", "DateTimeFormatter#parse(Ljava/lang/CharSequence;)"),
    ("withZone", "DateTimeFormatter#withZone(Ljava/time/ZoneId;)"),
    ("resolverStyle", "DateTimeFormatter#getResolverStyle()"),
    ("decimalStyle", "DateTimeFormatter#getDecimalStyle()"),
    ("hashCodeOf", "hashCode()"),
    (
        "localized",
        "DateTimeFormatter#ofLocalizedDate(Ljava/time/format/FormatStyle;)",
    ),
    ("builder", "DateTimeFormatterBuilder#"),
];

#[test]
fn what_java_25_has_no_row_for_is_counted() {
    let fixture = javac_fixture::Fixture::build(
        "datetime_formatter_counted",
        &[("demo/Counted.java", PROBE)],
    );
    for (method, expected) in CASES {
        let mut host = fixture.jar.seed_host(horizon_native_java::StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Counted",
            method,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let calls = host.unknown_host_calls();
        assert!(
            calls.iter().any(|(call, _)| call.contains(expected)),
            "{method}: {expected} not counted: {calls:?}"
        );
    }
}
