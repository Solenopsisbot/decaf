package outside;
public enum LibraryEnum {
  FIRST, SECOND;
  public static Class<Thread.State> type() { return Thread.State.class; }
}
