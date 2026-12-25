//! What the coder and buffer models do not answer stays a counted unknown: never an exception the
//! JDK would not throw, and never bytes, text or a verdict that are not the JDK's. Every case
//! here is a call `charset_coder.rs` leaves to the host; a counted call that answers a value the
//! jar then uses stops the run with `UnknownValueUsed`.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};

const PROBE: &str = r#"
package demo;
import java.io.*;
import java.nio.file.*;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.*;
import java.nio.charset.CoderResult;
public class Probe {
  public static Object low_level_encode() throws Exception {
    return StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap("a"), ByteBuffer.allocate(4), true).isUnderflow();
  }
  public static Object low_level_decode() throws Exception {
    return StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(new byte[] {65}), CharBuffer.wrap(new char[1]), true).isUnderflow();
  }
  public static Object encoder_flush() throws Exception {
    return StandardCharsets.UTF_8.newEncoder().flush(ByteBuffer.allocate(4)).isUnderflow();
  }
  public static Object decoder_flush() throws Exception {
    return StandardCharsets.UTF_8.newDecoder().flush(CharBuffer.wrap(new char[1])).isUnderflow();
  }
  public static Object encoder_text() { return "" + StandardCharsets.UTF_8.newEncoder(); }
  public static Object decoder_hash() { return StandardCharsets.UTF_8.newDecoder().hashCode(); }
  public static Object encoder_class() { return StandardCharsets.UTF_8.newEncoder().getClass().getName(); }
  public static Object buffer_flip() { return ByteBuffer.wrap(new byte[2]).flip().remaining(); }
  public static Object buffer_put() { return ByteBuffer.allocate(2).put((byte) 1).position(); }
  public static Object buffer_get_one() { return ByteBuffer.wrap(new byte[] {7}).get(); }
  public static Object buffer_slice() { return ByteBuffer.wrap(new byte[2]).slice().capacity(); }
  public static Object buffer_set_position() { return ByteBuffer.wrap(new byte[2]).position(1).remaining(); }
  public static Object buffer_equals() { return ByteBuffer.wrap(new byte[1]).equals(ByteBuffer.wrap(new byte[1])); }
  public static Object buffer_text() { return "" + ByteBuffer.allocate(1); }
  public static Object chars_get() { return CharBuffer.wrap("ab").get(); }
  public static Object chars_char_at() { return CharBuffer.wrap("ab").charAt(1); }
  public static Object chars_of_builder() { return CharBuffer.wrap(new StringBuilder("ab")).remaining(); }
  public static Object chars_text() { return "" + CharBuffer.wrap("ab"); }
  public static Object chars_in_builder() { return new StringBuilder().append(CharBuffer.wrap("ab")).toString(); }
  // Text with U+FFFD may be a lone surrogate this runtime lost: the JDK codes the two differently.
  public static Object encode_replacement_char() throws Exception {
    return StandardCharsets.UTF_8.newEncoder().encode(CharBuffer.wrap("�")).remaining();
  }
  public static Object can_encode_replacement_char() { return StandardCharsets.US_ASCII.newEncoder().canEncode("�"); }
  public static Object decoder_replace_with_replacement_char() { return StandardCharsets.UTF_8.newDecoder().replaceWith("�").replacement(); }
  public static Object can_encode_builder() { return StandardCharsets.UTF_8.newEncoder().canEncode(new StringBuilder("ab")); }
  public static Object siblings() {
    Object e = StandardCharsets.UTF_8.newEncoder();
    Object b = ByteBuffer.allocate(1);
    return "" + (e instanceof CharsetDecoder) + (b instanceof CharBuffer) + (e instanceof CharSequence);
  }
  // An `OutputStreamWriter` encodes through the encoder it is given: its charset, actions and
  // state. JDK 25 writes [-2, -1, 0, 65] for UTF-16 "A", [65, 0] for UTF-16LE "A" and [-23] for
  // ISO-8859-1 "\u00E9", throws UnmappableCharacterException("Input length = 1") for US-ASCII
  // "\u00E9", and throws IllegalStateException("Current state = FLUSHED, new state = CODING") for
  // an encoder that already encoded ("... CODING_END ..." for one whose encode failed).
  private static byte[] through(CharsetEncoder encoder, String text) throws Exception {
    ByteArrayOutputStream out = new ByteArrayOutputStream();
    try (Writer w = new OutputStreamWriter(out, encoder)) { w.write(text); }
    return out.toByteArray();
  }
  public static Object writer_utf16_encoder() throws Exception { return through(StandardCharsets.UTF_16.newEncoder(), "A").length; }
  public static Object writer_utf16le_encoder() throws Exception { return through(StandardCharsets.UTF_16LE.newEncoder(), "A").length; }
  public static Object writer_latin1_encoder() throws Exception { return through(StandardCharsets.ISO_8859_1.newEncoder(), "\u00E9")[0]; }
  public static Object writer_ascii_encoder() throws Exception { return through(StandardCharsets.US_ASCII.newEncoder(), "\u00E9").length; }
  public static Object writer_utf8_encoder() throws Exception { return through(StandardCharsets.UTF_8.newEncoder(), "A").length; }
  public static Object writer_encoder_to_file() throws Exception {
    Path p = Paths.get("out.bin");
    try (Writer w = new OutputStreamWriter(Files.newOutputStream(p), StandardCharsets.UTF_16.newEncoder())) { w.write("A"); }
    return Files.readAllBytes(p).length;
  }
  public static Object writer_encoder_after_encode() throws Exception {
    CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
    e.encode(CharBuffer.wrap("x"));
    return through(e, "A").length;
  }
  public static Object writer_encoder_after_failed_encode() throws Exception {
    CharsetEncoder e = StandardCharsets.UTF_8.newEncoder();
    try { e.encode(CharBuffer.wrap(new char[] {0xD800})); } catch (CharacterCodingException expected) { }
    return through(e, "A").length;
  }
  // An `InputStreamReader` keeps decoding through the decoder it is given. JDK 25 throws
  // IllegalStateException("Current state = FLUSHED, new state = CODING") for a decoder that
  // already decoded, "... CODING_END ..." for one whose decode failed, and the same FLUSHED
  // exception from `read()` when a `decode` ran between the reader's construction and its read.
  private static int first(InputStream in, CharsetDecoder decoder) throws Exception {
    return new InputStreamReader(in, decoder).read();
  }
  public static Object reader_decoder_after_decode() throws Exception {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    d.decode(ByteBuffer.wrap(new byte[] {65}));
    return first(Probe.class.getResourceAsStream("/settings.toml"), d);
  }
  public static Object reader_decoder_after_failed_decode() throws Exception {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    try { d.decode(ByteBuffer.wrap(new byte[] {(byte) 0xFF})); } catch (CharacterCodingException expected) { }
    return first(Probe.class.getResourceAsStream("/settings.toml"), d);
  }
  public static Object reader_decoder_taken_by_a_reader() throws Exception {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    first(Probe.class.getResourceAsStream("/settings.toml"), d);
    return first(Probe.class.getResourceAsStream("/settings.toml"), d);
  }
  public static Object reader_decoder_decoded_after_reader() throws Exception {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    Reader r = new InputStreamReader(Probe.class.getResourceAsStream("/settings.toml"), d);
    d.decode(ByteBuffer.wrap(new byte[] {65}));
    return r.read();
  }
  public static Object reader_decoder_reset_after_reader() throws Exception {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    Reader r = new InputStreamReader(Probe.class.getResourceAsStream("/settings.toml"), d);
    return d.reset().maxCharsPerByte();
  }
  // The writer over an encoder the model cannot stand for is counted where it is built, so a
  // wrapper that opens a sink of its own over it stays counted. JDK 25 writes byte 33 for US-ASCII
  // "\u00E9" with REPLACE and replaceWith({33}) (size 1) through a BufferedWriter and a PrintWriter.
  private static CharsetEncoder replacing() {
    return StandardCharsets.US_ASCII.newEncoder().onUnmappableCharacter(CodingErrorAction.REPLACE).replaceWith(new byte[] {33});
  }
  public static Object writer_encoder_in_buffered_writer() throws Exception {
    ByteArrayOutputStream out = new ByteArrayOutputStream();
    try (Writer w = new BufferedWriter(new OutputStreamWriter(out, replacing()))) { w.write("\u00E9"); }
    return out.size();
  }
  public static Object writer_encoder_in_print_writer() throws Exception {
    ByteArrayOutputStream out = new ByteArrayOutputStream();
    PrintWriter w = new PrintWriter(new OutputStreamWriter(out, replacing()));
    w.print("\u00E9");
    w.flush();
    return out.size();
  }
  // A reader over bytes that are not UTF-8 is counted, whatever the decoder's actions. JDK 25 reads
  // [-1, 65] as 33 then 65 for REPLACE with replaceWith("!"), as 65 then -1 for IGNORE, as 65533
  // then 65 for REPLACE, and throws MalformedInputException("Input length = 1") for REPORT.
  private static CharsetDecoder decoderOf(int kind) {
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    if (kind == 0) return d.onMalformedInput(CodingErrorAction.REPLACE).replaceWith("!");
    if (kind == 1) return d.onMalformedInput(CodingErrorAction.IGNORE);
    return d;
  }
  private static int firstOfFile(CharsetDecoder d, byte[] bytes) throws Exception {
    Path p = Paths.get("test.bin");
    Files.write(p, bytes);
    return new InputStreamReader(new FileInputStream(p.toFile()), d).read();
  }
  public static Object reader_malformed_replace() throws Exception { return firstOfFile(decoderOf(0), new byte[] {-1, 65}); }
  public static Object reader_malformed_ignore() throws Exception { return firstOfFile(decoderOf(1), new byte[] {-1, 65}); }
  public static Object reader_malformed_report() throws Exception { return firstOfFile(decoderOf(2), new byte[] {-1, 65}); }
  public static Object reader_malformed_resource() throws Exception {
    return first(Probe.class.getResourceAsStream("/binary.dat"), decoderOf(0));
  }
  // JDK 25 reads U+1F600 then "A" as 55357, 56832 (the low surrogate), 65: the second unit is a
  // lone surrogate, which a String cannot hold, so the reader's position is unknown from there.
  private static final byte[] SUPPLEMENTARY = {(byte) 0xF0, (byte) 0x9F, (byte) 0x98, (byte) 0x80, 65};
  public static Object reader_supplementary_second_unit() throws Exception {
    Path p = Paths.get("test.bin");
    Files.write(p, SUPPLEMENTARY);
    Reader r = new InputStreamReader(new FileInputStream(p.toFile()), StandardCharsets.UTF_8.newDecoder());
    r.read();
    return r.read();
  }
  public static Object reader_supplementary_second_unit_buffered() throws Exception {
    Path p = Paths.get("test.bin");
    Files.write(p, SUPPLEMENTARY);
    Reader r = new InputStreamReader(new FileInputStream(p.toFile()), StandardCharsets.UTF_8.newDecoder());
    r.read();
    return new BufferedReader(r).read();
  }
  public static Object unrelated_charset_decoder_in_reader() throws Exception {
    return new InputStreamReader(Probe.class.getResourceAsStream("/settings.toml"), StandardCharsets.UTF_16.newDecoder()).read();
  }
  // A file the jar wrote is decided on its bytes, not on the text kept for it. JDK 25 over the
  // ISO-8859-1 byte E9, the UTF-16 bytes of "A", or either written by an OutputStreamWriter:
  // MalformedInputException("Input length = 1") for REPORT, 33 for REPLACE with "!", -1 for IGNORE.
  private static Path latin1() throws Exception {
    Path p = Paths.get("l1.txt");
    Files.writeString(p, "\u00E9", StandardCharsets.ISO_8859_1);
    return p;
  }
  private static int firstOf(Path p, CharsetDecoder d) throws Exception {
    return new InputStreamReader(new FileInputStream(p.toFile()), d).read();
  }
  public static Object file_latin1_report() throws Exception {
    Path p = latin1();
    CharsetDecoder d = StandardCharsets.UTF_8.newDecoder();
    d.decode(ByteBuffer.wrap(new byte[] {65}));
    d.reset();
    return firstOf(p, d);
  }
  public static Object file_latin1_fresh() throws Exception { return firstOf(latin1(), decoderOf(2)); }
  public static Object file_latin1_replace() throws Exception { return firstOf(latin1(), decoderOf(0)); }
  public static Object file_latin1_ignore() throws Exception { return firstOf(latin1(), decoderOf(1)); }
  public static Object file_utf16() throws Exception {
    Path p = Paths.get("u16.txt");
    Files.writeString(p, "A", StandardCharsets.UTF_16);
    return firstOf(p, decoderOf(2));
  }
  public static Object file_writer_latin1() throws Exception {
    Path p = Paths.get("w.txt");
    try (Writer w = new OutputStreamWriter(Files.newOutputStream(p), StandardCharsets.ISO_8859_1)) { w.write("\u00E9"); }
    return firstOf(p, decoderOf(2));
  }
  // The stream is not at the file's start: JDK 25 reads 66, the text kept for it starts at 65.
  private static int secondOf(InputStream in) throws Exception {
    in.read();
    return new InputStreamReader(in, decoderOf(2)).read();
  }
  private static Path ab() throws Exception {
    Path p = Paths.get("ab.txt");
    Files.writeString(p, "AB");
    return p;
  }
  public static Object file_read_one_byte() throws Exception { return secondOf(new FileInputStream(ab().toFile())); }
  public static Object file_read_one_byte_nio() throws Exception { return secondOf(Files.newInputStream(ab())); }
  // The open stream reads the file's new bytes, or those of the deleted file: JDK 25 throws
  // MalformedInputException for both.
  public static Object file_overwritten_after_open() throws Exception {
    Path p = ab();
    InputStream in = new FileInputStream(p.toFile());
    Files.writeString(p, "\u00E9", StandardCharsets.ISO_8859_1);
    return new InputStreamReader(in, decoderOf(2)).read();
  }
  public static Object file_deleted_after_open() throws Exception {
    Path p = latin1();
    InputStream in = new FileInputStream(p.toFile());
    Files.delete(p);
    return new InputStreamReader(in, decoderOf(2)).read();
  }
  // A coder the models cannot stand for: a jar's own subclass changes every byte. JDK 25 reads 66
  // through this decoder from "A" and writes "B" through this encoder.
  static class MyDec extends CharsetDecoder {
    MyDec() { super(StandardCharsets.UTF_8, 1f, 1f); }
    protected CoderResult decodeLoop(ByteBuffer in, CharBuffer out) {
      while (in.hasRemaining()) { out.put((char) (in.get() + 1)); }
      return CoderResult.UNDERFLOW;
    }
  }
  static class MyEnc extends CharsetEncoder {
    MyEnc() { super(StandardCharsets.UTF_8, 1f, 1f); }
    protected CoderResult encodeLoop(CharBuffer in, ByteBuffer out) {
      while (in.hasRemaining()) { out.put((byte) (in.get() + 1)); }
      return CoderResult.UNDERFLOW;
    }
  }
  static class MyWriter extends OutputStreamWriter { MyWriter(OutputStream o) { super(o, new MyEnc()); } }
  private static InputStream res() { return Probe.class.getResourceAsStream("/settings.toml"); }
  private static CharsetDecoder utf8() { return StandardCharsets.UTF_8.newDecoder(); }
  private static String written(Writer w, ByteArrayOutputStream out) throws Exception { w.write("A"); w.close(); return out.toString(); }
  public static Object custom_decoder_reader() throws Exception { return new InputStreamReader(res(), new MyDec()).read(); }
  public static Object custom_encoder_writer() throws Exception { ByteArrayOutputStream o = new ByteArrayOutputStream(); return written(new OutputStreamWriter(o, new MyEnc()), o); }
  public static Object custom_encoder_buffered_writer() throws Exception { ByteArrayOutputStream o = new ByteArrayOutputStream(); return written(new BufferedWriter(new OutputStreamWriter(o, new MyEnc())), o); }
  public static Object custom_encoder_writer_subclass() throws Exception { ByteArrayOutputStream o = new ByteArrayOutputStream(); return written(new MyWriter(o), o); }
  public static Object custom_encoder_writer_reference() throws Exception {
    java.util.function.BiFunction<OutputStream, CharsetEncoder, OutputStreamWriter> make = OutputStreamWriter::new;
    ByteArrayOutputStream o = new ByteArrayOutputStream();
    return written(make.apply(o, new MyEnc()), o);
  }
  // A decoder reader over a stream whose liveness is not proven. JDK 25 answers in the comments.
  private static Path abc(String name) throws Exception { Path p = Paths.get(name); Files.writeString(p, "ABC"); return p; }
  private static InputStream fis(String name) throws Exception { return new FileInputStream(abc(name).toFile()); }
  // IOException("Stream Closed")
  public static Object closed_file_stream() throws Exception { InputStream in = fis("a"); in.close(); return new InputStreamReader(in, utf8()).read(); }
  // ClosedChannelException
  public static Object closed_nio_stream() throws Exception { InputStream in = Files.newInputStream(abc("b")); in.close(); return new InputStreamReader(in, utf8()).read(); }
  // IOException("Stream closed")
  public static Object closed_resource_stream() throws Exception { InputStream in = res(); in.close(); return new InputStreamReader(in, utf8()).read(); }
  // IOException("Stream Closed")
  public static Object closed_stream_charset_reader() throws Exception { InputStream in = fis("c"); in.close(); return new InputStreamReader(in, StandardCharsets.UTF_8).read(); }
  public static Object file_closed_after_reader() throws Exception { InputStream in = fis("d"); Reader r = new InputStreamReader(in, utf8()); in.close(); return r.read(); }
  public static Object resource_closed_after_reader() throws Exception { InputStream in = res(); Reader r = new InputStreamReader(in, utf8()); in.close(); return r.read(); }
  public static Object file_closed_under_buffered_reader() throws Exception { InputStream in = fis("f"); BufferedReader r = new BufferedReader(new InputStreamReader(in, utf8())); in.close(); return r.readLine(); }
  public static Object closed_reader_read_by_reference() throws Exception { Reader r = new InputStreamReader(fis("g"), utf8()); r.close(); java.util.concurrent.Callable<Integer> c = r::read; return c.call(); }
  // MalformedInputException("Input length = 1")
  public static Object overwritten_after_reader() throws Exception { Path p = abc("h"); Reader r = new InputStreamReader(new FileInputStream(p.toFile()), utf8()); Files.writeString(p, "\u00E9", StandardCharsets.ISO_8859_1); return r.read(); }
  // 122: the stream still reads the first file, which was rewritten before it was deleted.
  public static Object recreated_before_reader() throws Exception { Path p = abc("i"); InputStream in = new FileInputStream(p.toFile()); Files.writeString(p, "zz"); Files.delete(p); Files.writeString(p, "ABC"); return new InputStreamReader(in, utf8()).read(); }
  // 66
  public static Object stream_read_after_reader() throws Exception { InputStream in = fis("j"); Reader r = new InputStreamReader(in, utf8()); in.read(); return r.read(); }
  // -1: the reader took every byte.
  public static Object stream_read_after_reader_read() throws Exception { InputStream in = fis("k"); Reader r = new InputStreamReader(in, utf8()); r.read(); return in.read(); }
  public static Object resource_read_after_reader_read() throws Exception { InputStream in = res(); Reader r = new InputStreamReader(in, utf8()); r.read(); return in.read(); }
  // -1
  public static Object second_reader_of_a_stream() throws Exception { InputStream in = fis("l"); Reader first = new InputStreamReader(in, utf8()); Reader second = new InputStreamReader(in, utf8()); first.read(); return second.read(); }
  // IOException("Stream Closed"): the wrapper closed the file.
  public static Object stream_closed_by_a_wrapper() throws Exception { InputStream in = fis("m"); new BufferedInputStream(in).close(); return new InputStreamReader(in, utf8()).read(); }
  // A `CharBuffer` is not the empty text a model that reads a `String` took it for.
  private static CharBuffer cb(String text) { return CharBuffer.wrap(text); }
  public static Object buffer_write_string() throws Exception { Path p = Paths.get("w"); Files.writeString(p, cb("hello")); return Files.readString(p); }
  public static Object buffer_contains() { return "hello".contains(cb("ell")); }
  public static Object buffer_replace_target() { return "hello".replace(cb("l"), "x"); }
  public static Object buffer_replacement() { return "hello".replace("l", cb("x")); }
  public static Object buffer_delimiter_joining() { return java.util.stream.Stream.of("a", "b").collect(java.util.stream.Collectors.joining(cb(","))); }
  public static Object buffer_elements_joining() { return java.util.stream.Stream.of("a", "b").map(Probe::cb).collect(java.util.stream.Collectors.joining(",")); }
  public static Object buffer_join_varargs() { return String.join(",", cb("a"), cb("b")); }
  public static Object buffer_join_delimiter() { return String.join(cb("-"), "a", "b"); }
  public static Object buffer_join_list() { java.util.List<CharSequence> l = new java.util.ArrayList<>(); l.add(cb("a")); l.add("b"); return String.join(",", l); }
  public static Object buffer_writer_append() throws Exception { StringWriter w = new StringWriter(); w.append(cb("ab")); return w.toString(); }
  public static Object buffer_contains_reference() { java.util.function.Predicate<CharSequence> has = "hello"::contains; return has.test(cb("ell")); }
  // The buffer an encoder answers in is bounded like `ByteBuffer.allocate`. JDK 25 answers
  // 18000002. A decoder's answer is never longer than its input array, so has no such case.
  public static Object encode_over_the_buffer_bound() throws Exception { return StandardCharsets.UTF_16.newEncoder().encode(CharBuffer.wrap(new char[9_000_000])).remaining(); }
  // A `super` call runs the JDK's method, whatever the jar class overrides. JDK 25 answers in the
  // comments.
  static class SuperRead extends InputStreamReader {
    SuperRead(InputStream in) { super(in, utf8()); }
    public int read() throws IOException { return super.read(); }
  }
  static class SuperClose extends InputStreamReader {
    SuperClose(InputStream in) { super(in, utf8()); }
    public void close() throws IOException { super.close(); }
  }
  static class DeepClose extends SuperClose {
    DeepClose(InputStream in) { super(in); }
    public void close() throws IOException { super.close(); }
  }
  static class SameCtor extends InputStreamReader {
    SameCtor(InputStream in, CharsetDecoder d) { super(in, d); }
  }
  static class ClosingStream extends FileInputStream {
    ClosingStream(String name) throws Exception { super(abc(name).toFile()); }
    public void close() throws IOException { super.close(); }
  }
  static class Draining extends BufferedInputStream {
    Draining(InputStream in) { super(in); }
  }
  static class Counting extends FileInputStream {
    Counting(String name) throws Exception { super(abc(name).toFile()); }
    public int read() throws IOException { return super.read(); }
  }
  static class Appending extends StringWriter {
    public StringWriter append(CharSequence text) { return super.append(text); }
  }
  static class QuietStream extends FileInputStream {
    QuietStream(String name) throws Exception { super(abc(name).toFile()); }
    public void close() {}
  }
  // IOException("Stream Closed")
  public static Object super_read_of_a_closed_file() throws Exception { InputStream in = fis("sa"); Reader r = new SuperRead(in); in.close(); return r.read(); }
  // 88
  public static Object super_read_of_an_overwritten_file() throws Exception { Path p = abc("sb"); Reader r = new SuperRead(new FileInputStream(p.toFile())); Files.writeString(p, "XYZ"); return r.read(); }
  // IOException("Stream Closed")
  public static Object super_close_of_a_stream_before() throws Exception { InputStream in = new ClosingStream("sc"); in.close(); return new InputStreamReader(in, utf8()).read(); }
  public static Object super_close_of_a_stream_after() throws Exception { InputStream in = new ClosingStream("sd"); Reader r = new InputStreamReader(in, utf8()); in.close(); return r.read(); }
  // IOException("Stream closed")
  public static Object super_close_of_a_reader() throws Exception { Reader r = new SuperClose(fis("se")); r.close(); return new BufferedReader(r).readLine(); }
  public static Object super_close_two_levels() throws Exception { Reader r = new DeepClose(fis("sf")); r.close(); return new BufferedReader(r).readLine(); }
  // "ABC,null" and "65,null": the first reader took every byte.
  public static Object super_constructor_of_a_second_reader() throws Exception { InputStream in = fis("sg"); String a = new BufferedReader(new SameCtor(in, utf8())).readLine(); return a + "," + new BufferedReader(new SameCtor(in, utf8())).readLine(); }
  public static Object super_constructor_after_a_read() throws Exception { InputStream in = fis("sh"); int a = new InputStreamReader(in, utf8()).read(); return a + "," + new BufferedReader(new SameCtor(in, utf8())).readLine(); }
  // IOException("Stream Closed"): the wrapper closed the file.
  public static Object super_constructor_of_a_wrapper() throws Exception { InputStream in = fis("si"); new Draining(in).close(); return new InputStreamReader(in, utf8()).read(); }
  // -1: the reader took every byte.
  public static Object super_read_of_a_taken_stream() throws Exception { InputStream in = new Counting("sk"); Reader r = new InputStreamReader(in, utf8()); r.read(); return in.read(); }
  public static Object super_append_of_a_buffer() { Appending w = new Appending(); w.append(cb("ab")); return w.toString(); }
  // 65: the override runs, and nothing is closed.
  public static Object overridden_close_leaves_it_open() throws Exception { InputStream in = new QuietStream("sj"); in.close(); return new InputStreamReader(in, utf8()).read(); }
  // "a\nb\n" for each: the model holds no line of an `Iterable`.
  public static Object write_lines_of_buffers() throws Exception { Path p = Paths.get("wl"); Files.write(p, java.util.List.of(cb("a"), cb("b"))); return Files.exists(p) ? Files.readString(p) : ""; }
  public static Object write_lines_of_strings() throws Exception { Path p = Paths.get("ws"); Files.write(p, java.util.List.of("a", "b"), StandardCharsets.UTF_8); return Files.exists(p) ? Files.readString(p) : ""; }
  // A counted constructor leaves the stream as it was: 255 either way.
  public static Object stream_after_a_counted_reader() throws Exception {
    InputStream in = Probe.class.getResourceAsStream("/binary.dat");
    new InputStreamReader(in, utf8());
    return in.read();
  }
  // The plain case is answered, again after the same resource is opened again: nothing counted.
  public static Object resource_read_twice_through_decoder_readers() throws Exception {
    String text = "";
    for (int i = 0; i < 2; i++) {
      try (InputStream in = res(); BufferedReader r = new BufferedReader(new InputStreamReader(in, utf8()))) {
        text += r.readLine() + r.readLine() + ";";
      }
    }
    try (InputStream in = res()) { return text + in.read(); }
  }
}
"#;

