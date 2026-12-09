package demo;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;

/**
 * Fileio round 11: the JDK file I/O four real-pack mods' Mixin config plugins do at config
 * selection (kiwi's `File.listFiles`, Packet Fixer's `Properties` round trip, ZFastNoise's
 * night-config save). Each `b…` body is one reproducer; `main` prints JDK 25's answer for each
 * as `name=answer` (java25-round11.txt). Run from an empty folder.
 */
public class Round11 {
  interface X { Object run() throws Exception; }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon11");

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }
  static String names(File[] files) {
    if (files == null) return "null";
    StringBuilder out = new StringBuilder("[");
    for (File f : files) out.append(out.length() > 1 ? "," : "").append(f.getPath());
    return out.append(']').toString();
  }

  // --- kiwi: `File.list`/`listFiles` ---------------------------------------------------------
  // A folder that does not exist (kiwi's `kiwipacks`), with kiwi's filter: `null`, filter never called.
  static Object bListMissing() {
    return names(new File(D.toFile(), "kiwipacks").listFiles(f -> f.isDirectory() || f.getName().endsWith(".zip")));
  }
  static Object bListMissingNames() { return Arrays.toString(new File("hon11/kiwipacks2").list()); }
  // A regular file is no folder: `null`.
  static Object bListRegularFile() throws IOException {
    return Arrays.toString(file("plain.txt", "x").toFile().list()) + "/" + names(D.resolve("plain.txt").toFile().listFiles());
  }
  // An empty folder: empty arrays, every overload, the filters never called.
  static Object bListEmpty() throws IOException {
    Files.createDirectories(D.resolve("empty"));
    File dir = D.resolve("empty").toFile();
    return dir.list().length + "," + dir.list((d, n) -> true).length + "," + dir.listFiles().length + ","
        + dir.listFiles(f -> true).length + "," + dir.listFiles((d, n) -> true).length + ","
        + names(dir.listFiles((FileFilter) null));
  }
  // One entry and no filter: the order cannot matter.
  static Object bListOne() throws IOException {
    Files.createDirectories(D.resolve("one"));
    Files.writeString(D.resolve("one/a.txt"), "a");
    File dir = new File("hon11/one");
    return Arrays.toString(dir.list()) + "/" + names(dir.listFiles()) + "/" + names(dir.listFiles((FileFilter) null));
  }
  // A folder below a folder `mkdirs` made is an entry.
  static Object bListOneDir() throws IOException {
    new File("hon11/nest/inner/deep").mkdirs();
    return names(new File("hon11/nest").listFiles());
  }
  // Counted: two entries (the order is the file system's), one entry with a filter (mod code).
  static Object bListTwo() throws IOException {
    Files.createDirectories(D.resolve("two"));
    Files.writeString(D.resolve("two/a.txt"), "a");
    Files.writeString(D.resolve("two/b.txt"), "b");
    return new File("hon11/two").list().length;
  }
  static Object bListOneFiltered() throws IOException {
    Files.createDirectories(D.resolve("onef"));
    Files.writeString(D.resolve("onef/a.zip"), "a");
    return new File("hon11/onef").listFiles(f -> f.getName().endsWith(".zip")).length;
  }

  // --- Packet Fixer: `Properties` read through a stream it never closes, then saved ----------
  // JDK 25: the write-open truncates and writes; the open reader changes nothing in the file.
  static Object bReaderThenWriter() throws IOException {
    File dir = new File("hon11");
    if (!dir.exists()) dir.mkdirs();
    File f = new File(dir, "pf.properties");
    if (!f.exists()) f.createNewFile();
    Properties props = new Properties();
    props.load(Files.newInputStream(f.toPath()));
    try (OutputStream out = Files.newOutputStream(f.toPath())) {
      out.write("k=v\n".getBytes(StandardCharsets.UTF_8));
    }
    return Files.readString(f.toPath()).trim() + "/" + props.size();
  }
  // The same through `FileInputStream`/`FileOutputStream`, and `FileReader`/`FileWriter`.
  static Object bReaderThenStreams() throws IOException {
    Path p = file("rs.txt", "old");
    var in = new FileInputStream(p.toFile());
    int first = in.read();
    try (var out = new FileOutputStream(p.toFile())) { out.write('n'); }
    var reader = new FileReader(p.toFile());
    int second = reader.read();
    try (var w = new FileWriter(p.toFile())) { w.write("w"); }
    return first + "/" + second + "/" + Files.readString(p);
  }
  // Counted: the reader's own read after the write-open (it reads the new bytes from its old
  // position, which the model does not follow).
  static Object bReaderAfterWriter() throws IOException {
    Path p = file("ra.txt", "abc");
    var in = new FileInputStream(p.toFile());
    in.read();
    try (var out = new FileOutputStream(p.toFile())) { out.write(new byte[] {'x', 'y', 'z'}); }
    return in.read();
  }
  // Still counted: a writer open over the file, and a whole-file write under a reader.
  static Object bWriterThenWriter() throws IOException {
    Path p = file("ww.txt", "a");
    try (var first = new FileOutputStream(p.toFile())) {
      try (var second = new FileOutputStream(p.toFile())) { second.write('b'); }
      first.write('c');
    }
    return Files.readString(p);
  }
  static Object bReaderThenWriteString() throws IOException {
    Path p = file("rw.txt", "a");
    var in = new FileInputStream(p.toFile());
    in.read();
    Files.writeString(p, "b");
    return Files.readString(p);
  }

  // `write(byte[])` through `OutputStream` (how Packet Fixer's `Files.newOutputStream` stream is
  // written): `FileOutputStream`'s override and the channel stream's inherited body write the
  // same bytes; closed, an empty array still returns and a byte fails with each class's text.
  static Object bOutputStreamWrite() throws IOException {
    Path p = file("osw.bin", "");
    OutputStream channel = Files.newOutputStream(p);
    channel.write("ab".getBytes(StandardCharsets.UTF_8));
    channel.close();
    Path q = file("osw2.bin", "");
    OutputStream plain = new FileOutputStream(q.toFile());
    plain.write("cd".getBytes(StandardCharsets.UTF_8));
    plain.close();
    return Files.readString(p) + Files.readString(q) + "/" + show(() -> { plain.write(new byte[0]); return "ok"; })
        + "/" + show(() -> { plain.write(new byte[1]); return "ok"; })
        + "/" + show(() -> { channel.write(new byte[0]); return "ok"; })
        + "/" + show(() -> { channel.write(new byte[1]); return "ok"; });
  }

  // --- ZFastNoise: night-config's `REPLACE_ATOMIC` save ---------------------------------------
  // `newBufferedWriter(path, UTF_8, WRITE, CREATE, TRUNCATE_EXISTING)` is the default open.
  static Object bWriterOptions() throws IOException {
    Path p = file("nc.toml", "old");
    try (var w = Files.newBufferedWriter(p, StandardCharsets.UTF_8, StandardOpenOption.WRITE,
        StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING)) { w.write("a = 1"); }
    return Files.readString(p);
  }
  // `Files.move(tmp, file, ATOMIC_MOVE)` onto an existing file in the same folder: `rename`.
  static Object bAtomicSibling() throws IOException {
    Path target = file("z.toml", "");
    Path tmp = file("z.toml.new.tmp", "b = 2");
    Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE);
    return Files.readString(target) + "/" + Files.exists(tmp);
  }
  // Counted still: an atomic move onto an existing file in another folder (another file
  // system, `EXDEV`, is possible there).
  static Object bAtomicAcross() throws IOException {
    Path target = file("x.toml", "");
    Files.createDirectories(D.resolve("sub"));
    Path tmp = Files.writeString(D.resolve("sub/x.toml"), "c = 3");
    Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE);
    return Files.readString(target);
  }

  public static String listMissing() { return show(Round11::bListMissing); }
  public static String listMissingNames() { return show(Round11::bListMissingNames); }
  public static String listRegularFile() { return show(Round11::bListRegularFile); }
  public static String listEmpty() { return show(Round11::bListEmpty); }
  public static String listOne() { return show(Round11::bListOne); }
  public static String listOneDir() { return show(Round11::bListOneDir); }
  public static String listTwo() { return show(Round11::bListTwo); }
  public static String listOneFiltered() { return show(Round11::bListOneFiltered); }
  public static String readerThenWriter() { return show(Round11::bReaderThenWriter); }
  public static String readerThenStreams() { return show(Round11::bReaderThenStreams); }
  public static String readerAfterWriter() { return show(Round11::bReaderAfterWriter); }
  public static String writerThenWriter() { return show(Round11::bWriterThenWriter); }
  public static String readerThenWriteString() { return show(Round11::bReaderThenWriteString); }
  public static String outputStreamWrite() { return show(Round11::bOutputStreamWrite); }
  public static String writerOptions() { return show(Round11::bWriterOptions); }
  public static String atomicSibling() { return show(Round11::bAtomicSibling); }
  public static String atomicAcross() { return show(Round11::bAtomicAcross); }
  // Counted, and not in `main` (its answer is whatever the loader put there): the loader's own
  // `config` folder, which the model knows only in part.
  public static String listConfig() { return show(() -> new File("config").list().length); }

  // Two invocations on one host: a reader left open at the end of the first (rule 5), then a
  // write-open (answered) or a whole-file read (counted: the reader still holds the file).
  public static String leaveReaderOpen() { return show(() -> { var in = new FileInputStream(file("left.txt", "l").toFile()); return in.read(); }); }
  public static String writeAfterLeftOpen() { return show(() -> { try (var out = new FileOutputStream("hon11/left.txt")) { out.write('m'); } return Files.readString(Path.of("hon11/left.txt")); }); }
  public static String readAfterLeftOpen() { return show(() -> Files.readString(Path.of("hon11/left.txt"))); }

  public static void main(String[] args) throws Exception {
    for (String name : new String[] {"listMissing", "listMissingNames", "listRegularFile", "listEmpty", "listOne",
        "listOneDir", "listTwo", "listOneFiltered", "readerThenWriter", "readerThenStreams", "readerAfterWriter",
        "writerThenWriter", "readerThenWriteString", "outputStreamWrite", "writerOptions", "atomicSibling", "atomicAcross"}) {
      System.out.println(name + "=" + Round11.class.getMethod(name).invoke(null));
    }
    System.out.println("leaveReaderOpen=" + leaveReaderOpen());
    System.out.println("writeAfterLeftOpen=" + writeAfterLeftOpen());
    System.out.println("readAfterLeftOpen=" + readAfterLeftOpen());
  }
}
