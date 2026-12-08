package demo;
import java.io.*; import java.nio.charset.*; import java.nio.file.*; import java.util.*;
/**
 * Review round 3: answers Decaf gives exactly (exact, compared with JDK 25.0.5's) and calls it
 * now counts (counted, each listed in the test). Counted calls return their placeholder, so
 * `quiet` reports "ok" for them; answered ones report what JDK 25.0.5 does.
 */
public class Round3 {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon3");

  /** M7: `Files.newOutputStream`'s `write(int)` writes the low byte at the stream's position. */
  static String channelByte() throws Exception {
    Path p=D.resolve("b.bin");
    try (OutputStream out=Files.newOutputStream(p)) {
      out.write(65); out.write(0x80); out.write(new byte[]{66},0,1); out.write(0x1C3);
    }
    return Arrays.toString(Files.readAllBytes(p));
  }
  /** H3: a path below a missing directory is exactly missing. */
  static String missingParent() {
    return Files.exists(D.resolve("none/x.txt"))+","+new File("hon3/none/x.txt").exists();
  }

  public static String exact() {
    try {
      Files.createDirectories(D);
      return channelByte()+"|"+missingParent();
    } catch (Exception e) { return e.toString(); }
  }

  // Round 4: `counted()` is split into sections, each its own invocation, with the model's
  // unknown marks reset before each (`StdHost::reset_file_marks_for_test`): under the epoch
  // (docs/hotspot/sandbox.md, "Files") a section's first counted file call makes its every
  // later file call count, and a reset keeps the other sections' checks exact.
  interface S { String run() throws Exception; }
  static String section(S s){ try { Files.createDirectories(D); return s.run(); } catch(Exception x){return x.toString();} }
  /** H2: a counted appending FileOutputStream keeps its file: a whole-file write under it,
   *  its own write, and the read after are counted (JDK: "resetA"). */
  public static String countedH2() { return section(()->{
      Path a=D.resolve("append.txt"); Files.writeString(a,"x");
      OutputStream out=new FileOutputStream(a.toFile(), true);
      return quiet(()->Files.writeString(a,"reset"))+","+quiet(()->{out.write(65);return null;})
        +","+quiet(()->{out.close();return null;})+","+quiet(()->Files.readString(a)); }); }
  /** H6: whole-file reads and stats under an open writer. */
  public static String countedH6w() { return section(()->{
      Path w=D.resolve("w.txt");
      FileWriter fw=new FileWriter(w.toFile()); fw.write("hello");
      String h6w=quiet(()->Files.readString(w))+","+quiet(()->w.toFile().length())+","+quiet(()->Files.exists(w));
      fw.close();
      return h6w; }); }
  /** H6: a whole-file write under an open reader (and the reader's read after it). */
  public static String countedH6r() { return section(()->{
      Path r=D.resolve("r.txt"); Files.writeString(r,"abc");
      FileReader fr=new FileReader(r.toFile());
      String h6r=quiet(()->Files.writeString(r,"XYZ"))+","+quiet(()->fr.read());
      fr.close();
      return h6r; }); }
  /** H3: a path outside the modelled roots, a NUL, `..` through a missing directory, an
   *  inner `.`, `/horizon/x`, and a regular file as a directory. */
  public static String countedH3() { return section(()->{
      Path s=D.resolve("s.txt"); Files.writeString(s,"s");
      return quiet(()->new FileOutputStream("/etc"))+","+quiet(()->new FileOutputStream("hon3/a\0b.txt"))
        +","+quiet(()->new FileInputStream("hon3/missing/../s.txt"))+","+quiet(()->Files.readString(Path.of("hon3/./s.txt")))
        +","+quiet(()->Files.exists(Path.of("/horizon/x.txt")))+","+quiet(()->new FileWriter("hon3/s.txt/x")); }); }
  /** H5: an option check that throws leaves the mark (the read after is counted). Round 4,
   *  rule 3: a write onto an unknown target is counted, so the truncating write no longer
   *  makes the file known again, and the read after it is counted too. */
  public static String countedH5() { return section(()->{
      Path u=D.resolve("u.txt");
      try (var uw=new FileWriter(u.toFile())) { uw.write(0xD800); }
      return quiet(()->Files.writeString(u,"new",StandardOpenOption.CREATE,StandardOpenOption.TRUNCATE_EXISTING,StandardOpenOption.READ))
        +","+quiet(()->Files.readString(u))+","+quiet(()->Files.writeString(u,"known"))+","+quiet(()->Files.readString(u)); }); }
  /** H5: a counted move may have made anything of either end: a truncating open of the
   *  target, a stat of the source and a listing of their directory are counted. */
  public static String countedH5b() { return section(()->{
      Path v=D.resolve("v.txt"); Path mv=D.resolve("mv.txt");
      try (var vw=new FileWriter(v.toFile())) { vw.write(0xD800); }
      return quiet(()->Files.move(v,mv))+","+quiet(()->new FileOutputStream(mv.toFile()))
        +","+quiet(()->Files.exists(v))+","+quiet(()->Files.list(D)); }); }

  public static void main(String[] a) { System.out.println(exact()); System.out.println(countedH2()+"|"+countedH6w()+"|"+countedH6r()+"|"+countedH3()+"|"+countedH5()+"|"+countedH5b()); }
}
