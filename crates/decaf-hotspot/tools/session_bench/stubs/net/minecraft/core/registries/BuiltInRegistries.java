package net.minecraft.core.registries;

/**
 * Compile-only stand-in for the session bench: the generated {@code BuiltInRegistries} has no
 * static fields, because a mod's {@code getstatic} on it is rewritten to the host's accessor.
 */
public final class BuiltInRegistries {
    public static final net.minecraft.core.DefaultedRegistry ITEM = null;
}
