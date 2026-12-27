package decaf.rt;

import java.lang.ref.Reference;
import java.lang.ref.WeakReference;
import java.util.List;
import java.util.Optional;
import java.util.function.UnaryOperator;
import net.minecraft.ChatFormatting;
import net.minecraft.network.chat.ClickEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.ComponentContents;
import net.minecraft.network.chat.FormattedText;
import net.minecraft.network.chat.HoverEvent;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.Style;
import net.minecraft.util.FormattedCharSequence;

/** Trusted JNI fixture, compiled against the generated Fabric surface: a click-to-copy text. */
public final class ClickToCopy {
    private static void check(boolean ok, String reason) {
        if (!ok) throw new AssertionError(reason);
    }

    /** A mod's own component. */
    private static final class Own implements Component {
        @Override public Style getStyle() { throw new AssertionError("read"); }
        @Override public ComponentContents getContents() { throw new AssertionError("read"); }
        @Override public List<Component> getSiblings() { throw new AssertionError("read"); }
        @Override public FormattedCharSequence getVisualOrderText() { throw new AssertionError("read"); }
        @Override public String getString() { throw new AssertionError("read"); }
        @Override public <T> Optional<T> visit(FormattedText.ContentConsumer<T> output) {
            throw new AssertionError("read");
        }
        @Override public <T> Optional<T> visit(FormattedText.StyledContentConsumer<T> output, Style parent) {
            throw new AssertionError("read");
        }
    }

    /** What must be exact, with nothing counted: the two events, the hover text and one over {@link Own}. */
    public static Object[] exact() {
        events();
        operators();
        MutableComponent text = Component.literal("hi");
        return new Object[] {new ClickEvent.CopyToClipboard("42"), new HoverEvent.ShowText(text), text,
                new HoverEvent.ShowText(new Own())};
    }

    private static void events() {
        String value = new String("42");
        ClickEvent.CopyToClipboard copy = new ClickEvent.CopyToClipboard(value);
        check(copy.value() == value, "copy value");
        check(copy.equals(copy) && copy.equals(new ClickEvent.CopyToClipboard("42")), "copy equals");
        check(!copy.equals(new ClickEvent.CopyToClipboard("43")) && !copy.equals("42") && !copy.equals(null),
                "copy differs");
        check(copy.hashCode() == value.hashCode(), "copy hash");
        check(copy.toString().equals("CopyToClipboard[value=42]"), "copy text " + copy);
        check(new ClickEvent.CopyToClipboard("").value().isEmpty(), "empty copy");

        MutableComponent text = Component.literal("hi");
        HoverEvent.ShowText show = new HoverEvent.ShowText(text);
        check(show.value() == text, "hover value");
        check(show.equals(new HoverEvent.ShowText(text)) && !show.equals(copy) && !copy.equals(show),
                "hover equals");
        // ChatValues has the component's hash.
        check(show.hashCode() == 132311680, "hover hash");
        check(show.toString().equals("ShowText[value=" + text + "]"), "hover text " + show);
        Component own = new Own();
        check(new HoverEvent.ShowText(own).value() == own, "own component");
    }

    private static void operators() {
        MutableComponent text = Component.literal("hi");
        Style before = text.getStyle();
        Style[] seen = new Style[2];
        MutableComponent same = text.withStyle(style -> {
            seen[0] = style;
            return seen[1] = style.withBold(true);
        });
        check(same == text && seen[0] == before && text.getStyle() == seen[1], "operator");
        check(text.getStyle().isBold(), "operator result");
        check(text.withStyle(UnaryOperator.identity()) == text && text.getStyle() == seen[1], "identity");

        // The outer call's result wins, from the style it was given.
        text.withStyle(style -> {
            text.withStyle(inner -> inner.withItalic(true));
            check(text.getStyle().isItalic(), "inner operator");
            return style.withUnderlined(true);
        });
        Style nested = text.getStyle();
        check(nested.isUnderlined() && nested.isBold() && !nested.isItalic(), "nested operators");

        IllegalStateException boom = new IllegalStateException("boom");
        try {
            text.withStyle((UnaryOperator<Style>) style -> { throw boom; });
            throw new AssertionError("no exception");
        } catch (IllegalStateException thrown) {
            check(thrown == boom && text.getStyle() == nested, "operator's exception");
        }
    }

    private static void refused(MutableComponent text, UnaryOperator<Style> operator, String reason) {
        Style before = text.getStyle();
        try {
            // A counted call may answer with its placeholder, whose use is refused.
            check(Placeholders.isPlaceholder(text.withStyle(operator)), reason + " was accepted");
        } catch (Refused expected) {
            // The Rust side checks that it was counted.
        }
        check(text.getStyle() == before, reason + " changed the style");
    }

