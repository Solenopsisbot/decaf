package m5probe;

public class MultiSessionProbe {
    static final class CollidingKey {
        @Override public int hashCode() { return "java.vendor".hashCode(); }
        @Override public boolean equals(Object o) { return "java.vendor".equals(o); }
    }

    static final class ThrowingKey {
        @Override public int hashCode() { throw new RuntimeException("m4-hash-boom"); }
        @Override public boolean equals(Object o) { throw new RuntimeException("m4-eq-boom"); }
    }

    public static String setDump() {
        return System.setProperty("fabric.event.dumpInvokers", "x");
    }

    public static String clearDump() {
        return System.clearProperty("fabric.event.dumpInvokers");
    }

    public static String escapeThenReset() {
        System.getProperties();
        System.setProperties(null);
        return "reset";
    }

    public static String mutateAllThree() {
        // Condition 5: pre-existing host keys must not leak into a clean launch's overlay.
        if (System.getProperty("decaf.m5.preexisting.mod") != null) {
            throw new AssertionError("host preexisting.mod leaked into overlay");
        }
        if (System.getProperty("decaf.m5.preexisting.clr") != null) {
            throw new AssertionError("host preexisting.clr leaked into overlay");
        }
        System.setProperty("decaf.m5.preexisting.mod", "changed-by-mod");
        System.clearProperty("decaf.m5.preexisting.clr");
        System.setProperty("decaf.m5.added", "added-by-mod");
        return "mutated";
    }

    public static String resetViaSetPropertiesNull() {
        System.setProperties(null);
        if (System.getProperty("decaf.m5.added") != null) {
            throw new AssertionError("added key survived setProperties(null)");
        }
        return "reset-null";
    }

    public static String mutateAgainBeforeDrop() {
        System.setProperty("decaf.m5.preexisting.mod", "changed-before-drop");
        System.clearProperty("decaf.m5.preexisting.clr");
        System.setProperty("decaf.m5.added", "added-before-drop");
        return "mutated-2";
    }

    public static String session2EvilKeys() {
        System.setProperty("decaf.m5.s2.added", "s2-val");
        // Dropping the counted placeholders is allowed. A key callback throwing
        // here must fail the test, so leave exceptions uncaught.
        // The first non-String write taints the table. A fresh getProperties()
        // would itself count and prevent the second put from reaching the table.
        var props = System.getProperties();
        props.put(new CollidingKey(), "evil");
        props.put(new ThrowingKey(), "evil");
        return "s2-done";
    }

    public static String skippedXml() throws Exception {
        System.setProperty("decaf.xml", "old");
        System.getProperties().loadFromXML(new java.io.ByteArrayInputStream(new byte[0]));
        return "skipped";
    }

    public static String session3Clean() {
        if (!Boolean.getBoolean("log4j2.formatMsgNoLookups")) throw new AssertionError("launch flag missing");
        if (System.getProperty("decaf.m5.added") != null) {
            throw new AssertionError("s1 added leaked into s3");
        }
        if (System.getProperty("decaf.m5.s2.added") != null) {
            throw new AssertionError("s2 added leaked into s3");
        }
        System.setProperty("decaf.m5.s3.clean", "ok");
        if (!"ok".equals(System.getProperty("decaf.m5.s3.clean"))) {
            throw new AssertionError("s3 clean write failed");
        }
        return "s3-clean";
    }
}
