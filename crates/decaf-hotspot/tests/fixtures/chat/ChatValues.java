package decaf.rt;

import java.lang.ref.WeakReference;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.List;
import net.minecraft.ChatFormatting;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.Style;
import net.minecraft.network.chat.TextColor;

/** Trusted JNI fixture, compiled against the generated Fabric surface. */
public final class ChatValues {
    private static void check(boolean ok, String reason) {
        if (!ok) throw new AssertionError(reason);
    }

    private static <T> T field(Class<T> owner, String name) throws Exception {
        // ShimGen emits synthetic static field accessors.
        return owner.cast(owner.getMethod("$decaf$get$" + name).invoke(null));
    }

    private static void checkRetention(MutableComponent component) {
        Style set = component.getStyle();
        TextColor rgb = set.getColor();
        WeakReference<Style> saved = new WeakReference<>(set);
        WeakReference<TextColor> colour = new WeakReference<>(rgb);
        set = null;
        rgb = null;
        System.gc();
        check(saved.get() != null && saved.get() == component.getStyle(), "collected stored style");
        check(colour.get() != null && colour.get() == component.getStyle().getColor(), "collected stored RGB");
    }

    // Each root below is the only strong reference the fixture retains.
    // In particular its child is styled *after* insertion into the parent.
    private record Retained(MutableComponent root, WeakReference<MutableComponent> child,
                            WeakReference<Style> style, WeakReference<TextColor> colour) {}

    private static Retained parentOnly(int path) {
        MutableComponent child = Component.literal("child");
        MutableComponent root = switch (path) {
            case 0 -> Component.literal("root").append(child);
            case 1 -> Component.literal("root").append(child).copy();
            case 2 -> Component.translatable("demo.key", child);
            case 3 -> Component.translatable("demo.key", child).plainCopy();
            case 4 -> Component.translatable("demo.key", child).copy();
            case 5 -> Component.literal("root").append(child);
            default -> throw new AssertionError(path);
        };
        if (path == 5) child.append(root); // A cycle is legal until rendered.
        TextColor colour = TextColor.fromRgb(0x124500 + path);
        Style style = child.getStyle().withColor(colour).withBold(true);
        check(child.setStyle(style) == child, "setStyle child");
        return new Retained(root, new WeakReference<>(child), new WeakReference<>(style),
                new WeakReference<>(colour));
    }

    private static void parentAfterCollection(Retained retained, int path) {
        MutableComponent child = retained.child().get();
        check(child != null, "collected retained child " + path);
        Style style = retained.style().get();
        TextColor colour = retained.colour().get();
        check(style != null && child.getStyle() == style, "collected child style " + path);
        check(colour != null && style.getColor() == colour, "collected child colour " + path);
        check(colour.getValue() == 0x124500 + path && style.isBold(), "changed child values " + path);
        java.lang.ref.Reference.reachabilityFence(retained.root());
    }

    private static WeakReference<?>[] checkParentEdges() {
        Retained[] roots = new Retained[6];
        for (int i = 0; i < roots.length; i++) roots[i] = parentOnly(i);
        WeakReference<Object> control = new WeakReference<>(new Object());
        for (int attempt = 0; attempt < 4 && !control.refersTo(null); attempt++) System.gc();
        check(control.refersTo(null), "retention test inconclusive because GC did not clear control");
        WeakReference<?>[] retired = new WeakReference<?>[4 * roots.length];
        for (int i = 0; i < roots.length; i++) {
            Retained retained = roots[i];
            parentAfterCollection(retained, i);
            retired[4 * i] = new WeakReference<>(retained.root());
            retired[4 * i + 1] = retained.child();
            retired[4 * i + 2] = retained.style();
            retired[4 * i + 3] = retained.colour();
        }
        java.lang.ref.Reference.reachabilityFence(roots);
        return retired;
    }

    private static void checkComponentOwnership() {
        WeakReference<?>[] retired = checkParentEdges();
        for (int attempt = 0; attempt < 4; attempt++) {
            System.gc();
            boolean allGone = true;
            for (WeakReference<?> ref : retired) allGone &= ref.refersTo(null);
            if (allGone) return;
        }
        for (int i = 0; i < retired.length; i++) {
            check(retired[i].refersTo(null), "component retained past root lifetime, path "
                    + (i / 4) + ", field " + (i % 4));
        }
    }

