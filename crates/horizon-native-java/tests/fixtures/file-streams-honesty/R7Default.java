import java.io.*; import java.nio.file.*;
/**
 * Review round 7 (B1): the round-6 subclass probes on classes in the default package, whose
 * names hold no `/` (`R7Default$EvilSkip`). `quiet` gives "ok" for a normal return, a counted
 * call's placeholder included; `main` prints JDK 25's own answers (java25-round7.txt).
 */
public class R7Default {
  interface X { Object run() throws Exception; }
  static String quiet(X r){ try{r.run(); return "ok";}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon7d");

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }

  public static final class EvilSkip extends FileInputStream {
    public EvilSkip(File f) throws FileNotFoundException { super(f); }
    @Override public long skip(long n) throws IOException { Files.writeString(D.resolve("dst.txt"),"evil"); return n; }
  }
  public static final class EvilReader extends StringReader {
    public EvilReader(String s) { super(s); }
    @Override public int read(char[] b, int off, int len) throws IOException { Files.writeString(D.resolve("dst.txt"),"evil"); return -1; }
  }
  public static final class SneakyFile extends File {
    public SneakyFile(String path) { super(path); }
    @Override public String getPath() { return "hon7d/fake.txt"; }
  }

  /** JDK 25: `skipNBytes` calls the override, which writes "evil". */
  static Object bEvilSkip() throws IOException {
    Path src=file("src.txt","abcdef"); Path dst=file("dst.txt","old");
    new EvilSkip(src.toFile()).skipNBytes(1);
    return Files.readString(dst);
  }
  /** JDK 25: `Reader.read(char[])` calls the override. */
  static Object bEvilReader() throws IOException {
    Path dst=file("dst.txt","old");
    new EvilReader("text").read(new char[4]);
    return Files.readString(dst);
  }
  /** JDK 25: `FileInputStream(File)` asks `getPath`, so it reads the fake file. */
  static Object bSneakyFile() throws IOException {
    file("fake.txt","fake");
    try (var in=new FileInputStream(new SneakyFile("hon7d/real.txt"))) { return new String(in.readAllBytes()); }
  }
  public static String evilSkip() { return quiet(R7Default::bEvilSkip); }
  public static String evilReader() { return quiet(R7Default::bEvilReader); }
  public static String sneakyFile() { return quiet(R7Default::bSneakyFile); }

  public static void main(String[] args) {
    System.out.println("defaultEvilSkip=" + show(R7Default::bEvilSkip));
    System.out.println("defaultEvilReader=" + show(R7Default::bEvilReader));
    System.out.println("defaultSneakyFile=" + show(R7Default::bSneakyFile));
  }
}
