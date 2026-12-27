package demo;

import java.util.*;
import net.minecraft.ChatFormatting;
import net.minecraft.client.KeyMapping;
import net.minecraft.network.chat.Style;
import net.minecraft.network.chat.TextColor;
import net.minecraft.resources.Identifier;

/** The client value checks of `Oracle.java` (vanilla 26.3 on Java 25), one `key=value` per line. */
public class Probe {
  static StringBuilder out;

  static void p(String k, Object v) { out.append(k).append('=').append(v).append('\n'); }

  public static String run() {
    out = new StringBuilder();
    Style e = Style.EMPTY;
    p("empty_text", e); p("empty_hash", e.hashCode());
    Style gold = e.withColor(ChatFormatting.GOLD);
    p("gold_text", gold); p("gold_hash", gold.hashCode());
    Style rgb = e.withColor(0xFFAA00);
    p("rgb_text", rgb); p("rgb_hash", rgb.hashCode());
    p("gold_equals_rgb", gold.equals(rgb));
    Style bold = e.withBold(true);
    p("bold_text", bold); p("bold_hash", bold.hashCode());
    Style notBold = e.withBold(false);
    p("notbold_text", notBold); p("notbold_hash", notBold.hashCode());
    p("notbold_equals_empty", notBold.equals(e)); p("notbold_isEmpty", notBold.isEmpty());
    p("bold_twice_same", bold.withBold(true) == bold);
    p("bold_then_null_is_empty", bold.withBold(null) == e);
    p("bold_italic_equals_italic_bold", e.withBold(true).withItalic(true).equals(e.withItalic(true).withBold(true)));
    p("bold_italic_text", e.withBold(true).withItalic(true));
    p("gold_red_equals_red", gold.withColor(ChatFormatting.RED).equals(e.withColor(ChatFormatting.RED)));
    Style legacy = bold.applyLegacyFormat(ChatFormatting.GOLD);
    p("legacy_text", legacy); p("legacy_hash", legacy.hashCode());
    Style applied = bold.applyFormat(ChatFormatting.GOLD);
    p("applied_text", applied); p("applied_hash", applied.hashCode());
    p("reset_is_empty", bold.applyFormat(ChatFormatting.RESET) == e);
    Style all = e.withColor(0x123456).withBold(true).withItalic(false).withUnderlined(true).withStrikethrough(false).withObfuscated(true);
    p("all_text", all); p("all_hash", all.hashCode());
    p("two_bold_equals", e.withBold(true).equals(e.withBold(true)));
    p("bold_hashset", new HashSet<Object>(List.of(e.withBold(true), e.withBold(true))).size());
    TextColor tg = TextColor.fromLegacyFormat(ChatFormatting.GOLD), tr = TextColor.fromRgb(0xFFAA00);
    p("tc_gold_text", tg); p("tc_gold_hash", tg.hashCode()); p("tc_rgb_text", tr); p("tc_rgb_hash", tr.hashCode());
    p("tc_gold_equals_rgb", tg.equals(tr)); p("tc_rgb_equals_gold", tr.equals(tg));
    p("tc_gold_same", tg == TextColor.fromLegacyFormat(ChatFormatting.GOLD));
    p("tc_rgb_equals", TextColor.fromRgb(5).equals(TextColor.fromRgb(5)));
    p("tc_small_text", TextColor.fromRgb(0x00000a));
    p("tc_dark_blue_text", TextColor.fromLegacyFormat(ChatFormatting.DARK_BLUE));
    p("tc_dark_blue_hash", TextColor.fromLegacyFormat(ChatFormatting.DARK_BLUE).hashCode());
    p("tc_value", tg.getValue());
    KeyMapping.Category misc = KeyMapping.Category.MISC;
    p("cat_text", misc); p("cat_hash", misc.hashCode());
    KeyMapping.Category mine = KeyMapping.Category.register(Identifier.fromNamespaceAndPath("demo", "keys"));
    p("cat_mine_text", mine); p("cat_mine_hash", mine.hashCode());
    java.awt.Color red = java.awt.Color.RED;
    p("awt_text", red); p("awt_hash", red.hashCode()); p("awt_same", red == java.awt.Color.red);
    p("awt_pink_text", java.awt.Color.PINK); p("awt_pink_hash", java.awt.Color.PINK.hashCode());
    p("awt_lightgray", java.awt.Color.lightGray == java.awt.Color.LIGHT_GRAY);
    p("awt_darkgray", java.awt.Color.darkGray == java.awt.Color.DARK_GRAY);
    // Forgery: text spelled like the old markers.
    String head = "client";
    Object fs = head + "/style/§l", fc = "key-category/" + "minecraft:misc", fm = head + "/minecraft";
    p("forged_style_equals", bold.equals(fs) + "," + fs.equals(bold));
    p("forged_cat_equals", misc.equals(fc) + "," + fc.equals(misc));
    p("forged_cat_set", new HashSet<Object>(List.of(misc, fc)).size());
    p("forged_hash", fs.hashCode() + "," + fc.hashCode() + "," + fm.hashCode());
    p("forged_concat", "x" + fm);
    var map = new HashMap<Object, Integer>(); map.put(fm, 1); map.put(misc, 2);
    p("forged_map", map.get("client/minecraft") + "," + map.get(fc));
    p("forged_style_instanceof", (fs instanceof Style) + "," + (fs instanceof String));
    p("forged_class", fm.getClass().getName());
    try { Object c = (KeyMapping.Category) fc; p("forged_cast", "ok"); } catch (ClassCastException x) { p("forged_cast", "CCE"); }
    try { Object v = "client/Vec3"; p("forged_vec3_cast", ((net.minecraft.world.phys.Vec3) v).toString()); } catch (ClassCastException x) { p("forged_vec3_cast", "CCE"); }
    TextColor tg2 = TextColor.fromLegacyFormat(ChatFormatting.GOLD);
    var ig = new IdentityHashMap<Object, Integer>(); ig.put(tg, 1); ig.put(tg2, 2);
    var ib = new IdentityHashMap<Object, Integer>(); ib.put(bold, 1); ib.put(bold.withBold(true), 2);
    var ie = new IdentityHashMap<Object, Integer>(); ie.put(e, 1); ie.put(bold.withBold(null), 2); ie.put(misc, 3); ie.put(KeyMapping.Category.MISC, 4);
    p("idmap_sizes", ig.size() + "," + ib.size() + "," + ie.size());
    return out.toString();
  }

