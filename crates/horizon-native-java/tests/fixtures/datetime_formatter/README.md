# `DateTimeFormatter.ofPattern` Java 25 capture

`java25.txt` is the raw, unedited output of a real JDK 25 run (OpenJDK 25.0.5.1, `openjdk version
"25.0.5.1" 2026-11-17`, build 25.0.5.1), captured from this folder:

```
javac -d out demo/Probe.java && java -cp out demo.Probe > java25.txt
```

SHA-256 of `java25.txt`: `b8eeafbbb1b126877481886c318bda640dcbc7f65328730c758dbfa49b3415c6`. No jar is
involved. `Probe.main` prints `rows()`, which is the sections `section(0)` to `section(sections() - 1)`
in order; `fixture_datetime_formatter.rs` asks for the sections one at a time (a runtime that copies a
builder on every append stays linear) and compares the concatenation to `java25.txt` byte for byte.

Rows (`label|...|result`), 9284 in all. A result is `OK <toString of the formatter>` or `EXC <class>: <message>`:

| rows | count | what |
| --- | --- | --- |
| `L\|letter\|n\|result` | 1275 | every ASCII letter but `p` repeated 1 to 25 times, `Locale.ROOT` |
| `X\|locale\|letter\|k` | 306 | for each other locale (US, UK, GERMANY, FRANCE, ITALY, JAPAN) and letter, how many of the 25 runs read exactly as in ROOT (`25` everywhere: the printer and the message do not depend on a locale) |
| `P\|locale\|pattern\|OK ... locale=A/B zone=.. chrono=.. fields=.. same=..` | 1281 | 183 patterns of every shape in seven locales: the printer, `getLocale() == locale`, `getLocale().equals(locale)`, `getZone()`, `getChronology()`, `getResolverFields()`, `withLocale(locale) == f` |
| `D\|pattern\|result` | 183 | the same patterns through `ofPattern(String)` (the host's default locale; only the printer and the exceptions are shown) |
| `O\|escaped pattern\|ROOT\|JAPAN\|default` | 14 | patterns with non-ASCII characters, controls and the backslash, written as `\uXXXX` in the row |
| `F\|pattern\|result` | 1296 | every ordered pair of 36 pieces (letters of several counts, literals, quotes, brackets, reserved characters) |
| `T\|pattern\|result` | 4913 | every ordered triple of 17 pieces |
| `N\|label\|...` | 8 | `null` pattern and `null` locale (the pattern is checked first, then the pattern's text, then the locale) |
| `M\|label\|...` | 8 | identity: one object per construction, `getLocale()` returns the object given, `withLocale` of an equal locale returns the receiver, `equals`, `toString` in a concatenation, `getZone()`/`getChronology()`/`getResolverFields()` of the default-locale formatter, `getClass()` |

The rows do not depend on the host's default locale: the same probe run with `-Duser.language=it
-Duser.country=IT`, `th_TH`, `ja_JP` with `-Duser.variant=JP`, `ar_SA` and `hi_IN` gives output
identical to `java25.txt` (`cmp` reports no difference). The probe does not print a default-locale
formatter's `getLocale()`: that is the host's, and a runtime counts it.

What a runtime answers from these rows: `ofPattern(String, Locale)` and `ofPattern(String)` for a pattern the
rows show (a letter run of 25 or fewer, any other character, quotes, optional sections, the reserved characters,
the exceptions in the order Java throws them), `toString()`, `getLocale()`, `withLocale(Locale)`, `getZone()`,
`getChronology()`, `getResolverFields()`, `equals`. What the rows do not show stays counted
(`fixture_datetime_formatter_counted.rs`): a run of more than 25 of one letter, the pad letter `p`, a
character outside the Basic Multilingual Plane, text shaped like one of the runtime's own markers (`dd/MM/yyyy`:
`value_class::is_plain_string`), `format`, `parse`, `withZone`, `withDecimalStyle`, `getResolverStyle`, `hashCode`
(an identity hash), `ofLocalized*`, `DateTimeFormatterBuilder`, a `Locale` the runtime keeps as a jar object, and
`getLocale()`/`withLocale` of the default-locale formatter.

Development check not committed: the pattern parser in `src/datetime_pattern.rs` was also compared with
`DateTimeFormatter.ofPattern(p, Locale.ROOT)` on 1,545,593 other patterns (every one, two and three printable
ASCII characters except `p`, every one to three of 47 pieces, and 600,000 random sequences of 4 to 9 of 68 pieces):
no difference. Those runs are not in this folder.
