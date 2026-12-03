package demo;

import java.util.*;
import java.util.concurrent.TimeUnit;
import net.minecraft.core.Direction;
import outside.LibraryEnum;

public final class Probe {
  enum Color { RED, GREEN, BLUE { @Override public String toString() { return "blue"; } } }

  private static String map(EnumMap<Color, String> map) {
    map.put(Color.GREEN, "g");
    map.put(Color.RED, "r");
    return map.toString();
  }

  public static String exact() {
    EnumSet<Color> all = EnumSet.allOf(Color.class);
    EnumSet<Color> none = EnumSet.noneOf(Color.class);
    EnumSet<Color> range = EnumSet.range(Color.RED, Color.GREEN);
    EnumSet<Color> fixed = EnumSet.of(Color.BLUE, Color.RED, Color.BLUE);
    EnumSet<Color> varargs = EnumSet.of(Color.GREEN, new Color[] { Color.BLUE, Color.RED });
    EnumSet<Color> complement = EnumSet.complementOf(fixed);
    EnumSet<Color> copiedCollection = EnumSet.copyOf(new ArrayList<>(fixed));
    EnumSet<Color> copiedSet = EnumSet.copyOf(fixed);
    return all + "|" + none + "|" + range + "|" + fixed + "|" + varargs + "|"
        + complement + "|" + copiedCollection + "|" + copiedSet + "|"
        + map(new EnumMap<Color, String>(Color.class)) + "|"
        + map(new EnumMap<Color, String>(Map.of(Color.RED, "r")));
  }

  public static String arities() {
    return EnumSet.of(Color.BLUE) + "|" + EnumSet.of(Color.BLUE, Color.RED) + "|"
        + EnumSet.of(Color.BLUE, Color.GREEN, Color.RED) + "|"
        + EnumSet.of(Color.BLUE, Color.GREEN, Color.RED, Color.RED) + "|"
        + EnumSet.of(Color.BLUE, Color.GREEN, Color.RED, Color.RED, Color.BLUE) + "|"
        + EnumSet.of(Color.BLUE, Color.RED, Color.GREEN, Color.RED, Color.GREEN, Color.BLUE);
  }

  public static String emptyCopies() {
    EnumSet<Color> none = EnumSet.noneOf(Color.class);
    Collection<Color> collection = none;
    EnumMap<Color, String> empty = new EnumMap<>(Color.class);
    Map<Color, String> sourceMap = empty;
    return EnumSet.copyOf(none) + "|" + EnumSet.copyOf(collection) + "|"
        + new EnumMap<>(empty) + "|" + new EnumMap<>(sourceMap);
  }

  public static String addOrder() {
    EnumSet<Color> set = EnumSet.noneOf(Color.class);
    boolean first = set.add(Color.BLUE);
    boolean second = set.add(Color.RED);
    boolean duplicate = set.add(Color.BLUE);
    return first + "|" + second + "|" + duplicate + "|" + set;
  }

  public static String direction() {
    EnumSet<Direction> all = EnumSet.allOf(Direction.class);
    EnumSet<Direction> none = EnumSet.noneOf(Direction.class);
    none.add(Direction.EAST);
    none.add(Direction.DOWN);
    EnumSet<Direction> range = EnumSet.range(Direction.NORTH, Direction.WEST);
    EnumMap<Direction, String> map = new EnumMap<>(Direction.class);
    map.put(Direction.EAST, "e");
    return all.size() + "|" + none.size() + "|" + range.size() + "|"
        + EnumSet.of(Direction.UP).size() + "|"
        + EnumSet.of(Direction.UP, Direction.DOWN).size() + "|"
        + EnumSet.of(Direction.UP, Direction.DOWN, Direction.NORTH).size() + "|"
        + EnumSet.of(Direction.UP, Direction.DOWN, Direction.NORTH, Direction.WEST).size() + "|"
        + EnumSet.of(Direction.UP, Direction.DOWN, Direction.NORTH, Direction.WEST, Direction.EAST).size() + "|"
        + EnumSet.of(Direction.UP, Direction.DOWN, Direction.NORTH, Direction.WEST, Direction.EAST, Direction.SOUTH).size() + "|"
        + EnumSet.complementOf(none).size() + "|" + EnumSet.copyOf(none).size() + "|"
        + EnumSet.copyOf((Collection<Direction>)none).size() + "|"
        + map.size() + "|" + new EnumMap<Direction, String>((Map<Direction, String>)map).size();
  }

