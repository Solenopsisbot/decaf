package decaf.rt.island;

/**
 * What {@link IslandHits} asks a loader that defines island classes: {@link IslandLoader} for an
 * island this launch built, {@link StoredIsland.Loader} for one an earlier launch built.
 */
interface IslandClasses {
    /** Whether {@code binary} is defined here as an aborting stub (EDGE-GAME, EDGE, NEIGHBOUR). */
    boolean isStub(String binary);
}
