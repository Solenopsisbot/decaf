package game;

public class Item {
    public Item() {}
    public static PackageItem packageItem() { return new ConcreteItem(); }
}

// The caller needs a tweaker to see the symbolic owner, even if the receiver
// has an ordinary implementation of the injected interface's method.
abstract class PackageItem extends Item implements java.util.function.IntSupplier {}

final class ConcreteItem extends PackageItem {
    public int getAsInt() { return 4; }
}
