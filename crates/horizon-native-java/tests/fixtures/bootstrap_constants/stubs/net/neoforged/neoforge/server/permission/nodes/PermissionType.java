package net.neoforged.neoforge.server.permission.nodes;

/** Compile-only stand-in: the interpreter's host answers every member. */
public final class PermissionType {
    public String typeName() { throw new AssertionError("host answers"); }
    public Class<?> typeToken() { throw new AssertionError("host answers"); }
}