/// Run `Probe.<name>()` on a fresh host: the answer and the unknown calls it counted.
fn run(name: &str) -> (Result<Value, String>, Vec<String>) {
    let fixture = javac_fixture::Fixture::build_with_lib(
        "charset_encoder_counted",
        &[("demo/Probe.java", PROBE)],
        &[
            ("settings.toml", &b"answer = 42\n"[..]),
            ("binary.dat", &[0xffu8, 65][..]),
        ],
    );
    let mut host = fixture.jar.seed_host(StdHost::new().with_sandbox_paths());
    let answer = fixture
        .jar
        .invoke_method_with_args(
            "demo/Probe",
            name,
            "()Ljava/lang/Object;",
            None,
            &[],
            &mut host,
        )
        .map_err(|error| format!("{error:?}"));
    let counted = host
        .unknown_host_calls()
        .into_iter()
        .map(|(call, _)| call)
        .collect();
    (answer, counted)
}

#[test]
fn what_the_models_do_not_cover_is_counted() {
    let cases: &[(&str, &str)] = &[
        (
            "low_level_encode",
            "java/nio/charset/CharsetEncoder#encode(Ljava/nio/CharBuffer;Ljava/nio/ByteBuffer;Z)Ljava/nio/charset/CoderResult;",
        ),
        (
            "low_level_decode",
            "java/nio/charset/CharsetDecoder#decode(Ljava/nio/ByteBuffer;Ljava/nio/CharBuffer;Z)Ljava/nio/charset/CoderResult;",
        ),
        (
            "encoder_flush",
            "java/nio/charset/CharsetEncoder#flush(Ljava/nio/ByteBuffer;)Ljava/nio/charset/CoderResult;",
        ),
        (
            "decoder_flush",
            "java/nio/charset/CharsetDecoder#flush(Ljava/nio/CharBuffer;)Ljava/nio/charset/CoderResult;",
        ),
        ("decoder_hash", "java/lang/Object#hashCode()I"),
        (
            "buffer_flip",
            "java/nio/ByteBuffer#flip()Ljava/nio/ByteBuffer;",
        ),
        (
            "buffer_put",
            "java/nio/ByteBuffer#put(B)Ljava/nio/ByteBuffer;",
        ),
        ("buffer_get_one", "java/nio/ByteBuffer#get()B"),
        (
            "buffer_slice",
            "java/nio/ByteBuffer#slice()Ljava/nio/ByteBuffer;",
        ),
        (
            "buffer_set_position",
            "java/nio/ByteBuffer#position(I)Ljava/nio/ByteBuffer;",
        ),
        (
            "buffer_equals",
            "java/nio/ByteBuffer#equals(Ljava/lang/Object;)Z",
        ),
        ("chars_get", "java/nio/CharBuffer#get()C"),
        ("chars_char_at", "java/nio/CharBuffer#charAt(I)C"),
        (
            "chars_of_builder",
            "java/nio/CharBuffer#wrap(Ljava/lang/CharSequence;)Ljava/nio/CharBuffer;",
        ),
        (
            "encode_replacement_char",
            "java/nio/CharBuffer#wrap(Ljava/lang/CharSequence;)Ljava/nio/CharBuffer;",
        ),
        (
            "can_encode_replacement_char",
            "java/nio/charset/CharsetEncoder#canEncode(Ljava/lang/CharSequence;)Z",
        ),
        (
            "decoder_replace_with_replacement_char",
            "java/nio/charset/CharsetDecoder#replaceWith(Ljava/lang/String;)Ljava/nio/charset/CharsetDecoder;",
        ),
        (
            "can_encode_builder",
            "java/nio/charset/CharsetEncoder#canEncode(Ljava/lang/CharSequence;)Z",
        ),
        (
            "writer_utf16_encoder",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_utf16le_encoder",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_latin1_encoder",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_ascii_encoder",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_utf8_encoder",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_encoder_to_file",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_encoder_after_encode",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "writer_encoder_after_failed_encode",
            "java/io/Writer#write(Ljava/lang/String;)V",
        ),
        (
            "reader_decoder_after_decode",
            "java/io/InputStreamReader#read()I",
        ),
        (
            "reader_decoder_after_failed_decode",
            "java/io/InputStreamReader#read()I",
        ),
        (
            "reader_decoder_taken_by_a_reader",
            "java/io/InputStreamReader#read()I",
        ),
        (
            "reader_decoder_decoded_after_reader",
            "java/nio/charset/CharsetDecoder#decode(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;",
        ),
        (
            "reader_decoder_reset_after_reader",
            "java/nio/charset/CharsetDecoder#reset()Ljava/nio/charset/CharsetDecoder;",
        ),
        (
            "writer_encoder_in_buffered_writer",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/nio/charset/CharsetEncoder;)V",
        ),
        (
            "writer_encoder_in_print_writer",
            "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/nio/charset/CharsetEncoder;)V",
        ),
        (
            "reader_malformed_replace",
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V",
        ),
        (
            "reader_malformed_ignore",
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V",
        ),
        (
            "reader_malformed_report",
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V",
        ),
        (
            "reader_malformed_resource",
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V",
        ),
        ("reader_supplementary_second_unit", "java/io/Reader#read()I"),
        (
            "reader_supplementary_second_unit_buffered",
            "java/io/BufferedReader#read()I",
        ),
        (
            // The reader decodes UTF-8 only: a UTF-16 decoder is not read as UTF-8.
            "unrelated_charset_decoder_in_reader",
            "java/io/InputStreamReader#read()I",
        ),
    ];
    for (name, expected) in cases {
        let (answer, counted) = run(name);
        assert!(
            counted.iter().any(|call| call == expected),
            "{name} counted {counted:?} (answer {answer:?})"
        );
    }
}

