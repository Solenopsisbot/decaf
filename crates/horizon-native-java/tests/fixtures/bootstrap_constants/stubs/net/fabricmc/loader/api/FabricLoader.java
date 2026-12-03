package net.fabricmc.loader.api;

import java.nio.file.Path;

/** Compile-only stand-in: the interpreter's host answers every member. */
public interface FabricLoader {
    static FabricLoader getInstance() { throw new AssertionError("host answers"); }
    Path getGameDir();
    Path getConfigDir();
}