  /** TextColor.parseColor's DataResult success/error shape. */
  public static String parseColors() {
    var good = TextColor.parseColor("#000a");
    var named = TextColor.parseColor("gold");
    var bad = TextColor.parseColor("missing");
    return good.isError() + "," + good.result().get().getValue() + ","
        + named.result().get().toString() + "," + bad.isError() + "," + bad.result().isEmpty();
  }

  /** A decoded colour still supplies fields through a style builder. */
  public static String parsedStyle() {
    TextColor parsed = TextColor.parseColor("#000a").result().get();
    Style decoded = Style.EMPTY.withColor(parsed);
    Style inherited = Style.EMPTY.withBold(true).applyTo(decoded);
    return decoded.getColor().getValue() + "," + inherited.getColor().getValue() + ","
        + inherited.isBold() + "," + inherited.isItalic();
  }

  /** 50,000 deterministic builder chains against the real 26.3 Style. */
  public static String randomChains() {
    long hashes = 0;
    long texts = 0;
    int empties = 0;
    for (int i = 0; i < 50000; i++) {
      int x = i * 1103515245 + 12345;
      Style style = Style.EMPTY;
      for (int step = 0; step < 6; step++) {
        x = x * 1664525 + 1013904223;
        switch ((x >>> 28) & 7) {
          case 0 -> style = style.withColor(x);
          case 1 -> style = style.withColor((x & 1) == 0 ? ChatFormatting.RED : ChatFormatting.GOLD);
          case 2 -> style = style.withBold((x & 1) == 0 ? Boolean.TRUE : Boolean.FALSE);
          case 3 -> style = style.withItalic((x & 1) == 0 ? Boolean.TRUE : null);
          case 4 -> style = style.applyFormat((x & 1) == 0 ? ChatFormatting.BOLD : ChatFormatting.RESET);
          case 5 -> style = style.applyLegacyFormat((x & 1) == 0 ? ChatFormatting.RED : ChatFormatting.ITALIC);
          case 6 -> style = style.applyFormats((x & 1) == 0 ? new ChatFormatting[] { ChatFormatting.BOLD, ChatFormatting.RED } : new ChatFormatting[] { ChatFormatting.RESET });
          default -> style = style.applyTo(Style.EMPTY);
        }
      }
      hashes += style.hashCode();
      texts += style.toString().hashCode();
      if (style.isEmpty()) empties++;
    }
    return hashes + "," + texts + "," + empties;
  }

  /** Two styles built alike: equal, two objects (Java `two_bold_eq=false`). */
  public static String twoBold() {
    return String.valueOf(Style.EMPTY.withBold(true) == Style.EMPTY.withBold(true));
  }

  /** A jar's own `new Category(id)` against the registered one (Java `cat_equals_new=true`). */
  public static String newCategory() {
    return String.valueOf(KeyMapping.Category.MISC.equals(new KeyMapping.Category(Identifier.withDefaultNamespace("misc"))));
  }

  public static String nullCategory() {
    return String.valueOf(new KeyMapping("null", 0, null).getCategory());
  }

  public static String ownCategorySet() {
    KeyMapping.Category a = new KeyMapping.Category(Identifier.withDefaultNamespace("same"));
    KeyMapping.Category b = new KeyMapping.Category(Identifier.withDefaultNamespace("same"));
    return String.valueOf(new HashSet<Object>(List.of(a, b)).size());
  }

  /** A mapping returns the exact Category object passed to its constructor. */
  public static String ownCategoryMapping() {
    KeyMapping.Category own = new KeyMapping.Category(Identifier.withDefaultNamespace("own"));
    KeyMapping mapping = new KeyMapping("own", 0, own);
    return String.valueOf(mapping.getCategory() == own) + "," + String.valueOf(mapping.getCategory().equals(own));
  }

  /** A second registration of one id (Java `cat_register_twice=IAE`). */
  public static String registerTwice() {
    KeyMapping.Category.register(Identifier.fromNamespaceAndPath("demo", "twice"));
    KeyMapping.Category.register(Identifier.fromNamespaceAndPath("demo", "twice"));
    return "ok";
  }
}
