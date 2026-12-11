package fixture;

/** The mod's own interface, which its tweaker injects into game/Item. */
public interface Extra {
    default int extra() { return 7; }
}
