package demo;
import java.io.*; import java.nio.charset.*; import java.nio.file.*; import java.nio.file.attribute.*; import java.util.*;
/**
 * Review round 4 (docs/hotspot/sandbox.md, "Files"): one method per finding of the round-3
 * re-review, each run on a fresh host by `fixture_file_streams_honesty.rs`. `exact` is JDK
 * 25.0.5's text (java25-round4.txt); every other method's calls are counted, each listed in the
 * test. A counted call returns its placeholder, so `quiet` reports "ok" for it.
 */
public class Round4 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon4");
  static OutputStream held;
  static Writer heldWriter;

  /** What stays answered: a plain config save and load, and `Scanner(String)` (its text). */
  public static String exact() {
    try {
      Files.createDirectories(D);
      Path c=D.resolve("c.json");
      try (Writer w=Files.newBufferedWriter(c)) { w.write("{\"a\":1}"); }
      String read;
      try (BufferedReader r=Files.newBufferedReader(c)) { read=r.readLine(); }
      // A scanner over text names no file: its token read (counted by the interpreter, which
      // does not model `next`) leaves the reads after it answered.
      Scanner s=new Scanner("hon4/c.json x"); s.next(); s.close();
      return read+"|"+Files.readString(c)+"|"+Files.exists(c)+"|"+Files.isDirectory(D);
    } catch (Exception e) { return e.toString(); }
  }

  /** The epoch: a counted call on the I/O family, then reads of two files the model knew. */
  public static String epoch() {
    try {
      Files.createDirectories(D);
      Path k=D.resolve("k.txt"); Path k2=D.resolve("k2.txt");
      Files.writeString(k,"known"); Files.writeString(k2,"other");
      String counted=quiet(()->Files.setPosixFilePermissions(k, EnumSet.noneOf(PosixFilePermission.class)));
      return counted+","+quiet(()->Files.readString(k))+","+quiet(()->Files.readString(k2))+","+quiet(()->Files.exists(D));
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-H1, tick 1: a counted appending stream held across the invocation. */
  public static String heldTick1() {
    try {
      Files.createDirectories(D);
      Path p=D.resolve("t.txt"); Files.writeString(p,"x");
      held=new FileOutputStream("hon4/t.txt", true);
      return "held";
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-H1, tick 2 (JDK: "resetA"). */
  public static String heldTick2() {
    Path p=D.resolve("t.txt");
    return quiet(()->Files.writeString(p,"reset"))+","+quiet(()->{held.write(65);return null;})
      +","+quiet(()->{held.close();return null;})+","+quiet(()->Files.readString(p));
  }

  /** Rule 5, tick 1: an answered writer left open at the end of the invocation. */
  public static String openTick1() {
    try {
      Files.createDirectories(D);
      heldWriter=new FileWriter("hon4/o.txt"); heldWriter.write("a");
      return "open";
    } catch (Exception e) { return e.toString(); }
  }

  /** Rule 5, tick 2: the file is unknown and the stream poisoned (JDK: "", then "ab"). */
  public static String openTick2() {
    Path p=D.resolve("o.txt");
    return quiet(()->Files.readString(p))+","+quiet(()->{heldWriter.write("b");return null;})
      +","+quiet(()->{heldWriter.close();return null;})+","+quiet(()->Files.readString(p));
  }

  /** R3-H2: creates and writes below a missing parent (JDK: NoSuchFileException, false,
   *  "IOException: No such file or directory"). */
  public static String missingParents() {
    try {
      Files.createDirectories(D);
      Path src=D.resolve("src.txt"); Files.writeString(src,"s");
      return quiet(()->Files.writeString(D.resolve("nope1/x"),"x"))
        +","+quiet(()->Files.write(D.resolve("nope2/x"),new byte[]{1}))
        +","+quiet(()->Files.createFile(D.resolve("nope3/x")))
        +","+quiet(()->Files.createDirectory(D.resolve("nope4/x")))
        +","+quiet(()->new File("hon4/nope5/x").mkdir())
        +","+quiet(()->new File("hon4/nope6/x").createNewFile())
        +","+quiet(()->Files.newBufferedWriter(D.resolve("nope7/x")))
        +","+quiet(()->Files.copy(src,D.resolve("nope8/x")));
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-H3: any open stream, of any kind, makes every other call on its file count. */
  public static String anyStream() {
    try {
      Files.createDirectories(D);
      Path a=D.resolve("a.txt"); Path b=D.resolve("b.txt"); Path r=D.resolve("r.txt");
      Files.writeString(r,"abc");
      BufferedWriter bw=Files.newBufferedWriter(a); bw.write("x");
      String underBw=quiet(()->Files.readString(a))+","+quiet(()->Files.exists(a));
      bw.close();
      PrintWriter pw=new PrintWriter(b.toFile()); pw.write("y");
      String underPw=quiet(()->Files.readString(b))+","+quiet(()->Files.size(b));
      pw.close();
      BufferedReader br=Files.newBufferedReader(r);
      String underBr=quiet(()->Files.exists(r))+","+quiet(()->Files.readString(r));
      br.close();
      return underBw+"|"+underPw+"|"+underBr;
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-H5 and the strict path rule: `./`, an inner `.`, a 256-byte name, a 4096-byte path. */
  public static String strictPaths() {
    try {
      Files.createDirectories(D);
      Files.writeString(D.resolve("s.txt"),"s");
      String longName="hon4/"+"n".repeat(256);
      String longPath="hon4/"+"d/".repeat(2046)+"x";
      return quiet(()->Files.readString(Path.of("./hon4/s.txt")))
        +","+quiet(()->Files.exists(Path.of("hon4/./s.txt")))
        +","+quiet(()->Files.exists(Path.of("hon4/none/../s.txt")))
        +","+quiet(()->Files.writeString(Path.of(longName),"x"))
        +","+quiet(()->new File(longPath).exists())
        +","+quiet(()->Files.newBufferedReader(Path.of("./hon4/missing")));
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-M3: a write over a directory, and `Files.write(path, lines)`. */
  public static String directoryTarget() {
    try {
      Files.createDirectories(D.resolve("dir"));
      return quiet(()->Files.writeString(D.resolve("dir"),"x"))
        +","+quiet(()->Files.write(D.resolve("lines.txt"),List.of("a","b")));
    } catch (Exception e) { return e.toString(); }
  }

  /** R3-H4: a symbolic link (the epoch), then a read of a file the model knew. */
  public static String symlink() {
    try {
      Files.createDirectories(D);
      Path k=D.resolve("k.txt"); Files.writeString(k,"known");
      return quiet(()->Files.createSymbolicLink(D.resolve("link"),Path.of("k.txt")))
        +","+quiet(()->Files.readString(k));
    } catch (Exception e) { return e.toString(); }
  }

  public static void main(String[] a) { System.out.println(exact()); }
}