#[test]
fn a_decoder_reader_over_a_file_is_decided_on_its_bytes() {
    let mut answered = Vec::new();
    for name in [
        "file_latin1_report",
        "file_latin1_fresh",
        "file_latin1_replace",
        "file_latin1_ignore",
        "file_utf16",
        "file_writer_latin1",
        "file_read_one_byte",
        "file_read_one_byte_nio",
        "file_overwritten_after_open",
        "file_deleted_after_open",
    ] {
        let (answer, counted) = run(name);
        let reader = "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V";
        if !counted.iter().any(|call| call == reader) {
            answered.push(format!("{name} counted {counted:?} (answer {answer:?})"));
        }
    }
    assert!(answered.is_empty(), "{answered:#?}");
}

#[test]
fn an_unmodelled_answer_is_never_used_as_a_value() {
    // The call is counted and answers an object the jar then uses: the run stops, it does not
    // continue with a guess. (A counted call that answers a number, a char or a flag, such as
    // `get()` or `canEncode`, is counted in the test above and answers the neutral value.)
    for name in [
        "low_level_encode",
        "low_level_decode",
        "encoder_flush",
        "decoder_flush",
        "buffer_flip",
        "buffer_put",
        "buffer_slice",
        "buffer_set_position",
        "chars_of_builder",
        "encode_replacement_char",
        "decoder_replace_with_replacement_char",
    ] {
        let (answer, counted) = run(name);
        assert!(!counted.is_empty(), "{name}: nothing was counted");
        assert!(
            matches!(&answer, Err(error) if error.starts_with("UnknownValueUsed")),
            "{name}: {answer:?}"
        );
    }
}

