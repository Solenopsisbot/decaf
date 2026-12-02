package probe;
import probe.mixin.MemberException;
import probe.mixin.MemberType;
public final class Target {
  public MemberType field;
  public Target(String value) throws MemberException {}
  public MemberType typedReturn(String value) throws MemberException { return null; }
  public String typedThrows(String value) throws MemberException { return value; }
}
