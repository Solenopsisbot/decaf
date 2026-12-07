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

  public static String counted() {
    try {
      Files.createDirectories(D);
      // H2: a counted appending FileOutputStream keeps its file: a whole-file write under it,
      // its own write, and the read after are counted (JDK: "resetA").
      Path a=D.resolve("append.txt"); Files.writeString(a,"x");
      OutputStream out=new FileOutputStream(a.toFile(), true);
      String h2=quiet(()->Files.writeString(a,"reset"))+","+quiet(()->{out.write(65);return null;})
        +","+quiet(()->{out.close();return null;})+","+quiet(()->Files.readString(a));
      // H6: whole-file reads and stats under an open writer, a whole-file write under an open
      // reader (and the reader's read after it).
      Path w=D.resolve("w.txt");
      FileWriter fw=new FileWriter(w.toFile()); fw.write("hello");
      String h6w=quiet(()->Files.readString(w))+","+quiet(()->w.toFile().length())+","+quiet(()->Files.exists(w));
      fw.close();
      Path r=D.resolve("r.txt"); Files.writeString(r,"abc");
      FileReader fr=new FileReader(r.toFile());
      String h6r=quiet(()->Files.writeString(r,"XYZ"))+","+quiet(()->fr.read());
      fr.close();
      // H3: a path outside the modelled roots, a NUL, `..` through a missing directory, an
      // inner `.`, `/horizon/x`, and a regular file as a directory.
      Path s=D.resolve("s.txt"); Files.writeString(s,"s");
      String h3=quiet(()->new FileOutputStream("/etc"))+","+quiet(()->new FileOutputStream("hon3/a\0b.txt"))
        +","+quiet(()->new FileInputStream("hon3/missing/../s.txt"))+","+quiet(()->Files.readString(Path.of("hon3/./s.txt")))
        +","+quiet(()->Files.exists(Path.of("/horizon/x.txt")))+","+quiet(()->new FileWriter("hon3/s.txt/x"));
      // H5: an option check that throws leaves the mark (the read after is counted); a valid
      // truncating write replaces a file whose contents alone were unknown.
      Path u=D.resolve("u.txt");
      try (var uw=new FileWriter(u.toFile())) { uw.write(0xD800); }
      String h5=quiet(()->Files.writeString(u,"new",StandardOpenOption.CREATE,StandardOpenOption.TRUNCATE_EXISTING,StandardOpenOption.READ))
        +","+quiet(()->Files.readString(u))+","+quiet(()->Files.writeString(u,"known"))+","+Files.readString(u);
      // H5: a counted move may have made anything of either end: a truncating open of the
      // target, a stat of the source and a listing of their directory are counted.
      Path v=D.resolve("v.txt"); Path mv=D.resolve("mv.txt");
      try (var vw=new FileWriter(v.toFile())) { vw.write(0xD800); }
      String moved=quiet(()->Files.move(v,mv))+","+quiet(()->new FileOutputStream(mv.toFile()))
        +","+quiet(()->Files.exists(v))+","+quiet(()->Files.list(D));
      return h2+"|"+h6w+"|"+h6r+"|"+h3+"|"+h5+"|"+moved;
    } catch (Exception e) { return e.toString(); }
  }

  public static void main(String[] a) { System.out.println(exact()); System.out.println(counted()); }
}