#[test]
fn an_objects_text_class_and_unproven_types_are_counted_not_guessed() {
    for name in [
        "encoder_text",
        "encoder_class",
        "buffer_text",
        "chars_text",
        "chars_in_builder",
        "siblings",
    ] {
        let (answer, counted) = run(name);
        assert!(
            !counted.is_empty()
                || matches!(&answer, Err(error) if error.starts_with("UnknownValueUsed")),
            "{name}: neither counted nor refused: {answer:?}"
        );
        if let Ok(Value::Ref(Some(text))) = &answer {
            assert!(
                !text.contains("sun.nio") && !text.contains("java.nio.Heap"),
                "{name} invented {text}"
            );
        }
    }
}

#[test]
fn a_coder_a_stream_or_a_buffer_the_models_cannot_stand_for_is_counted() {
    const READER: &str =
        "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V";
    const WRITER: &str = "java/io/OutputStreamWriter#<init>(Ljava/io/OutputStream;Ljava/nio/charset/CharsetEncoder;)V";
    const JOIN: &str = "java/lang/String#join(Ljava/lang/CharSequence;[Ljava/lang/CharSequence;)Ljava/lang/String;";
    const CONTAINS: &str = "java/lang/String#contains(Ljava/lang/CharSequence;)Z";
    const REPLACE: &str = "java/lang/String#replace(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;";
    const COLLECT: &str =
        "java/util/stream/Stream#collect(Ljava/util/stream/Collector;)Ljava/lang/Object;";
    let cases: &[(&str, &str)] = &[
        ("custom_decoder_reader", READER),
        ("custom_encoder_writer", WRITER),
        ("custom_encoder_buffered_writer", WRITER),
        ("custom_encoder_writer_subclass", WRITER),
        ("custom_encoder_writer_reference", WRITER),
        ("closed_file_stream", READER),
        ("closed_nio_stream", READER),
        ("closed_resource_stream", READER),
        (
            "closed_stream_charset_reader",
            "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/Charset;)V",
        ),
        ("file_closed_after_reader", "java/io/Reader#read()I"),
        ("resource_closed_after_reader", "java/io/Reader#read()I"),
        (
            "file_closed_under_buffered_reader",
            "java/io/BufferedReader#readLine()Ljava/lang/String;",
        ),
        ("closed_reader_read_by_reference", "java/io/Reader#read()I"),
        ("overwritten_after_reader", "java/io/Reader#read()I"),
        ("recreated_before_reader", READER),
        ("stream_read_after_reader", "java/io/InputStream#read()I"),
        (
            "stream_read_after_reader_read",
            "java/io/InputStream#read()I",
        ),
        (
            "resource_read_after_reader_read",
            "java/io/InputStream#read()I",
        ),
        ("second_reader_of_a_stream", READER),
        ("stream_closed_by_a_wrapper", READER),
        (
            "buffer_write_string",
            "java/nio/file/Files#writeString(Ljava/nio/file/Path;Ljava/lang/CharSequence;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
        ),
        ("buffer_contains", CONTAINS),
        ("buffer_contains_reference", CONTAINS),
        ("buffer_replace_target", REPLACE),
        ("buffer_replacement", REPLACE),
        (
            "buffer_delimiter_joining",
            "java/util/stream/Collectors#joining(Ljava/lang/CharSequence;)Ljava/util/stream/Collector;",
        ),
        ("buffer_elements_joining", COLLECT),
        ("buffer_join_varargs", JOIN),
        ("buffer_join_delimiter", JOIN),
        (
            "buffer_join_list",
            "java/lang/String#join(Ljava/lang/CharSequence;Ljava/lang/Iterable;)Ljava/lang/String;",
        ),
        (
            "buffer_writer_append",
            "java/io/StringWriter#append(Ljava/lang/CharSequence;)Ljava/io/StringWriter;",
        ),
        (
            "encode_over_the_buffer_bound",
            "java/nio/charset/CharsetEncoder#encode(Ljava/nio/CharBuffer;)Ljava/nio/ByteBuffer;",
        ),
    ];
    let mut failed = Vec::new();
    for (name, expected) in cases {
        let (answer, counted) = run(name);
        if !counted.iter().any(|call| call == expected) {
            failed.push(format!("{name} counted {counted:?} (answer {answer:?})"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn the_plain_decoder_reader_is_answered_and_a_counted_one_leaves_its_stream() {
    let (answer, counted) = run("resource_read_twice_through_decoder_readers");
    assert_eq!(
        answer,
        Ok(Value::Ref(Some(
            "answer = 42null;answer = 42null;97".into()
        )))
    );
    assert!(counted.is_empty(), "{counted:?}");
    let (answer, _) = run("stream_after_a_counted_reader");
    assert!(
        matches!(&answer, Ok(value) if format!("{value:?}").contains("255")),
        "{answer:?}"
    );
}

#[test]
fn a_super_call_is_guarded_like_the_jdk_method_it_runs() {
    const BUFFERED: &str = "java/io/BufferedReader#readLine()Ljava/lang/String;";
    const READ: &str = "java/io/InputStreamReader#read()I";
    const READER: &str =
        "java/io/InputStreamReader#<init>(Ljava/io/InputStream;Ljava/nio/charset/CharsetDecoder;)V";
    let cases: &[(&str, &str)] = &[
        ("super_read_of_a_closed_file", READ),
        ("super_read_of_an_overwritten_file", READ),
        ("super_close_of_a_stream_before", READER),
        ("super_close_of_a_stream_after", "java/io/Reader#read()I"),
        ("super_close_of_a_reader", BUFFERED),
        ("super_close_two_levels", BUFFERED),
        ("super_constructor_of_a_second_reader", READER),
        ("super_constructor_after_a_read", READER),
        ("super_constructor_of_a_wrapper", READER),
        (
            "super_read_of_a_taken_stream",
            "java/io/FileInputStream#read()I",
        ),
        (
            "super_append_of_a_buffer",
            "java/io/StringWriter#append(Ljava/lang/CharSequence;)Ljava/io/StringWriter;",
        ),
        (
            "write_lines_of_buffers",
            "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
        ),
        (
            "write_lines_of_strings",
            "java/nio/file/Files#write(Ljava/nio/file/Path;Ljava/lang/Iterable;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;)Ljava/nio/file/Path;",
        ),
    ];
    let mut failed = Vec::new();
    for (name, expected) in cases {
        let (answer, counted) = run(name);
        if !counted.iter().any(|call| call == expected) {
            failed.push(format!("{name} counted {counted:?} (answer {answer:?})"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    let (answer, counted) = run("overridden_close_leaves_it_open");
    assert!(
        matches!(&answer, Ok(value) if format!("{value:?}").contains("65")),
        "{answer:?}"
    );
    assert!(counted.is_empty(), "{counted:?}");
}
