# CharsetEncoder, CharsetDecoder, ByteBuffer, CharBuffer: Java 25 capture

Captured with OpenJDK 25.0.5.1 (`java -version`: `openjdk version "25.0.5.1" 2026-11-17`,
`OpenJDK Runtime Environment (build 25.0.5.1)`,
`OpenJDK 64-Bit Server VM (build 25.0.5.1, mixed mode, sharing)`):

```
J=/usr/lib/jvm/java-25-openjdk/bin
$J/javac --release 21 -d classes demo/Probe.java
cat > Run.java <<'JAVA'
public class Run { public static void main(String[] a) { System.out.print(demo.Probe.rows()); } }
JAVA
$J/javac -cp classes -d classes Run.java
$J/java -cp classes Run > java25.txt
```

`java25.txt` is `Probe.rows()`, unedited: 564 rows, `label=answer`, one per line. Every row is
a call a mod makes; a failure prints `EXC <class>: <message>`, and a char above U+007E prints as
`\uXXXX`. No row holds a lone surrogate as a string constant (this runtime reads one as U+FFFD, so
such a constant is counted): the rows that need one spell it as hex code units
(`chars("D800 0041")`) and wrap the `char[]`.

* Rows 0 to 349 are the probe `hunt/H98-charset-encoder` found Java 25 answers
  (UTF-8, US-ASCII, ISO-8859-1, UTF-16): `Charset.name()`, `encoder.charset()`,
  `maxBytesPerChar`/`averageBytesPerChar`/`maxCharsPerByte`/`averageCharsPerByte`, `replacement()`,
  the default actions, `canEncode(char)` and `canEncode(CharSequence)`, `encode(CharBuffer)` and
  `decode(ByteBuffer)` with and without each error action and a custom replacement,
  `isLegalReplacement`, and `reset()`.
* `x.props.*`: the same facts for the six charsets, a new coder per call, `charset()` identity.
* `x.enc.shape.*`, `x.enc.fail|replace|ignore.*`: the buffer `encode(CharBuffer)` answers
  (position, limit, capacity, backing array, `hasArray`, `arrayOffset`, `toString`), the input
  buffer's position after it, and after a failure.
* `x.dec.shape.*`, `x.dec.fail|replace|ignore.*`: the same for `decode(ByteBuffer)`.
* `x.state.*`, `x.canEncode.*`, `x.encode.empty.keeps.state`: the state rule
  (`canEncode(CharSequence)` after a failed `encode` is
  `IllegalStateException("Current state = CODING_END, new state = CODING")`, `canEncode(char)`
  never is), the actions `canEncode` leaves alone, null arguments, `CharBuffer` and `String`
  arguments.
* `x.replaceWith.*`, `x.decoder.builders.*`, `x.replacement.copies`, `x.builders.return.this`,
  `x.legal.*`: the builders, their argument checks in the JDK's order, the copies, and
  `isLegalReplacement`.
* `x.buffers.*`: `ByteBuffer.wrap`/`allocate`/`get(byte[])`/`array`, `CharBuffer.wrap(String)` and
  `wrap(char[])`, kept by reference, with their exceptions.
* `x.types`, `x.jei.shape`, `x.charset.of.coders`.
* `x.reader.*`, `x.writer.charset.*`: the `InputStreamReader` over a new or reset UTF-8 decoder (with
  error actions and a replacement set), and the `OutputStreamWriter` over a `Charset`, which the
  model answers. The same routes over a coder the model cannot stand for (below) are counted, so
  their JDK 25 answers are in the comments of `fixture_charset_encoder_counted.rs`, not here.
* `x.reader.file.*`: the same reader over a file of UTF-8 bytes the jar wrote (`writeString`, an
  `OutputStreamWriter`, a real U+FFFD), and over a stream already read to its end. Over a file
  whose bytes are not the text kept for it (another charset, a stream part way through) the reader
  is counted (in the comments of `fixture_charset_encoder_counted.rs`).
* `x.reader.null.stream.*`, `x.writer.null.stream.*`: a `null` stream is `NullPointerException`
  (message `null`) whatever the coder, before the coder is looked at. `x.reader.supplementary.first.unit`:
  the first unit of U+1F600 is its high surrogate; the second is the low one, which the model cannot
  hold, so it is counted (in the comments of `fixture_charset_encoder_counted.rs`).

* Rows 541 to 563: `x.ctor.*`, the argument checks of the `InputStreamReader` and
  `OutputStreamWriter` constructors (direct, by reference, from a subclass); `x.reader.file.helper`,
  `.twice*`, `.lines.nio`, the plain decoder reader that stays answered (`.passed.to.jar.code`: handed to the jar's own code); `x.buffers.equals.string`,
  `.listed`, `.jar.method`, the calls that take a `CharBuffer` as the object it is.

`differential/` is the larger comparison the rows are a sample of: `Gen.java` prints the JDK's
answer for 5.7 million coder inputs and `Check.rs` compares `src/charset_codec.rs` with each.

The test `fixture_charset_encoder.rs` runs `Probe.rows()` once and compares it with `java25.txt`
byte for byte, and requires that no unknown host call was counted.
`fixture_charset_encoder_counted.rs` checks the cases the model does not answer stay counted: the
low-level `encode(in, out, endOfInput)`, `decode`, `flush`, `flip`/`put`/`slice`/`position(int)`,
`get()`, `charAt`, an object's `toString`, `hashCode` and `getClass`, a `String` with U+FFFD
(possibly a lone surrogate the runtime lost), a `CharSequence` that is not a `String` or a
modelled `CharBuffer`, an `InputStreamReader` over a decoder that is not UTF-8, not in the
`RESET` state or already taken by a reader (and a `decode`/`reset` of a decoder a reader holds),
and an `OutputStreamWriter` over any `CharsetEncoder`.
It also checks that a `super` call or constructor is guarded like the JDK method it runs, and
that the lines of `Files.write(Path, Iterable)` are counted.
