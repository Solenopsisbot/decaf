package net.minecraft.fixture;

public abstract class FlagBase {
    protected FlagBase(boolean enabled) {}
    public interface View { FlagBase get(); }
    public interface DefaultView { default FlagBase get() { return null; } }
}
