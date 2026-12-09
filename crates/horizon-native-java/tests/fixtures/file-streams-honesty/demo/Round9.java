package demo;

import java.io.*;
import java.nio.charset.*;
import java.nio.file.*;
import java.util.*;
import java.util.zip.*;

/**
 * Review round 8's findings (round 9). Each `b…` body is one reproducer; `main` prints JDK 25's
 * answer for each as `name=answer` (java25-round9.txt). Run from an empty folder.
 */
public class Round9 {
  interface X { Object run() throws Exception; }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon9");

  static Path file(String name, byte[] bytes) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.write(p,bytes); return p;
  }
  static Path fresh(String name) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.deleteIfExists(p); return p;
  }
  static String hex(byte[] b){ StringBuilder s=new StringBuilder("bytes["+b.length+"]:"); for(int i=0;i<b.length;i++){ if(i>0)s.append(','); s.append(String.format("%02x", b[i]&0xff)); } return s.toString(); }

  /** A mod's filter that adds nothing. */
  static final class PlainFilter extends FilterInputStream {
    PlainFilter(InputStream in) { super(in); }
  }

  // --- B1: JDK constructors no model answers ------------------------------------------------
  static Object bOosFile() throws IOException { Path p=fresh("oos.bin"); try (var fos=new FileOutputStream(p.toFile())) { new ObjectOutputStream(fos); } return hex(Files.readAllBytes(p)); }
  static Object bOosBaos() throws IOException { var baos=new ByteArrayOutputStream(); new ObjectOutputStream(baos); return hex(baos.toByteArray()); }
  static Object bGzipOutFile() throws IOException { Path p=fresh("gz.bin"); try (var fos=new FileOutputStream(p.toFile())) { new GZIPOutputStream(fos); } return hex(Files.readAllBytes(p)); }
  static Object bGzipInFis() throws IOException { Path p=file("gzin.bin", new byte[]{1,2}); try (var fis=new FileInputStream(p.toFile())) { new GZIPInputStream(fis); return "opened:"+fis.read(); } }
  static Object bFormatterFile() throws IOException { Path p=fresh("fmt.txt"); Files.writeString(p,"keep-me"); new Formatter(p.toFile()); return "["+Files.readString(p)+"]"; }
  static Object bRafCreate() throws IOException { Path p=fresh("raf.bin"); new RandomAccessFile(p.toFile(),"rw"); return Files.exists(p); }
  static Object bScannerBadCharset() { new Scanner(new ByteArrayInputStream(new byte[]{65}), "NO_SUCH"); return "opened"; }
  static Object bScannerPath() throws IOException { Files.createDirectories(D); new Scanner(D.resolve("no-such.txt")); return "opened"; }
  static Object bLnrNull() { new LineNumberReader(null); return "opened"; }
  static Object bLnrZero() { new LineNumberReader(new StringReader("abc"), 0); return "opened"; }
  static Object bPushbackZero() { new PushbackReader(new StringReader("abc"), 0); return "opened"; }
  static Object bBosZero() { new BufferedOutputStream(new ByteArrayOutputStream(), 0); return "opened"; }
  static Object bCharArrayNeg() { new CharArrayWriter(-1); return "opened"; }
  static Object bFisFdNull() { new FileInputStream((FileDescriptor) null); return "opened"; }
  static Object bFosFdNull() { new FileOutputStream((FileDescriptor) null); return "opened"; }

  // --- B2: the allow-list's null files and in-memory constructors ---------------------------
  static Object bPwStringNull() throws IOException { new PrintWriter((String) null); return "opened"; }
  static Object bPwFileNull() throws IOException { new PrintWriter((File) null); return "opened"; }
  static Object bPwStringNullCs() throws IOException { new PrintWriter((String) null, StandardCharsets.UTF_8); return "opened"; }
  static Object bSwNeg() { var sw=new StringWriter(-1); sw.write("hi"); return sw.toString(); }
  static Object bBaosNeg() { return new ByteArrayOutputStream(-1).size(); }
  static Object bSrNull() throws IOException { return new StringReader(null).read(); }
  static Object bBaisNegOff() { return new ByteArrayInputStream(new byte[]{10,20,30}, -1, 2).read(); }
  static Object bBaisPastEnd() { return new ByteArrayInputStream(new byte[]{10,20,30}, 10, 2).available(); }
  static Object bBaisNegLen() { return new ByteArrayInputStream(new byte[]{10,20,30}, 1, -5).available(); }
  // Controls: allow-listed shapes, answered exactly.
  static Object bBaisSlice() { var in=new ByteArrayInputStream(new byte[]{10,20,30}, 1, 1); return in.read()+","+in.available()+","+in.read(); }
  static Object bSwSized() { var sw=new StringWriter(4); sw.write("hi"); return sw.toString(); }
  static Object bSrRead() throws IOException { return new StringReader("q").read(); }

  // --- B3: modelled arms with wrong answers -------------------------------------------------
  static Object bWsBuilder() throws IOException { Path p=fresh("ws-sb.txt"); Files.writeString(p, new StringBuilder("hello")); return Files.readString(p); }
  static Object bWsAppendUtf16() throws IOException { Path p=fresh("ws-16.txt"); Files.writeString(p,"a",StandardCharsets.UTF_16BE); Files.writeString(p,"b",StandardCharsets.UTF_16BE,StandardOpenOption.APPEND); return hex(Files.readAllBytes(p)); }
  static Object bNbrReady() throws IOException { Path p=file("nbr-ready.txt", new byte[]{(byte)0xFF}); try (var br=Files.newBufferedReader(p)) { return br.ready(); } }
  static Object bNbrSkip0() throws IOException { Path p=file("nbr-skip.txt", new byte[]{(byte)0xFF}); try (var br=Files.newBufferedReader(p)) { return br.skip(0); } }
  static Object bNbrPrefix() throws IOException {
    byte[] b=new byte[10000]; Arrays.fill(b,(byte)'a'); System.arraycopy("aaaaa\n".getBytes(StandardCharsets.US_ASCII),0,b,0,6); b[9999]=(byte)0xFF;
    Path p=file("nbr-prefix.txt", b); try (var br=Files.newBufferedReader(p)) { return br.readLine(); } }
  static Object bBaosWriteArr() { var baos=new ByteArrayOutputStream(); baos.write(new byte[]{65,66},0,2); return hex(baos.toByteArray()); }
  static Object bBaosWrite80() { var baos=new ByteArrayOutputStream(); baos.write(0x80); return hex(baos.toByteArray()); }
  static Object bPsWrite80() throws IOException { Path p=fresh("ps80.bin"); try (var ps=new PrintStream(new FileOutputStream(p.toFile()))) { ps.write(0x80); } return hex(Files.readAllBytes(p)); }
  static Object bPsMix() throws IOException { Path p=fresh("psmix.bin"); try (var ps=new PrintStream(new FileOutputStream(p.toFile()))) { ps.print("hi"); ps.write(new byte[]{65},0,1); } return hex(Files.readAllBytes(p)); }
  static Object bBwNullStr() throws IOException { Path p=fresh("bwnull.txt"); try (var bw=Files.newBufferedWriter(p)) { bw.write((String) null); } return Files.readString(p); }
  static Object bSwNullStr() { var sw=new StringWriter(); sw.write((String) null); return sw.toString(); }
  static Object bPropsClosed() throws IOException { Path p=fresh("pc.properties"); Files.writeString(p,"k=v\n"); var fis=new FileInputStream(p.toFile()); fis.close(); var props=new Properties(); props.load(fis); return props.getProperty("k"); }
  static Object bPropsPartial() throws IOException { Path p=fresh("pp.properties"); Files.writeString(p,"xk=v\n"); try (var fis=new FileInputStream(p.toFile())) { fis.read(); var props=new Properties(); props.load(fis); return props.getProperty("k"); } }
  // Controls.
  static Object bBaosWriteAscii() { var baos=new ByteArrayOutputStream(); baos.write(65); return hex(baos.toByteArray()); }
  static Object bPropsFresh() throws IOException { Path p=fresh("pf.properties"); Files.writeString(p,"k=v\n"); try (var fis=new FileInputStream(p.toFile())) { var props=new Properties(); props.load(fis); return props.getProperty("k"); } }
  static Object bWsAppendUtf8() throws IOException { Path p=fresh("ws-8.txt"); Files.writeString(p,"a"); Files.writeString(p,"b",StandardOpenOption.APPEND); return Files.readString(p); }

  // --- B4: counted primitives -----------------------------------------------------------------
  static Object bDataMarkSupported() { return new DataInputStream(new ByteArrayInputStream(new byte[]{1,2,3})).markSupported(); }
  static Object bPlainFilterOpaque() throws IOException {
    PlainFilter pf=new PlainFilter(new ByteArrayInputStream(new byte[]{1,2,3}));
    // An opaque buffer: a path outside Decaf's modelled roots is counted (a placeholder array);
    // in Java it is this process's stat line, always longer than the 3 bytes read.
    byte[] buf=Files.readAllBytes(Path.of("/proc/self/stat"));
    int n, total=0, loops=0;
    while ((n=pf.read(buf))!=-1 && loops++<10) total+=n;
    return total;
  }
  static Object bTokenizerLoop() throws IOException { StreamTokenizer st=new StreamTokenizer(new StringReader("abc")); int c=0; while (st.nextToken()!=StreamTokenizer.TT_EOF && c<10) c++; return c; }

  // --- NB1: an in-memory sink under a counted wrapper -------------------------------------------
  static Object bDosBaos() throws IOException { var baos=new ByteArrayOutputStream(); var dos=new DataOutputStream(baos); dos.writeInt(42); dos.flush(); return baos.size(); }

  public static String oosFile() { return show(Round9::bOosFile); }
  public static String oosBaos() { return show(Round9::bOosBaos); }
  public static String gzipOutFile() { return show(Round9::bGzipOutFile); }
  public static String gzipInFis() { return show(Round9::bGzipInFis); }
  public static String formatterFile() { return show(Round9::bFormatterFile); }
  public static String rafCreate() { return show(Round9::bRafCreate); }
  public static String scannerBadCharset() { return show(Round9::bScannerBadCharset); }
  public static String scannerPath() { return show(Round9::bScannerPath); }
  public static String lnrNull() { return show(Round9::bLnrNull); }
  public static String lnrZero() { return show(Round9::bLnrZero); }
  public static String pushbackZero() { return show(Round9::bPushbackZero); }
  public static String bosZero() { return show(Round9::bBosZero); }
  public static String charArrayNeg() { return show(Round9::bCharArrayNeg); }
  public static String fisFdNull() { return show(Round9::bFisFdNull); }
  public static String fosFdNull() { return show(Round9::bFosFdNull); }
  public static String pwStringNull() { return show(Round9::bPwStringNull); }
  public static String pwFileNull() { return show(Round9::bPwFileNull); }
  public static String pwStringNullCs() { return show(Round9::bPwStringNullCs); }
  public static String swNeg() { return show(Round9::bSwNeg); }
  public static String baosNeg() { return show(Round9::bBaosNeg); }
  public static String srNull() { return show(Round9::bSrNull); }
  public static String baisNegOff() { return show(Round9::bBaisNegOff); }
  public static String baisPastEnd() { return show(Round9::bBaisPastEnd); }
  public static String baisNegLen() { return show(Round9::bBaisNegLen); }
  public static String baisSlice() { return show(Round9::bBaisSlice); }
  public static String swSized() { return show(Round9::bSwSized); }
  public static String srRead() { return show(Round9::bSrRead); }
  public static String wsBuilder() { return show(Round9::bWsBuilder); }
  public static String wsAppendUtf16() { return show(Round9::bWsAppendUtf16); }
  public static String nbrReady() { return show(Round9::bNbrReady); }
  public static String nbrSkip0() { return show(Round9::bNbrSkip0); }
  public static String nbrPrefix() { return show(Round9::bNbrPrefix); }
  public static String baosWriteArr() { return show(Round9::bBaosWriteArr); }
  public static String baosWrite80() { return show(Round9::bBaosWrite80); }
  public static String psWrite80() { return show(Round9::bPsWrite80); }
  public static String psMix() { return show(Round9::bPsMix); }
  public static String bwNullStr() { return show(Round9::bBwNullStr); }
  public static String swNullStr() { return show(Round9::bSwNullStr); }
  public static String propsClosed() { return show(Round9::bPropsClosed); }
  public static String propsPartial() { return show(Round9::bPropsPartial); }
  public static String baosWriteAscii() { return show(Round9::bBaosWriteAscii); }
  public static String propsFresh() { return show(Round9::bPropsFresh); }
  public static String wsAppendUtf8() { return show(Round9::bWsAppendUtf8); }
  public static String dataMarkSupported() { return show(Round9::bDataMarkSupported); }
  public static String plainFilterOpaque() { return show(Round9::bPlainFilterOpaque); }
  public static String tokenizerLoop() { return show(Round9::bTokenizerLoop); }
  public static String dosBaos() { return show(Round9::bDosBaos); }

  static final String[] PROBES = {
    "oosFile", "oosBaos", "gzipOutFile", "gzipInFis", "formatterFile", "rafCreate",
    "scannerBadCharset", "scannerPath", "lnrNull", "lnrZero", "pushbackZero", "bosZero",
    "charArrayNeg", "fisFdNull", "fosFdNull",
    "pwStringNull", "pwFileNull", "pwStringNullCs", "swNeg", "baosNeg", "srNull", "baisNegOff",
    "baisPastEnd", "baisNegLen", "baisSlice", "swSized", "srRead",
    "wsBuilder", "wsAppendUtf16", "nbrReady", "nbrSkip0", "nbrPrefix", "baosWriteArr",
    "baosWrite80", "psWrite80", "psMix", "bwNullStr", "swNullStr", "propsClosed", "propsPartial",
    "baosWriteAscii", "propsFresh", "wsAppendUtf8",
    "dataMarkSupported", "plainFilterOpaque", "tokenizerLoop", "dosBaos",
  };

  public static void main(String[] args) throws Exception {
    for (String name : PROBES) System.out.println(name + "=" + Round9.class.getMethod(name).invoke(null));
  }
}
