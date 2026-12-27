package net.minecraft.fixture;

public class Flag extends FlagBase implements FlagBase.View {
    public Flag(boolean enabled) { super(enabled); }
    public Flag(int n) { super(n != 0); }
    @Override public Flag get() { return this; }
}
