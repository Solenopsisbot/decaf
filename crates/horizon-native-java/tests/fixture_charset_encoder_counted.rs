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
  public static Object unrelated_charset_decoder_in_reader() throws Exception {
    return new InputStreamReader(Probe.class.getResourceAsStream("/settings.toml"), StandardCharsets.UTF_16.newDecoder()).read();
  }
}
"#;

/// Run `Probe.<name>()` on a fresh host: the answer and the unknown calls it counted.
fn run(name: &str) -> (Result<Value, String>, Vec<String>) {
    let fixture = javac_fixture::Fixture::build_with_lib(
        "charset_encoder_counted",
        &[("demo/Probe.java", PROBE)],
        &[("settings.toml", b"answer = 42\n")],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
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
