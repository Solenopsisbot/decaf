package demo;

import com.google.gson.ExclusionStrategy;
import com.google.gson.FieldAttributes;
import com.google.gson.FieldNamingPolicy;
import com.google.gson.FieldNamingStrategy;
import com.google.gson.FormattingStyle;
import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonArray;
import com.google.gson.JsonDeserializationContext;
import com.google.gson.JsonDeserializer;
import com.google.gson.JsonElement;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.google.gson.JsonPrimitive;
import com.google.gson.JsonSerializationContext;
import com.google.gson.JsonSerializer;
import com.google.gson.LongSerializationPolicy;
import com.google.gson.Strictness;
import com.google.gson.ToNumberPolicy;
import com.google.gson.TypeAdapter;
import com.google.gson.TypeAdapterFactory;
import com.google.gson.annotations.JsonAdapter;
import com.google.gson.annotations.SerializedName;
import com.google.gson.internal.LazilyParsedNumber;
import com.google.gson.reflect.TypeToken;
import com.google.gson.stream.JsonWriter;
import java.io.BufferedWriter;
import java.io.IOException;
import java.io.StringReader;
import java.io.StringWriter;
import java.lang.reflect.Field;
import java.lang.reflect.Type;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.EnumMap;
import java.util.TreeMap;
import java.util.Comparator;
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.Collection;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.stream.Stream;

/**
 * Gson.toJson(JsonElement) and its Appendable / JsonWriter forms. Every row
 * writes a tree and prints the text; rows named {@code adapter*}, {@code
 * strategy*} and so on build the Gson with an option the tree writer must
 * ignore (a tree is written by {@code JsonElement}'s own adapter, never by the
 * adapter list).
 */
public final class Probe {
  /* ---------------- trees ---------------- */

  /** The shape a config manager writes: booleans, enum names, a string set. */
  static JsonObject config() {
    JsonObject o = new JsonObject();
    o.addProperty("sort_mode", "alphabetical");
    o.addProperty("count_libraries", Boolean.TRUE);
    o.addProperty("compact_list", Boolean.FALSE);
    JsonArray hidden = new JsonArray();
    hidden.add("alpha");
    hidden.add("beta");
    o.add("hidden_mods", hidden);
    o.add("empty_set", new JsonArray());
    return o;
  }

  /** Escapes, numbers, nesting, nulls. */
  static JsonObject rich() {
    JsonObject o = new JsonObject();
    o.addProperty("quote\"key", "a\"b\\c/d");
    o.addProperty("html", "<tag a='1'>&=</tag>");
    o.addProperty("ctl", "\u0000\u0001\b\t\n\f\r\u001f\u007f\u0080");
    o.addProperty("sep", "\u2028\u2029");
    o.addProperty("uni", "\u00e9\u4e2d\ud83d\ude00");
    o.addProperty("<k>", "v");
    o.addProperty("int", 7);
    o.addProperty("min", Integer.MIN_VALUE);
    o.addProperty("long", 9000000000L);
    o.addProperty("lmin", Long.MIN_VALUE);
    o.addProperty("dbl", 1.0);
    o.addProperty("dbl2", 100.0);
    o.addProperty("dbl3", 0.001);
    o.addProperty("dbl4", 1.0E-5);
    o.addProperty("dbl5", 1.0E7);
    o.addProperty("dbl6", 9999999.0);
    o.addProperty("dbl7", 123456789.123456789);
    o.addProperty("dbl8", -0.0);
    o.addProperty("flt", 1.1f);
    o.addProperty("sh", Short.valueOf((short) -3));
    o.addProperty("by", Byte.valueOf((byte) 5));
    o.addProperty("chr", 'x');
    o.addProperty("yes", true);
    o.addProperty("no", false);
    o.add("nul", JsonNull.INSTANCE);
    o.add("nested", config());
    JsonArray a = new JsonArray();
    a.add("s");
    a.add(1);
    a.add(2.5);
    a.add(true);
    a.add('c');
    a.add(JsonNull.INSTANCE);
    a.add(new JsonObject());
    a.add(new JsonArray());
    JsonArray inner = new JsonArray();
    inner.add(new JsonPrimitive("deep"));
    a.add(inner);
    JsonObject member = new JsonObject();
    member.addProperty("k", "v");
    member.add("n", JsonNull.INSTANCE);
    a.add(member);
    o.add("arr", a);
    o.add("emptyObj", new JsonObject());
    return o;
  }

  /* ---------------- adapters / strategies the tree ignores ---------------- */

  static final class Ser implements JsonSerializer<Object> {
    public JsonElement serialize(Object src, Type typeOfSrc, JsonSerializationContext context) {
      return new JsonPrimitive("SERIALIZER-RAN");
    }
  }

  static final class SkipAll implements ExclusionStrategy {
    public boolean shouldSkipField(FieldAttributes f) {
      return true;
    }

    public boolean shouldSkipClass(Class<?> clazz) {
      return true;
    }
  }

  static final class Names implements FieldNamingStrategy {
    public String translateName(Field f) {
      return "NAMED";
    }
  }

  static final class Factory implements TypeAdapterFactory {
    public <T> TypeAdapter<T> create(Gson gson, TypeToken<T> type) {
      return null;
    }
  }

  /* ---------------- helpers ---------------- */

  /** toJson(JsonElement), then toJson(JsonElement, Appendable). */
  static String both(Gson g, JsonElement e) {
    StringBuilder sb = new StringBuilder();
    g.toJson(e, sb);
    return g.toJson(e) + "\n--\n" + sb;
  }

  static String esc(String s) {
    return s.replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t");
  }

  /* ---------------- default Gson ---------------- */

  public static String defaultConfig() {
    return both(new Gson(), config());
  }

  public static String defaultRich() {
    return both(new Gson(), rich());
  }

  public static String prettyConfig() {
    return both(new GsonBuilder().setPrettyPrinting().create(), config());
  }

  public static String prettyRich() {
    return both(new GsonBuilder().setPrettyPrinting().create(), rich());
  }

  public static String nullsRich() {
    return both(new GsonBuilder().serializeNulls().create(), rich());
  }

  public static String noHtmlRich() {
    return both(new GsonBuilder().disableHtmlEscaping().create(), rich());
  }

  public static String prettyNullsNoHtmlRich() {
    return both(new GsonBuilder().setPrettyPrinting().serializeNulls().disableHtmlEscaping().create(), rich());
  }

  public static String nonExecutable() {
    return both(new GsonBuilder().generateNonExecutableJson().create(), config());
  }

  public static String longsAsStrings() {
    return both(new GsonBuilder().setLongSerializationPolicy(LongSerializationPolicy.STRING).create(), rich());
  }

  public static String specialFloatsOption() {
    return both(new GsonBuilder().serializeSpecialFloatingPointValues().create(), rich());
  }

  public static String formatTabs() {
    FormattingStyle s = FormattingStyle.PRETTY.withIndent("\t");
    return both(new GsonBuilder().setFormattingStyle(s).create(), rich());
  }

  public static String formatCrlf() {
    FormattingStyle s = FormattingStyle.PRETTY.withNewline("\r\n").withIndent("    ");
    return both(new GsonBuilder().setFormattingStyle(s).create(), rich());
  }

  public static String formatCompactSpaced() {
    FormattingStyle s = FormattingStyle.COMPACT.withSpaceAfterSeparators(true);
    return both(new GsonBuilder().setFormattingStyle(s).create(), rich());
  }

  public static String formatPrettyNoSpace() {
    FormattingStyle s = FormattingStyle.PRETTY.withSpaceAfterSeparators(false);
    return both(new GsonBuilder().setFormattingStyle(s).create(), rich());
  }

  /* ---------------- single-primitive and null documents ---------------- */

  public static String topLevels() {
    Gson g = new Gson();
    return g.toJson(new JsonPrimitive("a<b")) + "|" + g.toJson(new JsonPrimitive(7)) + "|"
        + g.toJson(new JsonPrimitive(true)) + "|" + g.toJson(JsonNull.INSTANCE) + "|" + g.toJson(new JsonObject()) + "|"
        + g.toJson(new JsonArray());
  }

  public static String nullElement() {
    Gson g = new Gson();
    StringBuilder sb = new StringBuilder();
    g.toJson((JsonElement) null, sb);
    return g.toJson((JsonElement) null) + "|" + sb;
  }

  public static String nullElementNulls() {
    Gson g = new GsonBuilder().serializeNulls().setPrettyPrinting().create();
    StringBuilder sb = new StringBuilder();
    g.toJson((JsonElement) null, sb);
    return g.toJson((JsonElement) null) + "|" + sb;
  }

  public static String nullMemberTop() {
    Gson g = new Gson();
    JsonObject o = new JsonObject();
    o.add("only", JsonNull.INSTANCE);
    JsonArray a = new JsonArray();
    a.add(JsonNull.INSTANCE);
    return g.toJson(o) + "|" + g.toJson(a);
  }

  /* ---------------- appendable targets ---------------- */

  public static String stringWriter() {
    StringWriter w = new StringWriter();
    new GsonBuilder().setPrettyPrinting().create().toJson(config(), w);
    return w.toString();
  }

  public static String stringBuilderAppends() {
    StringBuilder sb = new StringBuilder("<<");
    Gson g = new Gson();
    g.toJson(new JsonPrimitive("one"), sb);
    sb.append("::");
    g.toJson(config(), sb);
    return sb.toString();
  }

