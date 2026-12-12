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
for, a double whose scaled magnitude reaches 2^53, `E` or a non-ASCII digit in `parse`, a
`BigDecimal`, a `clone`) are not in the probe; `fixture_number_format_locale.rs` checks that they
are counted.
