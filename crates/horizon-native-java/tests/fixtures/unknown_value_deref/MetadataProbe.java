package demo;

import unknown.Source;

public final class MetadataProbe {
    private static boolean caught;
    public static String run() {
        try {
            int length = Source.class.getDeclaredMethods().length;
            return "members";
        } catch (NullPointerException error) {
            caught = true;
            return "caught";
        }
    }
    public static String field() {
        try {
            new unknown.Holder().value.toString();
            return "field";
        } catch (NullPointerException error) {
            caught = true;
            return "caught";
        }
    }
    public static String staticField() {
        try {
            unknown.Holder.staticValue.toString();
            return "field";
        } catch (NullPointerException error) {
            caught = true;
            return "caught";
        }
    }
    public static String wasCaught() { return caught ? "caught" : "clean"; }
}
