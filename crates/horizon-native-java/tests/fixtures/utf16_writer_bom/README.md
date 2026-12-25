# Writer bytes fixture (UTF-16 byte-order mark and the writer family)

Oracle for `tests/fixture_utf16_writer_bom.rs`: the bytes a writer puts into a sink, for every
charset the runtime encodes (`UTF-8`, `UTF-16`, `UTF-16BE`, `UTF-16LE`, `US-ASCII`,
`ISO-8859-1`), over a `ByteArrayOutputStream` and over a file, through `OutputStreamWriter`
(by `Charset` and by name), `BufferedWriter`, `PrintWriter`, `PrintStream`,
`Files.newBufferedWriter`, `Files.writeString`, `FileWriter` and `String.getBytes`, with ASCII,
non-ASCII BMP (`é中`), supplementary (`😀`), lone-surrogate and empty text; several writes, the
`write(int)`, `write(char[])`, `write(String, off, len)` and `append` shapes, flush without
close, close twice, writes after close, unflushed reads, two writers over one stream, raw bytes
written around the writers, and `toByteArray`, `size`, `toString` of the stream.

The second block of rows (`REVIEW_ROUTES` in the probe, from row 1131) holds what review of the first
version found wrong: autoFlush, `checkError` and `File.length` over a file, appends (`Files.writeString`
with `APPEND`, `FileWriter(file, append)` and `FileWriter(file, charset, append)`, mixed charsets, a
file that held bytes already), writers over streams the runtime does not model (`BufferedOutputStream`,
`DataOutputStream`, `FilterOutputStream`, `GZIPOutputStream`, an anonymous `OutputStream`), a stream or
writer closed through the writer that wraps it (and the other way round), `Files.lines` and
`readAllLines` over empty text and text ending in a terminator, a `PrintStream` printing 700 lines to a
file, lone surrogates reaching a writer through `String.valueOf(char)`, `substring`, `print(Object)` and
`printf`, and null or unknown charsets and a null text.

