# `NumberFormat.get*Instance(Locale)` Java 25 capture

`java25.txt` is the output of a real JDK 25 run (OpenJDK 25.0.5.1), captured from this folder:
```
javac -d out demo/Probe.java && java -cp out demo.Probe > java25.txt
```
Each row is `label=value`: a `format` result (non-ASCII characters as `\uXXXX`), a `parse` result
(`Long:<n>` or `Double:<`doubleToLongBits` in hex>`), a getter, or `EXC <class>: <message>` for what Java
throws. The probe covers `getInstance`, `getNumberInstance`, `getIntegerInstance` and
`getPercentInstance` for the root, US, UK, German, French, Italian and Japanese locales (and the
language-only ones), the digit, grouping, parse-integer-only and rounding-mode setters, and a table
of 66 doubles. Inputs a runtime counts instead of answering (a locale the model has no symbols
for, a no-argument factory, a double whose scaled magnitude reaches 2^53, `E` or a non-ASCII digit in
`parse`, a `BigDecimal`, a `clone`) are not in the probe; `fixture_number_format_locale.rs` checks that
they are counted.

The `tiny` and `tinyp` rows after the 4929 rows of `rows()` are Java's text for doubles below 2^-23
(2^-24, 2^-31, 2 * `Double.MIN_VALUE`...) at 0 to 340 fraction digits in `HALF_EVEN`, `DOWN` and
`UNNECESSARY`: `DecimalFormat` does not print `Double.toString`'s digits for them once the format
keeps fraction digits as far as the shortest ones reach (2^-24 is `0.000000059604644775390625`, not
`0.00000005960464477539063`), so a runtime counts some of those calls and answers the others, and the
test runs each row on its own and checks it is counted (the list is in the test) or equal to the row.