    /** {@code KUtil.clickToCopy(text)}, as javap shows it. */
    private static MutableComponent clickToCopy(MutableComponent text, Component hover) {
        String copied = text.getString();
        return text.withStyle(style -> style.withClickEvent(new ClickEvent.CopyToClipboard(copied))
                .withHoverEvent(new HoverEvent.ShowText(hover))
                .withInsertion(copied));
    }

    private static Component shown(Style style) {
        return ((HoverEvent.ShowText) style.getHoverEvent()).value();
    }

    private static String copied(Style style) {
        return ((ClickEvent.CopyToClipboard) style.getClickEvent()).value();
    }

    /** What must be exact with the events in a style. Answers Kiwi's text. */
    public static MutableComponent linked() {
        sameEvents();
        retention();
        MutableComponent text = clickToCopy(Component.literal("42"), Component.translatable("chat.copy.click"));
        check(copied(text.getStyle()).equals("42") && text.getStyle().getInsertion().equals("42"), "kiwi's text");
        return text;
    }

    private static void sameEvents() {
        MutableComponent text = Component.literal("42");
        Style empty = text.getStyle();
        MutableComponent tip = Component.literal("tip");
        ClickEvent.CopyToClipboard copy = new ClickEvent.CopyToClipboard("42");
        HoverEvent.ShowText show = new HoverEvent.ShowText(tip);
        check(empty.getClickEvent() == null && empty.getHoverEvent() == null && empty.getInsertion() == null,
                "events of a plain style");
        check(text.withStyle(style -> style.withClickEvent(copy).withHoverEvent(show).withInsertion("42")) == text,
                "events by an operator");
        Style style = text.getStyle();
        check(style.getClickEvent() == copy && style.getHoverEvent() == show && style.getInsertion().equals("42"),
                "the style's events");
        check(copy.value().equals("42") && show.value() == tip, "the events' values");

        // An equal event leaves the style, and its first event, as they are.
        ClickEvent.CopyToClipboard equal = new ClickEvent.CopyToClipboard("42");
        check(style.withClickEvent(equal) == style && style.withClickEvent(copy) == style, "equal click");
        check(style.withHoverEvent(show) == style && style.withHoverEvent(new HoverEvent.ShowText(tip)) == style,
                "equal hover");
        check(style.withInsertion("42") == style, "equal insertion");
        // One event in two styles, and two equal events in two.
        check(empty.withClickEvent(copy).getClickEvent() == copy, "a shared event");
        check(empty.withClickEvent(equal).getClickEvent() == equal, "an equal event of its own");

        Style bold = text.copy().withStyle(ChatFormatting.BOLD).getStyle();
        check(bold != style && bold.isBold() && bold.getClickEvent() == copy && bold.getHoverEvent() == show,
                "events of a changed style");
        ClickEvent other = new ClickEvent.CopyToClipboard("43");
        Style merged = empty.withClickEvent(other).applyTo(style);
        check(merged.getClickEvent() == other && merged.getHoverEvent() == show, "merged events");
        check(style.withClickEvent(null).getClickEvent() == null, "a cleared click");
        check(style.withClickEvent(null).withHoverEvent(null).withInsertion(null) == empty, "cleared events");

        // The event holds the component itself.
        tip.append("!");
        check(shown(text.getStyle()) == tip && shown(style).getString().equals("tip!"), "live hover text");
    }

    /** {@code root} is the one strong reference. */
    private record Kept(MutableComponent root, WeakReference<?>[] links) {}

    private static Kept keep(boolean cycle) {
        MutableComponent root = Component.literal("root");
        MutableComponent tip = cycle ? root : Component.literal("tip");
        ClickEvent.CopyToClipboard copy = new ClickEvent.CopyToClipboard("kept");
        HoverEvent.ShowText show = new HoverEvent.ShowText(tip);
        root.withStyle(style -> style.withClickEvent(copy).withHoverEvent(show));
        // The style of this moment is dropped, and its events live on in the next one.
        root.withStyle(ChatFormatting.ITALIC);
        return new Kept(root, new WeakReference<?>[] {new WeakReference<>(root.getStyle()),
                new WeakReference<>(copy), new WeakReference<>(show), new WeakReference<>(tip)});
    }

    private static void collect() {
        WeakReference<Object> control = new WeakReference<>(new Object());
        for (int i = 0; i < 4 && !control.refersTo(null); i++) System.gc();
        check(control.refersTo(null), "GC did not clear the control");
    }

    private static WeakReference<?>[] keptLinks(boolean cycle) {
        Kept kept = keep(cycle);
        collect();
        Style style = kept.root().getStyle();
        check(kept.links()[0].get() == style && style.isItalic(), "collected style");
        check(kept.links()[1].get() == style.getClickEvent() && copied(style).equals("kept"), "collected click");
        check(kept.links()[2].get() == style.getHoverEvent(), "collected hover");
        check(kept.links()[3].get() == shown(style), "collected hover text");
        Reference.reachabilityFence(kept.root());
        return kept.links();
    }

