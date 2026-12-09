package demo;

import java.io.*;
import java.nio.charset.*;
import java.nio.file.*;
import java.util.Scanner;

/**
 * Review round 7's findings (round 8). Each `b…` body is one reproducer; `main` prints JDK 25's
 * answer for each as `name=answer` (java25-round8.txt). Run from a folder holding `config/`,
 * with `r8.txt` ("abc") on the class path.
 */
public class Round8 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon8");
  static final byte[] DATA = {1, 2, 3, 4, 5, 6, 7, 8};

  static Path file(String name, byte[] bytes) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.write(p,bytes); return p;
  }

  /** A mod's writer: it keeps what reaches its own `write`. */
  static final class Seen extends Writer {
    final StringBuilder text = new StringBuilder();
    @Override public void write(char[] c, int off, int len) { text.append(c, off, len); }
    @Override public void flush() {}
    @Override public void close() {}
  }
  /** A mod's output stream: it counts the bytes that reach it. */
  static final class Tally extends OutputStream {
    int bytes;
    @Override public void write(int b) { bytes++; }
  }
  /** A mod's filter that adds nothing. */
  static final class Plain extends FilterInputStream {
    Plain(InputStream in) { super(in); }
  }

  // --- F1: Reader/Writer constructors -------------------------------------------------------
  static Object bBrZero() throws IOException { return new BufferedReader(new StringReader("abc"), 0).readLine(); }
  static Object bBwZero() { return new BufferedWriter(new StringWriter(), 0); }
  static Object bBwNull() throws IOException { BufferedWriter w=new BufferedWriter((Writer) null); w.write("ok"); w.close(); return "wrote"; }
  static Object bOswNull() throws IOException { OutputStreamWriter w=new OutputStreamWriter((OutputStream) null); w.write("ok"); w.close(); return "wrote"; }
  static Object bBwMod() throws IOException { Seen s=new Seen(); BufferedWriter w=new BufferedWriter(s); w.write("hello"); w.close(); return s.text.toString(); }
  static Object bPwMod() throws IOException { Seen s=new Seen(); PrintWriter w=new PrintWriter(s); w.print("hello"); w.close(); return s.text.toString(); }
  static Object bOswMod() throws IOException { Tally t=new Tally(); OutputStreamWriter w=new OutputStreamWriter(t); w.write("hello"); w.close(); return t.bytes; }
  static Object bOswName() throws IOException {
    Path p=file("osw-name.txt", new byte[0]);
    try (var w=new OutputStreamWriter(new FileOutputStream(p.toFile()), "ISO-8859-1")) { w.write("é"); }
    return Files.readAllBytes(p).length;
  }
  static Object bPwName() throws IOException {
    Path p=file("pw-name.txt", new byte[0]);
    try (var w=new PrintWriter(p.toString(), "ISO-8859-1")) { w.print("é"); }
    return Files.readAllBytes(p).length;
  }
  static Object bOswEncoder() throws IOException {
    Path p=file("osw-encoder.txt", new byte[0]);
    try (var w=new OutputStreamWriter(new FileOutputStream(p.toFile()), StandardCharsets.ISO_8859_1.newEncoder())) { w.write("é"); }
    return Files.readAllBytes(p).length;
  }
  static Object bPwCharsetNull() throws IOException { Path p=file("pw-null.txt", new byte[0]); return new PrintWriter(p.toFile(), (Charset) null); }
  public static String brZero() { return quiet(Round8::bBrZero); }
  public static String bwZero() { return quiet(Round8::bBwZero); }
  public static String bwNull() { return quiet(Round8::bBwNull); }
  public static String oswNull() { return quiet(Round8::bOswNull); }
  public static String bwMod() { return quiet(Round8::bBwMod); }
  public static String pwMod() { return quiet(Round8::bPwMod); }
  public static String oswMod() { return quiet(Round8::bOswMod); }
  public static String oswName() { return quiet(Round8::bOswName); }
  public static String pwName() { return quiet(Round8::bPwName); }
  public static String oswEncoder() { return quiet(Round8::bOswEncoder); }
  public static String pwCharsetNull() { return quiet(Round8::bPwCharsetNull); }

  // --- F2: malformed UTF-8 --------------------------------------------------------------------
  static String chars(Reader r) throws IOException {
    StringBuilder out=new StringBuilder(); int c, n=0;
    while ((c=r.read()) != -1) { out.append(n++ == 0 ? "" : ",").append(Integer.toHexString(c)); }
    r.close(); return n+":"+out;
  }
  static Object bFileReaderMalformed() throws IOException {
    Path p=file("bad4.txt", new byte[] {(byte) 0xF0, (byte) 0x90, (byte) 0x80, 'a'});
    return chars(new FileReader(p.toFile()));
  }
  static Object bReaderUtf8Malformed() throws IOException {
    Path p=file("bad2.txt", new byte[] {(byte) 0xE2, (byte) 0x82, 'a'});
    return chars(new InputStreamReader(new FileInputStream(p.toFile()), StandardCharsets.UTF_8));
  }
  static Object bFileReaderSurrogate() throws IOException {
    Path p=file("bad3.txt", new byte[0]);
    try (var out=new FileOutputStream(p.toFile())) { out.write(new byte[] {(byte) 0xED, (byte) 0xA0, (byte) 0x80}); }
    return chars(new FileReader(p.toFile()));
  }
  /** Non-blocking 1: a valid file holding a literal U+FFFD, through a strict UTF-8 decoder. */
  static Object bDecoderLiteralFffd() throws IOException {
    Path p=file("fffd.txt", new byte[] {(byte) 0xEF, (byte) 0xBF, (byte) 0xBD, 'a'});
    CharsetDecoder strict=StandardCharsets.UTF_8.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT);
    return chars(new InputStreamReader(new FileInputStream(p.toFile()), strict));
  }
  /** The same strict decoder over malformed bytes (JDK 25: `MalformedInputException`). */
  static Object bDecoderMalformed() throws IOException {
    Path p=file("bad-strict.txt", new byte[] {'a', (byte) 0xFF, 'b'});
    CharsetDecoder strict=StandardCharsets.UTF_8.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT);
    return chars(new InputStreamReader(new FileInputStream(p.toFile()), strict));
  }
  public static String fileReaderMalformed() { return show(Round8::bFileReaderMalformed); }
  public static String readerUtf8Malformed() { return show(Round8::bReaderUtf8Malformed); }
  public static String fileReaderSurrogate() { return show(Round8::bFileReaderSurrogate); }
  public static String decoderLiteralFffd() { return show(Round8::bDecoderLiteralFffd); }
  public static String decoderMalformed() { return show(Round8::bDecoderMalformed); }

  // --- F3: counted primitive results ------------------------------------------------------------
  /** A jar filter read through `InputStream` in a loop (JDK 25: 8 bytes). */
  static Object bModFilterLoop() throws IOException {
    InputStream in=new Plain(new ByteArrayInputStream(DATA));
    byte[] b=new byte[3]; int n, total=0;
    while ((n=in.read(b, 0, 3)) != -1) total+=n;
    return total;
  }
  /** A JDK filter over a file stream, whose constructor is counted (JDK 25: 2 bytes). */
  static Object bCountedFilterLoop() throws IOException {
    Path p=file("loop.bin", new byte[] {1, 2});
    InputStream in=new BufferedInputStream(new FileInputStream(p.toFile()));
    byte[] b=new byte[4]; int n, total=0;
    while ((n=in.read(b)) != -1) total+=n;
    return total;
  }
  public static String modFilterLoop() { return show(Round8::bModFilterLoop); }
  public static String countedFilterLoop() { return show(Round8::bCountedFilterLoop); }

  // --- Non-blocking 2 to 4 ----------------------------------------------------------------------
  /** 2: a reader the model counts must not drain the resource (JDK 25: 'a', 97). */
  static Object bResourceUndrained() throws IOException {
    InputStream in=Round8.class.getResourceAsStream("/r8.txt");
    new InputStreamReader(in, StandardCharsets.ISO_8859_1);
    return in.read();
  }
  /** 3: the bytes of a Latin-1 writer over a byte array (JDK 25: 1). */
  static Object bBaosLatin() throws IOException {
    ByteArrayOutputStream out=new ByteArrayOutputStream();
    try (var w=new OutputStreamWriter(out, StandardCharsets.ISO_8859_1)) { w.write("é"); }
    return out.toByteArray().length;
  }
  /** 4: a `Scanner` over a directory (JDK 25: `FileNotFoundException`, the OS's text). */
  static Object bScannerDir() throws IOException {
    Files.createDirectories(D.resolve("scan-dir"));
    return new Scanner(D.resolve("scan-dir").toFile()).hasNext();
  }
  public static String resourceUndrained() { return show(Round8::bResourceUndrained); }
  public static String baosLatin() { return show(Round8::bBaosLatin); }
  public static String scannerDir() { return show(Round8::bScannerDir); }

  /** JDK 25's answer for every body, `name=answer`, in this order. */
  public static void main(String[] args) throws Exception {
    Object[][] all = {
      {"brZero", (X) Round8::bBrZero}, {"bwZero", (X) Round8::bBwZero},
      {"bwNull", (X) Round8::bBwNull}, {"oswNull", (X) Round8::bOswNull},
      {"bwMod", (X) Round8::bBwMod}, {"pwMod", (X) Round8::bPwMod}, {"oswMod", (X) Round8::bOswMod},
      {"oswName", (X) Round8::bOswName}, {"pwName", (X) Round8::bPwName},
      {"oswEncoder", (X) Round8::bOswEncoder}, {"pwCharsetNull", (X) Round8::bPwCharsetNull},
      {"fileReaderMalformed", (X) Round8::bFileReaderMalformed},
      {"readerUtf8Malformed", (X) Round8::bReaderUtf8Malformed},
      {"fileReaderSurrogate", (X) Round8::bFileReaderSurrogate},
      {"decoderLiteralFffd", (X) Round8::bDecoderLiteralFffd},
      {"decoderMalformed", (X) Round8::bDecoderMalformed},
      {"modFilterLoop", (X) Round8::bModFilterLoop}, {"countedFilterLoop", (X) Round8::bCountedFilterLoop},
      {"resourceUndrained", (X) Round8::bResourceUndrained}, {"baosLatin", (X) Round8::bBaosLatin},
      {"scannerDir", (X) Round8::bScannerDir},
    };
    for (Object[] row : all) {
      X body=(X) row[1];
      String answer=show(body);
      System.out.println(row[0] + "=" + (answer.startsWith("java.io.") && answer.contains("@") ? "object" : answer));
    }
  }
}
