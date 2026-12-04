package fixture.api;

/** Compile-time API only: mods compile against these, then run against the shims. */
public interface Spec {
    String name();
}
