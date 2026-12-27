package fixture.api;

public class Thing {
    public int mass;

    public int weight() { throw new AssertionError("compile-time API"); }
}
