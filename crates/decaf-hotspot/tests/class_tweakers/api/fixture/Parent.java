package fixture;

public interface Parent {
    default int inherited() { return 2; }
    default int parent() { return 9; }
}
