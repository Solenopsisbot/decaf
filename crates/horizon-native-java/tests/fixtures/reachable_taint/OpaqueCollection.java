package com.google.common.collect;

/** Omitted library code: its package and method name do not prove it read-only. */
public final class OpaqueCollection {
    public static java.util.Collection<?> get(Object root) {
        lib.Mutator.touch(root);
        return java.util.List.of();
    }
}
