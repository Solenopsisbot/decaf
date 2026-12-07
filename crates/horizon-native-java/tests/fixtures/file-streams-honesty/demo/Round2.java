package demo;
import java.io.*; import java.nio.charset.*; import java.nio.file.*; import java.util.*;
/**
 * Review round 2: answers Decaf now gives exactly (exact, compared with JDK 25.0.5's) and
 * calls it now counts (counted, each listed in the test).
 */
public class Round2 {
  interface X { Object run() throws Exception; }
  static String err(X r){ try{ Object v=r.run(); return v==null?"ok":String.valueOf(v);}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon2");

  /** #1: `FileWriter(file, charset, true)` appends (the flag is the third operand). */
  static String append() throws Exception {
    Path p=D.resolve("a.txt"); Files.writeString(p,"abc");
    try (var w=new FileWriter(p.toFile(), StandardCharsets.UTF_8, true)) { w.write("d"); }
    try (var w=new FileWriter(p.toString(), StandardCharsets.UTF_8, true)) { w.write("e"); }
    return Files.readString(p);
  }
  /** #3: a UTF-16BE file read back by a UTF-8 reader; an empty UTF-16 file has no mark. */
  static String charsets() throws Exception {
    Path p=D.resolve("be.txt");
    try (var w=new FileWriter(p.toFile(), StandardCharsets.UTF_16BE)) { w.write("hi"); }
    StringBuilder s=new StringBuilder();
    try (var r=new FileReader(p.toFile())) { for (int c; (c=r.read())>=0;) s.append(c).append(','); }
    Path e=D.resolve("e16.txt");
    new FileWriter(e.toFile(), StandardCharsets.UTF_16).close();
    Path e2=D.resolve("e16b.txt");
    Files.writeString(e2,"",StandardCharsets.UTF_16);
    return s+"|"+Arrays.toString(Files.readAllBytes(p))+"|"+Files.readAllBytes(e).length+"|"+Files.readAllBytes(e2).length;
  }
  /** #9: `FileReader.skip` takes a long, refuses a negative count, stops at the end. */
  static String skip() throws Exception {
    Path p=D.resolve("s.txt"); Files.writeString(p,"abc");
    try (var r=new FileReader(p.toFile())) {
      long two=r.skip(2); int c=r.read();
      return two+","+c+"|"+err(()->r.skip(-1))+"|"+r.skip(100)+","+r.read();
    }
  }
  /** #9: the in-memory byte stream answers bytes unsigned. */
  static String unsigned() {
    return String.valueOf(new ByteArrayInputStream(new byte[]{(byte)0xc3}).read());
  }
  /** #9: `Files.newOutputStream`'s stream, open then closed, as `ChannelOutputStream` answers. */
  static String closedChannel() throws Exception {
    OutputStream open=Files.newOutputStream(D.resolve("r.bin"));
    String range=quiet(()->{open.write(new byte[1],0,5);return null;});
    open.close();
    OutputStream o=Files.newOutputStream(D.resolve("c.bin")); o.close();
    return range+"|"+quiet(()->{o.write(1);return null;})+"|"+quiet(()->{o.write(new byte[0]);return null;})
      +"|"+quiet(()->{o.write(new byte[1]);return null;})+"|"+quiet(()->{o.write(new byte[1],0,5);return null;})
      +"|"+quiet(()->{o.close();return null;});
  }
  public static String exact() {
    try {
      Files.createDirectories(D);
      return "append="+append()+";charsets="+charsets()+";skip="+skip()+";unsigned="+unsigned()
        +";closedChannel="+closedChannel();
    } catch(Exception x){return "ERR:"+x;}
  }

  /** Calls Decaf counts; each returns. Run after exact. */
  public static String counted() {
    try {
      Path dir=D.resolve("dir"); Files.createDirectories(dir);
      // #1: an append in another charset (counted), whose file is then unknown.
      Path iso=D.resolve("iso.txt"); Files.writeString(iso,"abc");
      String isoAppend=quiet(()->new FileWriter(iso.toFile(), StandardCharsets.ISO_8859_1, true))
        +","+quiet(()->Files.readString(iso));
      // #2: a supplementary character through FileReader.read().
      Path sup=D.resolve("sup.txt"); Files.writeString(sup,"😀x");
      var r=new FileReader(sup.toFile());
      String supplementary=quiet(()->r.read());
      // #3: bytes that are not UTF-8 under a UTF-8 reader (answered: Java's replacement
      // decoding, `fixture_non_utf8_readers`); text a charset cannot encode (counted).
      Path latin=D.resolve("latin.txt");
      try (var w=new FileWriter(latin.toFile(), StandardCharsets.ISO_8859_1)) { w.write("é"); }
      Path ascii=D.resolve("ascii.txt");
      try (var w=new FileWriter(ascii.toFile(), StandardCharsets.US_ASCII)) { w.write("é"); }
      String encodings=quiet(()->new FileReader(latin.toFile()))+","+quiet(()->Files.readAllBytes(ascii));
      // #4: newInputStream's options and directories; newOutputStream's checks; a whole-file
      // write under an open stream, whose close would have put the stream's copy back.
      Path q=D.resolve("q.txt"); Files.writeString(q,"x");
      String opens=quiet(()->Files.newInputStream(q, StandardOpenOption.WRITE))
        +","+quiet(()->Files.newInputStream(dir))
        +","+quiet(()->Files.newOutputStream(D.resolve("nope/x.bin")))
        +","+quiet(()->Files.newOutputStream(dir));
      Path o=D.resolve("o.txt");
      OutputStream out=Files.newOutputStream(o);
      String under=quiet(()->Files.writeString(o,"hello"))+","+quiet(()->{out.close();return null;})
        +","+quiet(()->Files.readString(o));
      // #5: a null file, name or charset.
      String nulls=quiet(()->new FileWriter((String)null))
        +","+quiet(()->new FileWriter(D.resolve("n.txt").toFile(),(Charset)null));
      // #7: an unknown file stays unknown to stats and deletes; counted copies and renames
      // make their files unknown.
      Path u=D.resolve("u.txt");
      try (var w=new FileWriter(u.toFile())) { w.write(0xD800); }
      String unknown=quiet(()->Files.isRegularFile(u))+","+quiet(()->{Files.delete(u);return null;})
        +","+quiet(()->Files.exists(u))
        +","+quiet(()->Files.writeString(u,"x",StandardOpenOption.TRUNCATE_EXISTING));
      Path t=D.resolve("t.txt"); Files.writeString(t,"old");
      String copy=quiet(()->Files.copy(new ByteArrayInputStream(new byte[]{1}), t, StandardCopyOption.REPLACE_EXISTING))
        +","+quiet(()->Files.readString(t));
      // #9: a second writer over one file; a null array; half a surrogate pair.
      Path two=D.resolve("two.txt");
      var w1=new FileWriter(two.toFile());
      String second=quiet(()->new FileWriter(two.toFile()));
      w1.close();
      var fos=new FileOutputStream(D.resolve("f.bin").toFile());
      String nullArray=quiet(()->{fos.write((byte[])null);return null;});
      fos.close();
      Path half=D.resolve("half.txt");
      var w=new FileWriter(half.toFile());
      String split=quiet(()->{w.write("😀",0,1);return null;});
      w.close();
      return isoAppend+"|"+supplementary+"|"+encodings+"|"+opens+"|"+under+"|"+nulls+"|"+unknown
        +"|"+copy+"|"+second+"|"+nullArray+"|"+split;
    } catch(Exception x){return "ERR:"+x;}
  }
  public static void main(String[] a){System.out.println(exact()); System.out.println(counted());}
}
