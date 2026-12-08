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
  // Round 4: `counted()` is split into sections, each its own invocation. Under the epoch
  // (docs/hotspot/sandbox.md, "Files") the first counted file call of a section makes every
  // later file call count, so the test resets the model's unknown marks before each section
  // (`StdHost::reset_file_marks_for_test`) to keep each section's own checks exact. A stream
  // a counted constructor returned is a placeholder, and a method on it cannot run: a
  // section never calls one after a counted open.
  interface S { String run() throws Exception; }
  static String section(S s){ try { Files.createDirectories(D.resolve("dir")); return s.run(); } catch(Exception x){return "ERR:"+x;} }
  /** #1: an append in another charset (counted), whose file is then unknown. */
  public static String counted1() { return section(()->{
      Path iso=D.resolve("iso.txt"); Files.writeString(iso,"abc");
      return quiet(()->new FileWriter(iso.toFile(), StandardCharsets.ISO_8859_1, true))
        +","+quiet(()->Files.readString(iso)); }); }
  /** #2: a supplementary character through FileReader.read(). */
  public static String counted2() { return section(()->{
      Path sup=D.resolve("sup.txt"); Files.writeString(sup,"😀x");
      var r=new FileReader(sup.toFile());
      return quiet(()->r.read()); }); }
  /** #3: bytes that are not UTF-8 under a UTF-8 reader (answered: Java's replacement
   *  decoding, `fixture_non_utf8_readers`); text a charset cannot encode (counted). */
  public static String counted3() { return section(()->{
      Path latin=D.resolve("latin.txt");
      try (var w=new FileWriter(latin.toFile(), StandardCharsets.ISO_8859_1)) { w.write("é"); }
      Path ascii=D.resolve("ascii.txt");
      try (var w=new FileWriter(ascii.toFile(), StandardCharsets.US_ASCII)) { w.write("é"); }
      return quiet(()->new FileReader(latin.toFile()))+","+quiet(()->Files.readAllBytes(ascii)); }); }
  /** #4: newInputStream's options and directories; newOutputStream's checks. */
  public static String counted4() { return section(()->{
      Path dir=D.resolve("dir");
      Path q=D.resolve("q.txt"); Files.writeString(q,"x");
      return quiet(()->Files.newInputStream(q, StandardOpenOption.WRITE))
        +","+quiet(()->Files.newInputStream(dir))
        +","+quiet(()->Files.newOutputStream(D.resolve("nope/x.bin")))
        +","+quiet(()->Files.newOutputStream(dir)); }); }
  /** #4: a whole-file write under an open stream, whose close would have put the stream's
   *  copy back. */
  public static String counted4b() { return section(()->{
      Path o=D.resolve("o.txt");
      OutputStream out=Files.newOutputStream(o);
      return quiet(()->Files.writeString(o,"hello"))+","+quiet(()->{out.close();return null;})
        +","+quiet(()->Files.readString(o)); }); }
  /** #5: a null file, name or charset. */
  public static String counted5() { return section(()->
      quiet(()->new FileWriter((String)null))
        +","+quiet(()->new FileWriter(D.resolve("n.txt").toFile(),(Charset)null))); }
  /** #7: an unknown file stays unknown to stats and deletes. */
  public static String counted7() { return section(()->{
      Path u=D.resolve("u.txt");
      try (var w=new FileWriter(u.toFile())) { w.write(0xD800); }
      return quiet(()->Files.isRegularFile(u))+","+quiet(()->{Files.delete(u);return null;})
        +","+quiet(()->Files.exists(u))
        +","+quiet(()->Files.writeString(u,"x",StandardOpenOption.TRUNCATE_EXISTING)); }); }
  /** #7: a counted copy makes its file unknown. */
  public static String counted7b() { return section(()->{
      Path t=D.resolve("t.txt"); Files.writeString(t,"old");
      return quiet(()->Files.copy(new ByteArrayInputStream(new byte[]{1}), t, StandardCopyOption.REPLACE_EXISTING))
        +","+quiet(()->Files.readString(t)); }); }
  /** #9: a second writer over one file. */
  public static String counted9() { return section(()->{
      Path two=D.resolve("two.txt");
      var w1=new FileWriter(two.toFile());
      String second=quiet(()->new FileWriter(two.toFile()));
      w1.close();
      return second; }); }
  /** #9: a null array. */
  public static String counted9b() { return section(()->{
      var fos=new FileOutputStream(D.resolve("f.bin").toFile());
      String nullArray=quiet(()->{fos.write((byte[])null);return null;});
      fos.close();
      return nullArray; }); }
  /** #9: half a surrogate pair. */
  public static String counted9c() { return section(()->{
      Path half=D.resolve("half.txt");
      var w=new FileWriter(half.toFile());
      String split=quiet(()->{w.write("😀",0,1);return null;});
      w.close();
      return split; }); }
  public static void main(String[] a){System.out.println(exact()); System.out.println(counted1()+"|"+counted2()+"|"+counted3()+"|"+counted4()+"|"+counted4b()+"|"+counted5()+"|"+counted7()+"|"+counted7b()+"|"+counted9()+"|"+counted9b()+"|"+counted9c());}
}
