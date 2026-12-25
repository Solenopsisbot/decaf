import java.nio.*; import java.nio.charset.*; import java.util.*;
public class St {
  static String cs(String n){ return n; }
  static String run(String csn, int[] ops, boolean enc) {
    StringBuilder sb = new StringBuilder();
    CharsetEncoder e = Charset.forName(csn).newEncoder();
    CharsetDecoder d = Charset.forName(csn).newDecoder();
    for (int op : ops) {
      String r;
      try {
        if (enc) {
          switch (op) {
            case 0: r = "encOk:" + e.encode(CharBuffer.wrap("A")).remaining(); break;
            case 1: r = "encBad:" + e.encode(CharBuffer.wrap("\uD800")).remaining(); break;
            case 2: r = "canCs:" + e.canEncode("x"); break;
            case 3: r = "canCsBad:" + e.canEncode("\uD800"); break;
            case 4: r = "reset:" + (e.reset() == e); break;
            case 5: r = "onMal:" + (e.onMalformedInput(CodingErrorAction.REPLACE) == e); break;
            case 6: r = "canChar:" + e.canEncode('x'); break;
            case 7: r = "encEmpty:" + e.encode(CharBuffer.wrap("")).remaining(); break;
            case 8: r = "canCsEmpty:" + e.canEncode(""); break;
            case 9: r = "replaceWith:" + (e.replaceWith(new byte[]{0x3f}) == e); break;
            default: r = "?";
          }
        } else {
          switch (op) {
            case 0: r = "decOk:" + d.decode(ByteBuffer.wrap(new byte[]{65})).remaining(); break;
            case 1: r = "decBad:" + d.decode(ByteBuffer.wrap(new byte[]{(byte)0xFF})).remaining(); break;
            case 4: r = "reset:" + (d.reset() == d); break;
            case 5: r = "onMal:" + (d.onMalformedInput(CodingErrorAction.REPLACE) == d); break;
            case 7: r = "decEmpty:" + d.decode(ByteBuffer.wrap(new byte[]{})).remaining(); break;
            case 9: r = "replaceWith:" + (d.replaceWith("?") == d); break;
            default: r = "skip";
          }
        }
      } catch (Throwable t) { r = "EXC:" + t.getClass().getSimpleName() + ":" + t.getMessage(); }
      sb.append(r).append(" ; ");
    }
    return sb.toString();
  }
  public static void main(String[] a) {
    int[] encOps = {0,1,2,3,4,5,6,7,8,9};
    int[] decOps = {0,1,4,5,7,9};
    for (String csn : new String[]{"UTF-8","UTF-16"}) {
      for (boolean enc : new boolean[]{true,false}) {
        int[] ops = enc ? encOps : decOps;
        int L = 4;
        int[] idx = new int[L];
        while (true) {
          int[] seq = new int[L]; for (int i=0;i<L;i++) seq[i]=ops[idx[i]];
          System.out.println((enc?"E ":"D ")+csn+" "+Arrays.toString(seq)+" => "+run(csn, seq, enc));
          int k=L-1; while(k>=0 && ++idx[k]==ops.length){idx[k]=0;k--;} if(k<0)break;
        }
      }
    }
  }
}
