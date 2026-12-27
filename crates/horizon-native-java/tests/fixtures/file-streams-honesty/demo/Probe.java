package demo;
import java.io.*; import java.nio.charset.StandardCharsets; import java.nio.file.*; import java.util.*;
/** File streams whose answers Decaf gives exactly (rows) or counts (countedRows). */
public class Probe {
  interface X { Object run() throws Exception; }
  static String err(X r){ try{ Object v=r.run(); return v==null?"ok":String.valueOf(v);}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon");
  static String text(Path p) throws Exception { return Files.readString(p); }
  static String bytes(Path p) throws Exception { return Arrays.toString(Files.readAllBytes(p)); }

  /** An appending writer starts from the file, not from an earlier stream's sink or charset. */
  static String append() throws Exception {
    Path a=D.resolve("a.txt");
    try (var o=new FileOutputStream(a.toFile())) { o.write("abc".getBytes(StandardCharsets.UTF_8)); }
    try (var w=new FileWriter(a.toFile(), true)) { w.write("d"); }
    Path b=D.resolve("b.txt");
    try (var w=new FileWriter(b.toFile())) { w.write("a"); }
    try (var w=new FileWriter(b.toFile(), true)) { w.write("b"); }
    try (var w=new FileWriter(b.toFile(), true)) { w.write("c"); }
    Path c=D.resolve("c.txt");
    try (var w=new FileWriter(c.toFile(), StandardCharsets.ISO_8859_1)) { w.write("é"); }
    try (var w=new FileWriter(c.toFile())) { w.write("é"); }
    Path n=D.resolve("new.txt");
    try (var w=new FileWriter(n.toFile(), true)) { w.write("q"); }
    return text(a)+"|"+text(b)+"|"+bytes(c)+"|"+text(n);
  }
  /** FileWriter's operand checks and its closed state, in Java's order and words. */
  static String writer() throws Exception {
    Path p=D.resolve("w.txt");
    var w=new FileWriter(p.toFile());
    String range=quiet(()->{w.write("abc",1,10);return null;});
    String negative=quiet(()->{w.write("abc",0,-1);return null;});
    String nul=quiet(()->{w.write((String)null);return null;});
    String nul3=quiet(()->{w.write((String)null,0,1);return null;});
    String nulNeg=quiet(()->{w.write((String)null,0,-1);return null;});
    w.write(0x10041);
    w.write("xyz",1,2);
    w.close();
    String write=quiet(()->{w.write("x");return null;});
    String writeInt=quiet(()->{w.write(65);return null;});
    String flush=quiet(()->{w.flush();return null;});
    String closeAgain=quiet(()->{w.close();return null;});
    String closedRange=quiet(()->{w.write("abc",1,10);return null;});
    return range+"|"+negative+"|"+nul+"|"+nul3+"|"+nulNeg+"|"+write+"|"+writeInt+"|"+flush+"|"+closeAgain+"|"+closedRange+"|"+bytes(p);
  }
  /** Zero-length calls after close answer before the stream looks at its file. */
  static String zero() throws Exception {
    Path p=D.resolve("z.bin");
    var o=new FileOutputStream(p.toFile()); o.close();
    String w00=quiet(()->{o.write(new byte[1],0,0);return null;});
    String w0=quiet(()->{o.write(new byte[0]);return null;});
    String w1=quiet(()->{o.write(new byte[1]);return null;});
    Files.write(p,new byte[]{1});
    var i=new FileInputStream(p.toFile()); i.close();
    var c=Files.newInputStream(p); c.close();
    return w00+"|"+w0+"|"+w1+"|"+err(()->i.read(new byte[1],0,0))+"|"+err(()->i.read(new byte[0]))
      +"|"+err(()->c.read(new byte[1],0,0))+"|"+err(()->c.read(new byte[0]))+"|"+err(()->i.read(new byte[1]));
  }
  /** Out-of-range reads: the native read has no text, the channel stream's check has. */
  static String bounds() throws Exception {
    Path p=D.resolve("z.bin");
    // One stream at a time (round 4, rule 4: a second open stream on a file is counted).
    String a, b;
    try (var i=new FileInputStream(p.toFile())) { a=err(()->i.read(new byte[1],0,5)); }
    try (var c=Files.newInputStream(p)) { b=err(()->c.read(new byte[1],0,5)); }
    return a+"|"+b;
  }
  /** A reader after close. */
  static String reader() throws Exception {
    Path p=D.resolve("r.txt"); Files.writeString(p,"xy\nz");
    var r=new FileReader(p.toFile()); r.close();
    var b=new BufferedReader(new FileReader(p.toFile())); b.close();
    return err(()->r.read())+"|"+err(()->r.ready())+"|"+err(()->r.skip(1))+"|"+quiet(()->{r.close();return null;})
      +"|"+err(()->b.readLine())+"|"+err(()->b.read());
  }
  public static String rows() {
    try {
      Files.createDirectories(D);
      return "append="+append()+";writer="+writer()+";zero="+zero()+";bounds="+bounds()+";reader="+reader();
    } catch(Exception x){return "ERR:"+x;}
  }

  /** Calls Decaf counts. Run after rows (its directory and files). */
  // Round 4: the counted rows are sections, each its own invocation, with the model's
  // unknown marks reset before each (`StdHost::reset_file_marks_for_test`): under the epoch
  // (docs/hotspot/sandbox.md, "Files") a section's first counted file call makes its every
  // later file call count, and a reset keeps the other sections' checks exact.
  interface S { String run() throws Exception; }
  static String section(S s){ try { Files.createDirectories(D.resolve("dir")); return s.run(); } catch(Exception x){return "ERR:"+x;} }
  /** Failures whose FileNotFoundException text is the OS's: nothing is written. */
  public static String countedOpens() { return section(()->{
      Path dir=D.resolve("dir");
      return quiet(()->new FileInputStream(D.resolve("missing.bin").toString()))
        +"|"+quiet(()->new FileReader(D.resolve("missing.bin").toString()))
        +"|"+quiet(()->new FileInputStream(dir.toString()))
        +"|"+quiet(()->new FileWriter(D.resolve("nope/x.txt").toString()))
        +"|"+quiet(()->new FileOutputStream(dir.toString()))
        +"|"+quiet(()->new FileWriter(dir.toString())); }); }
  /** A charset the reader does not decode. */
  public static String countedLatin() { return section(()->{
      Files.write(D.resolve("e9.bin"),new byte[]{(byte)0xe9});
      return quiet(()->new FileReader(D.resolve("e9.bin").toString(),StandardCharsets.ISO_8859_1)); }); }
  /** A lone surrogate: the file's contents become unknown, and so every later read counts.
   *  Round 4, rule 3: replacing the file whole is a write onto an unknown target, counted,
   *  so it no longer makes the file known again (JDK 25 reads back "known"). */
  public static String countedSurrogate() { return section(()->{
      Path s=D.resolve("s.txt");
      try (var w=new FileWriter(s.toString())) { w.write(0xD800); }
      return quiet(()->Files.readString(s))+"|"+quiet(()->new File(s.toString()).length())
        +"|"+quiet(()->Files.exists(s))
        // Review round 3: a counted reader may hold the file open, and a replacing write under
        // an open stream is counted, so the reader is closed (its close counted) first.
        +"|"+quiet(()->{try(var r=new FileReader(s.toString())){} return null;})
        +"|"+quiet(()->{try (var w=new FileWriter(s.toString())) { w.write("known"); } return Files.readString(s);}); }); }
  /** An append over bytes that are not UTF-8: counted, and the file is unknown. */
  public static String countedAppend() { return section(()->{
      Path u=D.resolve("u.bin"); Files.write(u,new byte[]{(byte)0xff});
      return quiet(()->new FileWriter(u.toString(),true))+"|"+quiet(()->Files.readAllBytes(u)); }); }
  public static void main(String[] a){System.out.println(rows());}
}