    private static void retention() {
        for (boolean cycle : new boolean[] {false, true}) {
            WeakReference<?>[] links = keptLinks(cycle);
            for (int i = 0; i < 4; i++) System.gc();
            for (WeakReference<?> link : links) check(link.refersTo(null), "kept past its root, cycle " + cycle);
        }
    }

    /** Enough garbage for the host's own collector to run at its next point. */
    public static void garbage() {
        for (int i = 0; i < 1100; i++) Component.literal("temporary").withColor(i);
    }

    /** {@link #linked}'s text after the host collected. */
    public static void collected(MutableComponent text) {
        collect();
        Style style = text.getStyle();
        check(style == text.getStyle() && copied(style).equals("42"), "click after a collection");
        check(shown(style) == shown(style) && !Placeholders.isPlaceholder(shown(style)), "hover after a collection");
    }

    /** A text whose hover shows the text itself when {@code cycle}. */
    public static MutableComponent hostKept(boolean cycle) {
        MutableComponent text = Component.literal("kept");
        return clickToCopy(text, cycle ? text : Component.literal("tip"));
    }

    /** {@link #hostKept}'s text, with every object made again from what the host kept. */
    public static void madeAgain(MutableComponent text, boolean cycle) {
        Style style = text.getStyle();
        check(style == text.getStyle(), "style made again");
        check(style.getClickEvent() == style.getClickEvent() && copied(style).equals("kept"), "click made again");
        check(style.getClickEvent().equals(new ClickEvent.CopyToClipboard("kept")), "click value made again");
        check(style.getHoverEvent() == style.getHoverEvent(), "hover made again");
        check(cycle ? shown(style) == text : shown(style).getString().equals("tip"), "hover text made again");
        collect();
        check(text.getStyle() == style && copied(style).equals("kept"), "events made again collected");
    }

    /** Another click event holds something else. */
    public static void otherClick() {
        refused(Component.literal("42"), style -> style.withClickEvent(new ClickEvent.RunCommand("/x")),
                "another click event");
    }

    /** The host can't read a mod's own component. */
    public static void ownHover() {
        HoverEvent own = new HoverEvent.ShowText(new Own());
        refused(Component.literal("42"), style -> style.withHoverEvent(own), "a mod's own hover text");
    }

    /** Java compares the two hover texts, which the host can't always do. */
    public static void otherHover() {
        MutableComponent text = hostKept(false);
        HoverEvent other = new HoverEvent.ShowText(Component.literal("tip"));
        refused(text, style -> style.withHoverEvent(other), "a second hover text");
    }

    private static Style keptStyle;
    private static ClickEvent keptClick;

    /** For the two below: an event the host knows, in a style. */
    public static void keepLinked() {
        keptClick = new ClickEvent.CopyToClipboard("42");
        keptStyle = Component.literal("42").getStyle().withClickEvent(keptClick);
    }

    /** Once a Mixin may change {@code Style}, an event it knows goes into none. */
    public static void withEventKept() {
        try {
            check(Placeholders.isPlaceholder(keptStyle.withClickEvent(keptClick)), "an event was accepted");
        } catch (Refused expected) {
            // Counted.
        }
    }

    public static void getEventKept() {
        try {
            check(Placeholders.isPlaceholder(keptStyle.getClickEvent()), "an event was answered");
        } catch (Refused expected) {
            // Counted.
        }
    }

    public static void nullValues() {
        ClickEvent.CopyToClipboard copy;
        try {
            copy = new ClickEvent.CopyToClipboard(null);
        } catch (Refused expected) {
            return;
        }
        try {
            check(copy.value() == null, "a value for a null");
        } catch (Refused expected) {
            // Counted.
        }
    }

    public static void nullOperator() {
        refused(Component.literal("hi"), null, "a null operator");
    }

    public static void nullStyle() {
        refused(Component.literal("hi"), style -> null, "a null style");
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static void notAStyle() {
        UnaryOperator raw = style -> "bold";
        refused(Component.literal("hi"), raw, "a String for a style");
    }

    /** The operator doesn't run once a Mixin may change the call. */
    public static void operatorKept() {
        boolean[] ran = {false};
        MutableComponent text = Component.literal("hi");
        try {
            text.withStyle(style -> {
                ran[0] = true;
                return style;
            });
        } catch (Refused expected) {
            // Counted either way; the Rust side checks that.
        }
        check(!ran[0], "the operator ran");
    }

    /** Nor does the constructor store its value here. */
    public static void constructorKept() throws Exception {
        ClickEvent.CopyToClipboard copy;
        try {
            copy = new ClickEvent.CopyToClipboard("42");
        } catch (Refused expected) {
            return;
        }
        check(ChatEvents.value(copy) == null, "the value was stored");
    }
}
