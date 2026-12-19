# CharsetEncoder / CharsetDecoder differential

`Gen.java` prints what JDK 25's `CharsetEncoder.encode(CharBuffer)` and
`CharsetDecoder.decode(ByteBuffer)` answer for every short input over an alphabet, under every
pair of error actions, one line each; `Check.rs` compiles `src/charset_codec.rs` alone and
compares each line. A line is the bytes (or chars) the call made, the capacity, limit and
backing array length of the buffer it answered, and how far the input was consumed, or the
exception, its message and where it left the input.

```
J=/usr/lib/jvm/java-25-openjdk/bin     # openjdk 25.0.5.1
$J/javac -d gen Gen.java
rustc -O --edition 2024 Check.rs -o check
$J/java -cp gen Gen enc 3 > enc.txt         && ./check enc.txt
$J/java -cp gen Gen dec 4 > dec.txt         && ./check dec.txt
$J/java -cp gen Gen declong > declong.txt   && ./check declong.txt
$J/java -cp gen Gen legal > legal.txt       && ./check legal.txt
$J/java -cp gen Gen can                     # the ranges of charset.can_encode_char (a unit test)
```

The four runs (the `*.txt` files are 40 to 200 MB and are not committed), all equal:

* `enc 3`: every string of up to 3 chars over 20 chars (the two ends of every UTF-8 and UTF-16
  width, a lone high and low surrogate, U+FFFD, U+FFFE, U+FFFF, U+FEFF), for the six charsets
  (UTF-8, US-ASCII, ISO-8859-1, UTF-16, UTF-16BE, UTF-16LE) and each of the 9 pairs of
  `malformed`/`unmappable` actions, and a custom replacement: 454,764 lines.
* `dec 4`: every byte string of up to 3 bytes over 27 bytes (and of up to 4 over 11 for UTF-8,
  over 9 for the UTF-16 charsets), each malformed action, and the unmappable actions on one-byte
  inputs: 527,634 lines.
* `declong`: every byte string of up to 6 bytes over 8 UTF-8 lead and continuation bytes, and
  over 6 bytes for the three UTF-16 charsets: 1,402,740 lines.
* `legal`: `isLegalReplacement` of every byte string of up to 4 bytes over 27 bytes, for the
  six charsets: 3,311,286 lines.

`St.java` prints the state sequences: every sequence of 4 of `encode`, a failing `encode`,
`canEncode(CharSequence)`, `canEncode(char)`, `reset`, an empty `encode`, the builders, over UTF-8
and UTF-16, encoder and decoder (22,592 sequences, with what each call answered).
`CheckState.py` holds the rule `charset_coder.rs` runs (a whole-buffer coding that fails leaves the
coder `END`, one that finishes leaves it `FLUSHED`, an empty input answers before touching the
state, `reset()` makes it `RESET`, `canEncode(CharSequence)` refuses `END` and otherwise leaves
`RESET`, `canEncode(char)` never looks at the state) and compares it with each sequence:

```
$J/javac -d gen St.java && $J/java -cp gen St > st.txt && python3 CheckState.py st.txt
```

(22,592 checked, 0 differ.) The interpreter rows in `../java25.txt` (`x.state.*`,
`x.encode.empty.keeps.state`) keep the cases that matter.