  public static String capturedJdk() {
    EnumSet<TimeUnit> set = EnumSet.of(TimeUnit.HOURS, TimeUnit.SECONDS);
    Collection<TimeUnit> source = List.of(TimeUnit.HOURS, TimeUnit.SECONDS);
    EnumMap<TimeUnit, String> map = new EnumMap<>(TimeUnit.class);
    map.put(TimeUnit.HOURS, "h");
    map.put(TimeUnit.SECONDS, "s");
    return EnumSet.allOf(TimeUnit.class) + "|" + EnumSet.noneOf(TimeUnit.class) + "|"
        + EnumSet.range(TimeUnit.SECONDS, TimeUnit.HOURS) + "|"
        + EnumSet.of(TimeUnit.HOURS) + "|" + set + "|"
        + EnumSet.of(TimeUnit.HOURS, TimeUnit.SECONDS, TimeUnit.DAYS) + "|"
        + EnumSet.of(TimeUnit.HOURS, TimeUnit.SECONDS, TimeUnit.DAYS, TimeUnit.MINUTES) + "|"
        + EnumSet.of(TimeUnit.HOURS, TimeUnit.SECONDS, TimeUnit.DAYS, TimeUnit.MINUTES, TimeUnit.NANOSECONDS) + "|"
        + EnumSet.of(TimeUnit.HOURS, TimeUnit.SECONDS, TimeUnit.DAYS, TimeUnit.MINUTES, TimeUnit.NANOSECONDS, TimeUnit.MICROSECONDS) + "|"
        + EnumSet.complementOf(set) + "|" + EnumSet.copyOf(set) + "|" + EnumSet.copyOf(source) + "|"
        + map + "|" + new EnumMap<TimeUnit, String>((Map<TimeUnit, String>)map) + "|"
        + EnumSet.allOf(StackWalker.Option.class);
  }

  // Every counted row immediately reads the new set/map directly. No formatting
  // helper is allowed to hide an exact size() answer from an uncertain placeholder.
  public static String jdkAll() { return "" + EnumSet.allOf(Thread.State.class).size(); }
  public static String jdkNone() { return "" + EnumSet.noneOf(Thread.State.class).size(); }
  public static String jdkRange() { return "" + EnumSet.range(java.time.DayOfWeek.MONDAY, java.time.DayOfWeek.WEDNESDAY).size(); }
  public static String jdkOf1() { return "" + EnumSet.of(Thread.State.NEW).size(); }
  public static String jdkOf2() { return "" + EnumSet.of(Thread.State.NEW, Thread.State.RUNNABLE).size(); }
  public static String jdkOf3() { return "" + EnumSet.of(Thread.State.NEW, Thread.State.RUNNABLE, Thread.State.BLOCKED).size(); }
  public static String jdkOf4() { return "" + EnumSet.of(Thread.State.NEW, Thread.State.RUNNABLE, Thread.State.BLOCKED, Thread.State.WAITING).size(); }
  public static String jdkOf5() { return "" + EnumSet.of(Thread.State.NEW, Thread.State.RUNNABLE, Thread.State.BLOCKED, Thread.State.WAITING, Thread.State.TIMED_WAITING).size(); }
  public static String jdkVarargs() { return "" + EnumSet.of(Thread.State.NEW, Thread.State.RUNNABLE, Thread.State.BLOCKED, Thread.State.WAITING, Thread.State.TIMED_WAITING, Thread.State.TERMINATED).size(); }
  public static String jdkComplement() { return "" + EnumSet.complementOf(EnumSet.noneOf(Thread.State.class)).size(); }
  public static String jdkCopyCollection() {
    Collection<Thread.State> source = EnumSet.allOf(Thread.State.class);
    return "" + EnumSet.copyOf(source).size();
  }
  public static String jdkCopySet() { return "" + EnumSet.copyOf(EnumSet.noneOf(Thread.State.class)).size(); }
  public static String jdkMapClass() { return "" + new EnumMap<Thread.State, String>(Thread.State.class).size(); }
  public static String jdkMapMap() {
    Map<Thread.State, String> source = new EnumMap<>(Thread.State.class);
    return "" + new EnumMap<>(source).size();
  }
  public static String jdkMapEnumMap() { return "" + new EnumMap<>(new EnumMap<Thread.State, String>(Thread.State.class)).size(); }
  public static String libraryAll() { return "" + EnumSet.allOf(LibraryEnum.class).size(); }
  public static String libraryNone() { return "" + EnumSet.noneOf(LibraryEnum.class).size(); }
  public static String libraryMap() { return "" + new EnumMap<LibraryEnum, String>(LibraryEnum.class).size(); }
  public static String fmlMapClass() { return "" + new EnumMap<net.neoforged.fml.loading.FMLPaths, String>(net.neoforged.fml.loading.FMLPaths.class).size(); }
  public static String unknownClassAll() { return "" + EnumSet.allOf(LibraryEnum.type()).size(); }
  public static String unknownClassNone() { return "" + EnumSet.noneOf(LibraryEnum.type()).size(); }
  public static String unknownClassMap() { return "" + new EnumMap<Thread.State, String>(LibraryEnum.type()).size(); }

  public static String nullErrors() {
    StringBuilder out = new StringBuilder();
    try { EnumSet.allOf((Class<Color>)null); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { EnumSet.noneOf((Class<Color>)null); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { new EnumMap<Color, String>((Class<Color>)null); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { new EnumMap<Color, String>((Map<Color, String>)null); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { new EnumMap<Color, String>((EnumMap<Color, String>)null); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    return out.toString();
  }

  public static String errors() {
    StringBuilder out = new StringBuilder();
    try { EnumSet.range(Color.GREEN, Color.RED); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { EnumSet.copyOf(new ArrayList<Color>()); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { EnumSet.range(Color.BLUE, Color.RED); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    out.append('|');
    try { new EnumMap<Color, String>(new HashMap<Color, String>()); } catch (RuntimeException e) { out.append(e.getClass().getName()).append(':').append(e.getMessage()); }
    return out.toString();
  }
}