    private static void checkComponentFields(Style empty, TextColor rgb) {
        MutableComponent plain = Component.literal("hi");
        MutableComponent bold = Component.literal("hi").withStyle(ChatFormatting.BOLD);
        MutableComponent copy = bold.copy();
        check(bold.getStyle().isBold() && bold.getStyle() == copy.getStyle(), "legacy to style");
        check(bold != copy && bold.equals(copy) && copy.equals(bold), "styled copy");
        check(!bold.equals(plain) && !plain.equals(bold), "changed equality");
        check(new HashSet<>(List.of(bold, copy)).size() == 1, "component HashSet");
        // The 26.3 component hash formula with the Java 25 style fixture's hashes.
        check(plain.hashCode() == 132311680 && bold.hashCode() == -51072945, "literal hashes");
        MutableComponent off = Component.literal("hi").setStyle(empty.withBold(false));
        check(!plain.equals(off) && off.hashCode() == 1989102165, "explicit false");
        MutableComponent named = Component.literal("hi").withStyle(ChatFormatting.GOLD);
        Style goldStyle = named.getStyle();
        MutableComponent numeric = Component.literal("hi").withColor(0xffaa00);
        check(named.equals(numeric) && numeric.equals(named), "same RGB");
        check(named.hashCode() == 1529581409 && numeric.hashCode() == -1479014655, "colour hashes");
        check(named.withColor(0xffaa00).getStyle() == goldStyle, "equal colour");
        Style old = numeric.getStyle();
        check(numeric.withColor(0xffaa00).getStyle() == old, "numeric no-op");
        numeric.setStyle(empty.withColor(rgb)).withStyle(ChatFormatting.BOLD);
        check(numeric.getStyle().getColor() == rgb && numeric.getStyle().isBold(), "keep colour");
        numeric.withStyle(ChatFormatting.ITALIC, ChatFormatting.UNDERLINE);
        Style flags = numeric.getStyle();
        check(flags.getColor() == rgb && flags.isBold() && flags.isItalic() && flags.isUnderlined(),
                "varargs retain RGB and previous flags");
        check(numeric.copy().getStyle() == flags && numeric.plainCopy().getStyle() == empty, "copy flags");
        check(numeric.withStyle(ChatFormatting.RESET, ChatFormatting.RED).getStyle() == empty,
                "component reset ends varargs");
        check(numeric.withStyle(ChatFormatting.RESET, null).getStyle() == empty,
                "component reset ignores trailing null");
        check(numeric.withStyle(ChatFormatting.RED).withStyle(ChatFormatting.RESET).getStyle() == empty,
                "component reset");
    }

    public static MutableComponent unknownHash() {
        return Component.literal("").withStyle(ChatFormatting.BOLD);
    }

    public static MutableComponent unknownEquality() {
        return Component.translatable("demo.key", 1).withStyle(ChatFormatting.RED);
    }

