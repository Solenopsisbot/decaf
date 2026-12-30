package decaf.rt;

import java.nio.file.*;
import java.util.List;

public class Run {
    public static void main(String[] args) throws Exception {
        LaneProbe.verify();
        try (var lines = Files.lines(Path.of(args[0]))) {
            lines.filter(s -> s.startsWith("M ") || s.startsWith("F ")).forEach(Bridge.rows::add);
        }
        var loader = new ModClassLoader(new String[]{args[1]}, args[0], Run.class.getClassLoader());
        try (java.io.Closeable closing = loader::close) {
            loader.loadClass("mod.Probe").getMethod("verify").invoke(null);
            if (Bridge.unknown != 1) throw new AssertionError("count: " + Bridge.unknown);
            // A copied prologue then takes the constructor's own host route, once. A this(...)
            // prologue that ends the body leaves it to the constructor it delegated to.
            for (String routed : new String[]{"Surface$EscapedFailure <init> (Ljava/lang/String;)V",
                    "Surface$IndexFailure <init> (I)V", "Surface$ForwardedFailure <init> (Ljava/lang/String;)V",
                    "Surface$ChainedFailure <init> (Ljava/lang/String;)V", "Surface$Offers <init> ()V",
                    "Surface$Tags <init> (Ljava/util/List;)V"}) {
                long n = Bridge.constructors.stream().filter(row -> row.contains("shimtest/" + routed + " ")).count();
                if (n != 1) throw new AssertionError(routed + " routed " + n + " times: " + Bridge.constructors);
            }
            // The chained failure ran its shim superclass's own constructor, route and all, just
            // before its own route (the probe also builds an ExternalFailure of its own earlier).
            int chained = Bridge.constructors.indexOf(Bridge.constructors.stream()
                    .filter(row -> row.contains("shimtest/Surface$ChainedFailure <init> ")).findFirst().orElseThrow());
            if (chained < 1 || !Bridge.constructors.get(chained - 1).contains("shimtest/Surface$ExternalFailure <init> (Ljava/lang/String;)V "))
                throw new AssertionError("superclass route: " + Bridge.constructors);
            if (Bridge.constructors.stream().anyMatch(row -> row.contains("shimtest/Surface$Tags <init> ()V ")))
                throw new AssertionError("delegating constructor routed: " + Bridge.constructors);
            var ctorRefusals = Bridge.refused.stream().filter(text -> text.startsWith("constructor ")).toList();
            if (!ctorRefusals.equals(List.of("constructor java/lang/RuntimeException",
                    "constructor java/lang/RuntimeException", "constructor java/util/ArrayList")))
                throw new AssertionError("constructor refusals: " + ctorRefusals);
            // Three unmodelled static reference reads: counted once each, and never
            // answered with a null the mod could mistake for the game's own value.
            if (Bridge.statics != 3) throw new AssertionError("counted static reads: " + Bridge.statics);
            var staticRefusals = Bridge.refused.stream()
                    .filter(text -> text.startsWith("counted static field ")).toList();
            if (staticRefusals.size() != 3) throw new AssertionError("static refusals: " + Bridge.refused);
            for (String field : new String[]{"UNMODELLED_OBJECT", "UNMODELLED_LIST", "UNMODELLED_MIDDLE"})
                if (staticRefusals.stream().noneMatch(text -> text.contains("#" + field)))
                    throw new AssertionError("refusal names " + field + ": " + staticRefusals);
        }
    }
}
