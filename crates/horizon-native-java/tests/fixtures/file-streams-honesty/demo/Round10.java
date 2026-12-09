package demo;

import java.io.*;
import java.nio.file.*;
import java.util.*;

/**
 * Review round 9's follow-ups (round 10). Each `b…` body is one reproducer; `main` prints JDK
 * 25's answer for each as `name=answer` (java25-round10.txt). Run from an empty folder.
 */
public class Round10 {
  interface X { Object run() throws Exception; }
  static String show(X r){ try{return String.valueOf(r.run());}catch(Exception x){return x.getClass().getName()+":"+x.getMessage();} }
  static final Path D = Path.of("hon10");
  static byte[] abc(){ return new byte[]{10,20,30}; }

  static Path file(String name, String text) throws IOException {
    Files.createDirectories(D);
    Path p=D.resolve(name); Files.writeString(p,text); return p;
  }

  // --- NB2: ByteArrayInputStream's offset + length wraps in JDK 25 -------------------------
  static Object bBaisOverflowRead() { return new ByteArrayInputStream(abc(),2,Integer.MAX_VALUE).read(); }
  static Object bBaisOverflowAvailable() { return new ByteArrayInputStream(abc(),2,Integer.MAX_VALUE).available(); }
  static Object bBaisOverflowSkip() { var s=new ByteArrayInputStream(abc(),2,Integer.MAX_VALUE); return s.skip(10)+"/"+s.read(); }
  static Object bBaisNoOverflow() { var s=new ByteArrayInputStream(abc(),1,Integer.MAX_VALUE-1); return s.read()+"/"+s.available(); }
  static Object bBaisZeroAtEnd() throws IOException { return new ByteArrayInputStream(abc(),3,0).read(new byte[2],0,0); }
  static Object bBaisZeroAfterDrain() throws IOException { var s=new ByteArrayInputStream(abc()); s.readAllBytes(); return s.read(new byte[2],0,0); }
  static Object bBaisZeroMid() throws IOException { return new ByteArrayInputStream(abc()).read(new byte[2],0,0); }

  // --- NB1: getProperty after a counted load ------------------------------------------------
  static Object bPropsGetAfterCounted() throws IOException {
    Path p=file("props-closed.properties","k=v\n");
    var props=new Properties();
    var fis=new FileInputStream(p.toFile()); fis.close();
    try { props.load(fis); } catch (IOException ignored) {}
    return props.getProperty("k");
  }
  static Object bPropsGetFresh() throws IOException {
    Path p=file("props-fresh.properties","k=v\n");
    var props=new Properties();
    try (var fis=new FileInputStream(p.toFile())) { props.load(fis); }
    return props.getProperty("k")+"/"+props.getProperty("missing");
  }

  // --- NB5: load(FileInputStream) leaves the stream at its end ------------------------------
  static Object bPropsLoadThenRead() throws IOException {
    Path p=file("props-read.properties","k=v\n");
    try (var fis=new FileInputStream(p.toFile())) { var props=new Properties(); props.load(fis); return props.getProperty("k")+"/"+fis.read()+"/"+fis.available(); }
  }

  // --- NB3: JDK packages past sun/ -----------------------------------------------------------
  static Object bComSunCtor() { return new com.sun.net.httpserver.HttpPrincipal("u","r").getName(); }
  static Object bSaxCtor() { return new org.xml.sax.InputSource("sys").getSystemId(); }

  public static String baisOverflowRead() { return show(Round10::bBaisOverflowRead); }
  public static String baisOverflowAvailable() { return show(Round10::bBaisOverflowAvailable); }
  public static String baisOverflowSkip() { return show(Round10::bBaisOverflowSkip); }
  public static String baisNoOverflow() { return show(Round10::bBaisNoOverflow); }
  public static String baisZeroAtEnd() { return show(Round10::bBaisZeroAtEnd); }
  public static String baisZeroAfterDrain() { return show(Round10::bBaisZeroAfterDrain); }
  public static String baisZeroMid() { return show(Round10::bBaisZeroMid); }
  public static String propsGetAfterCounted() { return show(Round10::bPropsGetAfterCounted); }
  public static String propsGetFresh() { return show(Round10::bPropsGetFresh); }
  public static String propsLoadThenRead() { return show(Round10::bPropsLoadThenRead); }
  public static String comSunCtor() { return show(Round10::bComSunCtor); }
  public static String saxCtor() { return show(Round10::bSaxCtor); }

  static final String[] PROBES = {
    "baisOverflowRead", "baisOverflowAvailable", "baisOverflowSkip", "baisNoOverflow",
    "baisZeroAtEnd", "baisZeroAfterDrain", "baisZeroMid",
    "propsGetAfterCounted", "propsGetFresh", "propsLoadThenRead",
    "comSunCtor", "saxCtor",
  };

  public static void main(String[] args) throws Exception {
    for (String name : PROBES) System.out.println(name + "=" + Round10.class.getMethod(name).invoke(null));
  }
}
