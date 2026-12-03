package decaf.rt.sandbox;

/** Check the member policy for cases whose public factory is itself blocked. */
public final class PolicyProbe {
    public static void check() {
        counted("java/beans/Expression", "getValue", "()Ljava/lang/Object;");
        counted("javax/xml/parsers/DocumentBuilder", "parse", "(Ljava/lang/String;)Lorg/w3c/dom/Document;");
        counted("java/util/prefs/Preferences", "flush", "()V");
        counted("jdk/jfr/Recording", "dump", "(Ljava/nio/file/Path;)V");
        counted("java/util/ServiceLoader", "loadInstalled", "(Ljava/lang/Class;)Ljava/util/ServiceLoader;");
        counted("java/util/ResourceBundle", "getBundle", "(Ljava/lang/String;)Ljava/util/ResourceBundle;");
        counted("java/util/stream/Gatherers", "mapConcurrent",
                "(ILjava/util/function/Function;)Ljava/util/stream/Gatherer;");
    }

    private static void counted(String owner, String name, String desc) {
        if (Policy.direct(owner, name, desc) != Policy.Action.COUNT) {
            throw new AssertionError(owner + "#" + name + desc);
        }
    }
}
