package net.minecraft.fixture;

public class Flag extends FlagBase implements FlagBase.View {
    protected Flag(boolean enabled) { super(enabled); }
    protected Flag(int n) { super(n != 0); }
    @Override public Flag get() { return this; }
}
