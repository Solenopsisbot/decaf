package demo;

import unknown.Source;

public final class DerefProbe {
    private static boolean caught;
    private static Object saved;
    private static final Object[] slots = new Object[1];
    private Object held;
    private static final java.util.List<Object> list = new java.util.ArrayList<>();

    public static String run() {
        try {
            Source.lock().lock();
            return "continued";
        } catch (NullPointerException error) {
            caught = true;
            return "caught";
        }
    }
    public static String retryInit() {
        try { return InitProbe.run(); }
        catch (ExceptionInInitializerError | NoClassDefFoundError error) {
            InitState.caught = true;
            return "caught-init";
        }
    }
    public static String wasCaught() { return caught ? "caught" : "clean"; }
    public static String ifNull() { return Source.object() == null ? "null" : "present"; }
    public static String ifNonNull() { return Source.object() != null ? "present" : "null"; }
    public static String instanceOf() { return Source.object() instanceof Object ? "yes" : "no"; }
    public static String cast() { Object value = Source.object(); Source cast = (Source)value; return "cast"; }
    public static String readField() { int value = Source.object().field; return "read"; }
    public static String writeField() { Source.object().field = 1; return "written"; }
    public static String length() { int value = Source.array().length; return "length"; }
    public static String loadElement() { Object value = Source.array()[0]; return "loaded"; }
    public static String storeElement() { Source.array()[0] = "value"; return "stored"; }
    public static String monitor() { synchronized(Source.object()) { return "locked"; } }
    public static String throwValue() {
        try { throw Source.exception(); }
        catch (RuntimeException error) { caught = true; return "caught"; }
    }
    public static String compare() { return Source.object() == new Object() ? "same" : "different"; }
    public static String listSize() { int value = Source.list().size(); return "size"; }
    private static Object identity(Object value) { return value; }
    public static String store() {
        Object value = identity(Source.object());
        saved = value;
        slots[0] = value;
        DerefProbe box = new DerefProbe();
        box.held = value;
        saved = box.held;
        return "stored";
    }
    public static String readSaved() { return saved == null ? "null" : "present"; }
    public static String readSlot() { return slots[0] == null ? "null" : "present"; }
    public static String mutateList() {
        list.add(Source.object());
        return "mutated";
    }
    public static String readList() { return Integer.toString(list.size()); }
    public static String forward() { Source.consume(Source.object()); return "forwarded"; }
    public static Object returnValue() { return Source.object(); }
    public static String implicitCollectionText() {
        try {
            String text = java.util.List.of(new Object()).toString();
            text.substring(10, 11);
            return "continued";
        } catch (IndexOutOfBoundsException error) {
            caught = true;
            return "caught";
        }
    }
    public static String implicitLambdaText() {
        try {
            Runnable lambda = () -> {};
            String text = java.util.List.of(lambda).toString();
            text.substring(10, 11);
            return "continued";
        } catch (IndexOutOfBoundsException error) {
            caught = true;
            return "caught";
        }
    }
    public static String manualList() {
        try {
            net.neoforged.fml.ModList.get().getMods().size();
            return "size";
        } catch (NullPointerException error) {
            caught = true;
            return "caught";
        }
    }
    public static String realNull() {
        try { Object value = null; value.toString(); return "continued"; }
        catch (NullPointerException error) { return "real-npe"; }
    }
    public static void main(String[] args) {
        System.out.println("run=" + run());
        System.out.println("init=" + InitProbe.run());
        System.out.println("retryInit=" + retryInit());
        System.out.println("wasCaught=" + wasCaught());
        System.out.println("initCaught=" + InitState.wasCaught());
        System.out.println("ifNull=" + ifNull());
        System.out.println("ifNonNull=" + ifNonNull());
        System.out.println("instanceOf=" + instanceOf());
        System.out.println("cast=" + cast());
        System.out.println("readField=" + readField());
        System.out.println("writeField=" + writeField());
        System.out.println("length=" + length());
        System.out.println("loadElement=" + loadElement());
        System.out.println("storeElement=" + storeElement());
        System.out.println("monitor=" + monitor());
        System.out.println("compare=" + compare());
        System.out.println("listSize=" + listSize());
        System.out.println("store=" + store());
        System.out.println("readSaved=" + readSaved());
        System.out.println("readSlot=" + readSlot());
        System.out.println("forward=" + forward());
        System.out.println("mutateList=" + mutateList());
        System.out.println("readList=" + readList());
        System.out.println("implicitCollectionText=" + implicitCollectionText());
        System.out.println("implicitLambdaText=" + implicitLambdaText());
        System.out.println("manualList=" + manualList());
        System.out.println("metadata=" + MetadataProbe.run());
        System.out.println("metadataCaught=" + MetadataProbe.wasCaught());
        System.out.println("metadataField=" + MetadataProbe.field());
        System.out.println("metadataFieldCaught=" + MetadataProbe.wasCaught());
        System.out.println("metadataStaticField=" + MetadataProbe.staticField());
        System.out.println("metadataStaticFieldCaught=" + MetadataProbe.wasCaught());
        System.out.println("realNull=" + realNull());
        System.out.println("throwValue=" + throwValue());
    }
}
