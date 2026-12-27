package demo;
import java.io.*; import java.nio.charset.StandardCharsets; import java.nio.file.*;
/**
 * Review round 7 (docs/hotspot/sandbox.md, "Files"): the round-6 re-review's probes, one method
 * per finding, each run on a fresh host by `fixture_file_streams_honesty.rs`. Each probe's body
 * is a `b*` method. The probe method runs it through `quiet`, which gives "ok" for a normal
 * return (a counted call's placeholder included) and the exception otherwise; `main` prints
 * every body's own answer on JDK 25 (java25-round7.txt, `name=answer` per line). The test
 * checks the exact ones against that file and lists each counted call for the rest.
 * `R7Default` holds the probes on default-package classes (B1).
 */
public class Round7 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon7");
  static final byte[] DATA = {1, 2, 3, 4, 5, 6, 7, 8};

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }

  // --- B3: jar FilterInputStream subclasses ---------------------------------------------------
  /** Fills every read with 42, whatever it wraps. */
  public static final class Fill extends FilterInputStream {
    public Fill(InputStream in) { super(in); }
    @Override public int read(byte[] b, int off, int len) { for (int i=0;i<len;i++) b[off+i]=42; return len; }
  }
  /** Overrides nothing: every read goes through `FilterInputStream`'s own bodies. */
  public static final class Plain extends FilterInputStream {
    public Plain(InputStream in) { super(in); }
    void swap(InputStream other) { this.in = other; }
  }
  /** An inner jar filter's `read([BII)` override, reached through an outer one's `read([B)`. */
  static Object bStacked() throws IOException {
    byte[] b=new byte[3];
    int n=new Plain(new Fill(new ByteArrayInputStream(DATA))).read(b);
    return n+":"+b[0]+","+b[1]+","+b[2];
  }
  /** `this.in = other`: the next read is the other stream's. */
  static Object bReassigned() throws IOException {
    Plain p=new Plain(new ByteArrayInputStream(DATA));
    int first=p.read();
    p.swap(new ByteArrayInputStream(new byte[] {9, 9}));
    return first+","+p.read();
  }
  public static String stacked() { return quiet(Round7::bStacked); }
  public static String reassigned() { return quiet(Round7::bReassigned); }

  // --- B4: the JDK filters' own checks ---------------------------------------------------------
  static Object bBufferedZero() { return new BufferedInputStream(new ByteArrayInputStream(DATA), 0); }
  static Object bPushbackZero() { return new PushbackInputStream(new ByteArrayInputStream(DATA), 0); }
  static Object bBufferedNull() throws IOException { return new BufferedInputStream(null).read(); }
  static Object bPushbackNull() throws IOException { return new PushbackInputStream(null).read(); }
  static Object bDataNull() throws IOException { return new DataInputStream(null).read(); }
  public static String bufferedZero() { return quiet(Round7::bBufferedZero); }
  public static String pushbackZero() { return quiet(Round7::bPushbackZero); }
  public static String bufferedNull() { return quiet(Round7::bBufferedNull); }
  public static String pushbackNull() { return quiet(Round7::bPushbackNull); }
  public static String dataNull() { return quiet(Round7::bDataNull); }

  // --- B5: InputStreamReader's charset -----------------------------------------------------
  static Path latin() throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve("latin.txt"); Files.write(p, new byte[] {(byte) 0xE9, 'a'}); return p;
  }
  static Object bReaderCharset() throws IOException {
    try (var r=new InputStreamReader(new FileInputStream(latin().toFile()), StandardCharsets.ISO_8859_1)) { return r.read(); }
  }
  static Object bReaderName() throws IOException {
    try (var r=new InputStreamReader(new FileInputStream(latin().toFile()), "ISO-8859-1")) { return r.read(); }
  }
  public static String readerCharset() { return quiet(Round7::bReaderCharset); }
  public static String readerName() { return quiet(Round7::bReaderName); }

  // --- B6: null options --------------------------------------------------------------------
  static Object bExistsNullArray() throws IOException { return Files.exists(file("e.txt","e"), (LinkOption[]) null); }
  static Object bExistsNullOption() throws IOException { return Files.exists(file("e.txt","e"), (LinkOption) null); }
  static Object bIsDirectoryNull() throws IOException { return Files.isDirectory(file("e.txt","e"), (LinkOption) null); }
  static Object bCopyNullArray() throws IOException { return Files.copy(file("c.txt","c"), D.resolve("c2.txt"), (CopyOption[]) null); }
  static Object bMoveNullArray() throws IOException { return Files.move(file("m.txt","m"), D.resolve("m2.txt"), (CopyOption[]) null); }
  public static String existsNullArray() { return quiet(Round7::bExistsNullArray); }
  public static String existsNullOption() { return quiet(Round7::bExistsNullOption); }
  public static String isDirectoryNull() { return quiet(Round7::bIsDirectoryNull); }
  public static String copyNullArray() { return quiet(Round7::bCopyNullArray); }
  public static String moveNullArray() { return quiet(Round7::bMoveNullArray); }

  // --- B7: `File` with a null path ---------------------------------------------------------
  public static class NullFile extends File { public NullFile() { super((String) null); } }
  static Object bFileNull() { return new File((String) null); }
  static Object bFileChildNull() { return new File("hon7", (String) null); }
  static Object bFileParentChildNull() { return new File((File) null, (String) null); }
  static Object bFileSuperNull() { return new NullFile(); }
  /** A null parent is no parent (JDK 25: the child alone). */
  static Object bFileParentNull() { return new File((String) null, "hon7/x.txt").getPath(); }
  public static String fileNull() { return show(Round7::bFileNull); }
  public static String fileChildNull() { return show(Round7::bFileChildNull); }
  public static String fileParentChildNull() { return show(Round7::bFileParentChildNull); }
  public static String fileSuperNull() { return show(Round7::bFileSuperNull); }
  public static String fileParentNull() { return show(Round7::bFileParentNull); }

  // --- non-blocking ------------------------------------------------------------------------
  /** `try (fis; isr; br)`: closed outermost first, then each inner stream (already closed). */
  static Object bTryThree() throws IOException {
    Path p=file("t.txt","line\nnext\n");
    var fis=new FileInputStream(p.toFile()); var isr=new InputStreamReader(fis); var br=new BufferedReader(isr);
    try (fis; isr; br) { return br.readLine(); }
  }
  /** `Files.newOutputStream`'s stream is a channel stream (JDK 25: `sun.nio.ch.ChannelOutputStream`). */
  static Object bChannelClass() throws IOException {
    Files.createDirectories(D);
    try (var out=Files.newOutputStream(D.resolve("ch.bin"))) { return out.getClass().getName(); }
  }
  public static String tryThree() { return show(Round7::bTryThree); }
  public static String channelClass() { return quiet(Round7::bChannelClass); }

  /** JDK 25's answer for every body, `name=answer`, in this order. */
  public static void main(String[] args) throws Exception {
    Object[][] all = {
      {"stacked", (X) Round7::bStacked}, {"reassigned", (X) Round7::bReassigned},
      {"bufferedZero", (X) Round7::bBufferedZero}, {"pushbackZero", (X) Round7::bPushbackZero},
      {"bufferedNull", (X) Round7::bBufferedNull}, {"pushbackNull", (X) Round7::bPushbackNull},
      {"dataNull", (X) Round7::bDataNull},
      {"readerCharset", (X) Round7::bReaderCharset}, {"readerName", (X) Round7::bReaderName},
      {"existsNullArray", (X) Round7::bExistsNullArray}, {"existsNullOption", (X) Round7::bExistsNullOption},
      {"isDirectoryNull", (X) Round7::bIsDirectoryNull},
      {"copyNullArray", (X) Round7::bCopyNullArray}, {"moveNullArray", (X) Round7::bMoveNullArray},
      {"fileNull", (X) Round7::bFileNull}, {"fileChildNull", (X) Round7::bFileChildNull},
      {"fileParentChildNull", (X) Round7::bFileParentChildNull}, {"fileSuperNull", (X) Round7::bFileSuperNull},
      {"fileParentNull", (X) Round7::bFileParentNull},
      {"tryThree", (X) Round7::bTryThree}, {"channelClass", (X) Round7::bChannelClass},
    };
    for (Object[] probe : all) {
      String answer = show((X) probe[1]);
      // An object's identity hash is no answer: print its class.
      if (answer.contains("@")) answer = answer.substring(0, answer.indexOf('@'));
      System.out.println(probe[0] + "=" + answer);
    }
  }
}
