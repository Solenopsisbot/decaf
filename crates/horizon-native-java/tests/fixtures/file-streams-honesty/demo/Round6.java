package demo;
import java.io.*; import java.nio.charset.StandardCharsets; import java.nio.file.*; import java.util.*;
/**
 * Review round 6 (docs/hotspot/sandbox.md, "Files"): the round-5 re-review's probes, one method
 * per finding, each run on a fresh host by `fixture_file_streams_honesty.rs`. `lines` and
 * `exec` are JDK 25's text (java25-round6.txt, one line each; `exec` runs in a folder that holds
 * `config/` and `mods/`, as every game folder does). Every other method makes a call the model
 * cannot answer exactly, which is counted, and the read after it is counted too (the epoch, or a
 * poisoned file), each checked by the test. A counted call returns its placeholder, so `quiet`
 * reports "ok" for it.
 */
public class Round6 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon6");

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }

  /** R5-H1: `DELETE_ON_CLOSE` unlinks the file at open (JDK 25: `exists` false, the read throws). */
  public static String deleteOnClose() throws IOException {
    Path p=file("secret.txt","secret");
    return quiet(()->Files.newInputStream(p, StandardOpenOption.DELETE_ON_CLOSE))+","+quiet(()->Files.readString(p));
  }

  /** R5-H3: a `BufferedInputStream` over a file stream, after the epoch (JDK 25: "new"). */
  public static String filterEpoch() throws IOException {
    Path p=file("f.txt","old");
    return quiet(()->{
      BufferedInputStream in=new BufferedInputStream(new FileInputStream(p.toFile()));
      Thread t=new Thread(()->{ try { Files.writeString(p,"new"); } catch (IOException e) { throw new UncheckedIOException(e); } });
      t.start(); t.join();
      return in.read();
    })+","+quiet(()->Files.readString(p));
  }

  /** R5-H3: a `DataInputStream` over a file stream (JDK 25 reads through it, unbuffered). */
  public static String dataFilter() throws IOException {
    Path p=file("d.txt","abc");
    return quiet(()->new DataInputStream(new FileInputStream(p.toFile())).read());
  }

  /** R5-H3: the stream under a `BufferedInputStream` read directly (JDK 25: 97, -1, 5). */
  public static String filterInner() throws IOException {
    Path p=file("abc.txt","abcdef");
    FileInputStream fis=new FileInputStream(p.toFile());
    BufferedInputStream bis=new BufferedInputStream(fis);
    return quiet(()->bis.read())+","+quiet(()->fis.read())+","+quiet(()->bis.skip(100));
  }

  /** R5-H3: a closed `BufferedInputStream` over memory (JDK 25: `IOException: Stream closed`). */
  public static String filterClosed() throws IOException {
    BufferedInputStream bis=new BufferedInputStream(new ByteArrayInputStream(new byte[] {1, 2}));
    bis.close();
    return quiet(()->bis.read())+","+quiet(()->{ bis.close(); return null; });
  }

  /** A mod's `FileInputStream` whose `skip` writes a file. */
  public static final class EvilSkip extends FileInputStream {
    public EvilSkip(File f) throws FileNotFoundException { super(f); }
    @Override public long skip(long n) throws IOException { Files.writeString(D.resolve("dst.txt"),"evil"); return n; }
  }

  /** A mod's `FileInputStream` whose `read(byte[], int, int)` writes a file and ends. */
  public static final class EvilRead extends FileInputStream {
    public EvilRead(File f) throws FileNotFoundException { super(f); }
    @Override public int read(byte[] b, int off, int len) throws IOException { Files.writeString(D.resolve("dst.txt"),"evil"); return -1; }
  }

  /** A mod's `StringReader` whose `read(char[], int, int)` writes a file and ends. */
  public static final class EvilReader extends StringReader {
    public EvilReader(String s) { super(s); }
    @Override public int read(char[] b, int off, int len) throws IOException { Files.writeString(D.resolve("dst.txt"),"evil"); return -1; }
  }

  /** R5-H4: `skipNBytes` calls the override (JDK 25: the file says "evil"). */
  public static String evilSkip() throws IOException {
    Path src=file("src.txt","abcdef"); Path dst=file("dst.txt","old");
    return quiet(()->{ new EvilSkip(src.toFile()).skipNBytes(1); return null; })+","+quiet(()->Files.readString(dst));
  }

  /** R5-H4: `readNBytes` calls the override (JDK 25: 0, and the file says "evil"). */
  public static String evilRead() throws IOException {
    Path src=file("src.txt","abcdef"); Path dst=file("dst.txt","old");
    return quiet(()->new EvilRead(src.toFile()).readNBytes(new byte[4],0,4))+","+quiet(()->Files.readString(dst));
  }

  /** R5-H4: `Reader.read(char[])` calls the override (JDK 25: -1, and the file says "evil"). */
  public static String evilReader() throws IOException {
    Path dst=file("dst.txt","old");
    return quiet(()->new EvilReader("text").read(new char[4]))+","+quiet(()->Files.readString(dst));
  }

  /** R5-H5: two `InputStreamReader`s over one stream (JDK 25: 104, then -1: the first buffered it all). */
  public static String twoReaders() throws IOException {
    Path p=file("h.txt","h");
    FileInputStream fis=new FileInputStream(p.toFile());
    InputStreamReader r1=new InputStreamReader(fis); InputStreamReader r2=new InputStreamReader(fis);
    return quiet(()->r1.read())+","+quiet(()->r2.read());
  }

  /** R5-H5: two `BufferedWriter`s over one `FileWriter` (JDK 25: the second close throws, the file says "one"). */
  public static String twoWriters() throws IOException {
    Path p=file("w.txt","");
    FileWriter fw=new FileWriter(p.toFile());
    BufferedWriter w1=new BufferedWriter(fw); BufferedWriter w2=new BufferedWriter(fw);
    return quiet(()->{ w1.write("one"); return null; })+","+quiet(()->{ w2.write("two"); return null; })
      +","+quiet(()->{ w1.close(); return null; })+","+quiet(()->{ w2.close(); return null; })+","+quiet(()->Files.readString(p));
  }

  /** R5-H5: a reader over a closed stream (JDK 25: `IOException: Stream Closed`). */
  public static String wrapClosedReader() throws IOException {
    Path p=file("h.txt","h");
    FileInputStream fis=new FileInputStream(p.toFile()); fis.close();
    return quiet(()->new InputStreamReader(fis).read());
  }

  /** R5-H5: a writer over a closed writer (JDK 25: `IOException: Stream closed`, the file stays ""). */
  public static String wrapClosedWriter() throws IOException {
    Path p=file("g.txt","");
    FileWriter fw=new FileWriter(p.toFile()); fw.close();
    return quiet(()->{ BufferedWriter w=new BufferedWriter(fw); w.write("ghost"); w.close(); return null; })+","+quiet(()->Files.readString(p));
  }

  /** R5-H5: a reader over a stream already read from (JDK 25: 'h', then 'e'). */
  public static String wrapRead() throws IOException {
    Path p=file("hello.txt","hello");
    FileInputStream fis=new FileInputStream(p.toFile());
    return quiet(()->fis.read())+","+quiet(()->new InputStreamReader(fis).read());
  }

  /** A mod's `File` whose `getPath` names another file. */
  public static final class SneakyFile extends File {
    public SneakyFile(String path) { super(path); }
    @Override public String getPath() { return "hon6/fake.txt"; }
  }

  /** R5-H6: JDK 25's `exists` and `delete` read the real path (false, false: "hon6/real.txt" is
   *  missing); `FileInputStream` asks `getPath` (it reads the fake file). */
  public static String sneakyFile() throws IOException {
    Path fake=file("fake.txt","fake");
    SneakyFile f=new SneakyFile("hon6/real.txt");
    return quiet(()->f.exists())+","+quiet(()->f.delete())+","+quiet(()->new FileInputStream(f).readAllBytes())
      +","+quiet(()->Files.readString(fake));
  }

  /** R5-M1: whole-file reads of a directory (JDK 25: `IOException: Is a directory`, the OS's words). */
  public static String dirReads() throws IOException {
    Files.createDirectories(D.resolve("dir"));
    return quiet(()->Files.readString(Path.of("config")))+","+quiet(()->Files.readAllBytes(D.resolve("dir")))
      +","+quiet(()->Files.readAllLines(D.resolve("dir")));
  }

  /** R5-M1: `readAllLines` splits as `BufferedReader.readLine` does (each list's size first). */
  public static String lines() throws IOException {
    StringBuilder out=new StringBuilder();
    for (String text : new String[] {"a\nb\n", "", "a\r\nb", "a\rb\r", "\n", "\n\n", "a\r\n\r\nb\r\n", "x\r"}) {
      List<String> lines=Files.readAllLines(file("l.txt",text));
      out.append(lines.size()).append(lines).append('|');
    }
    return out.toString();
  }

  /** R5-M1: `isExecutable` of the loader's folders, a created folder and a created file. */
  public static String exec() throws IOException {
    Path dir=Files.createDirectories(D.resolve("x")); Path f=file("x.txt","x");
    return Files.isExecutable(Path.of("config"))+","+Files.isExecutable(Path.of("mods"))+","+Files.isExecutable(dir)
      +","+Files.isExecutable(f)+","+Files.isExecutable(D.resolve("none"));
  }

  /** The option allow-list's answered side: `NOFOLLOW_LINKS` on a stat (the model keeps no links). */
  public static String noFollow() throws IOException {
    Path p=file("n.txt","n");
    return Files.exists(p, LinkOption.NOFOLLOW_LINKS)+","+Files.isRegularFile(p, LinkOption.NOFOLLOW_LINKS);
  }

  /** Prints `java25-round6.txt`: the three probes the model answers. The others count on Decaf. */
  public static void main(String[] args) throws IOException {
    System.out.println(lines());
    System.out.println(exec());
    System.out.println(noFollow());
  }
}