    public static Object[] exercise() throws Exception {
        var shims = Style.class.getProtectionDomain().getCodeSource();
        for (Class<?> type : List.of(Component.class, MutableComponent.class, TextColor.class, ChatFormatting.class)) {
            var source = type.getProtectionDomain().getCodeSource();
            check(shims != null && shims.equals(source), type.getName() + " loaded from " + source + ", expected " + shims);
        }
        Style empty = field(Style.class, "EMPTY");
        check(empty == field(Style.class, "EMPTY") && empty.isEmpty(), "EMPTY");
        check(empty.hashCode() == -1796951359 && empty.toString().equals("{}"), "empty value");
        check(!empty.equals("client/style/") && !empty.equals(null), "forged empty");
        int[] values = {0, 0xaa, 0xaa00, 0xaaaa, 0xaa0000, 0xaa00aa, 0xffaa00, 0xaaaaaa,
                0x555555, 0x5555ff, 0x55ff55, 0x55ffff, 0xff5555, 0xff55ff, 0xffff55, 0xffffff};
        for (ChatFormatting format : ChatFormatting.values()) {
            TextColor legacy = TextColor.fromLegacyFormat(format);
            if (format.ordinal() >= values.length) {
                check(legacy == null, "decoration " + format.name());
                continue;
            }
            TextColor named = field(TextColor.class, format.name());
            check(named == legacy && named == field(TextColor.class, format.name()), "named " + format.name());
            check(named.getValue() == values[format.ordinal()], "RGB " + format.name());
            check(named.serialize().equals(format.name().toLowerCase(java.util.Locale.ROOT)), "serialize");
            Style first = empty.withColor(format);
            Style second = empty.withColor(format);
            check(first != second && first.equals(second), "fresh named styles");
            check(first.getColor() == named && first.withColor(named) == first, "colour no-op");
        }
        Style a = empty.withBold(true), b = empty.withBold(true);
        check(a != b && a.equals(b) && a.hashCode() == 413890322, "bold");
        check(a.withBold(true) == a && a.withBold(null) == empty, "bold setters");
        check(a.applyTo(empty) == a && empty.applyTo(a) == a, "empty merge");
        check(a.applyFormat(ChatFormatting.RESET) == empty, "reset");
        check(a.applyFormats(ChatFormatting.RESET, ChatFormatting.RED) == empty, "varargs reset");
        check(new HashSet<>(List.of(a, b)).size() == 1, "HashSet");
        IdentityHashMap<Style, Boolean> ids = new IdentityHashMap<>();
        ids.put(a, true);
        ids.put(b, true);
        ids.put(a.withBold(true), false);
        check(ids.size() == 2, "IdentityHashMap");
        Style explicit = empty.withBold(false);
        check(!explicit.equals(empty) && !explicit.isEmpty() && explicit.hashCode() == -2014149556, "unset");
        TextColor gold = TextColor.fromLegacyFormat(ChatFormatting.GOLD);
        TextColor rgb = TextColor.fromRgb(0xffaa00), rgb2 = TextColor.fromRgb(0xffaa00);
        check(rgb != rgb2 && rgb.equals(rgb2), "fresh RGB");
        check(rgb != gold && rgb.equals(gold) && gold.equals(rgb), "cross-colour equality");
        check(gold.hashCode() == 522590753 && rgb.hashCode() == 519412161, "colour hashes");
        check(rgb.toString().equals("#FFAA00") && gold.toString().equals("gold"), "colour strings");
        check(!rgb.equals("client/text-color/§#ffaa00"), "forged RGB");
        Style named = empty.withColor(ChatFormatting.GOLD), dynamic = empty.withColor(rgb);
        check(named.equals(dynamic) && dynamic.equals(named), "cross-style equality");
        check(named.hashCode() == 326331840 && dynamic.hashCode() == -1987476960, "style hashes");
        check(dynamic.getColor() == rgb && dynamic.withColor(rgb2) == dynamic, "RGB no-op");
        check(dynamic.withColor(gold) == dynamic && named.withColor(rgb) == named, "equal RGB no-op");
        check(dynamic.withColor((TextColor) null) == empty, "cleared");
        Style combined = a.applyTo(dynamic);
        check(combined.getColor() == rgb && combined.isBold(), "inherited RGB");
        Style byCode = empty.applyFormats(ChatFormatting.DARK_AQUA, ChatFormatting.ITALIC);
        check(byCode.isItalic() && byCode.getColor() == field(TextColor.class, "DARK_AQUA"), "formats");
        MutableComponent component = Component.literal("sample");
        check(component.getStyle() == empty, "plain component");
        check(component.setStyle(dynamic) == component && component.getStyle() == dynamic, "setStyle");
        MutableComponent copy = component.copy();
        check(copy != component && copy.getStyle() == dynamic && copy.plainCopy().getStyle() == empty, "copy");
        check(component.withStyle(a) == component && component.getStyle().equals(combined), "merge");
        check(component.getStyle().getColor() == rgb && copy.getStyle() == dynamic, "retained RGB");
        component.setStyle(empty.withColor(0x123456).withItalic(true));
        checkRetention(component);
        checkComponentFields(empty, rgb);
        checkComponentOwnership();
        // Force the interpreter past COLLECT_SLACK before the Rust test's
        // collection point. Keep the returned component alive across it.
        for (int i = 0; i < 1100; ++i) {
            Component.literal("temporary").withColor(i);
        }
        return new Object[] {empty, gold, a, b, rgb, rgb2, dynamic, component};
    }
}