  public static String jsonWriterCompact() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    new Gson().toJson(rich(), jw);
    jw.flush();
    return w.toString();
  }

  public static String jsonWriterOptions() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    new GsonBuilder().disableHtmlEscaping().serializeNulls().create().toJson(rich(), jw);
    jw.flush();
    return w.toString();
  }

  /** A JsonNull written through a JsonWriter inside an array the jar opened: an element. */
  public static String jsonWriterNullInArray() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = new Gson();
    jw.beginArray();
    g.toJson(JsonNull.INSTANCE, jw);
    jw.value(1);
    g.toJson(JsonNull.INSTANCE, jw);
    jw.endArray();
    jw.flush();
    return w.toString();
  }

  /** A JsonNull as an object member's value: the member is skipped without serializeNulls. */
  public static String jsonWriterNullMember() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = new Gson();
    jw.beginObject();
    jw.name("a");
    g.toJson(JsonNull.INSTANCE, jw);
    jw.name("b");
    jw.value(2);
    jw.endObject();
    jw.flush();
    return w.toString();
  }

  /** The same member with a Gson that serializes nulls: written. */
  public static String jsonWriterNullMemberNulls() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = new GsonBuilder().serializeNulls().create();
    jw.beginObject();
    jw.name("a");
    g.toJson(JsonNull.INSTANCE, jw);
    jw.endObject();
    jw.flush();
    return w.toString();
  }

  /** An array holding nulls and a nested array of nulls, written inside a jar-opened object. */
  public static String jsonWriterNestedNulls() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = new Gson();
    JsonArray inner = new JsonArray();
    inner.add(JsonNull.INSTANCE);
    JsonArray a = new JsonArray();
    a.add(JsonNull.INSTANCE);
    a.add(inner);
    JsonObject o = new JsonObject();
    o.add("n", JsonNull.INSTANCE);
    o.add("k", new JsonPrimitive(3));
    a.add(o);
    jw.beginObject();
    jw.name("list");
    g.toJson(a, jw);
    jw.endObject();
    jw.flush();
    return w.toString();
  }

  /* ---------------- the Gson's writer options on a JsonWriter it did not open ---------------- */

  /** A Gson with an adapter registered (so its options are counted for every other call). */
  static GsonBuilder withAdapter() {
    return new GsonBuilder().registerTypeAdapter(JsonObject.class, new Ser());
  }

  static String htmlNames(Gson g, JsonWriter jw, StringWriter w) throws IOException {
    jw.beginObject();
    jw.name("<a>");
    g.toJson(new JsonPrimitive(1), jw);
    jw.name("<c>");
    jw.value(2);
    jw.endObject();
    jw.flush();
    return w.toString() + "|" + jw.isHtmlSafe();
  }

  /** The name written for the tree is escaped with the Gson's htmlSafe; the writer's own name is not. */
  public static String jsonWriterHtmlName() throws IOException {
    StringWriter w = new StringWriter();
    return htmlNames(withAdapter().create(), new JsonWriter(w), w);
  }

  public static String jsonWriterHtmlNameDefault() throws IOException {
    StringWriter w = new StringWriter();
    return htmlNames(new Gson(), new JsonWriter(w), w);
  }

  /** A Gson that does not escape, into a writer that does: the tree's name and string are raw, the writer's escaped. */
  public static String jsonWriterNoHtmlGson() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setHtmlSafe(true);
    Gson g = withAdapter().disableHtmlEscaping().create();
    jw.beginObject();
    jw.name("<a>");
    g.toJson(new JsonPrimitive("<b>"), jw);
    jw.name("<c>");
    jw.value("<d>");
    jw.endObject();
    jw.flush();
    return w.toString() + "|" + jw.isHtmlSafe();
  }

  /** The writer's own options come back after the call: html, serializeNulls and strictness. */
  public static String jsonWriterRestoresOptions() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setHtmlSafe(true);
    jw.setSerializeNulls(false);
    Gson g = withAdapter().disableHtmlEscaping().serializeNulls().create();
    jw.beginObject();
    jw.name("<a>");
    g.toJson(JsonNull.INSTANCE, jw);
    jw.name("<b>");
    jw.nullValue();
    jw.name("<c>");
    jw.value("<d>");
    jw.endObject();
    jw.flush();
    return w.toString() + "|" + jw.isHtmlSafe() + "|" + jw.getSerializeNulls() + "|" + jw.getStrictness().name();
  }

  /** Two top-level values: a Gson with no strictness writes into a LEGACY_STRICT writer as LENIENT. */
  public static String jsonWriterTwoTopLevel() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = withAdapter().create();
    g.toJson(new JsonPrimitive(1), jw);
    g.toJson(new JsonPrimitive(2), jw);
    jw.flush();
    return w.toString() + "|" + jw.getStrictness().name();
  }

  public static String jsonWriterTwoTopLevelDefault() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    g.toJson(new JsonPrimitive(2), jw);
    jw.flush();
    return w.toString() + "|" + jw.getStrictness().name();
  }

  /** The writer's own LEGACY_STRICT is back after the call: the writer's next top-level value throws. */
  public static String jsonWriterLegacyAfterCall() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    new Gson().toJson(new JsonPrimitive(1), jw);
    String after;
    try {
      jw.value(2);
      after = "no error";
    } catch (IllegalStateException e) {
      after = e.getMessage();
    }
    return w.toString() + "|" + after + "|" + jw.getStrictness().name();
  }

  /** A STRICT writer stays STRICT for a Gson with no strictness: the second top-level value throws. */
  public static String jsonWriterStrictWriterTwo() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setStrictness(Strictness.STRICT);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    return w.toString() + "|" + second + "|" + jw.getStrictness().name();
  }

  /** A STRICT Gson makes a LENIENT writer STRICT for the call, and the writer is LENIENT again after the throw. */
  public static String jsonWriterStrictGsonTwo() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setStrictness(Strictness.LENIENT);
    Gson g = withAdapter().setStrictness(Strictness.STRICT).create();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    jw.value(3);
    jw.flush();
    return w.toString() + "|" + second + "|" + jw.getStrictness().name();
  }

  /** A LEGACY_STRICT Gson is not turned into LENIENT: the second top-level value throws. */
  public static String jsonWriterLegacyGsonTwo() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setStrictness(Strictness.LENIENT);
    Gson g = withAdapter().setStrictness(Strictness.LEGACY_STRICT).create();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    return w.toString() + "|" + second + "|" + jw.getStrictness().name();
  }

  /** A lenient Gson writes a non-finite number even into a STRICT writer. */
  public static String jsonWriterLenientGsonNaN() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setStrictness(Strictness.STRICT);
    withAdapter().setLenient().create().toJson(new JsonPrimitive(Double.NaN), jw);
    jw.flush();
    return w.toString() + "|" + jw.getStrictness().name();
  }

  public static String jsonWriterLenientStrictnessInfinity() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setStrictness(Strictness.STRICT);
    JsonArray a = new JsonArray();
    a.add(1);
    a.add(Double.NEGATIVE_INFINITY);
    withAdapter().setStrictness(Strictness.LENIENT).create().toJson(a, jw);
    jw.flush();
    return w.toString() + "|" + jw.getStrictness().name();
  }

  /** A Gson with no strictness and a default writer (LEGACY_STRICT, so LENIENT for the call): written. */
  public static String jsonWriterDefaultNaN() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    withAdapter().create().toJson(new JsonPrimitive(Double.NaN), jw);
    jw.flush();
    return w.toString() + "|" + jw.getStrictness().name();
  }

  /** Java throws for a non-finite number when the call's strictness is not LENIENT; the runtime counts these. */
  public static String jsonWriterStrictGsonNaN() throws IOException {
    JsonWriter jw = new JsonWriter(new StringWriter());
    jw.setStrictness(Strictness.LENIENT);
    withAdapter().setStrictness(Strictness.STRICT).create().toJson(new JsonPrimitive(Double.NaN), jw);
    return "written";
  }

  public static String jsonWriterLegacyGsonNaN() throws IOException {
    JsonWriter jw = new JsonWriter(new StringWriter());
    jw.setStrictness(Strictness.LENIENT);
    withAdapter().setStrictness(Strictness.LEGACY_STRICT).create().toJson(new JsonPrimitive(Double.NaN), jw);
    return "written";
  }

  public static String jsonWriterStrictWriterNaN() throws IOException {
    JsonWriter jw = new JsonWriter(new StringWriter());
    jw.setStrictness(Strictness.STRICT);
    withAdapter().create().toJson(new JsonPrimitive(Double.NaN), jw);
    return "written";
  }

  /* ---------------- options the tree ignores ---------------- */

  public static String modMenuStyle() {
    return both(
        new GsonBuilder()
            .registerTypeHierarchyAdapter(Enum.class, new Ser())
            .setFieldNamingPolicy(FieldNamingPolicy.LOWER_CASE_WITH_UNDERSCORES)
            .setPrettyPrinting()
            .create(),
        config());
  }

  public static String adapterJsonObject() {
    return both(new GsonBuilder().registerTypeAdapter(JsonObject.class, new Ser()).create(), rich());
  }

  public static String adapterJsonArray() {
    return both(new GsonBuilder().registerTypeAdapter(JsonArray.class, new Ser()).create(), rich());
  }

  public static String adapterJsonPrimitive() {
    return both(new GsonBuilder().registerTypeAdapter(JsonPrimitive.class, new Ser()).create(), rich());
  }

  public static String adapterJsonElement() {
    return both(new GsonBuilder().registerTypeAdapter(JsonElement.class, new Ser()).create(), rich());
  }

  public static String hierarchyJsonElement() {
    return both(new GsonBuilder().registerTypeHierarchyAdapter(JsonElement.class, new Ser()).create(), rich());
  }

  public static String adapterString() {
    return both(new GsonBuilder().registerTypeAdapter(String.class, new Ser()).create(), rich());
  }

  public static String adapterBoolean() {
    return both(new GsonBuilder().registerTypeAdapter(Boolean.class, new Ser()).create(), rich());
  }

  public static String adapterNumber() {
    return both(new GsonBuilder().registerTypeAdapter(Integer.class, new Ser()).create(), rich());
  }

  public static String adapterFactory() {
    return both(new GsonBuilder().registerTypeAdapterFactory(new Factory()).create(), rich());
  }

  public static String namingStrategy() {
    return both(new GsonBuilder().setFieldNamingStrategy(new Names()).create(), rich());
  }

  public static String exclusionStrategies() {
    return both(new GsonBuilder().setExclusionStrategies(new SkipAll()).create(), rich());
  }

  public static String exclusionSerialization() {
    return both(new GsonBuilder().addSerializationExclusionStrategy(new SkipAll()).create(), rich());
  }

  public static String exclusionDeserialization() {
    return both(new GsonBuilder().addDeserializationExclusionStrategy(new SkipAll()).create(), rich());
  }

  public static String exposeOnly() {
    return both(new GsonBuilder().excludeFieldsWithoutExposeAnnotation().create(), rich());
  }

  public static String complexMapKeys() {
    return both(new GsonBuilder().enableComplexMapKeySerialization().create(), rich());
  }

  public static String dateFormat() {
    return both(new GsonBuilder().setDateFormat("yyyy-MM-dd").create(), rich());
  }

  public static String version() {
    return both(new GsonBuilder().setVersion(1.0).create(), rich());
  }

  public static String objectToNumber() {
    return both(new GsonBuilder().setObjectToNumberStrategy(ToNumberPolicy.DOUBLE).create(), rich());
  }

  public static String numberToNumber() {
    return both(new GsonBuilder().setNumberToNumberStrategy(ToNumberPolicy.BIG_DECIMAL).create(), rich());
  }

  public static String innerClasses() {
    return both(new GsonBuilder().disableInnerClassSerialization().create(), rich());
  }

  public static String everythingAtOnce() {
    return both(
        new GsonBuilder()
            .registerTypeHierarchyAdapter(JsonElement.class, new Ser())
            .registerTypeAdapterFactory(new Factory())
            .setFieldNamingStrategy(new Names())
            .setExclusionStrategies(new SkipAll())
            .excludeFieldsWithoutExposeAnnotation()
            .enableComplexMapKeySerialization()
            .setDateFormat("yyyy")
            .setVersion(2.0)
            .setObjectToNumberStrategy(ToNumberPolicy.DOUBLE)
            .disableInnerClassSerialization()
            .setPrettyPrinting()
            .serializeNulls()
            .disableHtmlEscaping()
            .generateNonExecutableJson()
            .create(),
        rich());
  }

  public static String adapterJsonWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    new GsonBuilder().registerTypeAdapter(JsonObject.class, new Ser()).setExclusionStrategies(new SkipAll()).create().toJson(rich(), jw);
    jw.flush();
    return w.toString();
  }

  /* ---------------- toJson(Object) of a tree: only the default Gson is answered ---------------- */

  public static String objectDefault() {
    return new Gson().toJson((Object) config());
  }

  public static String objectWithAdapter() {
    return new GsonBuilder().registerTypeAdapter(JsonObject.class, new Ser()).create().toJson((Object) config());
  }

  public static String nullElementAdapter() {
    Gson g = new GsonBuilder().registerTypeAdapter(JsonObject.class, new Ser()).create();
    StringBuilder sb = new StringBuilder();
    g.toJson((JsonElement) null, sb);
    return g.toJson((JsonElement) null) + "|" + sb;
  }

  /** Write the config, read it back (a config manager's save then load). */
  public static String roundTrip() {
    Gson g =
        new GsonBuilder()
            .registerTypeHierarchyAdapter(Enum.class, new Ser())
            .setFieldNamingPolicy(FieldNamingPolicy.LOWER_CASE_WITH_UNDERSCORES)
            .setPrettyPrinting()
            .create();
    String text = g.toJson(config());
    JsonObject back = JsonParser.parseReader(new StringReader(text)).getAsJsonObject();
    return back.get("sort_mode").getAsString() + "|" + back.get("count_libraries").getAsBoolean() + "|"
        + back.getAsJsonArray("hidden_mods").size() + "|" + back.has("empty_set");
  }

  /* ---------------- non-finite numbers (stay counted) ---------------- */

  public static String nanDefault() {
    return new Gson().toJson(new JsonPrimitive(Double.NaN));
  }

  public static String infinityInArray() {
    JsonArray a = new JsonArray();
    a.add(1);
    a.add(Double.POSITIVE_INFINITY);
    return new Gson().toJson(a);
  }


  /* ---------------- JsonWriters Gson.newJsonWriter opens, and the typed overloads ---------------- */

  static String thrown(Exception e) {
    return e.getClass().getName() + ": " + e.getMessage();
  }

  static String describeFactory(Gson g) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = g.newJsonWriter(w);
    jw.flush();
    return jw.getStrictness().name() + "," + jw.isHtmlSafe() + "," + jw.getSerializeNulls() + "|" + w.toString();
  }

  static String nanDirect(Gson g) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = g.newJsonWriter(w);
    try {
      jw.value(Double.NaN);
      jw.flush();
      return "wrote " + w.toString();
    } catch (IllegalArgumentException e) {
      return thrown(e);
    }
  }

  static String directTwoRoots(Gson g) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = g.newJsonWriter(w);
    jw.value(1);
    String second;
    try {
      jw.value(2);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    jw.flush();
    return w.toString() + "|" + second + "|" + jw.getStrictness().name();
  }

  /** Two roots written by a second Gson into a writer the first one opened. */
  static String twoRoots(GsonBuilder creating, GsonBuilder writing) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = creating.create().newJsonWriter(w);
    Gson g = writing.create();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    jw.flush();
    return w.toString() + "|" + second + "|" + jw.getStrictness().name();
  }

  /** A non-finite number written by a second Gson into a writer the first one opened. */
  static String nanTree(GsonBuilder creating, GsonBuilder writing) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = creating.create().newJsonWriter(w);
    Gson g = writing.create();
    try {
      g.toJson(new JsonPrimitive(Double.NaN), jw);
      jw.flush();
      return "wrote " + w.toString() + "|" + jw.getStrictness().name();
    } catch (IllegalArgumentException e) {
      return thrown(e) + "|" + w.toString() + "|" + jw.getStrictness().name();
    }
  }

  static String factoryTree(GsonBuilder creating, GsonBuilder writing, String before) throws IOException {
    StringWriter w = new StringWriter();
    w.write(before);
    JsonWriter jw = creating.create().newJsonWriter(w);
    writing.create().toJson(config(), jw);
    jw.flush();
    return w.toString();
  }

  public static String newWriterNone() throws IOException {
    return describeFactory(new GsonBuilder().create());
  }

  public static String newWriterNewGson() throws IOException {
    return describeFactory(new Gson());
  }

  public static String newWriterLenient() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.LENIENT).create());
  }

  public static String newWriterStrict() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.STRICT).create());
  }

  public static String newWriterLegacyStrict() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT).create());
  }

  public static String newWriterSetLenient() throws IOException {
    return describeFactory(new GsonBuilder().setLenient().create());
  }

  public static String newWriterStrictThenLenient() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.STRICT).setLenient().create());
  }

  public static String newWriterLenientThenStrict() throws IOException {
    return describeFactory(new GsonBuilder().setLenient().setStrictness(Strictness.STRICT).create());
  }

  public static String newWriterNewBuilderStrict() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.STRICT).create().newBuilder().create());
  }

  public static String newWriterHtmlOff() throws IOException {
    return describeFactory(new GsonBuilder().disableHtmlEscaping().create());
  }

  public static String newWriterNullsOn() throws IOException {
    return describeFactory(new GsonBuilder().serializeNulls().create());
  }

  public static String newWriterLenientHtmlOffNulls() throws IOException {
    return describeFactory(new GsonBuilder().setStrictness(Strictness.LENIENT).disableHtmlEscaping().serializeNulls().create());
  }

  public static String newWriterNonExec() throws IOException {
    return describeFactory(new GsonBuilder().generateNonExecutableJson().create());
  }

  public static String newWriterNonExecStrict() throws IOException {
    return describeFactory(new GsonBuilder().generateNonExecutableJson().setStrictness(Strictness.STRICT).create());
  }

  public static String newWriterNanLenient() throws IOException {
    return nanDirect(new GsonBuilder().setStrictness(Strictness.LENIENT).create());
  }

  public static String newWriterNanDefault() throws IOException {
    return nanDirect(new GsonBuilder().create());
  }

  public static String newWriterNanStrict() throws IOException {
    return nanDirect(new GsonBuilder().setStrictness(Strictness.STRICT).create());
  }

  public static String newWriterNanLegacy() throws IOException {
    return nanDirect(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT).create());
  }

  public static String newWriterNanSetLenient() throws IOException {
    return nanDirect(new GsonBuilder().setLenient().create());
  }

  public static String newWriterDirectTwoRootsLenient() throws IOException {
    return directTwoRoots(new GsonBuilder().setStrictness(Strictness.LENIENT).create());
  }

  public static String newWriterDirectTwoRootsStrict() throws IOException {
    return directTwoRoots(new GsonBuilder().setStrictness(Strictness.STRICT).create());
  }

  public static String newWriterDirectTwoRootsDefault() throws IOException {
    return directTwoRoots(new GsonBuilder().create());
  }

  public static String twoRootsUnsetPlain() throws IOException {
    return twoRoots(new GsonBuilder(), new GsonBuilder());
  }

  public static String twoRootsUnsetAdapter() throws IOException {
    return twoRoots(new GsonBuilder(), withAdapter());
  }

  public static String twoRootsLenientPlain() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LENIENT), new GsonBuilder());
  }

  public static String twoRootsLenientAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LENIENT), withAdapter());
  }

  public static String twoRootsStrictPlain() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.STRICT), new GsonBuilder());
  }

  public static String twoRootsStrictAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.STRICT), withAdapter());
  }

  public static String twoRootsLegacyPlain() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), new GsonBuilder());
  }

  public static String twoRootsLegacyAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), withAdapter());
  }

  public static String twoRootsSetLenientPlain() throws IOException {
    return twoRoots(new GsonBuilder().setLenient(), new GsonBuilder());
  }

  public static String twoRootsSetLenientAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setLenient(), withAdapter());
  }

  public static String twoRootsUnsetStrictAdapter() throws IOException {
    return twoRoots(new GsonBuilder(), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String twoRootsUnsetLenientAdapter() throws IOException {
    return twoRoots(new GsonBuilder(), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String twoRootsLenientStrictAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LENIENT), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String twoRootsLenientLenientAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.LENIENT), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String twoRootsStrictStrictAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.STRICT), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String twoRootsStrictLenientAdapter() throws IOException {
    return twoRoots(new GsonBuilder().setStrictness(Strictness.STRICT), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String nanTreeUnsetPlain() throws IOException {
    return nanTree(new GsonBuilder(), new GsonBuilder());
  }

  public static String nanTreeLenientPlain() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.LENIENT), new GsonBuilder());
  }

  public static String nanTreeStrictPlain() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.STRICT), new GsonBuilder());
  }

  public static String nanTreeLegacyPlain() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), new GsonBuilder());
  }

  public static String nanTreeSetLenientPlain() throws IOException {
    return nanTree(new GsonBuilder().setLenient(), new GsonBuilder());
  }

  public static String nanTreeUnsetStrictAdapter() throws IOException {
    return nanTree(new GsonBuilder(), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String nanTreeUnsetLenientAdapter() throws IOException {
    return nanTree(new GsonBuilder(), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String nanTreeLenientStrictAdapter() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.LENIENT), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String nanTreeLenientLenientAdapter() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.LENIENT), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String nanTreeStrictStrictAdapter() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.STRICT), withAdapter().setStrictness(Strictness.STRICT));
  }

  public static String nanTreeStrictLenientAdapter() throws IOException {
    return nanTree(new GsonBuilder().setStrictness(Strictness.STRICT), withAdapter().setStrictness(Strictness.LENIENT));
  }

  public static String reviewStrictFactoryTwoRoots() throws IOException {
    StringWriter sw = new StringWriter();
    JsonWriter j = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(sw);
    Gson g = withAdapter().create();
    g.toJson(new JsonPrimitive(1), j);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), j);
      second = "no error";
    } catch (IllegalStateException e) {
      second = e.getMessage();
    }
    return sw.toString() + "|" + second + "|" + j.getStrictness().name();
  }

  public static String reviewStrictFactoryNaN() throws IOException {
    StringWriter sw = new StringWriter();
    JsonWriter j = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(sw);
    Gson g = withAdapter().create();
    try {
      g.toJson(new JsonPrimitive(Double.NaN), j);
      return "wrote " + sw.toString();
    } catch (IllegalArgumentException e) {
      return thrown(e) + "|" + sw.toString() + "|" + j.getStrictness().name();
    }
  }

  public static String nonExecFactoryTree() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson(), new GsonBuilder(), "");
  }

  public static String nonExecFactoryTreePretty() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson().setPrettyPrinting(), new GsonBuilder(), "");
  }

  public static String nonExecFactoryTreeAdapter() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson(), withAdapter(), "");
  }

  public static String nonExecFactoryTreePrettyAdapter() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson().setPrettyPrinting(), withAdapter(), "");
  }

  public static String nonExecFactoryTreePrefilled() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson(), new GsonBuilder(), "x");
  }

  public static String nonExecFactoryTreeWrittenByNonExec() throws IOException {
    return factoryTree(new GsonBuilder().generateNonExecutableJson(), new GsonBuilder().generateNonExecutableJson(), "");
  }

  public static String nonExecFactoryTreeWriterOnly() throws IOException {
    return factoryTree(new GsonBuilder(), new GsonBuilder().generateNonExecutableJson(), "");
  }

  public static String nonExecFactoryEmpty() throws IOException {
    StringWriter w = new StringWriter();
    new GsonBuilder().generateNonExecutableJson().create().newJsonWriter(w);
    return w.toString();
  }

  public static String nonExecFactoryManual() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().generateNonExecutableJson().setPrettyPrinting().create().newJsonWriter(w);
    jw.beginObject();
    jw.name("<a>");
    jw.value(1);
    jw.name("b");
    jw.beginArray();
    jw.value("x");
    jw.nullValue();
    jw.endArray();
    jw.endObject();
    jw.flush();
    return w.toString();
  }

  public static String nonExecFactoryTwice() throws IOException {
    StringWriter w = new StringWriter();
    Gson g = new GsonBuilder().generateNonExecutableJson().create();
    g.newJsonWriter(w);
    g.newJsonWriter(w);
    return w.toString();
  }

  public static String prettyFactoryTree() throws IOException {
    return factoryTree(new GsonBuilder().setPrettyPrinting().serializeNulls().disableHtmlEscaping(), new GsonBuilder(), "");
  }

  public static String prettyFactoryTreeAdapter() throws IOException {
    return factoryTree(new GsonBuilder().setPrettyPrinting(), withAdapter(), "");
  }

  public static String nullStrictnessFactory() throws IOException {
    try {
      new GsonBuilder().setStrictness(null).create().newJsonWriter(new StringWriter());
      return "no error";
    } catch (NullPointerException e) {
      return "NullPointerException";
    }
  }

  public static String typedNaNString() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(Double.NaN), String.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedNaNElement() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(Double.NaN), JsonElement.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedNaNPrimitive() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(Double.NaN), JsonPrimitive.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedNaNObject() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(Double.NaN), Object.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedNumberString() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(1), String.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedNumberElement() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(1), JsonElement.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedConfigElement() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(config(), JsonElement.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedConfigObject() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(config(), JsonObject.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedConfigString() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson(config(), String.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedFactoryWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.LENIENT).create().newJsonWriter(w);
    try {
      new Gson().toJson(new JsonPrimitive(Double.NaN), String.class, jw);
      return "wrote " + w.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + w.toString();
    }
  }

  public static String typedAppendableNumberString() throws IOException {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson(new JsonPrimitive(1), String.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + sb.toString();
    }
  }

  public static String typedAppendableConfigElement() throws IOException {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson(config(), JsonElement.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + sb.toString();
    }
  }

  public static String typedAppendableConfigString() throws IOException {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson(config(), String.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + sb.toString();
    }
  }

  public static String typedStringNumberString() throws IOException {
    try {
      return "wrote " + new Gson().toJson(new JsonPrimitive(1), String.class);
    } catch (Exception e) {
      return e.getClass().getName();
    }
  }

  public static String typedStringConfigElement() throws IOException {
    try {
      return "wrote " + new Gson().toJson(config(), JsonElement.class);
    } catch (Exception e) {
      return e.getClass().getName();
    }
  }

  public static String typedStringConfigString() throws IOException {
    try {
      return "wrote " + new Gson().toJson(config(), String.class);
    } catch (Exception e) {
      return e.getClass().getName();
    }
  }

  /* ---------------- attack rows (adversarial review) ---------------- */

  static String stateOf(JsonWriter jw) {
    return jw.getStrictness().name() + "," + jw.isLenient() + "," + jw.isHtmlSafe() + "," + jw.getSerializeNulls();
  }

  static String attackTwoRootsWithState(GsonBuilder creating, GsonBuilder writing) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = creating.create().newJsonWriter(w);
    Gson g = writing.create();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = thrown(e);
    }
    jw.flush();
    return w.toString() + "|" + second + "|" + stateOf(jw);
  }

  public static String attackFactoryStrictThenSetLenientFalse() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    jw.setLenient(false);
    String before = stateOf(jw);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = thrown(e);
    }
    jw.flush();
    return before + "|" + w.toString() + "|" + second + "|" + stateOf(jw);
  }

  public static String attackFactoryLenientThenSetLenientFalse() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.LENIENT).create().newJsonWriter(w);
    jw.setLenient(false);
    String before = stateOf(jw);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = thrown(e);
    }
    jw.flush();
    return before + "|" + w.toString() + "|" + second + "|" + stateOf(jw);
  }

  public static String attackFactoryStrictThenSetLenientTrue() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    jw.setLenient(true);
    String before = stateOf(jw);
    new Gson().toJson(new JsonPrimitive(Double.NaN), jw);
    jw.flush();
    return before + "|" + w.toString() + "|" + stateOf(jw);
  }

  public static String attackFactoryStrictThenSetStrictnessLenient() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    jw.setStrictness(Strictness.LENIENT);
    String before = stateOf(jw);
    new Gson().toJson(new JsonPrimitive(Double.NaN), jw);
    jw.flush();
    return before + "|" + w.toString() + "|" + stateOf(jw);
  }

  public static String attackFactoryLenientThenSetStrictnessStrict() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.LENIENT).create().newJsonWriter(w);
    jw.setStrictness(Strictness.STRICT);
    String before = stateOf(jw);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    String second;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      second = "no error";
    } catch (IllegalStateException e) {
      second = thrown(e);
    }
    jw.flush();
    return before + "|" + w.toString() + "|" + second + "|" + stateOf(jw);
  }

  public static String attackFactoryGettersLegacyStrict() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT).create().newJsonWriter(w);
    return stateOf(jw) + "|" + w.toString();
  }

  public static String attackFactoryGettersStrict() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).disableHtmlEscaping().serializeNulls().create().newJsonWriter(w);
    return stateOf(jw) + "|" + w.toString();
  }

  public static String attackFactoryGettersLenient() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setLenient().create().newJsonWriter(w);
    return stateOf(jw) + "|" + w.toString();
  }

  public static String attackTwoRootsLegacyStrictWriter() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), new GsonBuilder().setStrictness(Strictness.STRICT));
  }

  public static String attackTwoRootsLegacyLegacyWriter() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT));
  }

  public static String attackTwoRootsLegacyLenientWriter() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT), new GsonBuilder().setStrictness(Strictness.LENIENT));
  }

  public static String attackTwoRootsSetLenientStrictWriter() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setLenient(), new GsonBuilder().setStrictness(Strictness.STRICT));
  }

  public static String attackTwoRootsSetLenientLegacyWriter() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setLenient(), new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT));
  }

  public static String attackTwoRootsUnsetLegacyPlain() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder(), new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT));
  }

  public static String attackTwoRootsStrictLegacyPlain() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().setStrictness(Strictness.STRICT), new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT));
  }

  public static String attackNanTreeLegacyLenientPlain() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.LEGACY_STRICT).create().newJsonWriter(w);
    new GsonBuilder().setStrictness(Strictness.LENIENT).create().toJson(new JsonPrimitive(Double.NaN), jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackNanTreeStrictFloatLenient() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    JsonArray a = new JsonArray();
    a.add(1);
    a.add(Float.NEGATIVE_INFINITY);
    new GsonBuilder().setStrictness(Strictness.LENIENT).create().toJson(a, jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackNonExecCrlfFactoryTree() throws IOException {
    FormattingStyle fs = FormattingStyle.PRETTY.withNewline("\r\n");
    return factoryTree(new GsonBuilder().generateNonExecutableJson().setFormattingStyle(fs), new GsonBuilder(), "");
  }

  public static String attackNonExecFactoryNullElement() {
    Gson g = new GsonBuilder().generateNonExecutableJson().create();
    StringBuilder sb = new StringBuilder();
    g.toJson((JsonElement) null, sb);
    return g.toJson((JsonElement) null) + "|" + sb;
  }

  public static String attackNonExecFactoryJsonNull() {
    Gson g = new GsonBuilder().generateNonExecutableJson().create();
    StringBuilder sb = new StringBuilder();
    g.toJson(JsonNull.INSTANCE, sb);
    return g.toJson(JsonNull.INSTANCE) + "|" + sb;
  }

  public static String attackNonExecPlainJsonWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    new GsonBuilder().generateNonExecutableJson().create().toJson(new JsonPrimitive(1), jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackNonExecNewBuilderFactory() throws IOException {
    StringWriter w = new StringWriter();
    Gson g = new GsonBuilder()
        .generateNonExecutableJson()
        .setStrictness(Strictness.STRICT)
        .setPrettyPrinting()
        .disableHtmlEscaping()
        .serializeNulls()
        .create()
        .newBuilder()
        .create();
    JsonWriter jw = g.newJsonWriter(w);
    jw.flush();
    return stateOf(jw) + "|" + w.toString();
  }

  public static String attackNonExecFactoryEmptyClose() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().generateNonExecutableJson().create().newJsonWriter(w);
    String err;
    try {
      jw.close();
      err = "no error";
    } catch (Exception e) {
      err = thrown(e);
    }
    return err + "|" + w.toString();
  }

  public static String attackNonExecStrictFactoryTwoRoots() throws IOException {
    return attackTwoRootsWithState(new GsonBuilder().generateNonExecutableJson().setStrictness(Strictness.STRICT), new GsonBuilder());
  }

  public static String attackFactoryPrettySwapOptions() throws IOException {
    StringWriter w = new StringWriter();
    FormattingStyle fs = FormattingStyle.PRETTY.withIndent("\t").withSpaceAfterSeparators(false);
    JsonWriter jw = new GsonBuilder()
        .setFormattingStyle(fs)
        .disableHtmlEscaping()
        .serializeNulls()
        .setStrictness(Strictness.STRICT)
        .create()
        .newJsonWriter(w);
    JsonObject o = new JsonObject();
    o.addProperty("<a>", "<v>");
    o.add("nul", JsonNull.INSTANCE);
    JsonArray a = new JsonArray();
    a.add(1);
    a.add(JsonNull.INSTANCE);
    o.add("arr", a);
    new Gson().toJson(o, jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackFactoryCompactSpaced() throws IOException {
    FormattingStyle fs = FormattingStyle.COMPACT.withSpaceAfterSeparators(true);
    return factoryTree(new GsonBuilder().setFormattingStyle(fs), new GsonBuilder(), "");
  }

  public static String attackFactorySetIndentEmpty() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setPrettyPrinting().generateNonExecutableJson().create().newJsonWriter(w);
    jw.setIndent("");
    new Gson().toJson(config(), jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackJsonNullMemberDropKeepsHtmlRestore() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder()
        .setStrictness(Strictness.STRICT)
        .serializeNulls()
        .create()
        .newJsonWriter(w);
    jw.beginObject();
    jw.name("<a>");
    withAdapter().disableHtmlEscaping().create().toJson(JsonNull.INSTANCE, jw);
    jw.name("<c>");
    jw.value("<d>");
    jw.endObject();
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  public static String attackReuseAfterTwoRootsException() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    Gson g = new Gson();
    g.toJson(new JsonPrimitive(1), jw);
    String err;
    try {
      g.toJson(new JsonPrimitive(2), jw);
      err = "no error";
    } catch (IllegalStateException e) {
      err = thrown(e);
    }
    String afterErr = stateOf(jw);
    jw.setStrictness(Strictness.LENIENT);
    g.toJson(new JsonPrimitive(3), jw);
    jw.close();
    return w.toString() + "|" + err + "|" + afterErr + "|" + stateOf(jw);
  }

  public static String attackReuseAfterClosedWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder()
        .setStrictness(Strictness.STRICT)
        .disableHtmlEscaping()
        .serializeNulls()
        .create()
        .newJsonWriter(w);
    jw.beginObject();
    jw.endObject();
    jw.close();
    String err;
    try {
      withAdapter().create().toJson(new JsonPrimitive(1), jw);
      err = "no error";
    } catch (Exception e) {
      err = thrown(e);
    }
    return w.toString() + "|" + err + "|" + stateOf(jw);
  }

  public static String attackObjectNaNStrict() {
    try {
      return "wrote " + new GsonBuilder().setStrictness(Strictness.STRICT).create().toJson((Object) new JsonPrimitive(Double.NaN));
    } catch (Exception e) {
      return thrown(e);
    }
  }

  public static String attackAppendableNaNStrict() {
    StringBuilder sb = new StringBuilder();
    try {
      new GsonBuilder().setStrictness(Strictness.STRICT).create().toJson(new JsonPrimitive(Double.NaN), sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return thrown(e) + "|" + sb.toString();
    }
  }

  public static String attackAppendableNaNLenient() {
    StringBuilder sb = new StringBuilder();
    try {
      new GsonBuilder().setStrictness(Strictness.LENIENT).create().toJson(new JsonPrimitive(Double.NaN), sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return thrown(e) + "|" + sb.toString();
    }
  }

  public static String attackObjectAppendableConfig() {
    StringBuilder sb = new StringBuilder("<<");
    new Gson().toJson((Object) config(), (Appendable) sb);
    return sb.toString();
  }

  public static String attackTypedNullStringWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    try {
      new Gson().toJson((JsonElement) null, String.class, jw);
      jw.flush();
      return "wrote " + w.toString();
    } catch (Exception e) {
      return thrown(e) + "|" + w.toString();
    }
  }

  public static String attackTypedNullElementAppendable() {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson((Object) null, JsonElement.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return thrown(e) + "|" + sb.toString();
    }
  }

  public static String attackTypedJsonNullStringAppendable() {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson(JsonNull.INSTANCE, String.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return thrown(e) + "|" + sb.toString();
    }
  }

  public static String attackTypedStringBadTypeAppendable() {
    StringBuilder sb = new StringBuilder("<<");
    try {
      new Gson().toJson((Object) "abc", Integer.class, sb);
      return "wrote " + sb.toString();
    } catch (Exception e) {
      return e.getClass().getName() + "|" + sb.toString();
    }
  }

  public static String attackTypedStringBadTypeString() {
    try {
      return "wrote " + new Gson().toJson((Object) "abc", Integer.class);
    } catch (Exception e) {
      return e.getClass().getName();
    }
  }

  public static String attackNullElementToJsonWriter() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new GsonBuilder().setStrictness(Strictness.STRICT).create().newJsonWriter(w);
    new Gson().toJson((JsonElement) null, jw);
    jw.flush();
    return w.toString() + "|" + stateOf(jw);
  }

  /* ---------------- typed writes of non-tree values ---------------- */

  /** Tiny POJO for typedOk rows (`config()` above returns a `JsonObject` tree, not a POJO). */
  static final class SamplePojo {
    String name = "alpha";
    int count = 2;
  }

  /** Superclass / subclass pair: Gson writes only the declared superclass's fields. */
  static class Base {
    String base = "b";
  }

  static final class Sub extends Base {
    String sub = "s";
  }

  /** toJson(Object, Type), then toJson(Object, Type, Appendable). */
  static String bothTyped(Object src, Type type) {
    Gson g = new Gson();
    StringBuilder sb = new StringBuilder();
    String appendable;
    try {
      g.toJson(src, type, sb);
      appendable = sb.toString();
    } catch (Exception e) {
      appendable = e.getClass().getName();
    }
    String text;
    try {
      text = g.toJson(src, type);
    } catch (Exception e) {
      text = e.getClass().getName();
    }
    return text + "|" + appendable;
  }

  public static String typedOkListOfAsList() {
    return bothTyped(List.of(1, 2), List.class);
  }

  public static String typedOkListOfAsCollection() {
    return bothTyped(List.of(1, 2), Collection.class);
  }

  public static String typedOkArrayListAsList() {
    return bothTyped(new ArrayList<>(List.of(1, 2)), List.class);
  }

  public static String typedOkArrayListAsArrayList() {
    return bothTyped(new ArrayList<>(List.of(1, 2)), ArrayList.class);
  }

  public static String typedOkMapOfAsMap() {
    return bothTyped(Map.of("a", 1), Map.class);
  }

  public static String typedOkLinkedHashMapAsMap() {
    LinkedHashMap<String, Integer> map = new LinkedHashMap<>();
    map.put("a", 1);
    map.put("b", 2);
    return bothTyped(map, Map.class);
  }

  public static String typedOkSetOfAsSet() {
    return bothTyped(Set.of(1), Set.class);
  }

  public static String typedOkStringAsObject() {
    return bothTyped("abc", Object.class);
  }

  public static String typedOkStringAsString() {
    return bothTyped("abc", String.class);
  }

  public static String typedOkIntegerAsObject() {
    return bothTyped(42, Object.class);
  }

  public static String typedOkIntegerAsInteger() {
    return bothTyped(42, Integer.class);
  }

  public static String typedOkPojoAsSelf() {
    return bothTyped(new SamplePojo(), SamplePojo.class);
  }

  public static String typedOkPojoAsObject() {
    return bothTyped(new SamplePojo(), Object.class);
  }

  public static String typedCountSubAsBase() {
    return bothTyped(new Sub(), Base.class);
  }

  public static String typedCountStringAsList() {
    return bothTyped("abc", List.class);
  }

  public static String typedCountListOfAsMap() {
    return bothTyped(List.of(1, 2), Map.class);
  }

  public static String typedCountConfigJsonObject() {
    return bothTyped(config(), JsonObject.class);
  }

  public static String typedCountConfigObject() {
    return bothTyped(config(), Object.class);
  }

  /* ---------------- the writer's FormattingStyle object ---------------- */

  public static String factoryStyleSet() throws IOException {
    FormattingStyle f = FormattingStyle.PRETTY.withIndent("\t");
    JsonWriter j = new GsonBuilder().setFormattingStyle(f).create().newJsonWriter(new StringWriter());
    FormattingStyle s = j.getFormattingStyle();
    return (s == f) + "|" + (s == FormattingStyle.PRETTY.withIndent("\t"));
  }

  public static String factoryStyleCompact() throws IOException {
    FormattingStyle s = new Gson().newJsonWriter(new StringWriter()).getFormattingStyle();
    return (s == FormattingStyle.COMPACT) + "|" + (s == FormattingStyle.PRETTY);
  }

  public static String factoryStylePretty() throws IOException {
    Gson g = new GsonBuilder().setPrettyPrinting().create();
    FormattingStyle s = g.newJsonWriter(new StringWriter()).getFormattingStyle();
    return (s == FormattingStyle.PRETTY) + "|" + (s == FormattingStyle.COMPACT);
  }

  public static String factoryStyleTwoWriters() throws IOException {
    Gson g = new GsonBuilder().setFormattingStyle(FormattingStyle.PRETTY.withNewline("\r\n")).create();
    FormattingStyle a = g.newJsonWriter(new StringWriter()).getFormattingStyle();
    FormattingStyle b = g.newJsonWriter(new StringWriter()).getFormattingStyle();
    FormattingStyle c = g.newBuilder().create().newJsonWriter(new StringWriter()).getFormattingStyle();
    return (a == b) + "|" + (a == c) + "|" + (a == FormattingStyle.PRETTY);
  }

  /** Not a row: the test hands in a {@code Gson} the runtime did not build. */
  public static String foreignStyle(Gson g) throws IOException {
    return String.valueOf(g.newJsonWriter(new StringWriter()).getFormattingStyle() == FormattingStyle.COMPACT);
  }

  /* ---------------- untyped writes of values the runtime cannot reflect ---------------- */

  /** toJson(Object), then toJson(Object, Appendable). */
  static String bothUntyped(Object src) {
    Gson g = new Gson();
    StringBuilder sb = new StringBuilder();
    g.toJson(src, sb);
    return g.toJson(src) + "|" + sb;
  }

  public static String markerStringBuilder() {
    return new Gson().toJson(new StringBuilder("ab"));
  }

  public static String markerStringBuilderAppendable() {
    StringBuilder sb = new StringBuilder();
    new Gson().toJson(new StringBuilder("ab"), sb);
    return sb.toString();
  }

  public static String typedMarkerStringBuilder() {
    return new Gson().toJson(new StringBuilder("ab"), StringBuilder.class);
  }

  public static String markerStream() {
    return new Gson().toJson(Stream.of(1));
  }

  public static String typedMarkerStream() {
    return new Gson().toJson(Stream.of(1), Stream.class);
  }

  public static String markerInList() {
    return new Gson().toJson(List.of(new StringBuilder("ab")));
  }

  public static String markerSlashStrings() {
    return bothUntyped(List.of("a/b", "textures/block/stone.png", "stream/x", "a#b"));
  }

  /* ---------------- program classes that extend a parameterised collection ---------------- */

  static final class Seven extends Number {
    int n = 1;

    public int intValue() {
      return 7;
    }

    public long longValue() {
      return 7;
    }

    public float floatValue() {
      return 7;
    }

    public double doubleValue() {
      return 7;
    }

    public String toString() {
      return "7";
    }
  }

  static final class Nums extends ArrayList<Number> {}

  static final class Words extends ArrayList<String> {}

  static final class Objs extends ArrayList<Object> {}

  static class Open<E> extends ArrayList<E> {}

  static final class Closed extends Open<Number> {}

  static final class NumsField {
    Nums nums = sevens();
  }

  static Nums sevens() {
    Nums n = new Nums();
    n.add(new Seven());
    return n;
  }

  public static String numsUntyped() {
    return bothUntyped(sevens());
  }

  public static String numsInList() {
    return bothUntyped(List.of(sevens()));
  }

  public static String numsInField() {
    return bothUntyped(new NumsField());
  }

  public static String numsThroughGeneric() {
    Closed c = new Closed();
    c.add(new Seven());
    return bothUntyped(c);
  }

  public static String typedCountNumsSelf() {
    return bothTyped(sevens(), Nums.class);
  }

  public static String typedCountNumsObject() {
    return bothTyped(sevens(), Object.class);
  }

  public static String typedOkNumsAsList() {
    return bothTyped(sevens(), List.class);
  }

  public static String typedOkNumsAsCollection() {
    return bothTyped(sevens(), Collection.class);
  }

  public static String numsBoxes() {
    Nums n = new Nums();
    n.add(1);
    n.add(2.5);
    n.add(null);
    return bothUntyped(n);
  }

  public static String wordsStrings() {
    Words n = new Words();
    n.add("a");
    return bothUntyped(n);
  }

  public static String objsSeven() {
    Objs o = new Objs();
    o.add(new Seven());
    return bothUntyped(o);
  }

  public static String openSeven() {
    Open<Number> o = new Open<>();
    o.add(new Seven());
    return bothUntyped(o);
  }

  static final class Bases extends ArrayList<Base> {}

  public static String basesSubElements() {
    Bases b = new Bases();
    b.add(new Sub());
    return bothUntyped(b);
  }

  /* ---------------- element types other than a plain superclass chain ---------------- */

  record Pt(int x) {}

  static final class Points extends ArrayList<Pt> {}

  static class Num extends Number {
    int n = 3;

    public int intValue() {
      return 9;
    }

    public long longValue() {
      return 9;
    }

    public float floatValue() {
      return 9;
    }

    public double doubleValue() {
      return 9;
    }
  }

  static final class Num2 extends Num {
    int m = 4;
  }

  static final class NumList extends ArrayList<Num> {}

  static final class PointLists extends ArrayList<Points> {}

  interface Shape {}

  interface Round extends Shape {}

  static class Sq implements Shape {
    int s = 2;
  }

  static final class Sq2 extends Sq {
    int t = 5;
  }

  static final class Dot implements Round {
    int r = 1;
  }

  record Named(String a) implements Shape {}

  static final class Shapes extends ArrayList<Shape> {}

  static final class TagSer implements JsonSerializer<Object> {
    public JsonElement serialize(Object src, Type type, JsonSerializationContext context) {
      return new JsonPrimitive("tag");
    }
  }

  @JsonAdapter(TagSer.class)
  interface Tagged {}

  static final class Tag implements Tagged {
    int g = 1;
  }

  static final class Tags extends ArrayList<Tagged> {}

  @JsonAdapter(TagSer.class)
  static class Marked {}

  static final class Unmarked extends Marked {
    int u = 1;
  }

  static final class Markeds extends ArrayList<Marked> {}

  @JsonAdapter(TagSer.class)
  static final class Sticker implements Shape {}

  static final class Worker extends Thread {
    int w = 1;
  }

  static final class Workers extends ArrayList<Worker> {}

  public static String elemRecord() {
    Points p = new Points();
    p.add(new Pt(1));
    return bothUntyped(p);
  }

  public static String elemNumberSelf() {
    NumList l = new NumList();
    l.add(new Num());
    return bothUntyped(l);
  }

  public static String elemNumberSub() {
    NumList l = new NumList();
    l.add(new Num2());
    return bothUntyped(l);
  }

  public static String elemCollection() {
    Points p = new Points();
    p.add(new Pt(2));
    PointLists l = new PointLists();
    l.add(p);
    return bothUntyped(l);
  }

  public static String elemInterface() {
    Shapes l = new Shapes();
    l.add(new Sq());
    return bothUntyped(l);
  }

  public static String elemInterfaceRecord() {
    Shapes l = new Shapes();
    l.add(new Named("q"));
    return bothUntyped(l);
  }

  public static String elemInterfaceInherited() {
    Shapes l = new Shapes();
    l.add(new Sq2());
    l.add(new Dot());
    l.add(null);
    return bothUntyped(l);
  }

  public static String elemInterfaceLocalRecord() {
    record Local(int k) implements Shape {}
    Shapes l = new Shapes();
    l.add(new Local(6));
    return bothUntyped(l);
  }

  public static String elemInterfaceAnonymous() {
    Shapes l = new Shapes();
    l.add(
        new Shape() {
          int s = 2;
        });
    return bothUntyped(l);
  }

  public static String elemBaseAnonymous() {
    Bases l = new Bases();
    l.add(
        new Base() {
          int z = 9;
        });
    return bothUntyped(l);
  }

  public static String elemInterfaceLocalClass() {
    class Local implements Shape {
      int k = 6;
    }
    Shapes l = new Shapes();
    l.add(new Local());
    return bothUntyped(l);
  }

  public static String elemAdapterInterface() {
    Tags l = new Tags();
    l.add(new Tag());
    return bothUntyped(l);
  }

  public static String elemAdapterSuperclass() {
    Markeds l = new Markeds();
    l.add(new Unmarked());
    return bothUntyped(l);
  }

  public static String elemAdapterOwn() {
    Shapes l = new Shapes();
    l.add(new Sticker());
    return bothUntyped(l);
  }

  public static String elemThread() {
    Workers l = new Workers();
    l.add(new Worker());
    return bothUntyped(l);
  }

  static <C extends Collection<E>, E> C with(C collection, E element) {
    collection.add(element);
    return collection;
  }

  /* ---------------- a writer whose close failed, and numbers Gson rejects ---------------- */

  /** A writer holding the name `a` whose `close` threw "Incomplete document". */
  static JsonWriter unclosed(StringWriter w) throws IOException {
    JsonWriter jw = new JsonWriter(w);
    jw.beginObject();
    jw.name("a");
    try {
      jw.close();
    } catch (IOException incomplete) {
      w.write("!");
    }
    return jw;
  }

  public static String unclosedJsonNull() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = unclosed(w);
    new Gson().toJson(JsonNull.INSTANCE, jw);
    return w.toString();
  }

  public static String unclosedJsonNullNulls() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = unclosed(w);
    new GsonBuilder().serializeNulls().create().toJson(JsonNull.INSTANCE, jw);
    return w.toString();
  }

  public static String unclosedBufferedJsonNull() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(new BufferedWriter(w));
    jw.beginObject();
    jw.name("a");
    try {
      jw.close();
    } catch (IOException incomplete) {
      w.write("!");
    }
    new Gson().toJson(JsonNull.INSTANCE, jw);
    return w.toString();
  }

  public static String unclosedWritesOn() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = unclosed(w);
    jw.value("z");
    jw.endObject();
    jw.close();
    return w.toString();
  }

  public static String unclosedNullValues() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = unclosed(w);
    jw.setSerializeNulls(false);
    jw.value((Number) null);
    jw.name("b");
    jw.value((String) null);
    jw.name("c");
    jw.value((Boolean) null);
    jw.name("d");
    jw.nullValue();
    jw.endObject();
    return w.toString();
  }

  static String nullNumber(boolean serializeNulls) throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.setSerializeNulls(serializeNulls);
    jw.beginObject();
    jw.name("a");
    jw.value((Number) null);
    jw.endObject();
    return w.toString();
  }

  public static String writerNullNumber() throws IOException {
    return nullNumber(false) + nullNumber(true);
  }

  static JsonArray badNumbers() {
    JsonArray a = new JsonArray();
    a.add(1);
    a.add(new JsonPrimitive(new LazilyParsedNumber("bad")));
    return a;
  }

  static String thrown(Exception e, Object written) {
    return e.getClass().getSimpleName() + "|" + written;
  }

  public static String badNumberArrayToWriter() {
    StringWriter w = new StringWriter();
    try {
      withAdapter().create().toJson(badNumbers(), new JsonWriter(w));
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberAfterName() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.beginObject();
    jw.name("a");
    try {
      new Gson().toJson(new JsonPrimitive(new LazilyParsedNumber("bad")), jw);
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberValueAfterName() throws IOException {
    StringWriter w = new StringWriter();
    JsonWriter jw = new JsonWriter(w);
    jw.beginObject();
    jw.name("a");
    try {
      jw.value(Double.NaN);
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberArrayToAppendable() {
    StringBuilder w = new StringBuilder("<<");
    try {
      new Gson().toJson(badNumbers(), w);
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberListToAppendable() {
    StringBuilder w = new StringBuilder("<<");
    try {
      new Gson().toJson((Object) with(new ArrayList<Object>(), badNumbers()), w);
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberRootToWriter() {
    StringWriter w = new StringWriter();
    try {
      new Gson().toJson(new JsonPrimitive(new LazilyParsedNumber("bad")), new JsonWriter(w));
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  public static String badNumberRootToAppendable() {
    StringBuilder w = new StringBuilder("<<");
    try {
      new Gson().toJson(new JsonPrimitive(new LazilyParsedNumber("bad")), w);
    } catch (Exception e) {
      return thrown(e, w.toString());
    }
    return "ok|" + w;
  }

  /* ---------------- excluded classes, `@JsonAdapter`, and the declared type's adapter ---------------- */

  static final class NullSer implements JsonSerializer<Object> {
    public JsonElement serialize(Object src, Type type, JsonSerializationContext context) {
      return new JsonPrimitive(src == null ? "CUSTOM_NULL" : "tag");
    }
  }

  @JsonAdapter(value = NullSer.class, nullSafe = false)
  interface NullTagged {}

  @JsonAdapter(NullSer.class)
  interface SafeTagged {}

  @JsonAdapter(value = NullSer.class, nullSafe = false)
  static class NullTaggedClass {}

  static final class NullTaggedSub extends NullTaggedClass {
    int u = 1;
  }

  static final class Impl implements NullTagged {
    int g = 1;
  }

  @JsonAdapter(value = NullSer.class, nullSafe = false)
  enum Adapted {
    A,
    B {
      int q;
    }
  }

  enum TaggedEnum implements NullTagged {
    X
  }

  static final class NullTags extends ArrayList<NullTagged> {}

  static final class SafeTags extends ArrayList<SafeTagged> {}

  static final class NullClasses extends ArrayList<NullTaggedClass> {}

  static final class Adapteds extends ArrayList<Adapted> {}

  static final class TaggedEnums extends ArrayList<TaggedEnum> {}

  static class Bounded<T extends NullTagged> extends ArrayList<T> {}

  @JsonAdapter(value = NullSer.class, nullSafe = false)
  static final class AdaptedList extends ArrayList<Object> {}

  static class Seven2Base extends Number {
    int n = 1;

    public int intValue() {
      return 7;
    }

    public long longValue() {
      return 7;
    }

    public float floatValue() {
      return 7;
    }

    public double doubleValue() {
      return 7;
    }

    public String toString() {
      return "7";
    }
  }

  static final class Seven2 extends Number {
    int n = 1;

    public int intValue() {
      return 7;
    }

    public long longValue() {
      return 7;
    }

    public float floatValue() {
      return 7;
    }

    public double doubleValue() {
      return 7;
    }

    public String toString() {
      return "7";
    }
  }

  static String plain(Object src) {
    return new Gson().toJson(src);
  }

  static String nulls(Object src) {
    return new GsonBuilder().serializeNulls().create().toJson(src);
  }

  public static String declLocalElement() {
    class LocalBase {
      int a = 1;

      static class StaticSub extends LocalBase {
        int b = 2;
      }
    }
    class LocalList extends ArrayList<LocalBase> {}
    return plain(with(new LocalList(), new LocalBase.StaticSub()));
  }

  public static String declLocalElementAnonymousList() {
    class LocalBase {
      static class StaticSub extends LocalBase {
        int b = 2;
      }
    }
    return plain(with(new ArrayList<LocalBase>() {}, new LocalBase.StaticSub()));
  }

  public static String declLocalElementNull() {
    class LocalBase {}
    class LocalList extends ArrayList<LocalBase> {}
    return plain(with(new LocalList(), null));
  }

  public static String exclLocalRoot() {
    class Local {
      int a = 1;
    }
    return plain(new Local()) + "|" + bothUntyped(new Local());
  }

  public static String exclAnonymousRoot() {
    return plain(
        new Object() {
          int q = 1;
        });
  }

  public static String exclAnonymousNumber() {
    return plain(new Seven2Base() {});
  }

  public static String exclInList() {
    class Local {
      int a = 1;
    }
    return plain(with(new ArrayList<Object>(), new Local()));
  }

  public static String exclInMap() {
    class Local {
      int a = 1;
    }
    Map<String, Object> m = new LinkedHashMap<>();
    m.put("a", new Local());
    m.put("b", 1);
    return plain(m) + "|" + nulls(m);
  }

  public static String exclAnonymousList() {
    return plain(with(new ArrayList<Object>() {}, 1));
  }

  public static String exclLocalList() {
    class LocalList extends ArrayList<Object> {}
    return plain(with(new LocalList(), 1));
  }

  static final class ObjectHolder {
    Object z = anonymous();
    int k = 1;
  }

  static Object anonymous() {
    return new Object() {
      int q = 1;
    };
  }

  public static String exclObjectField() {
    return plain(new ObjectHolder()) + "|" + nulls(new ObjectHolder());
  }

  public static String exclLocalFieldNull() {
    class Local {
      static class Holder {
        Local y;
        int k = 1;
      }
    }
    return plain(new Local.Holder()) + "|" + nulls(new Local.Holder());
  }

  public static String exclLocalFieldSub() {
    class Local {
      static class Sub2 extends Local {
        int b = 2;
      }

      static class Holder {
        Local x = new Sub2();
        int k = 1;
      }
    }
    return plain(new Local.Holder());
  }

  public static String exclLocalFieldList() {
    class Local {
      static class Sub2 extends Local {
        int b = 2;
      }

      static class Holder {
        List<Local> list = with(new ArrayList<>(), new Sub2());
      }
    }
    return plain(new Local.Holder());
  }

  public static String exclListField() {
    class Holder {}
    return plain(new ListHolder());
  }

  static final class ListHolder {
    List<Object> list = with(new ArrayList<>(), anonymous());
  }

  public static String adaptNullElement() {
    return bothUntyped(with(new NullTags(), null));
  }

  public static String adaptSafeNullElement() {
    return bothUntyped(with(new SafeTags(), null));
  }

  public static String adaptNullClassElement() {
    return bothUntyped(with(new NullClasses(), null));
  }

  public static String adaptBoundedNullElement() {
    return bothUntyped(with(new Bounded<NullTagged>(), null));
  }

  public static String adaptEnumElement() {
    return bothUntyped(with(new Adapteds(), Adapted.A));
  }

  public static String adaptEnumNullElement() {
    return bothUntyped(with(new Adapteds(), null));
  }

  public static String adaptEnumBodyElement() {
    return bothUntyped(with(new Adapteds(), Adapted.B));
  }

  public static String adaptEnumRoot() {
    return plain(Adapted.A);
  }

  public static String adaptEnumInList() {
    return plain(with(new ArrayList<Object>(), Adapted.A));
  }

  public static String adaptEnumBodyRoot() {
    return plain(Adapted.B);
  }

  public static String adaptTaggedEnum() {
    return plain(with(new TaggedEnums(), TaggedEnum.X)) + plain(with(new TaggedEnums(), null));
  }

  public static String adaptEnumInNullTags() {
    return plain(with(new NullTags(), TaggedEnum.X));
  }

  public static String adaptNotInherited() {
    return plain(new Impl()) + plain(new NullTaggedSub());
  }

  public static String adaptClassRoot() {
    return plain(new NullTaggedClass());
  }

  public static String adaptClassInList() {
    return plain(with(new ArrayList<Object>(), new NullTaggedClass()));
  }

  public static String adaptCollectionClass() {
    return plain(with(new AdaptedList(), 1));
  }

  static final class AnnotatedNull {
    @JsonAdapter(value = NullSer.class, nullSafe = false)
    String a;
  }

  static final class AnnotatedSafeNull {
    @JsonAdapter(NullSer.class)
    String b;

    int k = 1;
  }

  static final class AnnotatedValue {
    @JsonAdapter(NullSer.class)
    String c = "x";
  }

  static final class AnnotatedInt {
    @JsonAdapter(NullSer.class)
    int n = 3;
  }

  static final class TypedNull {
    NullTaggedClass d;
  }

  static final class TypedSub {
    NullTaggedClass e = new NullTaggedSub();
  }

  static final class TypedSafeNull {
    SafeTagged k;
    int i = 1;
  }

  static final class TypedEnumBody {
    Adapted g = Adapted.B;
  }

  static final class ListNull {
    List<NullTagged> l = with(new ArrayList<>(), null);
  }

  static final class MapNull {
    Map<String, NullTagged> m = new LinkedHashMap<>();

    MapNull() {
      m.put("k", null);
    }
  }

  static final class ArrayNull {
    NullTagged[] arr = new NullTagged[] {null};
  }

  static final class ListNumber {
    List<Number> nums = with(new ArrayList<>(), new Seven2());
  }

  static final class NestedNumber {
    Map<String, List<Number>> nums = new LinkedHashMap<>();

    NestedNumber() {
      nums.put("k", with(new ArrayList<>(), new Seven2()));
    }
  }

  static final class PlainNumber {
    Number num = new Seven2();
  }

  static final class BoxedNumbers {
    List<Number> nums = with(new ArrayList<>(), 1);
    Number num = 2;
    Map<String, List<Impl>> impls = new LinkedHashMap<>();
    List<String> words = with(new ArrayList<>(), "w");
    Impl none;

    BoxedNumbers() {
      impls.put("k", with(new ArrayList<>(), new Impl()));
    }
  }

  public static String adaptFieldNull() {
    return plain(new AnnotatedNull());
  }

  public static String adaptFieldSafeNull() {
    return plain(new AnnotatedSafeNull()) + "|" + nulls(new AnnotatedSafeNull());
  }

  public static String adaptFieldValue() {
    return plain(new AnnotatedValue());
  }

  public static String adaptFieldPrimitive() {
    return plain(new AnnotatedInt());
  }

  public static String adaptTypedFieldNull() {
    return plain(new TypedNull());
  }

  public static String adaptTypedFieldSub() {
    return plain(new TypedSub());
  }

  public static String adaptTypedFieldSafeNull() {
    return plain(new TypedSafeNull());
  }

  public static String adaptTypedFieldEnumBody() {
    return plain(new TypedEnumBody());
  }

  public static String adaptFieldListNull() {
    return plain(new ListNull());
  }

  public static String adaptFieldMapNull() {
    return plain(new MapNull());
  }

  public static String adaptFieldArrayNull() {
    return plain(new ArrayNull());
  }

  public static String declFieldListNumber() {
    return plain(new ListNumber());
  }

  public static String declFieldNestedNumber() {
    return plain(new NestedNumber());
  }

  public static String declFieldNumber() {
    return plain(new PlainNumber());
  }

  public static String declFieldOrdinary() {
    return plain(new BoxedNumbers());
  }

  /* ---------------- a `@JsonAdapter` that only reads ---------------- */

  static final class ReadOnly implements JsonDeserializer<Object> {
    public Object deserialize(JsonElement json, Type type, JsonDeserializationContext context) {
      return null;
    }
  }

  @JsonAdapter(value = ReadOnly.class, nullSafe = false)
  static class Read {
    int a = 1;
  }

  static final class ReadSub extends Read {
    int b = 2;
  }

  @JsonAdapter(ReadOnly.class)
  enum ReadEnum {
    A
  }

  static final class Reads extends ArrayList<Read> {}

  static final class ReadHolder {
    Read c;
    Read d = new ReadSub();

    @JsonAdapter(value = ReadOnly.class, nullSafe = false)
    String s;

    @JsonAdapter(ReadOnly.class)
    int n = 3;

    ReadEnum e = ReadEnum.A;
  }

  public static String adaptReadOnlyRoot() {
    return plain(new Read()) + plain(ReadEnum.A);
  }

  public static String adaptReadOnlyElements() {
    return plain(with(with(new Reads(), new ReadSub()), null));
  }

  public static String adaptReadOnlyFields() {
    return plain(new ReadHolder()) + "|" + nulls(new ReadHolder());
  }

  /* ---------------- objects held as text ---------------- */

  public static String markerCharset() {
    return plain(StandardCharsets.UTF_8);
  }

  /* ---------------- `toJsonTree`, arrays, type variables and held generic types ---------------- */

  static String tree(Object src) {
    return new Gson().toJson(new Gson().toJsonTree(src));
  }

  static Seven2 seven() {
    return new Seven2();
  }

  static final class HoldTags {
    NullTags l = with(new NullTags(), null);
  }

  static final class IntArrays extends ArrayList<int[]> {}

  static final class Rows extends ArrayList<List<String>> {}

  static final class ObjectSlot {
    Object a;

    ObjectSlot(Object a) {
      this.a = a;
    }
  }

  static final class ObjectArraySlot {
    Object[] a = new Number[] {seven()};
  }

  static final class NumberArraySlot {
    Number[] a = new Seven2[] {seven()};
  }

  static class Gen<T> {
    T v;

    Gen() {}

    Gen(T v) {
      this.v = v;
    }
  }

  static final class NumGen extends Gen<Number> {
    NumGen() {
      super(seven());
    }
  }

  static final class StringGen extends Gen<String> {
    StringGen() {
      super("s");
    }
  }

  static class MidGen<U> extends Gen<U> {
    MidGen(U u) {
      super(u);
    }
  }

  static final class LowGen extends MidGen<Number> {
    LowGen() {
      super(seven());
    }
  }

  @SuppressWarnings({"rawtypes", "unchecked"})
  static final class RawGen extends Gen {
    RawGen() {
      super(seven());
    }
  }

  static final class TagGen extends Gen<NullTagged> {}

  static class GenList<T> {
    List<T> l = new ArrayList<>();
  }

  static final class NumGenList extends GenList<Number> {
    NumGenList() {
      l.add(seven());
    }
  }

  static class GenMap<T> {
    Map<String, T> m = new LinkedHashMap<>();
  }

  static final class NumGenMap extends GenMap<Number> {
    NumGenMap() {
      m.put("k", seven());
    }
  }

  static class GenArray<T> {
    T[] a;

    GenArray(T[] a) {
      this.a = a;
    }
  }

  static final class NumGenArray extends GenArray<Number> {
    NumGenArray() {
      super(new Number[] {seven()});
    }
  }

  static final class HoldGenNumber {
    Gen<Number> g = new Gen<>(seven());
  }

  static final class HoldGenString {
    Gen<String> g = new Gen<>("s");
  }

  static final class HoldGenTag {
    Gen<NullTagged> g = new Gen<>();
  }

  static final class HoldGenList {
    List<Gen<Number>> l = with(new ArrayList<>(), new Gen<Number>(seven()));
  }

  static final class HoldGenGen {
    Gen<Gen<Number>> g = new Gen<>(new Gen<Number>(seven()));
  }

  static final class Gens extends ArrayList<Gen<Number>> {}

  static final class StringGens extends ArrayList<Gen<String>> {}

  static class BoundedGen<T extends Number> {
    T v;

    BoundedGen(T v) {
      this.v = v;
    }
  }

  static final class BoundedSlots {
    Object o = new BoundedGen<>(seven());
    BoundedGen<Seven2> t = new BoundedGen<>(seven());
    Gen<?> w = new Gen<>(seven());
  }

  static class GBase {
    int a = 1;
  }

  static final class GSub extends GBase {
    int b = 2;
  }

  static final class GenSub<T> extends Gen<T> {
    int extra = 3;

    GenSub(T v) {
      super(v);
    }
  }

  static final class GenSame<T> extends Gen<T> {
    GenSame(T v) {
      super(v);
    }
  }

  static final class WildList {
    List<? extends GBase> l = with(new ArrayList<>(), new GSub());
  }

  static final class WildExact {
    List<? extends GBase> l = with(new ArrayList<>(), new GBase());
  }

  static final class WildGen {
    Gen<? extends GBase> g = new Gen<>(new GSub());
  }

  static final class WildNumber {
    List<? extends Number> l = with(new ArrayList<>(), seven());
  }

  static final class WildBoxes {
    List<? extends Number> n = with(new ArrayList<>(), 1);
    List<? extends String> s = with(new ArrayList<>(), "w");
    List<?> q = with(new ArrayList<>(), new GSub());
  }

  static final class WildTag {
    List<? extends NullTagged> l = with(new ArrayList<>(), null);
  }

  static final class ParamSub {
    Gen<String> g = new GenSub<>("s");
  }

  static final class ParamAnonymous {
    Gen<String> g = new Gen<String>("s") {};
  }

  static final class ParamSame {
    Gen<String> g = new GenSame<>("s");
  }

  static final class ParamText {
    Comparable<String> c = "x";
  }

  static final class ParamIterable {
    Iterable<String> i = with(new ArrayList<>(), "z");
  }

  static final class NoFields implements java.util.function.Supplier<String> {
    public String get() {
      return "";
    }
  }

  static final class ParamInterface {
    java.util.function.Supplier<String> s = new NoFields();
  }

  static final class Dated extends java.util.Date {
    int x = 1;

    Dated() {
      super(0);
    }
  }

  static final class DateSlot {
    java.util.Date d = new Dated();
  }

  public static String treeTagList() {
    return tree(with(new NullTags(), null));
  }

  public static String treeNumList() {
    return tree(sevens());
  }

  public static String treeNumListField() {
    return tree(new NumsField());
  }

  public static String treeTagListField() {
    return tree(new HoldTags());
  }

  public static String treeOkBoxList() {
    return tree(with(new Nums(), 1));
  }

  public static String treeOkIntArrayList() {
    return tree(with(new IntArrays(), new int[] {1}));
  }

  public static String treeOkListList() {
    return tree(with(new Rows(), with(new ArrayList<>(), "r")));
  }

  public static String treeTagArray() {
    return tree(new NullTagged[] {null});
  }

  public static String treeTagImplArray() {
    return tree(new NullTagged[] {new Impl()});
  }

  public static String treeNumberArray() {
    return tree(new Number[] {seven()});
  }

  public static String treeNumberArray2() {
    return tree(new Number[][] {{seven()}});
  }

  public static String treeObjectNumberArray() {
    return tree(new ObjectSlot(new Number[] {seven()}));
  }

  public static String treeObjectTagArray() {
    return tree(new ObjectSlot(new NullTagged[] {null}));
  }

  public static String treeListNumberArray() {
    return tree(with(new ArrayList<Object>(), new Number[] {seven()}));
  }

  public static String treeNumberArrayField() {
    return tree(new NumberArraySlot());
  }

  public static String treeOkObjectArray() {
    return tree(new Object[] {seven(), new GSub()});
  }

  public static String treeOkSevenArray() {
    return tree(new Seven2[] {seven()});
  }

  public static String treeOkNestedSevenArray() {
    return tree(new Number[][] {new Seven2[] {seven()}});
  }

  public static String treeOkObjectArrayField() {
    return tree(new ObjectArraySlot());
  }

  public static String treeOkBoxArray() {
    return tree(new Number[] {1, 2L});
  }

  public static String treeOkBaseArray() {
    return tree(new GBase[] {new GSub()});
  }

  public static String genSuperNumber() {
    return plain(new NumGen()) + "|" + tree(new NumGen());
  }

  public static String genSuperNumberDeep() {
    return plain(new LowGen());
  }

  public static String genSuperList() {
    return plain(new NumGenList());
  }

  public static String genSuperMap() {
    return plain(new NumGenMap());
  }

  public static String genSuperArray() {
    return tree(new NumGenArray());
  }

  public static String genSuperTagNull() {
    return plain(new TagGen());
  }

  public static String genSuperTagNulls() {
    return nulls(new TagGen());
  }

  public static String genHeldNumber() {
    return plain(new HoldGenNumber());
  }

  public static String genHeldTagNull() {
    return plain(new HoldGenTag());
  }

  public static String genHeldList() {
    return plain(new HoldGenList());
  }

  public static String genHeldNested() {
    return plain(new HoldGenGen());
  }

  public static String genElements() {
    return plain(with(new Gens(), new Gen<Number>(seven())));
  }

  public static String genOkSuperString() {
    return plain(new StringGen()) + "|" + tree(new StringGen());
  }

  public static String genOkSuperRaw() {
    return plain(new RawGen());
  }

  public static String genOkRoot() {
    return plain(new Gen<Number>(seven()));
  }

  public static String genOkHeldString() {
    return plain(new HoldGenString());
  }

  public static String genOkElements() {
    return plain(with(new StringGens(), new Gen<>("e")));
  }

  public static String genOkBounded() {
    return plain(new BoundedSlots());
  }

  public static String wildListSub() {
    return plain(new WildList());
  }

  public static String wildGenSub() {
    return plain(new WildGen());
  }

  public static String wildNumber() {
    return plain(new WildNumber());
  }

  public static String wildTagNull() {
    return plain(new WildTag());
  }

  public static String wildOkExact() {
    return plain(new WildExact());
  }

  public static String wildOkBoxes() {
    return plain(new WildBoxes());
  }

  public static String paramSub() {
    return plain(new ParamSub());
  }

  public static String paramAnonymous() {
    return plain(new ParamAnonymous());
  }

  public static String paramText() {
    return plain(new ParamText());
  }

  public static String paramIterable() {
    return plain(new ParamIterable());
  }

  public static String paramOkSame() {
    return plain(new ParamSame());
  }

  public static String paramOkInterface() {
    return plain(new ParamInterface());
  }

  public static String paramDate() {
    return plain(new DateSlot()).substring(0, 6);
  }

  enum Color {
    RED,
    BLUE {
      int q;
    }
  }

  interface Kind2 {}

  static final class Kind2Dot implements Kind2 {
    int r = 1;
  }

  record Pair<A, B>(A a, B b) {}

  static class Node<T> {
    T v;
    Node<T> next;

    Node(T v, Node<T> next) {
      this.v = v;
      this.next = next;
    }
  }

  static final class Common {
    List<String> words = with(new ArrayList<>(), "w");
    Set<Integer> ints = with(new LinkedHashSet<>(), 3);
    Map<String, Integer> counts = new LinkedHashMap<>();
    Map<Color, List<Kind2>> shapes = new LinkedHashMap<>();
    List<List<Kind2>> nested = with(new ArrayList<>(), with(new ArrayList<>(), (Kind2) new Kind2Dot()));
    Color color = Color.BLUE;
    Kind2 shape = new Kind2Dot();
    GBase base = new GSub();
    List<GBase> bases = with(new ArrayList<>(), new GSub());
    Object any = with(new ArrayList<>(), (Object) 1);
    JsonObject tree = new JsonObject();
    Map<String, Object> m = new LinkedHashMap<>();
    Kind2 none;

    Common() {
      counts.put("a", 1);
      shapes.put(Color.RED, with(new ArrayList<>(), new Kind2Dot()));
      m.put("x", Color.RED);
      m.put("y", new GSub());
    }
  }

  static final class Generic {
    Pair<String, Integer> p = new Pair<>("a", 1);
    Pair<Color, List<Kind2>> q = new Pair<>(Color.RED, with(new ArrayList<>(), new Kind2Dot()));
    Node<String> n = new Node<>("h", new Node<>("t", null));
    List<Pair<String, GBase>> ps = with(new ArrayList<>(), new Pair<>("k", new GSub()));
    Gen<List<String>> gl = new Gen<>(with(new ArrayList<>(), "s"));
    Gen<Map<String, GBase>> gm = new Gen<>(new LinkedHashMap<>());
    Gen<Object> go = new Gen<>(new GSub());
    Gen<Kind2> gs = new Gen<>(new Kind2Dot());
    Gen<GBase> gb = new Gen<>(new GSub());
  }

  static final class ArrayFields {
    int[] ia = {1};
    String[][] ss = {{"q"}};
    Kind2[] sa = {new Kind2Dot()};
    Gen<int[]> arr = new Gen<>(new int[] {2});
  }

  interface Bag<T> extends List<T> {}

  static final class NumberBag extends ArrayList<Number> implements Bag<Number> {}

  static final class StringBag extends ArrayList<String> implements Bag<String> {}

  static final class HoldNumberBag {
    Bag<Number> b = with(new NumberBag(), seven());
  }

  static final class HoldStringBag {
    Bag<String> b = with(new StringBag(), "b");
  }

  static final class PairList extends ArrayList<Pair<String, Integer>> {}

  static final class Comparables extends ArrayList<Comparable<?>> {}

  public static String okCommon() {
    return plain(new Common());
  }

  public static String okCommonNulls() {
    return nulls(new Common());
  }

  public static String okCommonTree() {
    return tree(new Common());
  }

  public static String okGeneric() {
    return plain(new Generic());
  }

  public static String okPairList() {
    return plain(with(new PairList(), new Pair<>("p", 2)));
  }

  public static String okBoxArrayTree() {
    return tree(new Object[] {1, "s", Color.BLUE, new int[] {4}, with(new ArrayList<>(), 2)});
  }

  public static String genHeldInterface() {
    return plain(new HoldNumberBag());
  }
  public static String okHeldInterface() {
    return plain(new HoldStringBag());
  }
  public static String okArrayFieldsTree() {
    return tree(new ArrayFields());
  }
  public static String okShapeArrayTree() {
    return tree(new Kind2[] {new Kind2Dot(), null});
  }

  public static String okColorArrayTree() {
    return tree(new Color[] {Color.RED, Color.BLUE});
  }

  public static String okLongArrayTree() {
    return tree(new long[] {5L}) + tree(new int[] {6}) + tree(new String[] {"z"});
  }

  /* ---------------- the rows ---------------- */

  interface Row {
    String run() throws Exception;
  }

  static void row(StringBuilder b, String label, Row r) {
    String text;
    try {
      text = r.run();
    } catch (Throwable t) {
      text = "THROWS " + t.getClass().getName() + ": " + t.getMessage();
    }
    b.append(label).append('=').append(esc(text)).append('\n');
  }

  // ---- Program maps, map keys and JDK objects in a tree. ----

  enum KeyMode { FAST, @SerializedName("slow_mode") SLOW }

  enum KeyLoud { ONE { int n() { return 1; } }, TWO; int n() { return 0; }
    @Override public String toString() { return "loud-" + name(); } }

  enum KeyBody { LEFT { int n() { return 1; } }, @SerializedName("r") RIGHT { int n() { return 2; } }; abstract int n(); }

  record KeyRec(String a, int b) {}

  static class KeyText { @Override public String toString() { return "key \"text\""; } }

  static class NamedMap extends HashMap<String, Integer> { int own = 9; }

  static class ValueMap<V> extends LinkedHashMap<String, V> {}

  static class NullMap extends LinkedHashMap<String, KeyRec> {}

  static class HidingMap extends LinkedHashMap<String, Integer> {
    @Override public Set<Map.Entry<String, Integer>> entrySet() { return new HashMap<String, Integer>().entrySet(); }
  }

  static class ShoutList extends ArrayList<String> {
    @Override public Iterator<String> iterator() { return List.of("shout").iterator(); }
  }

  static class MapFields {
    NamedMap named = new NamedMap();
    Map<String, Integer> plain = new HashMap<>() {{ put("dbl", 1); }};
    ValueMap<KeyRec> values = new ValueMap<>();
    MapFields() { named.put("n", 1); values.put("v", new KeyRec("x", 2)); }
  }

  static class IdField { java.util.UUID id = new java.util.UUID(1L, 2L); }

  static Map<String, Integer> fill(Map<String, Integer> map) {
    for (String key : new String[] {"zeta", "a", "key4", "Q", "mid", "dbl", "m1", "m2", "longer key", "e"}) {
      map.put(key, key.length());
    }
    return map;
  }

  static <K> Map<K, Integer> one(K key) {
    Map<K, Integer> map = new LinkedHashMap<>();
    map.put(key, 1);
    return map;
  }

  static Map<String, Integer> dropped() {
    Map<String, Integer> map = fill(new NamedMap());
    map.remove("a");
    map.remove("mid");
    map.put("again", 0);
    return map;
  }

  static Map<String, KeyRec> nulls() {
    NullMap map = new NullMap();
    map.put("none", null);
    map.put("some", new KeyRec(null, 1));
    return map;
  }

  static Map<String, Map<String, Integer>> one2(Map<String, Integer> value) {
    Map<String, Map<String, Integer>> map = new LinkedHashMap<>();
    map.put("in", value);
    return map;
  }

  static List<String> shout() {
    ShoutList list = new ShoutList();
    list.add("quiet");
    return list;
  }

  public static String mapSubAnonymous() {
    return new Gson().toJson(new HashMap<String, Integer>() {{ put("dbl", 1); }});
  }

  public static String mapSubAnonymousPretty() {
    return new GsonBuilder().setPrettyPrinting().create().toJson(new HashMap<String, Integer>() {{ put("dbl", 1); put("b", 2); }});
  }

  public static String mapSubAnonymousTree() {
    return new Gson().toJsonTree(new HashMap<String, Integer>() {{ put("dbl", 1); }}).toString();
  }

  public static String mapSubNamed() {
    return new Gson().toJson(fill(new NamedMap()));
  }

  public static String mapSubRemoved() {
    return new Gson().toJson(dropped());
  }

  public static String mapSubLinked() {
    return new Gson().toJson(fill(new LinkedHashMap<>() {}));
  }

  public static String mapSubSorted() {
    return new Gson().toJson(fill(new TreeMap<String, Integer>(Comparator.reverseOrder()) {}));
  }

  public static String mapSubEmpty() {
    return new Gson().toJson(new NamedMap());
  }

  public static String mapSubNull() {
    return new Gson().toJson(nulls());
  }

  public static String mapSubNullKept() {
    return new GsonBuilder().serializeNulls().create().toJson(nulls());
  }

  public static String mapSubFields() {
    return new Gson().toJson(new MapFields());
  }

  public static String mapSubFieldsTree() {
    return new Gson().toJsonTree(new MapFields()).toString();
  }

  public static String mapSubInList() {
    return new Gson().toJson(new ArrayList<>(List.of(fill(new NamedMap()), new NamedMap())));
  }

  public static String mapSubInMap() {
    return new Gson().toJson(one2(fill(new NamedMap())));
  }

  public static String mapSubHiding() {
    return new Gson().toJson(fill(new HidingMap()));
  }

  public static String listSubIterator() {
    return new Gson().toJson(shout());
  }

  public static String mapKeyEnum() {
    return new Gson().toJson(one(KeyMode.SLOW));
  }

  public static String mapKeyEnumMap() {
    return new Gson().toJson(new EnumMap<KeyMode, Integer>(Map.of(KeyMode.SLOW, 1)));
  }

  public static String mapKeyEnumTree() {
    return new Gson().toJsonTree(one(KeyMode.SLOW)).toString();
  }

  public static String mapKeyEnumPlain() {
    return new Gson().toJson(one(KeyMode.FAST));
  }

  public static String mapKeyEnumText() {
    return new Gson().toJson(one(KeyLoud.TWO));
  }

  public static String mapKeyEnumTextBody() {
    return new Gson().toJson(one(KeyLoud.ONE));
  }

  public static String mapKeyEnumBody() {
    return new Gson().toJson(one(KeyBody.RIGHT));
  }

  public static String mapKeyRecord() {
    return new Gson().toJson(one(new KeyRec("x", 2)));
  }

  public static String mapKeyText() {
    return new Gson().toJson(one(new KeyText()));
  }

  public static String mapKeyTextTree() {
    return new Gson().toJsonTree(one(new KeyText())).toString();
  }

  public static String mapKeyUuid() {
    return new Gson().toJson(one(new java.util.UUID(1L, 2L)));
  }

  public static String mapKeyUuidTree() {
    return new Gson().toJsonTree(one(new java.util.UUID(1L, 2L))).toString();
  }

  public static String mapKeyFloat() {
    return new Gson().toJson(one(1.5f));
  }

  public static String mapKeyDouble() {
    return new Gson().toJson(one(2.0));
  }

  public static String mapKeyChar() {
    return new Gson().toJson(one('c'));
  }

  public static String mapKeyBoolean() {
    return new Gson().toJson(one(true));
  }

  public static String mapKeyLong() {
    return new Gson().toJson(one(5L));
  }

  public static String mapKeyNull() {
    return new Gson().toJson(one((String) null));
  }

  public static String mapKeyList() {
    return new Gson().toJson(one(new ArrayList<>(List.of(1, "a"))));
  }

  public static String mapKeySpelled() {
    return new Gson().toJson(one("java/util/UUID#1"));
  }

  public static String uuidField() {
    return new Gson().toJson(new IdField());
  }

  public static String uuidFieldTree() {
    return new Gson().toJsonTree(new IdField()).toString();
  }

  public static String uuidTree() {
    return new Gson().toJsonTree(new java.util.UUID(1L, 2L)).toString();
  }

  public static String uuidListTree() {
    return new Gson().toJsonTree(new ArrayList<>(List.of(new java.util.UUID(1L, 2L)))).toString();
  }

  public static String builderTree() {
    return new Gson().toJsonTree(new StringBuilder("sb")).toString();
  }

  static class CharsetField { Object charset = StandardCharsets.UTF_16LE; }

  static class LazyField { Object number = new LazilyParsedNumber("12.50"); }

  static class TextFields { String id = "java/util/UUID#1"; String at = "a/b#c"; Object text = "path/x"; }

  public static String charsetTree() {
    return new Gson().toJsonTree(new CharsetField()).toString();
  }

  public static String lazyFieldTree() {
    return new Gson().toJsonTree(new LazyField()).toString();
  }

  public static String stringFieldTree() {
    return new Gson().toJsonTree(new TextFields()).toString();
  }

  public static String rows() {
    StringBuilder b = new StringBuilder();
    row(b, "defaultConfig", Probe::defaultConfig);
    row(b, "defaultRich", Probe::defaultRich);
    row(b, "prettyConfig", Probe::prettyConfig);
    row(b, "prettyRich", Probe::prettyRich);
    row(b, "nullsRich", Probe::nullsRich);
    row(b, "noHtmlRich", Probe::noHtmlRich);
    row(b, "prettyNullsNoHtmlRich", Probe::prettyNullsNoHtmlRich);
    row(b, "nonExecutable", Probe::nonExecutable);
    row(b, "longsAsStrings", Probe::longsAsStrings);
    row(b, "specialFloatsOption", Probe::specialFloatsOption);
    row(b, "formatTabs", Probe::formatTabs);
    row(b, "formatCrlf", Probe::formatCrlf);
    row(b, "formatCompactSpaced", Probe::formatCompactSpaced);
    row(b, "formatPrettyNoSpace", Probe::formatPrettyNoSpace);
    row(b, "topLevels", Probe::topLevels);
    row(b, "nullElement", Probe::nullElement);
    row(b, "nullElementNulls", Probe::nullElementNulls);
    row(b, "nullMemberTop", Probe::nullMemberTop);
    row(b, "stringWriter", Probe::stringWriter);
    row(b, "stringBuilderAppends", Probe::stringBuilderAppends);
    row(b, "jsonWriterCompact", Probe::jsonWriterCompact);
    row(b, "jsonWriterOptions", Probe::jsonWriterOptions);
    row(b, "jsonWriterNullInArray", Probe::jsonWriterNullInArray);
    row(b, "jsonWriterNullMember", Probe::jsonWriterNullMember);
    row(b, "jsonWriterNullMemberNulls", Probe::jsonWriterNullMemberNulls);
    row(b, "jsonWriterNestedNulls", Probe::jsonWriterNestedNulls);
    row(b, "jsonWriterHtmlName", Probe::jsonWriterHtmlName);
    row(b, "jsonWriterHtmlNameDefault", Probe::jsonWriterHtmlNameDefault);
    row(b, "jsonWriterNoHtmlGson", Probe::jsonWriterNoHtmlGson);
    row(b, "jsonWriterRestoresOptions", Probe::jsonWriterRestoresOptions);
    row(b, "jsonWriterTwoTopLevel", Probe::jsonWriterTwoTopLevel);
    row(b, "jsonWriterTwoTopLevelDefault", Probe::jsonWriterTwoTopLevelDefault);
    row(b, "jsonWriterLegacyAfterCall", Probe::jsonWriterLegacyAfterCall);
    row(b, "jsonWriterStrictWriterTwo", Probe::jsonWriterStrictWriterTwo);
    row(b, "jsonWriterStrictGsonTwo", Probe::jsonWriterStrictGsonTwo);
    row(b, "jsonWriterLegacyGsonTwo", Probe::jsonWriterLegacyGsonTwo);
    row(b, "jsonWriterLenientGsonNaN", Probe::jsonWriterLenientGsonNaN);
    row(b, "jsonWriterLenientStrictnessInfinity", Probe::jsonWriterLenientStrictnessInfinity);
    row(b, "jsonWriterDefaultNaN", Probe::jsonWriterDefaultNaN);
    row(b, "jsonWriterStrictGsonNaN", Probe::jsonWriterStrictGsonNaN);
    row(b, "jsonWriterLegacyGsonNaN", Probe::jsonWriterLegacyGsonNaN);
    row(b, "jsonWriterStrictWriterNaN", Probe::jsonWriterStrictWriterNaN);
    row(b, "modMenuStyle", Probe::modMenuStyle);
    row(b, "adapterJsonObject", Probe::adapterJsonObject);
    row(b, "adapterJsonArray", Probe::adapterJsonArray);
    row(b, "adapterJsonPrimitive", Probe::adapterJsonPrimitive);
    row(b, "adapterJsonElement", Probe::adapterJsonElement);
    row(b, "hierarchyJsonElement", Probe::hierarchyJsonElement);
    row(b, "adapterString", Probe::adapterString);
    row(b, "adapterBoolean", Probe::adapterBoolean);
    row(b, "adapterNumber", Probe::adapterNumber);
    row(b, "adapterFactory", Probe::adapterFactory);
    row(b, "namingStrategy", Probe::namingStrategy);
    row(b, "exclusionStrategies", Probe::exclusionStrategies);
    row(b, "exclusionSerialization", Probe::exclusionSerialization);
    row(b, "exclusionDeserialization", Probe::exclusionDeserialization);
    row(b, "exposeOnly", Probe::exposeOnly);
    row(b, "complexMapKeys", Probe::complexMapKeys);
    row(b, "dateFormat", Probe::dateFormat);
    row(b, "version", Probe::version);
    row(b, "objectToNumber", Probe::objectToNumber);
    row(b, "numberToNumber", Probe::numberToNumber);
    row(b, "innerClasses", Probe::innerClasses);
    row(b, "everythingAtOnce", Probe::everythingAtOnce);
    row(b, "adapterJsonWriter", Probe::adapterJsonWriter);
    row(b, "objectDefault", Probe::objectDefault);
    row(b, "objectWithAdapter", Probe::objectWithAdapter);
    row(b, "nullElementAdapter", Probe::nullElementAdapter);
    row(b, "roundTrip", Probe::roundTrip);
    row(b, "nanDefault", Probe::nanDefault);
    row(b, "infinityInArray", Probe::infinityInArray);
    row(b, "newWriterNone", Probe::newWriterNone);
    row(b, "newWriterNewGson", Probe::newWriterNewGson);
    row(b, "newWriterLenient", Probe::newWriterLenient);
    row(b, "newWriterStrict", Probe::newWriterStrict);
    row(b, "newWriterLegacyStrict", Probe::newWriterLegacyStrict);
    row(b, "newWriterSetLenient", Probe::newWriterSetLenient);
    row(b, "newWriterStrictThenLenient", Probe::newWriterStrictThenLenient);
    row(b, "newWriterLenientThenStrict", Probe::newWriterLenientThenStrict);
    row(b, "newWriterNewBuilderStrict", Probe::newWriterNewBuilderStrict);
    row(b, "newWriterHtmlOff", Probe::newWriterHtmlOff);
    row(b, "newWriterNullsOn", Probe::newWriterNullsOn);
    row(b, "newWriterLenientHtmlOffNulls", Probe::newWriterLenientHtmlOffNulls);
    row(b, "newWriterNonExec", Probe::newWriterNonExec);
    row(b, "newWriterNonExecStrict", Probe::newWriterNonExecStrict);
    row(b, "newWriterNanLenient", Probe::newWriterNanLenient);
    row(b, "newWriterNanDefault", Probe::newWriterNanDefault);
    row(b, "newWriterNanStrict", Probe::newWriterNanStrict);
    row(b, "newWriterNanLegacy", Probe::newWriterNanLegacy);
    row(b, "newWriterNanSetLenient", Probe::newWriterNanSetLenient);
    row(b, "newWriterDirectTwoRootsLenient", Probe::newWriterDirectTwoRootsLenient);
    row(b, "newWriterDirectTwoRootsStrict", Probe::newWriterDirectTwoRootsStrict);
    row(b, "newWriterDirectTwoRootsDefault", Probe::newWriterDirectTwoRootsDefault);
    row(b, "twoRootsUnsetPlain", Probe::twoRootsUnsetPlain);
    row(b, "twoRootsUnsetAdapter", Probe::twoRootsUnsetAdapter);
    row(b, "twoRootsLenientPlain", Probe::twoRootsLenientPlain);
    row(b, "twoRootsLenientAdapter", Probe::twoRootsLenientAdapter);
    row(b, "twoRootsStrictPlain", Probe::twoRootsStrictPlain);
    row(b, "twoRootsStrictAdapter", Probe::twoRootsStrictAdapter);
    row(b, "twoRootsLegacyPlain", Probe::twoRootsLegacyPlain);
    row(b, "twoRootsLegacyAdapter", Probe::twoRootsLegacyAdapter);
    row(b, "twoRootsSetLenientPlain", Probe::twoRootsSetLenientPlain);
    row(b, "twoRootsSetLenientAdapter", Probe::twoRootsSetLenientAdapter);
    row(b, "twoRootsUnsetStrictAdapter", Probe::twoRootsUnsetStrictAdapter);
    row(b, "twoRootsUnsetLenientAdapter", Probe::twoRootsUnsetLenientAdapter);
    row(b, "twoRootsLenientStrictAdapter", Probe::twoRootsLenientStrictAdapter);
    row(b, "twoRootsLenientLenientAdapter", Probe::twoRootsLenientLenientAdapter);
    row(b, "twoRootsStrictStrictAdapter", Probe::twoRootsStrictStrictAdapter);
    row(b, "twoRootsStrictLenientAdapter", Probe::twoRootsStrictLenientAdapter);
    row(b, "nanTreeUnsetPlain", Probe::nanTreeUnsetPlain);
    row(b, "nanTreeLenientPlain", Probe::nanTreeLenientPlain);
    row(b, "nanTreeStrictPlain", Probe::nanTreeStrictPlain);
    row(b, "nanTreeLegacyPlain", Probe::nanTreeLegacyPlain);
    row(b, "nanTreeSetLenientPlain", Probe::nanTreeSetLenientPlain);
    row(b, "nanTreeUnsetStrictAdapter", Probe::nanTreeUnsetStrictAdapter);
    row(b, "nanTreeUnsetLenientAdapter", Probe::nanTreeUnsetLenientAdapter);
    row(b, "nanTreeLenientStrictAdapter", Probe::nanTreeLenientStrictAdapter);
    row(b, "nanTreeLenientLenientAdapter", Probe::nanTreeLenientLenientAdapter);
    row(b, "nanTreeStrictStrictAdapter", Probe::nanTreeStrictStrictAdapter);
    row(b, "nanTreeStrictLenientAdapter", Probe::nanTreeStrictLenientAdapter);
    row(b, "reviewStrictFactoryTwoRoots", Probe::reviewStrictFactoryTwoRoots);
    row(b, "reviewStrictFactoryNaN", Probe::reviewStrictFactoryNaN);
    row(b, "nonExecFactoryTree", Probe::nonExecFactoryTree);
    row(b, "nonExecFactoryTreePretty", Probe::nonExecFactoryTreePretty);
    row(b, "nonExecFactoryTreeAdapter", Probe::nonExecFactoryTreeAdapter);
    row(b, "nonExecFactoryTreePrettyAdapter", Probe::nonExecFactoryTreePrettyAdapter);
    row(b, "nonExecFactoryTreePrefilled", Probe::nonExecFactoryTreePrefilled);
    row(b, "nonExecFactoryTreeWrittenByNonExec", Probe::nonExecFactoryTreeWrittenByNonExec);
    row(b, "nonExecFactoryTreeWriterOnly", Probe::nonExecFactoryTreeWriterOnly);
    row(b, "nonExecFactoryEmpty", Probe::nonExecFactoryEmpty);
    row(b, "nonExecFactoryManual", Probe::nonExecFactoryManual);
    row(b, "nonExecFactoryTwice", Probe::nonExecFactoryTwice);
    row(b, "prettyFactoryTree", Probe::prettyFactoryTree);
    row(b, "prettyFactoryTreeAdapter", Probe::prettyFactoryTreeAdapter);
    row(b, "nullStrictnessFactory", Probe::nullStrictnessFactory);
    row(b, "typedNaNString", Probe::typedNaNString);
    row(b, "typedNaNElement", Probe::typedNaNElement);
    row(b, "typedNaNPrimitive", Probe::typedNaNPrimitive);
    row(b, "typedNaNObject", Probe::typedNaNObject);
    row(b, "typedNumberString", Probe::typedNumberString);
    row(b, "typedNumberElement", Probe::typedNumberElement);
    row(b, "typedConfigElement", Probe::typedConfigElement);
    row(b, "typedConfigObject", Probe::typedConfigObject);
    row(b, "typedConfigString", Probe::typedConfigString);
    row(b, "typedFactoryWriter", Probe::typedFactoryWriter);
    row(b, "typedAppendableNumberString", Probe::typedAppendableNumberString);
    row(b, "typedAppendableConfigElement", Probe::typedAppendableConfigElement);
    row(b, "typedAppendableConfigString", Probe::typedAppendableConfigString);
    row(b, "typedStringNumberString", Probe::typedStringNumberString);
    row(b, "typedStringConfigElement", Probe::typedStringConfigElement);
    row(b, "typedStringConfigString", Probe::typedStringConfigString);
    row(b, "attackFactoryStrictThenSetLenientFalse", Probe::attackFactoryStrictThenSetLenientFalse);
    row(b, "attackFactoryLenientThenSetLenientFalse", Probe::attackFactoryLenientThenSetLenientFalse);
    row(b, "attackFactoryStrictThenSetLenientTrue", Probe::attackFactoryStrictThenSetLenientTrue);
    row(b, "attackFactoryStrictThenSetStrictnessLenient", Probe::attackFactoryStrictThenSetStrictnessLenient);
    row(b, "attackFactoryLenientThenSetStrictnessStrict", Probe::attackFactoryLenientThenSetStrictnessStrict);
    row(b, "attackFactoryGettersLegacyStrict", Probe::attackFactoryGettersLegacyStrict);
    row(b, "attackFactoryGettersStrict", Probe::attackFactoryGettersStrict);
    row(b, "attackFactoryGettersLenient", Probe::attackFactoryGettersLenient);
    row(b, "attackTwoRootsLegacyStrictWriter", Probe::attackTwoRootsLegacyStrictWriter);
    row(b, "attackTwoRootsLegacyLegacyWriter", Probe::attackTwoRootsLegacyLegacyWriter);
    row(b, "attackTwoRootsLegacyLenientWriter", Probe::attackTwoRootsLegacyLenientWriter);
    row(b, "attackTwoRootsSetLenientStrictWriter", Probe::attackTwoRootsSetLenientStrictWriter);
    row(b, "attackTwoRootsSetLenientLegacyWriter", Probe::attackTwoRootsSetLenientLegacyWriter);
    row(b, "attackTwoRootsUnsetLegacyPlain", Probe::attackTwoRootsUnsetLegacyPlain);
    row(b, "attackTwoRootsStrictLegacyPlain", Probe::attackTwoRootsStrictLegacyPlain);
    row(b, "attackNanTreeLegacyLenientPlain", Probe::attackNanTreeLegacyLenientPlain);
    row(b, "attackNanTreeStrictFloatLenient", Probe::attackNanTreeStrictFloatLenient);
    row(b, "attackNonExecCrlfFactoryTree", Probe::attackNonExecCrlfFactoryTree);
    row(b, "attackNonExecFactoryNullElement", Probe::attackNonExecFactoryNullElement);
    row(b, "attackNonExecFactoryJsonNull", Probe::attackNonExecFactoryJsonNull);
    row(b, "attackNonExecPlainJsonWriter", Probe::attackNonExecPlainJsonWriter);
    row(b, "attackNonExecNewBuilderFactory", Probe::attackNonExecNewBuilderFactory);
    row(b, "attackNonExecFactoryEmptyClose", Probe::attackNonExecFactoryEmptyClose);
    row(b, "attackNonExecStrictFactoryTwoRoots", Probe::attackNonExecStrictFactoryTwoRoots);
    row(b, "attackFactoryPrettySwapOptions", Probe::attackFactoryPrettySwapOptions);
    row(b, "attackFactoryCompactSpaced", Probe::attackFactoryCompactSpaced);
    row(b, "attackFactorySetIndentEmpty", Probe::attackFactorySetIndentEmpty);
    row(b, "attackJsonNullMemberDropKeepsHtmlRestore", Probe::attackJsonNullMemberDropKeepsHtmlRestore);
    row(b, "attackReuseAfterTwoRootsException", Probe::attackReuseAfterTwoRootsException);
    row(b, "attackReuseAfterClosedWriter", Probe::attackReuseAfterClosedWriter);
    row(b, "attackObjectNaNStrict", Probe::attackObjectNaNStrict);
    row(b, "attackAppendableNaNStrict", Probe::attackAppendableNaNStrict);
    row(b, "attackAppendableNaNLenient", Probe::attackAppendableNaNLenient);
    row(b, "attackObjectAppendableConfig", Probe::attackObjectAppendableConfig);
    row(b, "attackTypedNullStringWriter", Probe::attackTypedNullStringWriter);
    row(b, "attackTypedNullElementAppendable", Probe::attackTypedNullElementAppendable);
    row(b, "attackTypedJsonNullStringAppendable", Probe::attackTypedJsonNullStringAppendable);
    row(b, "attackTypedStringBadTypeAppendable", Probe::attackTypedStringBadTypeAppendable);
    row(b, "attackTypedStringBadTypeString", Probe::attackTypedStringBadTypeString);
    row(b, "attackNullElementToJsonWriter", Probe::attackNullElementToJsonWriter);
    row(b, "typedOkListOfAsList", Probe::typedOkListOfAsList);
    row(b, "typedOkListOfAsCollection", Probe::typedOkListOfAsCollection);
    row(b, "typedOkArrayListAsList", Probe::typedOkArrayListAsList);
    row(b, "typedOkArrayListAsArrayList", Probe::typedOkArrayListAsArrayList);
    row(b, "typedOkMapOfAsMap", Probe::typedOkMapOfAsMap);
    row(b, "typedOkLinkedHashMapAsMap", Probe::typedOkLinkedHashMapAsMap);
    row(b, "typedOkSetOfAsSet", Probe::typedOkSetOfAsSet);
    row(b, "typedOkStringAsObject", Probe::typedOkStringAsObject);
    row(b, "typedOkStringAsString", Probe::typedOkStringAsString);
    row(b, "typedOkIntegerAsObject", Probe::typedOkIntegerAsObject);
    row(b, "typedOkIntegerAsInteger", Probe::typedOkIntegerAsInteger);
    row(b, "typedOkPojoAsSelf", Probe::typedOkPojoAsSelf);
    row(b, "typedOkPojoAsObject", Probe::typedOkPojoAsObject);
    row(b, "typedCountSubAsBase", Probe::typedCountSubAsBase);
    row(b, "typedCountStringAsList", Probe::typedCountStringAsList);
    row(b, "typedCountListOfAsMap", Probe::typedCountListOfAsMap);
    row(b, "typedCountConfigJsonObject", Probe::typedCountConfigJsonObject);
    row(b, "typedCountConfigObject", Probe::typedCountConfigObject);
    row(b, "factoryStyleSet", Probe::factoryStyleSet);
    row(b, "factoryStyleCompact", Probe::factoryStyleCompact);
    row(b, "factoryStylePretty", Probe::factoryStylePretty);
    row(b, "factoryStyleTwoWriters", Probe::factoryStyleTwoWriters);
    row(b, "markerStringBuilder", Probe::markerStringBuilder);
    row(b, "markerStringBuilderAppendable", Probe::markerStringBuilderAppendable);
    row(b, "typedMarkerStringBuilder", Probe::typedMarkerStringBuilder);
    row(b, "markerStream", Probe::markerStream);
    row(b, "typedMarkerStream", Probe::typedMarkerStream);
    row(b, "markerInList", Probe::markerInList);
    row(b, "markerSlashStrings", Probe::markerSlashStrings);
    row(b, "numsUntyped", Probe::numsUntyped);
    row(b, "numsInList", Probe::numsInList);
    row(b, "numsInField", Probe::numsInField);
    row(b, "numsThroughGeneric", Probe::numsThroughGeneric);
    row(b, "typedCountNumsSelf", Probe::typedCountNumsSelf);
    row(b, "typedCountNumsObject", Probe::typedCountNumsObject);
    row(b, "typedOkNumsAsList", Probe::typedOkNumsAsList);
    row(b, "typedOkNumsAsCollection", Probe::typedOkNumsAsCollection);
    row(b, "numsBoxes", Probe::numsBoxes);
    row(b, "wordsStrings", Probe::wordsStrings);
    row(b, "objsSeven", Probe::objsSeven);
    row(b, "openSeven", Probe::openSeven);
    row(b, "basesSubElements", Probe::basesSubElements);
    row(b, "elemRecord", Probe::elemRecord);
    row(b, "elemNumberSelf", Probe::elemNumberSelf);
    row(b, "elemNumberSub", Probe::elemNumberSub);
    row(b, "elemCollection", Probe::elemCollection);
    row(b, "elemInterface", Probe::elemInterface);
    row(b, "elemInterfaceRecord", Probe::elemInterfaceRecord);
    row(b, "elemInterfaceInherited", Probe::elemInterfaceInherited);
    row(b, "elemInterfaceLocalRecord", Probe::elemInterfaceLocalRecord);
    row(b, "elemInterfaceAnonymous", Probe::elemInterfaceAnonymous);
    row(b, "elemBaseAnonymous", Probe::elemBaseAnonymous);
    row(b, "elemInterfaceLocalClass", Probe::elemInterfaceLocalClass);
    row(b, "elemAdapterInterface", Probe::elemAdapterInterface);
    row(b, "elemAdapterSuperclass", Probe::elemAdapterSuperclass);
    row(b, "elemAdapterOwn", Probe::elemAdapterOwn);
    row(b, "elemThread", Probe::elemThread);
    row(b, "unclosedJsonNull", Probe::unclosedJsonNull);
    row(b, "unclosedJsonNullNulls", Probe::unclosedJsonNullNulls);
    row(b, "unclosedBufferedJsonNull", Probe::unclosedBufferedJsonNull);
    row(b, "unclosedWritesOn", Probe::unclosedWritesOn);
    row(b, "unclosedNullValues", Probe::unclosedNullValues);
    row(b, "writerNullNumber", Probe::writerNullNumber);
    row(b, "badNumberArrayToWriter", Probe::badNumberArrayToWriter);
    row(b, "badNumberAfterName", Probe::badNumberAfterName);
    row(b, "badNumberValueAfterName", Probe::badNumberValueAfterName);
    row(b, "badNumberArrayToAppendable", Probe::badNumberArrayToAppendable);
    row(b, "badNumberListToAppendable", Probe::badNumberListToAppendable);
    row(b, "badNumberRootToWriter", Probe::badNumberRootToWriter);
    row(b, "badNumberRootToAppendable", Probe::badNumberRootToAppendable);
    row(b, "declLocalElement", Probe::declLocalElement);
    row(b, "declLocalElementAnonymousList", Probe::declLocalElementAnonymousList);
    row(b, "declLocalElementNull", Probe::declLocalElementNull);
    row(b, "exclLocalRoot", Probe::exclLocalRoot);
    row(b, "exclAnonymousRoot", Probe::exclAnonymousRoot);
    row(b, "exclAnonymousNumber", Probe::exclAnonymousNumber);
    row(b, "exclInList", Probe::exclInList);
    row(b, "exclInMap", Probe::exclInMap);
    row(b, "exclAnonymousList", Probe::exclAnonymousList);
    row(b, "exclLocalList", Probe::exclLocalList);
    row(b, "exclObjectField", Probe::exclObjectField);
    row(b, "exclLocalFieldNull", Probe::exclLocalFieldNull);
    row(b, "exclLocalFieldSub", Probe::exclLocalFieldSub);
    row(b, "exclLocalFieldList", Probe::exclLocalFieldList);
    row(b, "exclListField", Probe::exclListField);
    row(b, "adaptNullElement", Probe::adaptNullElement);
    row(b, "adaptSafeNullElement", Probe::adaptSafeNullElement);
    row(b, "adaptNullClassElement", Probe::adaptNullClassElement);
    row(b, "adaptBoundedNullElement", Probe::adaptBoundedNullElement);
    row(b, "adaptEnumElement", Probe::adaptEnumElement);
    row(b, "adaptEnumNullElement", Probe::adaptEnumNullElement);
    row(b, "adaptEnumBodyElement", Probe::adaptEnumBodyElement);
    row(b, "adaptEnumRoot", Probe::adaptEnumRoot);
    row(b, "adaptEnumInList", Probe::adaptEnumInList);
    row(b, "adaptEnumBodyRoot", Probe::adaptEnumBodyRoot);
    row(b, "adaptTaggedEnum", Probe::adaptTaggedEnum);
    row(b, "adaptEnumInNullTags", Probe::adaptEnumInNullTags);
    row(b, "adaptNotInherited", Probe::adaptNotInherited);
    row(b, "adaptClassRoot", Probe::adaptClassRoot);
    row(b, "adaptClassInList", Probe::adaptClassInList);
    row(b, "adaptCollectionClass", Probe::adaptCollectionClass);
    row(b, "adaptFieldNull", Probe::adaptFieldNull);
    row(b, "adaptFieldSafeNull", Probe::adaptFieldSafeNull);
    row(b, "adaptFieldValue", Probe::adaptFieldValue);
    row(b, "adaptFieldPrimitive", Probe::adaptFieldPrimitive);
    row(b, "adaptTypedFieldNull", Probe::adaptTypedFieldNull);
    row(b, "adaptTypedFieldSub", Probe::adaptTypedFieldSub);
    row(b, "adaptTypedFieldSafeNull", Probe::adaptTypedFieldSafeNull);
    row(b, "adaptTypedFieldEnumBody", Probe::adaptTypedFieldEnumBody);
    row(b, "adaptFieldListNull", Probe::adaptFieldListNull);
    row(b, "adaptFieldMapNull", Probe::adaptFieldMapNull);
    row(b, "adaptFieldArrayNull", Probe::adaptFieldArrayNull);
    row(b, "declFieldListNumber", Probe::declFieldListNumber);
    row(b, "declFieldNestedNumber", Probe::declFieldNestedNumber);
    row(b, "declFieldNumber", Probe::declFieldNumber);
    row(b, "declFieldOrdinary", Probe::declFieldOrdinary);
    row(b, "markerCharset", Probe::markerCharset);
    row(b, "adaptReadOnlyRoot", Probe::adaptReadOnlyRoot);
    row(b, "adaptReadOnlyElements", Probe::adaptReadOnlyElements);
    row(b, "adaptReadOnlyFields", Probe::adaptReadOnlyFields);
    row(b, "okCommon", Probe::okCommon);
    row(b, "okCommonNulls", Probe::okCommonNulls);
    row(b, "okCommonTree", Probe::okCommonTree);
    row(b, "okGeneric", Probe::okGeneric);
    row(b, "okPairList", Probe::okPairList);
    row(b, "okBoxArrayTree", Probe::okBoxArrayTree);
    row(b, "genHeldInterface", Probe::genHeldInterface);
    row(b, "okHeldInterface", Probe::okHeldInterface);
    row(b, "okArrayFieldsTree", Probe::okArrayFieldsTree);
    row(b, "okShapeArrayTree", Probe::okShapeArrayTree);
    row(b, "okColorArrayTree", Probe::okColorArrayTree);
    row(b, "okLongArrayTree", Probe::okLongArrayTree);
    row(b, "treeTagList", Probe::treeTagList);
    row(b, "treeNumList", Probe::treeNumList);
    row(b, "treeNumListField", Probe::treeNumListField);
    row(b, "treeTagListField", Probe::treeTagListField);
    row(b, "treeOkBoxList", Probe::treeOkBoxList);
    row(b, "treeOkIntArrayList", Probe::treeOkIntArrayList);
    row(b, "treeOkListList", Probe::treeOkListList);
    row(b, "treeTagArray", Probe::treeTagArray);
    row(b, "treeTagImplArray", Probe::treeTagImplArray);
    row(b, "treeNumberArray", Probe::treeNumberArray);
    row(b, "treeNumberArray2", Probe::treeNumberArray2);
    row(b, "treeObjectNumberArray", Probe::treeObjectNumberArray);
    row(b, "treeObjectTagArray", Probe::treeObjectTagArray);
    row(b, "treeListNumberArray", Probe::treeListNumberArray);
    row(b, "treeNumberArrayField", Probe::treeNumberArrayField);
    row(b, "treeOkObjectArray", Probe::treeOkObjectArray);
    row(b, "treeOkSevenArray", Probe::treeOkSevenArray);
    row(b, "treeOkNestedSevenArray", Probe::treeOkNestedSevenArray);
    row(b, "treeOkObjectArrayField", Probe::treeOkObjectArrayField);
    row(b, "treeOkBoxArray", Probe::treeOkBoxArray);
    row(b, "treeOkBaseArray", Probe::treeOkBaseArray);
    row(b, "genSuperNumber", Probe::genSuperNumber);
    row(b, "genSuperNumberDeep", Probe::genSuperNumberDeep);
    row(b, "genSuperList", Probe::genSuperList);
    row(b, "genSuperMap", Probe::genSuperMap);
    row(b, "genSuperArray", Probe::genSuperArray);
    row(b, "genSuperTagNull", Probe::genSuperTagNull);
    row(b, "genSuperTagNulls", Probe::genSuperTagNulls);
    row(b, "genHeldNumber", Probe::genHeldNumber);
    row(b, "genHeldTagNull", Probe::genHeldTagNull);
    row(b, "genHeldList", Probe::genHeldList);
    row(b, "genHeldNested", Probe::genHeldNested);
    row(b, "genElements", Probe::genElements);
    row(b, "genOkSuperString", Probe::genOkSuperString);
    row(b, "genOkSuperRaw", Probe::genOkSuperRaw);
    row(b, "genOkRoot", Probe::genOkRoot);
    row(b, "genOkHeldString", Probe::genOkHeldString);
    row(b, "genOkElements", Probe::genOkElements);
    row(b, "genOkBounded", Probe::genOkBounded);
    row(b, "wildListSub", Probe::wildListSub);
    row(b, "wildGenSub", Probe::wildGenSub);
    row(b, "wildNumber", Probe::wildNumber);
    row(b, "wildTagNull", Probe::wildTagNull);
    row(b, "wildOkExact", Probe::wildOkExact);
    row(b, "wildOkBoxes", Probe::wildOkBoxes);
    row(b, "paramSub", Probe::paramSub);
    row(b, "paramAnonymous", Probe::paramAnonymous);
    row(b, "paramText", Probe::paramText);
    row(b, "paramIterable", Probe::paramIterable);
    row(b, "paramOkSame", Probe::paramOkSame);
    row(b, "paramOkInterface", Probe::paramOkInterface);
    row(b, "paramDate", Probe::paramDate);
    row(b, "mapSubAnonymous", Probe::mapSubAnonymous);
    row(b, "mapSubAnonymousPretty", Probe::mapSubAnonymousPretty);
    row(b, "mapSubAnonymousTree", Probe::mapSubAnonymousTree);
    row(b, "mapSubNamed", Probe::mapSubNamed);
    row(b, "mapSubRemoved", Probe::mapSubRemoved);
    row(b, "mapSubLinked", Probe::mapSubLinked);
    row(b, "mapSubSorted", Probe::mapSubSorted);
    row(b, "mapSubEmpty", Probe::mapSubEmpty);
    row(b, "mapSubNull", Probe::mapSubNull);
    row(b, "mapSubNullKept", Probe::mapSubNullKept);
    row(b, "mapSubFields", Probe::mapSubFields);
    row(b, "mapSubFieldsTree", Probe::mapSubFieldsTree);
    row(b, "mapSubInList", Probe::mapSubInList);
    row(b, "mapSubInMap", Probe::mapSubInMap);
    row(b, "mapSubHiding", Probe::mapSubHiding);
    row(b, "listSubIterator", Probe::listSubIterator);
    row(b, "mapKeyEnum", Probe::mapKeyEnum);
    row(b, "mapKeyEnumMap", Probe::mapKeyEnumMap);
    row(b, "mapKeyEnumTree", Probe::mapKeyEnumTree);
    row(b, "mapKeyEnumPlain", Probe::mapKeyEnumPlain);
    row(b, "mapKeyEnumText", Probe::mapKeyEnumText);
    row(b, "mapKeyEnumTextBody", Probe::mapKeyEnumTextBody);
    row(b, "mapKeyEnumBody", Probe::mapKeyEnumBody);
    row(b, "mapKeyRecord", Probe::mapKeyRecord);
    row(b, "mapKeyText", Probe::mapKeyText);
    row(b, "mapKeyTextTree", Probe::mapKeyTextTree);
    row(b, "mapKeyUuid", Probe::mapKeyUuid);
    row(b, "mapKeyUuidTree", Probe::mapKeyUuidTree);
    row(b, "mapKeyFloat", Probe::mapKeyFloat);
    row(b, "mapKeyDouble", Probe::mapKeyDouble);
    row(b, "mapKeyChar", Probe::mapKeyChar);
    row(b, "mapKeyBoolean", Probe::mapKeyBoolean);
    row(b, "mapKeyLong", Probe::mapKeyLong);
    row(b, "mapKeyNull", Probe::mapKeyNull);
    row(b, "mapKeyList", Probe::mapKeyList);
    row(b, "mapKeySpelled", Probe::mapKeySpelled);
    row(b, "uuidField", Probe::uuidField);
    row(b, "uuidFieldTree", Probe::uuidFieldTree);
    row(b, "uuidTree", Probe::uuidTree);
    row(b, "uuidListTree", Probe::uuidListTree);
    row(b, "builderTree", Probe::builderTree);
    row(b, "charsetTree", Probe::charsetTree);
    row(b, "lazyFieldTree", Probe::lazyFieldTree);
    row(b, "stringFieldTree", Probe::stringFieldTree);
    return b.toString();
  }

  public static void main(String[] args) {
    System.out.print(rows());
  }
}
