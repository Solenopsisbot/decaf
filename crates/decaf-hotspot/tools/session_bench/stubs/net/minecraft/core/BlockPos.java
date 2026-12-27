package net.minecraft.core;

/**
 * Compile-only stand-in for the session bench. The generated {@code BlockPos} has no {@code ZERO}
 * field: a mod's {@code getstatic} on it is rewritten to the host's accessor, which answers it.
 */
public class BlockPos {
    public static final BlockPos ZERO = null;

    public BlockPos(int x, int y, int z) {}

    public int getX() {
        throw new AssertionError("the host answers");
    }
}
