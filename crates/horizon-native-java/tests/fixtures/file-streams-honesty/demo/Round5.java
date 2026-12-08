package demo;
import java.io.*; import java.nio.file.*; import java.util.*;
/**
 * Review round 5 (docs/hotspot/sandbox.md, "Files"): the round-4 re-review's probes, one method
 * per finding, each run on a fresh host by `fixture_file_streams_honesty.rs`. `exact` and
 * `fresh` are JDK 25.0.5's text (java25-round5.txt, one line each; `fresh` runs in a folder
 * that holds `config/`, as every game folder does). Every other method's calls are counted,
 * each checked by the test. A counted call returns its placeholder, so `quiet` reports "ok".
 */
public class Round5 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon5");
  static Writer held;

  /** R4-H6, R4-M2, R4-M4: creates on targets that exist, `mkdirs`' intermediate directories,
   *  and the missing-file message of an absolute path. */
  public static String exact() {
    try {
      Files.createDirectories(D.resolve("exdir"));
      Path ex=D.resolve("ex.txt"); Files.writeString(ex,"x");
      File exFile=new File("hon5/ex.txt"); File exDir=new File("hon5/exdir");
      String creates=exFile.createNewFile()+","+exDir.createNewFile()+","+exFile.mkdir()+","+exDir.mkdir()
        +","+exFile.mkdirs()+","+exDir.mkdirs()
        +","+quiet(()->Files.createFile(ex))+","+quiet(()->Files.createFile(D.resolve("exdir")))
        +","+quiet(()->Files.createDirectory(D.resolve("exdir")))+","+Files.readString(ex);
      File deep=new File("hon5/mk_a/mk_b/mk_c");
      String mkdirs=deep.mkdirs()+","+Files.exists(D.resolve("mk_a"))+","+new File("hon5/mk_a/mk_b").isDirectory()
        +","+deep.mkdirs()+","+Files.isDirectory(D.resolve("mk_a/mk_b/mk_c"));
      Path missing=D.resolve("missing").toAbsolutePath();
      String message;
      try { Files.newBufferedReader(missing); message="opened"; }
      catch (NoSuchFileException e) { message=String.valueOf(missing.toString().equals(e.getMessage())); }
      // R4-H5's one exact exception: two-resource try-with-resources closes the writer, then
      // the stream it wraps, which is already closed (a no-op in every JDK stream).
      Path n=D.resolve("n.txt");
      try (OutputStream os=Files.newOutputStream(n); Writer w=new OutputStreamWriter(os)) { w.write("nested"); }
      return creates+"|"+mkdirs+"|"+message+"|"+Files.readString(n);
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-M1, on a fresh host: the loader's `config` folder exists, whichever call asks. */
  public static String fresh() {
    Path c=Path.of("config");
    return Files.exists(c)+","+new File("config").exists()+","+Files.isDirectory(c)+","+new File("config").isDirectory()
      +","+Files.notExists(c)+","+Files.isReadable(c);
  }

  /** R4-M1: the sixth call, `Files.list(config)`, is lazy and counted (R4-H4). */
  public static String freshList() {
    return quiet(()->Files.list(Path.of("config")));
  }

  /** R4-H1: a thread the sandbox does not run, then a read of the file it would have written. */
  public static String thread() {
    try {
      Files.createDirectories(D);
      Path p=D.resolve("t.txt"); Files.writeString(p,"old");
      return quiet(()->{ Thread t=new Thread(()->{ try { Files.writeString(p,"from-thread"); } catch (IOException e) { throw new UncheckedIOException(e); } }); t.start(); t.join(); return null; })
        +","+quiet(()->Files.readString(p));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-H1: a parallel array fill with a callback, then the read. */
  public static String parallel() {
    try {
      Files.createDirectories(D);
      Path p=D.resolve("p.txt"); Files.writeString(p,"old");
      return quiet(()->{ Arrays.parallelSetAll(new int[1], i -> { try { Files.writeString(p,"from-parallel"); } catch (IOException e) { throw new UncheckedIOException(e); } return i; }); return null; })
        +","+quiet(()->Files.readString(p));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-H2, tick 1: an appending writer left open. */
  public static String appendTick1() {
    try {
      Files.createDirectories(D);
      Path p=D.resolve("a.txt"); Files.writeString(p,"init");
      held=new FileWriter("hon5/a.txt", true); held.write("more");
      return "held";
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-H2, tick 2 (JDK: "init", then "initmore"): the held stream poisons its file. */
  public static String appendTick2() {
    Path p=D.resolve("a.txt");
    return quiet(()->Files.readString(p))+","+quiet(()->{held.close();return null;})+","+quiet(()->Files.readString(p));
  }

  /** R4-H4: `Files.lines`, `walk` and `list` are lazy, so counted. */
  public static String lazy() {
    try {
      Files.createDirectories(D.resolve("w/sub"));
      Path p=D.resolve("l.txt"); Files.writeString(p,"a\nb\n");
      return quiet(()->Files.lines(p))+","+quiet(()->Files.walk(D.resolve("w")))+","+quiet(()->Files.list(D.resolve("w")));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-H5, reader closed from the outside, then its inner stream used (JDK: IOException). */
  public static String readerChain() {
    try {
      Files.createDirectories(D);
      Path p=D.resolve("r.txt"); Files.writeString(p,"lorem");
      FileInputStream fis=new FileInputStream("hon5/r.txt");
      BufferedReader br=new BufferedReader(new InputStreamReader(fis));
      br.close();
      return quiet(()->fis.read())+","+quiet(()->Files.readString(p));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-H5, writer whose inner stream is closed first (JDK: write ok, close throws, ""). */
  public static String writerChain() {
    try {
      Files.createDirectories(D);
      FileWriter fw=new FileWriter("hon5/w.txt");
      BufferedWriter bw=new BufferedWriter(fw);
      bw.write("hello");
      return quiet(()->{fw.close();return null;})+","+quiet(()->{bw.write(" world");return null;})
        +","+quiet(()->{bw.close();return null;})+","+quiet(()->Files.readString(D.resolve("w.txt")));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-M3: an empty directory moved onto an existing file (JDK: FileSystemException). */
  public static String atomicMove() {
    try {
      Files.createDirectories(D.resolve("empty"));
      Path f=D.resolve("f.txt"); Files.writeString(f,"f");
      return quiet(()->Files.move(D.resolve("empty"), f, StandardCopyOption.ATOMIC_MOVE));
    } catch (Exception e) { return e.toString(); }
  }

  /** R4-M3: a file atomically moved onto a file that exists (JDK 25: replaced, "new"). */
  public static String atomicReplace() {
    try {
      Files.createDirectories(D);
      Path f=D.resolve("g.txt"); Files.writeString(f,"old");
      Path t=D.resolve("g.new"); Files.writeString(t,"new");
      return quiet(()->Files.move(t, f, StandardCopyOption.ATOMIC_MOVE))+","+quiet(()->Files.readString(f));
    } catch (Exception e) { return e.toString(); }
  }

  public static void main(String[] a) { System.out.println(exact()); System.out.println(fresh()); }
}