The third block of rows (`FIX_FULL_ROUTES`, `FIX_CHARSET_ROUTES` and `FIX_ROUTES` in the probe, from row 1643)
holds what the second review found wrong, all of it silent: `Files.write(path, lines[, charset])`
(over every charset and four texts), readers that decode a file's bytes in a charset
(`InputStreamReader(FileInputStream, cs)`, `FileReader(file, cs)`, `Files.lines/readAllLines/readString/newBufferedReader`
with a charset, and raw byte shapes: an odd byte, byte-order marks, a surrogate pair, a lone surrogate); raw bytes
and writers over one `FileOutputStream` or `Files.newOutputStream` stream (the UTF-8 byte-order-mark idiom, `write(65)`
before or after the writer, a byte array, text held back, a `PrintWriter`); two writers over one stream (each
with its own byte-order mark, the order they flush in, closing both) and two `FileWriter`s over one file; a file deleted
or moved while a writer has it open; files Java refuses to open for writing (a missing parent, a directory, a file used
as a directory, the root, a path under `/tmp`); a `null` stream, writer or file given to a constructor and a buffer size of
0 or less. The `open.*` rows print the exception class only for the constructors (the message is the operating
system's, in its locale); a user other than root runs the probe (`open.fw.root` is a permission error for such a user).

The fourth block of rows (from row 2721; the probe's `R3_ROUTES`, `LINE_ROUTES` and `CS_ROUTES`) holds what the third
review found. The policy of that round is to count what the runtime cannot show exact, not to model more. Route
groups: `np.*` (paths with `.`/`..` segments, a missing parent, NUL, `File.mkdir`, `mkdirs`, `createNewFile`), `fo.*`
(a path touched by another API while a writer is open on it), `rdc.*` (reader constructors and reads after close),
`mix.*` (raw stream reads mixed with a reader over the same stream, a reader opened before a file is rewritten),
`pso.*` (a writer over a `PrintStream`), `u8.*` (malformed UTF-8 shapes), `sc.*` (`Scanner(File)`), `rl.*`
(`readLine` over lone `CR`, `LF CR`, `CR LF` texts in five charsets), `cs.*` (charset names Java has or lacks) and
`prop.*` (`file.encoding`, `native.encoding`, `stdout.encoding`). The probe holds no row table: a table of 4000
entries saturates the runtime's taint walk (4096 edges) and every later row would count `Array#get`.

`java25.txt` is the unedited output of `demo.Probe` on JDK 25, one `route|charset|text=result`
line per row (`-` is no bytes). Run it in an empty directory: the file routes create and delete
`u1-N.bin` there. Generated on the build machine (Linux x86_64), from a clean copy of this folder:

```sh
J=/usr/lib/jvm/java-25-openjdk/bin
mkdir -p scratch && cd scratch
"$J/javac" --release 21 -d . ../demo/Probe.java
LC_ALL=en_US.UTF-8 "$J/java" -XX:ActiveProcessorCount=1 -Xmx512m -cp . demo.Probe > java25.txt
```

`LC_ALL=en_US.UTF-8` keeps the operating system's error texts (`No such file or directory`) in English and the native
encoding UTF-8, as the committed file has them (see the fourth review below). The `IOException` rows print the class only (the message is the operating system's, in its locale) unless the
message is `Stream closed` or `Invalid file path`. `prop.nativeencoding` and `prop.stdoutencoding` depend on the
environment of the machine that ran the probe: the runtime counts them.

Java version: `openjdk 25.0.5.1 2026-11-17`, `OpenJDK 64-Bit Server VM (build 25.0.5.1, mixed mode,
sharing)`. No jar is involved. Two runs give the same bytes.

`answered.txt` is the list of rows the runtime answers; the test holds each of them to the exact
`java25.txt` line, and every other row to being counted as an unknown host call. The test's host is
given the launch the rows were recorded under (`oracle_launch`): the declared separators, the fixture
file system, and `java.version`, `java.io.tmpdir`, `file.encoding` and `os.name`. A host without
them counts those reads (`docs/java-mod-compat.md`, "Launch values and class loaders").

What stays counted, and why (each is a row of `java25.txt` the runtime does not answer):

- a character the charset cannot encode (`US-ASCII`/`ISO-8859-1` with `é中`, `😀`): Java writes
  `?`; the model does not make the replacement;
- a lone surrogate, in a literal, through `write(int)`, `append(char)` or a range that cuts a pair,
  and through `String.valueOf(char)`, `substring`, `StringBuilder`, `new String(char[])`,
  `Character.toString`, `print(Object)` or `printf` (18 rows of the oracle; the String model counts
  each of them already). The model's text cannot hold a lone surrogate and holds U+FFFD instead, so
  every text with a U+FFFD that reaches a writer is counted too, a genuine U+FFFD with it (the
  runtime cannot tell the two apart);
- a read of a `ByteArrayOutputStream` while a writer over it holds text back (no flush or close
  since the last write), more than 170 units held back (a run of small writes reaches the sink once the encoder
  holds more than 512 bytes; `r4.spill.*`), a
  second writer over the same stream (its own buffer, its own byte-order mark), raw `write(int)`
  or `write(byte[])` to the stream or its `PrintStream`, `reset`, `writeTo`, `toString(charset)`,
  and `toString()` of UTF-16 or non-ASCII bytes;
- a charset the model does not encode (`windows-1252`, `UTF-32`);
- a write or flush after close on a `PrintWriter` or `PrintStream` (the error becomes
  `checkError`), and a write whose range is outside the string.
- a writer or stream over a class the runtime does not model as a link of a writer chain
  (`BufferedOutputStream`, `DataOutputStream`, `FilterOutputStream`, `GZIPOutputStream`, a program's own
  `OutputStream` or `Writer`): counted at the constructor, as is `PrintStream(String|File)`, which opens
  and truncates a file itself;
- a null charset argument other than the two the oracle shows (`OutputStreamWriter` and
  `PrintStream(OutputStream, ...)`, which throw the `NullPointerException` named `charset` or
  `charsetName`), a charset name the runtime cannot say is supported (Java throws
  `UnsupportedEncodingException` for `nope`), `getEncoding()` of an open writer, `write((String) null)`
  on a `StringWriter` (Java appends `null`) or with `off`/`len`;
- a flush, `checkError` or close of a writer (also of the stream `Files.newOutputStream` opened) that
  another writer above it wraps while that one holds text back (the outer buffer is not the inner
  one's), a write, flush or print on a writer whose inner
  writer or stream was closed on its own, a `File.length()` of a file a writer has held more than 170
  units for, a second writer opened for appending while another is still open over the same file, and
  `Files.newBufferedWriter` or `newOutputStream` with options other than the default truncating ones
  (`open_options.rs` counts those).

Answered where it was silently wrong, by the review's findings, each with oracle rows over four charsets
and `bmp`/`emoji` text: autoFlush and `checkError` publish a `PrintWriter`'s text to its file; an
appending writer or `Files.writeString(..., APPEND)` encodes its text alone after the file's bytes (a
UTF-16 one writes its byte-order mark again, and the file's earlier bytes keep their charset);
`FileWriter(file, charset, append)` honours `append`; a writer opened without appending starts with
UTF-8 whatever an earlier writer of the file used; closing a writer closes what it wraps; `getEncoding()`
of a closed writer is `null`; `write((String) null)` throws the `NullPointerException` of
`OutputStreamWriter`, `BufferedWriter`, `FileWriter` and `PrintWriter`; `Files.lines` and
`readAllLines` split lines as `BufferedReader` does; a `PrintStream` over a file encodes only what a
print added.

Answered by the second review's fixes, each with oracle rows (and a test that the neighbouring shapes stay counted):
`Files.write(path, lines[, charset])` with a list of strings stores the lines, each followed by the launch's line
separator (counted when the launch gave none), encoded as one text
(one byte-order mark for `UTF-16`; the file the JDK writes, truncated first); a `null` first operand of
`OutputStreamWriter`, `PrintWriter(OutputStream|Writer[, flag])`, `PrintStream(OutputStream[, flag[, name]])`,
`FileWriter(String|File[, append])`, `PrintWriter(String|File)`, `FileOutputStream(File|String)` and `BufferedWriter`
throws the `NullPointerException` JDK 25 throws (message included), a buffer size of 0 or less the
`IllegalArgumentException` of `BufferedWriter` and `BufferedReader` (after the `null` check); `InputStreamReader` and
`FileReader` decode the bytes of the file in `ISO-8859-1`, `US-ASCII` (a byte above 0x7f is one U+FFFD),
`UTF-16`, `UTF-16BE` and `UTF-16LE` (`UTF-16` drops and follows a byte-order mark, big-endian without one).

Counted by the second review's fixes: a writer, print writer or print stream built over a file stream that raw bytes
went into or that another chain wraps, and a raw `write` to a stream a chain wraps; any `FileWriter`, `PrintWriter`,
`Files.newBufferedWriter`, `Files.newOutputStream` or `FileOutputStream` opened over a file another writer has open (the
runtime keeps one text per file, Java one position per writer); `File.delete`, `Files.delete`, `Files.deleteIfExists` and
`Files.move`/`copy` of a file a writer has open; a write-open of a file that is a directory, whose parent is not a
directory the model knows (a missing one, a file, the root) for the constructors, `Files.write`, `Files.writeString`,
`Files.newBufferedWriter` and `Files.newOutputStream`; a `null` operand of a shape the oracle does not show (a
`Charset` variant of `PrintStream`, `FileWriter(File, Charset)`...); `Files.write(path, lines)` with a set, a list of
character sequences that are not strings, a `null` line or a character the charset cannot encode; an `InputStreamReader`
or `FileReader` over a file of bytes that are not UTF-8 (the replacement count of the decoder), over odd or malformed
`UTF-16`, in a charset it does not decode, or with a `Charset` or name it does not know; `Files.lines` with a charset
that is not UTF-8.
`Reader.read()` of text with a supplementary character returned the high surrogate and dropped the low
one (found by the reader rows): that read is counted. A file written under `/tmp` (the host's temporary
directory, which exists) is not taken for a missing parent: `tmp.*` rows.

Third review (round 3 of this slice): narrowed. Counted, not answered, and never created or thrown by the runtime:

- A file path is answered only when its text says which file it names (no `..`, no `.` as the last segment, no NUL, no
  empty segment except a leading root, at most 4095 bytes and 255 per segment) and its parent directory is known to exist. Any other path
  given to `FileWriter`, `FileOutputStream`, `PrintWriter`, `FileReader`, `FileInputStream`, `Scanner(File)`,
  `Files.write*`, `Files.newBufferedWriter`, `Files.newOutputStream`, `Files.read*`, `Files.newBufferedReader`,
  `File.createNewFile`, `File.mkdir` and `File.mkdirs` is counted.
- A path with a writer or output stream open on it is counted for every other call on it (another writer, `Files.write*`,
  `delete`, `move`, `copy` from or to it, truncate, a reader) until all its writers are closed. A side effect: 90 rows
  of the earlier blocks that read the file back while the writer is open (`file.osw.flush`, `file.osw.unflushed`,
  `file.fw.lines.unflushed`, `file.ps.unflushed`, `file.pw.autoflush.*`, `file.pw.printf.autoflush`,
  `file.pw.checkerror`, `file.pw.noautoflush`, `file.ps.loop`) were answered before and are counted now.
- `InputStreamReader`, `FileReader`, `FileInputStream` and `Scanner(File)` constructors: a null or unknown `Charset` or
  charset name, a null file name or file, a directory, and any read after close are counted. Raw reads on a stream a reader
  or `BufferedInputStream` wraps, and any read after the file was rewritten under the reader, are counted.
- A writer, `PrintWriter` or `PrintStream` over a `PrintStream` is counted.
- `Files.readString`, `readAllLines`, `lines` and `newBufferedReader` of a malformed UTF-8 file are answered only for the
  eight shapes the `u8.*` rows prove (`c0 80`, `e0 80 80`, `ed a0 80`, `f5`, `ff`, `80`, `e2`, `f0 90`); other malformed
  files are counted. A truncated sequence at the end of the input of a reader is one U+FFFD.
- `BufferedReader.readLine` ends a line at `LF`, `CR` or `CR LF`.
- `Charset.forName`, `Charset.isSupported`, `String(bytes, name)` and `getBytes(name)` answer `UnsupportedCharsetException`,
  `false` or `UnsupportedEncodingException` only for a legal name Java 25 lacks (`charset_names_25.txt` holds the 927
  names Java has, generated from `Charset.availableCharsets()` and its aliases). A name Java has that the runtime does
  not encode, and an illegal name, are counted.
- `File.mkdir` and `File.mkdirs` of an existing path return `false`; `System.getProperty("file.encoding")` is `UTF-8`;
  `native.encoding`, `stdout.encoding` and `stderr.encoding` stay unset and are counted.
- `Files.copy` of an input stream the runtime does not model is counted (it was a silent `NullPointerException`).

Fourth review (round 4 of this slice): narrowed again, never by modelling more. The rows are the fifth block of the oracle
(from row 4592, the probe's `R4_ROUTES`, 122 rows, one charset, run in the fixed directory `u1-r4`); each is a finding of the
review. A row that prints an operating system message (`(No such file or directory)`, `(Not a directory)`) was generated
under `LC_ALL=en_US.UTF-8`, the locale of the other fixtures' oracles; under another locale Java prints another text and the
runtime does not follow it.

- A reader built over a stream that was read or skipped already, or that another reader or a `BufferedInputStream` was
  built over, is counted (`r4.f1.*`): the model's reader starts at the first byte of the file, Java's at the stream's
  position, and the second of two readers over one stream finds it at its end. A reader over a fresh stream
  (`FileInputStream` or `Files.newInputStream`, also after `available()`), is answered.
- `Files.create*`, `copy` and `move`, `Files.delete*`, `Files.exists`-family calls, `readAttributes` and the `File` calls
  `exists`, `isFile`, `isDirectory`, `length` and `delete` are answered only for a path whose
  text says which file it names (`r4.dot.*`, `r4.nul.*`, `r4.long.*`, `r4.empty.*`: a `..` is resolved by the file
  system through the directories it passes, so the model's lexical answer deleted the wrong entry, and a last `.` asks
  for a directory; NUL, a name over 255
  bytes and the empty path are Java's exceptions; `File.toPath` and `File.getCanonicalPath` of a path with a NUL are counted, the
  canonical path of a `.` or `..` is the lexical one Java computes too). Beyond that: `createFile` and `createDirectory` answer a missing target
  below a directory the model knows; `createDirectories` an existing directory or a missing target no ancestor of which is a
  file; `delete` and `deleteIfExists` of a missing path only when no ancestor is a file; `copy` and `move` a regular file the
  model holds, to a target that is not a directory, below a directory the model knows (a directory target, a directory
  source that holds entries or that the model did not make, which Java copies empty or moves with its entries, and a path
  below a file, are counted; an empty directory the model made is copied and moved as before; `r4.cd.*`, `r4.cf.*`,
  `r4.copy.*`, `r4.move.*`). The kind queries `isDirectory`, `isRegularFile` and `readAttributes` of exactly `.` or the
  empty path name the working directory, which always exists, and are answered; every other call on them is counted.
  The root and `/tmp` are the host's: any call that names them is counted, as is `File.length` of a directory (the
  file system's size, 4096 or 40). A read or a write-open below a regular file (`Not a directory`, not the model's missing
  file) is counted, `Files.writeString(..., WRITE | APPEND)` included (`r4.nio.*`).
- `FileInputStream`, `FileReader` and `Files.newBufferedReader`/`newInputStream` of a missing file throw the exception with the
  path as the program wrote it (`FileNotFoundException` adds the C library's `(No such file or directory)`).
- A write to a closed `Files.newOutputStream` stream throws `ClosedChannelException` with no message, and an empty range
  throws nothing, for both it and a `FileOutputStream` (`r4.os.*`, `r4.fos.*`); an empty range at an offset other than 0
  is counted.
- `Reader.skip(long)` over `FileReader`, `BufferedReader`, `InputStreamReader`, `StringReader` and a `Reader` reference
  answers the count (it failed on the `long` argument); a negative count is counted (`r4.skip.*`). A skip that stops
  between the two halves of a surrogate pair is counted (see the fifth review below).
- `System.getProperty`: `java.specification.version` and `java.class.version` are answered for every host, any other key
  only when the launch or the program gave it. A key nothing gave is counted, unless the host holds a complete snapshot
  of the launch's properties, which then answers `null` or the default. A null or empty key is counted (`r4.prop.*`;
  the `r4.prop.m.*` rows print only whether the property is set).
- A counted `read` of a `java.io` reader or stream answers `-1`, the end of the input, instead of `0`: the loop
  `while ((c = reader.read()) != -1)` ends on the counted call instead of spinning on it (`r4.loop.*`).

Fifth review (a final pass before the pull request): 13 rows appended after the fourth block (the probe's `R4_TAIL`), so
every earlier line is unchanged.

- `Reader.skip` that stops between the two halves of a surrogate pair is counted: the model rebuilt the rest as text and
  read back U+FFFD where Java reads the lone low surrogate `56832` (`r4.skip.pair.split.*`). Skipping the whole pair is
  answered (`r4.skip.pair.whole.*`). A `FileInputStream` or `ByteArrayInputStream` skip reads the stream's own bytes, so it
  is exact inside a UTF-8 sequence too (`r4.skip.utf8.*`); a byte stream the model holds only as text counts such a skip.
- A run of small writes reaches the file once the encoder holds more than 512 bytes (600 `write("A")` through a UTF-8
  `FileWriter`: `File.length()` is 512 before the close). The model counts a held-back file from 171 units on, the most
  that is sure to fit in 512 bytes (`r4.spill.*`).

The maintainer's review (the `Review` class in the test, expected values checked on the same JDK): a `.` segment before
the last one names no other file, so `./x` is answered as `x` (`np.fw.dot*` rows; a last `.` and `..` stay counted);
`java.version` is known only from the launch; `OutputStreamWriter(OutputStream, CharsetEncoder)` is counted, and so
is the stream's content; `InputStreamReader(InputStream, CharsetDecoder)` reads in the charset of a decoder
`Charset.newDecoder` made and counts any other decoder.

## The second review of the writer family (`R5_ROUTES`)

The rows from 4727 on, appended so every earlier line is unchanged.

- `r5.u8.*`: every reader of a file (`Files.readString`, `readAllLines`, `lines`, `newBufferedReader`, `FileReader`,
  `InputStreamReader`, Commons IO `readFileToString` in `fixture_commons_io`) reads the bytes the file holds, not the
  text the writers were given: `UTF-16`, `ISO-8859-1`, an append in another charset, raw bytes, a copy and a move.
  Over malformed bytes the `Files` readers answer only the byte strings the model has an exception for and count the
  rest; the `InputStreamReader` family replaces them.
- `r5.dec.*`: a reader given a `CharsetDecoder` is answered only over bytes that are UTF-8. Over any others it is
  counted, whatever the decoder's action (a jar resource shows them as U+FFFD, so a real U+FFFD in one counts too).
- `r5.wr.*`: a `BufferedWriter`, and an encoder over a byte or file sink, hold their text until a flush; a
  `PrintWriter` over a `Writer` and a `PrintStream` hold none. A read of a `StringWriter` while a writer above it holds
  text is counted, and so is a write that reaches the sink ahead of text held by another writer of it (Java writes
  them in another order). `StringWriter` behind a `PrintWriter`, and a `BufferedWriter` flushed or closed before the
  read, are answered. `printStackTrace(PrintWriter)`, `String.valueOf(sw)` and `"" + sw` were counted before and stay
  counted. Gson's writes follow the same rules (`fixture_gson_appendable`).
- `r5.ps.*`: an empty print publishes nothing, so a `UTF-16` print stream's byte-order mark comes with its first text.
- `r5.cl.*`, `r5.nul.*`: calls on closed and open writers and file streams. An empty array or range writes nothing and
  a `null` or out-of-range operand throws Java's exception before the stream is looked at. A closed `OutputStreamWriter`,
  `FileWriter` or `BufferedWriter` throws the `NullPointerException` of a `null` string or array; a range outside its
  text is counted. A closed `PrintWriter` or `PrintStream` stays counted.
- `r5.path.*`: a missing file or directory is named as the program spelt it (`Scanner(File)`, `Files.walk` and `list`
  named the canonical path).
- `r5.ws.*`, `r5.neg.*`: `Files.writeString` writes the `toString` of a `StringBuilder` or `StringBuffer` (another
  `CharSequence` of the program's is counted), and a negative size of a `StringWriter` or `ByteArrayOutputStream`
  throws.

`String.length()` of a `null` string in an open writer is not a row: HotSpot drops the message once `Writer.write` is
compiled, so the oracle's line would depend on the rows before it.

## Program subclasses (`R6_ROUTES`)

The `r6.*` rows use a program's own subclasses of the writers and streams, named and anonymous. An object is the JDK
class it extends for what it holds back, how it encodes and whether it has its file open: a `FileOutputStream` subclass
writes, checks and closes as one, and a `BufferedWriter`, `OutputStreamWriter` or `PrintWriter` subclass holds text as
its class does. A subclass that declares `write` or `append` is not given its class's answers to the other calls (a
closed writer's exception, say), as the model would not call the override; a `FileOutputStream` calls neither. A writer
built over a subclass is not modelled, and what the subclass holds is counted from then on. Reading a
`StringWriter` or `ByteArrayOutputStream` subclass stays counted.

## Strings spelled like something else (`R7_ROUTES`)

The `r7.*` rows write twenty strings whose text looks like a name, a path or an object's key (`a=one\` over `#two`,
`http://example.org/x#y`, `minecraft:stone`, `textures/block/stone.png`) through `Files.writeString`, whole, appended and
in `UTF-16BE`, and through a range write on a closed writer. They are only text, and all 120 rows are answered. A first
version of the `r5.ws.*` fix took such a string for an object and counted the call; `fixture_properties_load` found it.
