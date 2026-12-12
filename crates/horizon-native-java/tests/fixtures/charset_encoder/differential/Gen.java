import java.nio.*; import java.nio.charset.*; import java.util.*; import java.io.*;

/** Prints what JDK 25's CharsetEncoder/CharsetDecoder answer for every short input over an
 *  alphabet, under every pair of error actions. One line per case. */
public class Gen {
  static final String[] CS = {"UTF-8", "US-ASCII", "ISO-8859-1", "UTF-16", "UTF-16BE", "UTF-16LE"};
  static final CodingErrorAction[] ACT = {CodingErrorAction.REPORT, CodingErrorAction.REPLACE, CodingErrorAction.IGNORE};
  static final char[] CHARS = {0x0000, 'A', 0x007F, 0x0080, 0x00E9, 0x00FF, 0x0100, 0x07FF, 0x0800, 0xD7FF,
      0xD800, 0xDBFF, 0xDC00, 0xDFFF, 0xE000, 0xFEFF, 0xFFFD, 0xFFFE, 0xFFFF, 0x20AC};
  static final int[] BYTES = {0x00, 0x41, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xBF, 0xC0, 0xC1, 0xC2, 0xDF, 0xE0, 0xE1, 0xED, 0xEF, 0xF0, 0xF1, 0xF4, 0xF5, 0xFF, 0xFE, 0xD8, 0xDC, 0x3D, 0xDE};
  static final int[] BYTES4 = {0x41, 0x80, 0x8F, 0x90, 0xBF, 0xC2, 0xE0, 0xED, 0xF0, 0xF4, 0xF5};
  static final int[] BYTES16 = {0x00, 0x41, 0x80, 0xD8, 0xDC, 0x3D, 0xDE, 0xFE, 0xFF};
  static final String HEX = "0123456789ABCDEF";
  static String hb(byte b) { return "" + HEX.charAt((b >> 4) & 15) + HEX.charAt(b & 15); }
  static String hexs(byte[] r){StringBuilder s=new StringBuilder(); for(byte x:r) s.append(hb(x)); return s.toString();}
  static String hc(char c) { return "" + HEX.charAt((c >> 12) & 15) + HEX.charAt((c >> 8) & 15) + HEX.charAt((c >> 4) & 15) + HEX.charAt(c & 15); }
  static String ex(Throwable t) {
    String n = t.getClass().getSimpleName();
    return "EXC " + n + " " + t.getMessage();
  }
  static void enc(PrintStream out, String cs, CodingErrorAction m, CodingErrorAction u, byte[] repl, char[] in) {
    CharsetEncoder e = Charset.forName(cs).newEncoder();
    if (repl != null) e.replaceWith(repl);
    e.onMalformedInput(m).onUnmappableCharacter(u);
    CharBuffer cb = CharBuffer.wrap(new String(in));
    StringBuilder sb = new StringBuilder("E|" + cs + "|" + m + "|" + u + "|" + (repl == null ? "-" : hexs(repl)) + "|");
    for (char c : in) sb.append(hc(c)).append(' ');
    sb.append("|");
    try {
      ByteBuffer bb = e.encode(cb);
      sb.append("OK ");
      for (int i = bb.position(); i < bb.limit(); i++) sb.append(hb(bb.get(i)));
      sb.append(" cap=").append(bb.capacity()).append(" lim=").append(bb.limit()).append(" pos=").append(bb.position()).append(" arr=").append(bb.array().length).append(" in=").append(cb.position());
    } catch (Throwable t) { sb.append(ex(t)).append(" in=").append(cb.position()); }
    out.println(sb);
  }
  static void dec(PrintStream out, String cs, CodingErrorAction m, CodingErrorAction u, String repl, int[] in) {
    CharsetDecoder d = Charset.forName(cs).newDecoder();
    if (repl != null) d.replaceWith(repl);
    d.onMalformedInput(m).onUnmappableCharacter(u);
    byte[] b = new byte[in.length]; for (int i = 0; i < in.length; i++) b[i] = (byte) in[i];
    ByteBuffer bb = ByteBuffer.wrap(b);
    StringBuilder sb = new StringBuilder("D|" + cs + "|" + m + "|" + u + "|" + (repl == null ? "-" : hc(repl.charAt(0))) + "|");
    for (byte x : b) sb.append(hb(x)).append(' ');
    sb.append("|");
    try {
      CharBuffer cb = d.decode(bb);
      sb.append("OK ");
      for (int i = cb.position(); i < cb.limit(); i++) sb.append(hc(cb.get(i))).append(' ');
      sb.append("cap=").append(cb.capacity()).append(" lim=").append(cb.limit()).append(" pos=").append(cb.position()).append(" arr=").append(cb.array().length).append(" in=").append(bb.position());
    } catch (Throwable t) { sb.append(ex(t)).append(" in=").append(bb.position()); }
    out.println(sb);
  }
  static void encAll(PrintStream out, String cs, char[] alpha, int maxLen) {
    for (int len = 0; len <= maxLen; len++) {
      int[] idx = new int[len];
      while (true) {
        char[] in = new char[len]; for (int i = 0; i < len; i++) in[i] = alpha[idx[i]];
        for (CodingErrorAction m : ACT) for (CodingErrorAction u : ACT) enc(out, cs, m, u, null, in);
        int k = len - 1; while (k >= 0 && ++idx[k] == alpha.length) { idx[k] = 0; k--; }
        if (k < 0) break;
      }
    }
  }
  static void decAll(PrintStream out, String cs, int[] alpha, int maxLen, boolean allActions) {
    for (int len = 0; len <= maxLen; len++) {
      int[] idx = new int[len];
      while (true) {
        int[] in = new int[len]; for (int i = 0; i < len; i++) in[i] = alpha[idx[i]];
        for (CodingErrorAction m : ACT) dec(out, cs, m, CodingErrorAction.REPORT, null, in);
        if (len == 1) for (CodingErrorAction u : ACT) dec(out, cs, CodingErrorAction.REPLACE, u, null, in);
        int k = len - 1; while (k >= 0 && ++idx[k] == alpha.length) { idx[k] = 0; k--; }
        if (k < 0) break;
      }
    }
  }
  public static void main(String[] a) throws Exception {
    String mode = a[0];
    PrintStream out = new PrintStream(new BufferedOutputStream(System.out, 1 << 16), false, "US-ASCII");
    if (mode.equals("enc")) {
      for (String cs : CS) encAll(out, cs, CHARS, Integer.parseInt(a[1]));
      // custom replacement
      for (String cs : CS) for (char[] in : new char[][]{{0xD800}, {'A', 0xD800, 'B'}, {0x20AC}, {0xD83D, 0xDE00}, {0x100}})
        enc(out, cs, CodingErrorAction.REPLACE, CodingErrorAction.REPLACE, cs.startsWith("UTF-16") ? new byte[]{0x00, 0x2A} : new byte[]{0x2A}, in);
    } else if (mode.equals("dec")) {
      int n = Integer.parseInt(a[1]);
      for (String cs : CS) { decAll(out, cs, BYTES, 3, true); decAll(out, cs, cs.equals("UTF-8") ? BYTES4 : BYTES16, n, true); }
      for (String cs : CS) for (int[] in : new int[][]{{0x80}, {0xFF}, {0xD8}, {0x41, 0x80, 0x42}, {0xE2, 0x82}})
        dec(out, cs, CodingErrorAction.REPLACE, CodingErrorAction.REPLACE, "?", in);
    } else if (mode.equals("declong")) {
      decAll(out, "UTF-8", new int[]{0x41, 0x80, 0xA0, 0xC2, 0xE0, 0xED, 0xF0, 0x90}, 6, true);
      for (String cs : new String[]{"UTF-16", "UTF-16BE", "UTF-16LE"}) decAll(out, cs, new int[]{0x00, 0x41, 0xD8, 0xDC, 0xFE, 0xFF}, 6, true);
    } else if (mode.equals("legal")) {
      for (String cs : CS) {
        CharsetEncoder e = Charset.forName(cs).newEncoder();
        for (int len = 0; len <= 4; len++) {
          int[] idx = new int[len];
          while (true) {
            byte[] b = new byte[len]; for (int i = 0; i < len; i++) b[i] = (byte) BYTES[idx[i]];
            String r;
            try { r = String.valueOf(e.isLegalReplacement(b)); } catch (Throwable t) { r = ex(t); }
            out.println("L|" + cs + "|" + hexs(b) + "|" + r);
            int k = len - 1; while (k >= 0 && ++idx[k] == BYTES.length) { idx[k] = 0; k--; }
            if (k < 0) break;
          }
        }
      }
    } else if (mode.equals("can")) {
      for (String cs : CS) {
        CharsetEncoder e = Charset.forName(cs).newEncoder();
        StringBuilder sb = new StringBuilder(cs + " true:");
        int start = -1;
        for (int c = 0; c <= 0x10000; c++) {
          boolean ok = c < 0x10000 && e.canEncode((char) c);
          if (ok && start < 0) start = c;
          if (!ok && start >= 0) { sb.append(' ').append(Integer.toHexString(start)).append('-').append(Integer.toHexString(c - 1)); start = -1; }
        }
        out.println(sb);
      }
    }
    out.flush();
  }
}
