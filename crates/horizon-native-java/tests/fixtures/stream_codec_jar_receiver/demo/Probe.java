package demo;

import java.util.function.Function;
import net.minecraft.network.codec.StreamCodec;

/** A mod's own StreamCodec used through the interface's defaults, as REI's display registry does. */
public final class Probe {
  static class Own implements StreamCodec<Object, String> {
    public String decode(Object in) { throw new AssertionError("decode"); }
    public void encode(Object out, String value) { throw new AssertionError("encode"); }
  }

  static final class Overriding implements StreamCodec<Object, String> {
    int calls;
    public String decode(Object in) { throw new AssertionError("decode"); }
    public void encode(Object out, String value) { throw new AssertionError("encode"); }
    @Override public <S> StreamCodec<S, String> cast() { calls++; return StreamCodec.super.cast(); }
    @Override public <U> StreamCodec<Object, U> dispatch(
        Function<? super U, ? extends String> type,
        Function<? super String, ? extends StreamCodec<? super Object, ? extends U>> codec) {
      calls++;
      return null;
    }
  }

  static StreamCodec<Object, Integer> dispatch(StreamCodec<Object, String> own) {
    return own.dispatch(
        value -> { throw new AssertionError("type"); },
        key -> { throw new AssertionError("codec"); });
  }

  public static String rows() {
    StreamCodec<Object, String> own = new Own();
    StreamCodec<Object, String> cast = own.cast();
    StreamCodec<Object, Integer> first = dispatch(cast), again = dispatch(cast);
    StreamCodec<Object, Integer> mapped = own.map(String::length, String::valueOf);
    Overriding over = new Overriding();
    StreamCodec<Object, String> viaInterface = over;
    boolean same = viaInterface.cast() == viaInterface;
    return "cast=" + (cast == own)
        + "\ndispatch=" + first.getClass().getName() + " " + (first != again)
        + "\nnulls=" + own.dispatch(null, null).getClass().getName()
        + "\nmap=" + mapped.getClass().getName()
        + "\nover=" + same + " " + (dispatch(over) == null) + " " + over.calls + "\n";
  }

  public static String counted() {
    try { dispatch(new Own()).decode(null); } catch (Throwable expected) {}
    return "done";
  }

  public static void main(String[] args) { System.out.print(rows()); }
}
