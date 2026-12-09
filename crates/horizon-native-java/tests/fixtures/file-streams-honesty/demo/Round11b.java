package demo;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;

/**
 * Fileio round 11b: the review of round 11's reader retirement and raw-stream writes (and
 * round 11c's `Files.write(Path, Iterable, ..)` line sources). Each `b…`
 * body is one reproducer; `main` prints JDK 25's answer for each as `name=answer`
 * (java25-round11b.txt). Run from an empty folder. The Gson and `JsonParser` reads of a retired
 * reader are `Round11bGson` (compiled against signature-only Gson copies).
 */
public class Round11b {
  interface X { Object run() throws Exception; }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon11b");

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }

  // --- B2 and NB5: a null array written to a raw file stream (counted) -------------------------
  // `OutputStream.write(byte[])` and `FileOutputStream.write(byte[])` both start
  // `aload_1; arraylength`: the JVM's helpful NPE, naming the parameter.
  static Object bNullWriteChannel() throws IOException {
    OutputStream out = Files.newOutputStream(file("nwc.bin", ""));
    byte[] none = null;
    try { out.write(none); return "wrote"; }
    catch (NullPointerException e) { return "NPE:" + e.getMessage(); }
    finally { out.close(); }
  }
  static Object bNullWritePlain() throws IOException {
    FileOutputStream out = new FileOutputStream(file("nwp.bin", "").toFile());
    byte[] none = null;
    try { out.write(none); return "wrote"; }
    catch (NullPointerException e) { return "NPE:" + e.getMessage(); }
    finally { out.close(); }
  }
  // `ChannelOutputStream.write(null, 0, 0)`: the helpful NPE again (a `FileOutputStream`'s is
  // native and bare; both are counted).
  static Object bNullWriteRange() throws IOException {
    OutputStream out = Files.newOutputStream(file("nwr.bin", ""));
    byte[] none = null;
    try { out.write(none, 0, 0); return "wrote"; }
    catch (NullPointerException e) { return "NPE:" + e.getMessage(); }
    finally { out.close(); }
  }

  // --- NB2: an open the options refuse retires nothing (exact) --------------------------------
  // `READ` fails `newOutputStream` before it opens anything; the reader goes on reading.
  static Object bRefusedOpenKeepsReader() throws IOException {
    Path p = file("ro.txt", "abc");
    var in = new FileInputStream(p.toFile());
    int a = in.read();
    String refused = show(() -> Files.newOutputStream(p, StandardOpenOption.READ));
    int b = in.read();
    in.close();
    return a + "/" + refused + "/" + b;
  }

  // --- NB3: `close` of a retired reader (exact, and sets no epoch) ----------------------------
  // A wrapper over the reader closes both; a second `close` does nothing. A second reader over
  // the file would be counted (rule 4), so each holder is one chain.
  static Object bCloseRetiredReader() throws IOException {
    Path p = file("cr.txt", "x");
    var reader = new BufferedReader(new FileReader(p.toFile()));
    try (var out = new FileOutputStream(p.toFile())) { out.write('y'); }
    reader.close();
    reader.close();
    Path q = file("cr2.txt", "u");
    var in = new FileInputStream(q.toFile());
    try (var w = new FileWriter(q.toFile())) { w.write("v"); }
    in.close();
    return Files.readString(p) + Files.readString(q) + "/" + Files.exists(D.resolve("cr-missing.txt"));
  }

  // --- NB4: an atomic move across folders onto a missing target (counted) ---------------------
  static Object bAtomicAcrossMissing() throws IOException {
    Files.createDirectories(D.resolve("sub"));
    Path tmp = Files.writeString(D.resolve("sub/m.toml"), "m = 1");
    Path target = D.resolve("m.toml");
    Files.deleteIfExists(target);
    Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE);
    return Files.readString(target);
  }

  // --- ferrite-core: `Files.write(Path, Iterable, [Charset,] OpenOption...)` -----------------
  // Each element's `String.valueOf` and `System.lineSeparator()`, through a UTF-8 encoder.
  static String shown(Path p) throws IOException { return Files.readString(p).replace("\n", "|"); }
  static Object bWriteLines() throws IOException {
    Path p = file("wl.properties", "old");
    Files.write(p, java.util.List.of("a = 1", "b"));
    return shown(p);
  }
  static Object bWriteLinesCharset() throws IOException {
    Path p = file("wlc.txt", "old");
    var lines = new java.util.ArrayList<String>();
    lines.add("x");
    lines.add(null);
    lines.add("");
    Files.write(p, lines, StandardCharsets.UTF_8, StandardOpenOption.CREATE,
        StandardOpenOption.TRUNCATE_EXISTING, StandardOpenOption.WRITE);
    return shown(p);
  }
  static Object bWriteLinesEmpty() throws IOException {
    Path p = file("wle.txt", "old");
    Files.write(p, java.util.List.of());
    // `readAllBytes` (modelled), not `Files.size` (counted since round 4): the length is 0.
    return "[" + shown(p) + "]" + Files.readAllBytes(p).length;
  }
  // Counted: another `CharSequence`, another charset, an `APPEND`.
  static Object bWriteLinesBuilder() throws IOException {
    Path p = file("wlb.txt", "");
    Files.write(p, java.util.List.of(new StringBuilder("s")));
    return shown(p);
  }
  // A raw list holding a non-`CharSequence` (an enum constant): JDK 25's `checkcast` throws
  // after the open truncated the file. The runtime holds the constant as a marker `Ref`, which
  // must never be written as its marker text.
  @SuppressWarnings({"unchecked", "rawtypes"})
  static Object bWriteLinesEnum() throws IOException {
    Path p = file("wlx.txt", "old");
    java.util.List raw = new java.util.ArrayList();
    raw.add(StandardOpenOption.APPEND);
    try { Files.write(p, raw); return "wrote:" + shown(p); }
    catch (ClassCastException e) { return "CCE"; }
  }
  static Object bWriteLinesLatin() throws IOException {
    Path p = file("wll.txt", "");
    Files.write(p, java.util.List.of("\u00e9"), StandardCharsets.ISO_8859_1);
    return Files.size(p);
  }
  static Object bWriteLinesAppend() throws IOException {
    Path p = file("wla.txt", "a|");
    Files.write(p, java.util.List.of("b"), StandardOpenOption.APPEND);
    return shown(p);
  }

  // --- ferrite-core's save: `props.load(Files.newInputStream(p))` never closes its stream, then
  // a whole-file write over the same file. Rule 4: only a reader holds it, so the write goes
  // ahead, and the reader retires once it went through.
  static Object bWriteLinesOverLeakedReader() throws IOException {
    Path p = file("fc.properties", "a=false\n");
    var props = new java.util.Properties();
    props.load(Files.newInputStream(p));
    var lines = new java.util.ArrayList<String>();
    lines.add("# c");
    lines.add("a = " + props.getProperty("a"));
    Files.write(p, lines);
    return shown(p);
  }
  static Object bWriteStringOverLeakedReader() throws IOException {
    Path p = file("ws.txt", "old");
    var in = new FileInputStream(p.toFile());
    int first = in.read();
    Files.writeString(p, "new");
    return first + "/" + shown(p);
  }
  // Counted: a read of the reader the write retired (JDK 25 reads the new file's `e`).
  static Object bReaderAfterWholeWrite() throws IOException {
    Path p = file("rw.txt", "old");
    var in = new FileInputStream(p.toFile());
    int first = in.read();
    Files.write(p, java.util.List.of("new"));
    return first + "/" + in.read();
  }
  // Exact: a whole-file write JDK 25 refuses before it opens the file leaves the reader readable.
  static Object bRefusedWriteKeepsReader() throws IOException {
    Path p = file("rk.txt", "ab");
    var in = new FileInputStream(p.toFile());
    int first = in.read();
    String refused;
    try { Files.write(p, java.util.List.of("x"), StandardOpenOption.READ); refused = "wrote"; }
    catch (IllegalArgumentException e) { refused = e.getClass().getName() + ":" + e.getMessage(); }
    return first + "/" + refused + "/" + in.read();
  }

  public static String writeLinesOverLeakedReader() { return show(Round11b::bWriteLinesOverLeakedReader); }
  public static String writeStringOverLeakedReader() { return show(Round11b::bWriteStringOverLeakedReader); }
  public static String readerAfterWholeWrite() { return show(Round11b::bReaderAfterWholeWrite); }
  public static String refusedWriteKeepsReader() { return show(Round11b::bRefusedWriteKeepsReader); }
  public static String writeLines() { return show(Round11b::bWriteLines); }
  public static String writeLinesCharset() { return show(Round11b::bWriteLinesCharset); }
  public static String writeLinesEmpty() { return show(Round11b::bWriteLinesEmpty); }
  public static String writeLinesBuilder() { return show(Round11b::bWriteLinesBuilder); }
  public static String writeLinesEnum() { return show(Round11b::bWriteLinesEnum); }
  public static String writeLinesLatin() { return show(Round11b::bWriteLinesLatin); }
  public static String writeLinesAppend() { return show(Round11b::bWriteLinesAppend); }
  public static String nullWriteChannel() { return show(Round11b::bNullWriteChannel); }
  public static String nullWritePlain() { return show(Round11b::bNullWritePlain); }
  public static String nullWriteRange() { return show(Round11b::bNullWriteRange); }
  public static String refusedOpenKeepsReader() { return show(Round11b::bRefusedOpenKeepsReader); }
  public static String closeRetiredReader() { return show(Round11b::bCloseRetiredReader); }
  // --- Round 11c: `Files.write(Path, Iterable, ..)` answers only the JDK lists of
  // `FILES_WRITE_LINE_SOURCES`, whose order is their own and whose iteration runs no mod code.
  // Exact: every listed list kind, written one after another over one file.
  static Object cListKinds() throws IOException {
    Path p = file("lk.txt", "old");
    StringBuilder out = new StringBuilder();
    var linked = new java.util.LinkedList<String>();
    linked.add("l1");
    linked.add("l2");
    for (Iterable<String> lines : java.util.List.<Iterable<String>>of(linked,
        java.util.Arrays.asList("a1", "a2"), java.util.Collections.singletonList("s1"),
        java.util.List.of("n1", "n2", "n3"), java.util.Collections.<String>emptyList())) {
      Files.write(p, lines);
      out.append(shown(p)).append('/');
    }
    return out;
  }
  // Counted: hash- and identity-ordered sets, whatever wraps them (JDK 25's order is the
  // table's), and a stale `subList` (JDK 25: `READ`'s refusal, before any iteration).
  static Object cWrappedSetOf() throws IOException {
    Files.write(file("ws1.txt", ""), java.util.Collections.unmodifiableSet(java.util.Set.of("a", "b", "c")));
    return "wrote";
  }
  static Object cSynchronizedSetOf() throws IOException {
    Files.write(file("ws2.txt", ""), java.util.Collections.synchronizedSet(java.util.Set.of("a", "b", "c")));
    return "wrote";
  }
  static Object cNewKeySet() throws IOException {
    var keys = java.util.concurrent.ConcurrentHashMap.<String>newKeySet();
    keys.add("pear");
    keys.add("b");
    keys.add("apple");
    Files.write(file("ks1.txt", ""), keys);
    return "wrote";
  }
  static Object cMapKeySet() throws IOException {
    var map = new java.util.concurrent.ConcurrentHashMap<String, Integer>();
    map.put("pear", 1);
    map.put("b", 2);
    map.put("apple", 3);
    Files.write(file("ks2.txt", ""), map.keySet());
    return "wrote";
  }
  static Object cIdentitySet() throws IOException {
    var map = new java.util.IdentityHashMap<String, Integer>();
    map.put("a", 1);
    map.put("b", 2);
    map.put("c", 3);
    Files.write(file("is.txt", ""), map.keySet());
    return "wrote";
  }
  static Object cStaleSubList() throws IOException {
    var list = new java.util.ArrayList<String>();
    list.add("a");
    var sub = list.subList(0, 1);
    list.add("b");
    try { Files.write(file("sl.txt", ""), sub, StandardOpenOption.READ); return "wrote"; }
    catch (IllegalArgumentException e) { return e.getClass().getName() + ":" + e.getMessage(); }
  }

  public static String listKinds() { return show(Round11b::cListKinds); }
  public static String wrappedSetOf() { return show(Round11b::cWrappedSetOf); }
  public static String synchronizedSetOf() { return show(Round11b::cSynchronizedSetOf); }
  public static String newKeySet() { return show(Round11b::cNewKeySet); }
  public static String mapKeySet() { return show(Round11b::cMapKeySet); }
  public static String identitySet() { return show(Round11b::cIdentitySet); }
  public static String staleSubList() { return show(Round11b::cStaleSubList); }

  public static String atomicAcrossMissing() { return show(Round11b::bAtomicAcrossMissing); }

  // --- NB1: two invocations on one host. The first opens and closes a writer; the second holds
  // a reader open over the same file and then write-opens it (exact: the closed writer holds
  // nothing).
  public static String closedWriter() { return show(() -> { try (var w = new FileWriter(file("st.txt", "a").toFile())) { w.write("b"); } return Files.readString(D.resolve("st.txt")); }); }
  public static String readerThenWriterAfterClosedWriter() {
    return show(() -> {
      Path p = D.resolve("st.txt");
      var in = new FileInputStream(p.toFile());
      int first = in.read();
      try (var out = new FileOutputStream(p.toFile())) { out.write('c'); }
      return first + "/" + Files.readString(p);
    });
  }

  public static void main(String[] args) throws Exception {
    for (String name : new String[] {"nullWriteChannel", "nullWritePlain", "nullWriteRange",
        "refusedOpenKeepsReader", "closeRetiredReader", "atomicAcrossMissing", "closedWriter",
        "readerThenWriterAfterClosedWriter", "writeLines", "writeLinesCharset", "writeLinesEmpty",
        "writeLinesBuilder", "writeLinesEnum", "writeLinesLatin", "writeLinesAppend", "writeLinesOverLeakedReader",
        "writeStringOverLeakedReader", "readerAfterWholeWrite", "refusedWriteKeepsReader",
        "listKinds", "staleSubList"}) {
      System.out.println(name + "=" + Round11b.class.getMethod(name).invoke(null));
    }
  }
}
