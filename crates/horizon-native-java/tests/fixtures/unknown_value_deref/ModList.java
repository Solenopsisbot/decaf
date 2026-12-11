package net.neoforged.fml;

/** Oracle-only class: the native fixture packs demo classes, not this stub. */
public final class ModList {
    private static final ModList INSTANCE = new ModList();
    public static ModList get() { return INSTANCE; }
    public java.util.List<Object> getMods() { return java.util.List.of("known"); }
}
