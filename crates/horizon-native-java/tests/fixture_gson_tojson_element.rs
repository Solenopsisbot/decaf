//! `Gson.toJson(JsonElement)` and its `Appendable`/`JsonWriter` forms against Java 25 (F7).
//!
//! A tree (`JsonObject`, `JsonArray`, `JsonPrimitive`, `JsonNull`) is written by
//! `JsonElement`'s own adapter: the `Gson`'s type adapters, naming and exclusion
//! strategies, `@Expose`, date format, version and number strategies never see it.
//! A mod that builds its `Gson` with any of them (Mod Menu registers an `Enum`
//! hierarchy adapter and a field naming policy) therefore still gets exactly the
//! default writer's text from `toJson(JsonElement)`, and the runtime used to count
//! the call and answer a neutral `null`, which the mod then read back as
//! "Not a JSON Object: null".
//!
//! `fixtures/gson_tojson_element/demo/Probe.java` runs on Java 25 with the real
//! gson-2.14.0 jar (`oracle/java25.txt`, command in the README). Here it is
//! compiled against signature-only copies of the Gson API it calls (`STUBS`) and
//! only `demo/` ships, so every Gson call reaches the runtime's model. Each
//! oracle row is one `Probe` method; the runtime's answer, with `\n`, `\r` and
//! `\t` escaped as the probe does, must equal the row byte for byte with nothing
//! counted. `COUNTED` rows are ones the runtime must keep counting.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::{StdHost, Value};
use javac_fixture::Fixture;

const ORACLE: &str = include_str!("fixtures/gson_tojson_element/oracle/java25.txt");
const PROBE: &str = include_str!("fixtures/gson_tojson_element/demo/Probe.java");

/// Rows the runtime keeps counting, with what Java 25 answers in `java25.txt`:
/// - `nanDefault`/`infinityInArray`: a non-finite number. Java writes `NaN` and
///   `Infinity` for a default `Gson` (its writer is lenient) and throws for a
///   strict one; the runtime does not record that, so it counts the call.
/// - `objectWithAdapter`: `toJson(Object)`, not `toJson(JsonElement)`, with an
///   adapter registered. Java ignores the adapter for a tree here too, but that
///   is a different overload and is not claimed.
/// - `jsonWriterStrictGsonNaN`/`jsonWriterLegacyGsonNaN`/`jsonWriterStrictWriterNaN`: the call
///   runs STRICT or LEGACY_STRICT (the `Gson`'s, or the writer's own STRICT), and Java throws
///   `IllegalArgumentException` for the number. The runtime does not model the throw (Java also
///   leaves what it wrote before it in the writer), so it counts the call.
/// - `nanTree*` rows whose call is not LENIENT, and `reviewStrictFactoryNaN`: the same, for a writer
///   `Gson.newJsonWriter` opened.
/// - `typed*`: a `Type` argument selects the adapter (`String.class` throws
///   `ClassCastException` for a tree, `JsonElement.class` writes it); the runtime does not choose
///   that adapter, so it counts the call.
/// - `typedCount*`: typed writes of non-trees whose declared type is not `Object`, the value's own
///   runtime class, or a known `List`/`Collection`/`Set`/`Map` superinterface (plus `config()`,
///   which is a `JsonObject` tree). `typedOk*` rows are answered and must match `java25.txt`.
/// - `marker*`, `typedMarker*`: a value the runtime holds only as a marker (a `StringBuilder`, a
///   `Stream`), whose text is never what Java writes.
/// - `nums*` and `typedCountNums*` rows listed below: a program class that extends
///   `ArrayList<Number>`, so Gson writes its elements with the `Number` adapter, not the one of
///   their runtime class. `typedOkNums*` (declared `List`/`Collection`) are answered.
/// - `decl*`, `excl*`, `adapt*` rows listed below: a `@JsonAdapter` (of the class, the enum, the
///   field or the declared type) that Java runs; a value under a declared local class or `Number`
///   type, whose adapter Java keeps over the value's own.
/// - `badNumber*`: a number Gson rejects after it has written a name or an element.
/// - `markerCharset`: a `Charset`, which the runtime holds as text.
/// - `tree*` rows listed below: `toJsonTree` of a program collection or an array whose element or
///   component type has its own adapter (`@JsonAdapter`, `Number`). `treeOk*` rows are answered.
/// - `gen*` rows listed below: a type variable bound by a generic superclass or a parameterised
///   type to `Number` or a `@JsonAdapter` interface. `genOk*` rows are answered.
/// - `wild*`, `param*` rows listed below: a wildcard or parameterised type keeps its own adapter
///   over the value's class (and `Date`'s adapter wins over a subclass). `*Ok*` rows are answered.
/// - `attack*` rows listed below: attack rows a reviewer added (NaN through the
///   `Object`/`Appendable` paths, typed writes, a null tree).
/// - `mapSubHiding`, `listSubIterator`: a program collection that overrides the `entrySet` or
///   `iterator` Gson reads. `mapSubFieldsTree`: a record in a tree. The other `mapSub*` and all
///   `mapKey*` rows are answered.
/// - `uuid*`, `builderTree`, `charsetTree`, `lazyFieldTree`: a `UUID`, `StringBuilder`, `Charset`
///   or `LazilyParsedNumber` value; a tree used to hold its marker text.
const COUNTED: &[&str] = &[
    "mapSubHiding",
    "listSubIterator",
    "mapSubFieldsTree",
    "uuidField",
    "uuidFieldTree",
    "uuidTree",
    "uuidListTree",
    "builderTree",
    "charsetTree",
    "lazyFieldTree",
    "nanDefault",
    "infinityInArray",
    "objectWithAdapter",
    "jsonWriterStrictGsonNaN",
    "jsonWriterLegacyGsonNaN",
    "jsonWriterStrictWriterNaN",
    "nanTreeStrictPlain",
    "nanTreeUnsetStrictAdapter",
    "nanTreeLenientStrictAdapter",
    "nanTreeStrictStrictAdapter",
    "reviewStrictFactoryNaN",
    "typedNaNString",
    "typedNaNElement",
    "typedNaNPrimitive",
    "typedNaNObject",
    "typedNumberString",
    "typedNumberElement",
    "typedConfigElement",
    "typedConfigObject",
    "typedConfigString",
    "typedFactoryWriter",
    "typedAppendableNumberString",
    "typedAppendableConfigElement",
    "typedAppendableConfigString",
    "typedStringNumberString",
    "typedStringConfigElement",
    "typedStringConfigString",
    "attackObjectNaNStrict",
    "attackAppendableNaNStrict",
    "attackAppendableNaNLenient",
    "attackTypedNullStringWriter",
    "attackTypedNullElementAppendable",
    "attackTypedJsonNullStringAppendable",
    "attackTypedStringBadTypeAppendable",
    "attackTypedStringBadTypeString",
    "attackNullElementToJsonWriter",
    "typedCountSubAsBase",
    "typedCountStringAsList",
    "typedCountListOfAsMap",
    "typedCountConfigJsonObject",
    "typedCountConfigObject",
    "markerStringBuilder",
    "markerStringBuilderAppendable",
    "typedMarkerStringBuilder",
    "markerStream",
    "typedMarkerStream",
    "markerInList",
    "numsUntyped",
    "numsInList",
    "numsInField",
    "numsThroughGeneric",
    "typedCountNumsSelf",
    "typedCountNumsObject",
    "elemAdapterInterface",
    "elemAdapterSuperclass",
    "elemAdapterOwn",
    "elemThread",
    "declLocalElement",
    "declLocalElementAnonymousList",
    "exclLocalFieldSub",
    "exclLocalFieldList",
    "adaptNullElement",
    "adaptNullClassElement",
    "adaptEnumElement",
    "adaptEnumNullElement",
    "adaptEnumRoot",
    "adaptEnumInList",
    "adaptClassRoot",
    "adaptClassInList",
    "adaptFieldNull",
    "adaptFieldValue",
    "adaptFieldPrimitive",
    "adaptTypedFieldNull",
    "adaptTypedFieldSub",
    "adaptFieldListNull",
    "adaptFieldMapNull",
    "adaptFieldArrayNull",
    "declFieldListNumber",
    "declFieldNestedNumber",
    "declFieldNumber",
    "badNumberArrayToWriter",
    "badNumberAfterName",
    "badNumberArrayToAppendable",
    "badNumberListToAppendable",
    "markerCharset",
    "treeTagList",
    "treeNumList",
    "treeNumListField",
    "treeTagListField",
    "treeTagArray",
    "treeTagImplArray",
    "treeNumberArray",
    "treeNumberArray2",
    "treeObjectNumberArray",
    "treeObjectTagArray",
    "treeListNumberArray",
    "treeNumberArrayField",
    "genSuperNumber",
    "genSuperNumberDeep",
    "genSuperList",
    "genSuperMap",
    "genSuperArray",
    "genSuperTagNull",
    "genSuperTagNulls",
    "genHeldNumber",
    "genHeldTagNull",
    "genHeldList",
    "genHeldNested",
    "genElements",
    "wildListSub",
    "wildGenSub",
    "wildNumber",
    "wildTagNull",
    "paramSub",
    "paramAnonymous",
    "paramText",
    "paramIterable",
    "paramDate",
    "genHeldInterface",
];

/// Rows whose `GsonBuilder` is given a `ToNumberPolicy` constant: the runtime does not model the
/// constant, so the setter that receives it is counted and the row stops there
/// (`UnknownValueUsed`), never answered with a guessed text.
const STRATEGY_COUNTED: &[(&str, &str)] = &[
    (
        "objectToNumber",
        "com/google/gson/GsonBuilder#setObjectToNumberStrategy(Lcom/google/gson/ToNumberStrategy;)Lcom/google/gson/GsonBuilder;",
    ),
    (
        "numberToNumber",
        "com/google/gson/GsonBuilder#setNumberToNumberStrategy(Lcom/google/gson/ToNumberStrategy;)Lcom/google/gson/GsonBuilder;",
    ),
    (
        "everythingAtOnce",
        "com/google/gson/GsonBuilder#setObjectToNumberStrategy(Lcom/google/gson/ToNumberStrategy;)Lcom/google/gson/GsonBuilder;",
    ),
];

/// Signature-only copies of the gson-2.14.0 members the probe calls. The bodies
/// never run: the classes stay out of the fixture jar.
const STUBS: &[(&str, &str)] = &[
    (
        "com/google/gson/JsonElement.java",
        r#"package com.google.gson;
public abstract class JsonElement {
    public JsonObject getAsJsonObject() { return null; }
    public JsonArray getAsJsonArray() { return null; }
    public boolean getAsBoolean() { return false; }
    public String getAsString() { return null; }
}
"#,
    ),
    (
        "com/google/gson/JsonObject.java",
        r#"package com.google.gson;
public final class JsonObject extends JsonElement {
    public JsonObject() {}
    public void add(String property, JsonElement value) {}
    public void addProperty(String property, String value) {}
    public void addProperty(String property, Number value) {}
    public void addProperty(String property, Boolean value) {}
    public void addProperty(String property, Character value) {}
    public boolean has(String memberName) { return false; }
    public JsonElement get(String memberName) { return null; }
    public JsonArray getAsJsonArray(String memberName) { return null; }
}
"#,
    ),
    (
        "com/google/gson/JsonArray.java",
        r#"package com.google.gson;
public final class JsonArray extends JsonElement {
    public JsonArray() {}
    public void add(Boolean bool) {}
    public void add(Character character) {}
    public void add(Number number) {}
    public void add(String string) {}
    public void add(JsonElement element) {}
    public int size() { return 0; }
}
"#,
    ),
    (
        "com/google/gson/JsonPrimitive.java",
        r#"package com.google.gson;
public final class JsonPrimitive extends JsonElement {
    public JsonPrimitive(Boolean bool) {}
    public JsonPrimitive(Number number) {}
    public JsonPrimitive(String string) {}
    public JsonPrimitive(Character c) {}
}
"#,
    ),
    (
        "com/google/gson/JsonNull.java",
        r#"package com.google.gson;
public final class JsonNull extends JsonElement {
    public static final JsonNull INSTANCE = null;
}
"#,
    ),
    (
        "com/google/gson/JsonParser.java",
        r#"package com.google.gson;
import java.io.Reader;
public final class JsonParser {
    public static JsonElement parseReader(Reader reader) { return null; }
}
"#,
    ),
    (
        "com/google/gson/JsonSerializer.java",
        r#"package com.google.gson;
import java.lang.reflect.Type;
public interface JsonSerializer<T> {
    JsonElement serialize(T src, Type typeOfSrc, JsonSerializationContext context);
}
"#,
    ),
    (
        "com/google/gson/JsonDeserializer.java",
        r#"package com.google.gson;
import java.lang.reflect.Type;
public interface JsonDeserializer<T> {
    T deserialize(JsonElement json, Type typeOfT, JsonDeserializationContext context);
}
"#,
    ),
    (
        "com/google/gson/JsonDeserializationContext.java",
        "package com.google.gson;\npublic interface JsonDeserializationContext {}\n",
    ),
    (
        "com/google/gson/JsonSerializationContext.java",
        "package com.google.gson;\npublic interface JsonSerializationContext {}\n",
    ),
    (
        "com/google/gson/ExclusionStrategy.java",
        r#"package com.google.gson;
public interface ExclusionStrategy {
    boolean shouldSkipField(FieldAttributes f);
    boolean shouldSkipClass(Class<?> clazz);
}
"#,
    ),
    (
        "com/google/gson/FieldAttributes.java",
        "package com.google.gson;\npublic final class FieldAttributes {}\n",
    ),
    (
        "com/google/gson/FieldNamingStrategy.java",
        r#"package com.google.gson;
import java.lang.reflect.Field;
public interface FieldNamingStrategy {
    String translateName(Field f);
}
"#,
    ),
    (
        "com/google/gson/FieldNamingPolicy.java",
        r#"package com.google.gson;
import java.lang.reflect.Field;
public enum FieldNamingPolicy implements FieldNamingStrategy {
    IDENTITY, UPPER_CAMEL_CASE, LOWER_CASE_WITH_UNDERSCORES;
    public String translateName(Field f) { return null; }
}
"#,
    ),
    (
        "com/google/gson/FormattingStyle.java",
        r#"package com.google.gson;
public class FormattingStyle {
    public static final FormattingStyle COMPACT = null;
    public static final FormattingStyle PRETTY = null;
    public FormattingStyle withNewline(String newline) { return null; }
    public FormattingStyle withIndent(String indent) { return null; }
    public FormattingStyle withSpaceAfterSeparators(boolean space) { return null; }
}
"#,
    ),
    (
        "com/google/gson/LongSerializationPolicy.java",
        "package com.google.gson;\npublic enum LongSerializationPolicy { DEFAULT, STRING }\n",
    ),
    (
        "com/google/gson/Strictness.java",
        "package com.google.gson;\npublic enum Strictness { LEGACY_STRICT, LENIENT, STRICT }\n",
    ),
    (
        "com/google/gson/ToNumberStrategy.java",
        "package com.google.gson;\npublic interface ToNumberStrategy {}\n",
    ),
    (
        "com/google/gson/ToNumberPolicy.java",
        "package com.google.gson;\npublic enum ToNumberPolicy implements ToNumberStrategy { DOUBLE, BIG_DECIMAL }\n",
    ),
    (
        "com/google/gson/annotations/SerializedName.java",
        r#"package com.google.gson.annotations;
import java.lang.annotation.*;
@Retention(RetentionPolicy.RUNTIME)
@Target({ElementType.FIELD, ElementType.METHOD})
public @interface SerializedName {
    String value();
    String[] alternate() default {};
}
"#,
    ),
    (
        "com/google/gson/annotations/JsonAdapter.java",
        r#"package com.google.gson.annotations;
@java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
@java.lang.annotation.Target({java.lang.annotation.ElementType.TYPE, java.lang.annotation.ElementType.FIELD})
public @interface JsonAdapter {
    Class<?> value();
    boolean nullSafe() default true;
}
"#,
    ),
    (
        "com/google/gson/TypeAdapter.java",
        r#"package com.google.gson;
import com.google.gson.stream.JsonWriter;
public abstract class TypeAdapter<T> {
    public abstract void write(JsonWriter out, T value) throws java.io.IOException;
}
"#,
    ),
    (
        "com/google/gson/TypeAdapterFactory.java",
        r#"package com.google.gson;
import com.google.gson.reflect.TypeToken;
public interface TypeAdapterFactory {
    <T> TypeAdapter<T> create(Gson gson, TypeToken<T> type);
}
"#,
    ),
    (
        "com/google/gson/internal/LazilyParsedNumber.java",
        r#"package com.google.gson.internal;
public final class LazilyParsedNumber extends Number {
    public LazilyParsedNumber(String value) {}
    public int intValue() { return 0; }
    public long longValue() { return 0; }
    public float floatValue() { return 0; }
    public double doubleValue() { return 0; }
}
"#,
    ),
    (
        "com/google/gson/reflect/TypeToken.java",
        "package com.google.gson.reflect;\npublic class TypeToken<T> {}\n",
    ),
    (
        "com/google/gson/stream/JsonWriter.java",
        r#"package com.google.gson.stream;
import com.google.gson.Strictness;
import java.io.Writer;
public class JsonWriter implements java.io.Closeable, java.io.Flushable {
    public JsonWriter(Writer out) {}
    public final void setStrictness(Strictness strictness) {}
    public final Strictness getStrictness() { return null; }
    public final void setLenient(boolean lenient) {}
    public final boolean isLenient() { return false; }
    public final void setIndent(String indent) {}
    public final void setHtmlSafe(boolean htmlSafe) {}
    public final boolean isHtmlSafe() { return false; }
    public final void setSerializeNulls(boolean serializeNulls) {}
    public final boolean getSerializeNulls() { return false; }
    public final com.google.gson.FormattingStyle getFormattingStyle() { return null; }
    public JsonWriter nullValue() throws java.io.IOException { return this; }
    public JsonWriter beginArray() throws java.io.IOException { return this; }
    public JsonWriter endArray() throws java.io.IOException { return this; }
    public JsonWriter beginObject() throws java.io.IOException { return this; }
    public JsonWriter endObject() throws java.io.IOException { return this; }
    public JsonWriter name(String name) throws java.io.IOException { return this; }
    public JsonWriter value(String value) throws java.io.IOException { return this; }
    public JsonWriter value(boolean value) throws java.io.IOException { return this; }
    public JsonWriter value(Boolean value) throws java.io.IOException { return this; }
    public JsonWriter value(float value) throws java.io.IOException { return this; }
    public JsonWriter value(double value) throws java.io.IOException { return this; }
    public JsonWriter value(long value) throws java.io.IOException { return this; }
    public JsonWriter value(Number value) throws java.io.IOException { return this; }
    public void flush() throws java.io.IOException {}
    public void close() throws java.io.IOException {}
}
"#,
    ),
    (
        "com/google/gson/Gson.java",
        r#"package com.google.gson;
import com.google.gson.stream.JsonWriter;
public final class Gson {
    public Gson() {}
    public String toJson(Object src) { return null; }
    public JsonElement toJsonTree(Object src) { return null; }
    public void toJson(Object src, Appendable writer) {}
    public String toJson(JsonElement jsonElement) { return null; }
    public void toJson(JsonElement jsonElement, Appendable writer) {}
    public void toJson(JsonElement jsonElement, JsonWriter writer) {}
    public void toJson(Object src, java.lang.reflect.Type typeOfSrc, JsonWriter writer) {}
    public void toJson(Object src, java.lang.reflect.Type typeOfSrc, Appendable writer) {}
    public String toJson(Object src, java.lang.reflect.Type typeOfSrc) { return null; }
    public JsonWriter newJsonWriter(java.io.Writer writer) throws java.io.IOException { return null; }
    public GsonBuilder newBuilder() { return null; }
}
"#,
    ),
    (
        "com/google/gson/GsonBuilder.java",
        r#"package com.google.gson;
import java.lang.reflect.Type;
public final class GsonBuilder {
    public GsonBuilder() {}
    public GsonBuilder setPrettyPrinting() { return this; }
    public GsonBuilder serializeNulls() { return this; }
    public GsonBuilder disableHtmlEscaping() { return this; }
    public GsonBuilder setLenient() { return this; }
    public GsonBuilder setStrictness(Strictness strictness) { return this; }
    public GsonBuilder generateNonExecutableJson() { return this; }
    public GsonBuilder serializeSpecialFloatingPointValues() { return this; }
    public GsonBuilder setLongSerializationPolicy(LongSerializationPolicy serializationPolicy) { return this; }
    public GsonBuilder setFormattingStyle(FormattingStyle formattingStyle) { return this; }
    public GsonBuilder setFieldNamingPolicy(FieldNamingPolicy namingConvention) { return this; }
    public GsonBuilder setFieldNamingStrategy(FieldNamingStrategy fieldNamingStrategy) { return this; }
    public GsonBuilder setExclusionStrategies(ExclusionStrategy... strategies) { return this; }
    public GsonBuilder addSerializationExclusionStrategy(ExclusionStrategy strategy) { return this; }
    public GsonBuilder addDeserializationExclusionStrategy(ExclusionStrategy strategy) { return this; }
    public GsonBuilder excludeFieldsWithoutExposeAnnotation() { return this; }
    public GsonBuilder enableComplexMapKeySerialization() { return this; }
    public GsonBuilder setDateFormat(String pattern) { return this; }
    public GsonBuilder setVersion(double version) { return this; }
    public GsonBuilder setObjectToNumberStrategy(ToNumberStrategy objectToNumberStrategy) { return this; }
    public GsonBuilder setNumberToNumberStrategy(ToNumberStrategy numberToNumberStrategy) { return this; }
    public GsonBuilder disableInnerClassSerialization() { return this; }
    public GsonBuilder registerTypeAdapter(Type type, Object typeAdapter) { return this; }
    public GsonBuilder registerTypeHierarchyAdapter(Class<?> baseType, Object typeAdapter) { return this; }
    public GsonBuilder registerTypeAdapterFactory(TypeAdapterFactory factory) { return this; }
    public Gson create() { return null; }
}
"#,
    ),
];

fn fixture() -> Fixture {
    let mut sources: Vec<(&str, &str)> = STUBS.to_vec();
    sources.push(("demo/Probe.java", PROBE));
    Fixture::build("gson-tojson-element", &sources)
}

/// The oracle rows, `(label, value)`, in file order.
fn oracle() -> Vec<(&'static str, &'static str)> {
    ORACLE
        .lines()
        .map(|line| line.split_once('=').expect("an oracle row is label=value"))
        .collect()
}

/// What `Probe.row` prints for `text`.
fn escaped(text: &str) -> String {
    text.replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

#[test]
fn every_probe_row_is_java_25_text_or_counted() {
    let fixture = fixture();
    let rows = oracle();
    assert!(rows.len() >= 151, "the oracle lost rows: {}", rows.len());
    let mut failures = Vec::new();
    for (label, expected) in &rows {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let value = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            label,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        // Reading `ToNumberPolicy.DOUBLE` as the argument of `setObjectToNumberStrategy`
        // is its own counted field read (the runtime does not model the constant);
        // it is not the `toJson` and does not change its text.
        let unknown: Vec<_> = host
            .unknown_host_calls()
            .into_iter()
            .filter(|(call, _)| !call.starts_with("com/google/gson/ToNumberPolicy#"))
            .collect();
        if COUNTED.contains(label) {
            if unknown.is_empty() {
                failures.push(format!("{label}: expected a counted call, nothing counted"));
            }
            continue;
        }
        if let Some((_, setter)) = STRATEGY_COUNTED.iter().find(|(row, _)| row == label) {
            let stopped = matches!(&value, Err(error) if format!("{error:?}").starts_with("UnknownValueUsed"));
            if !stopped || !unknown.iter().any(|(call, _)| call == setter) {
                failures.push(format!(
                    "{label}: expected {setter} counted, got {value:?} {unknown:?}"
                ));
            }
            continue;
        }
        match value {
            Ok(Value::Ref(Some(text))) if escaped(&text) == *expected => {}
            Ok(Value::Ref(Some(text))) => failures.push(format!(
                "{label}\n  java:    {expected:?}\n  runtime: {:?}",
                escaped(&text)
            )),
            other => failures.push(format!("{label}: {other:?}")),
        }
        if !unknown.is_empty() {
            failures.push(format!("{label}: counted {unknown:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The call a counted row must count: a typed write (a `Type` argument selects the adapter, which
/// the runtime does not model; covers `typed*`, `typedCount*` and `attackTyped*`), or the plain
/// tree write. A row that calls `toJsonTree` counts it and then the write of its unknown result.
fn counted_call_prefix(label: &str) -> &'static str {
    if label.ends_with("Tree") {
        "com/google/gson/Gson#toJsonTree("
    } else if label.starts_with("tree") || label == "genSuperNumber" || label == "genSuperArray" {
        "com/google/gson/Gson#toJson"
    } else if label.starts_with("typed") || label.starts_with("attackTyped") {
        "com/google/gson/Gson#toJson(Ljava/lang/Object;Ljava/lang/reflect/Type;"
    } else {
        "com/google/gson/Gson#toJson("
    }
}

/// The counted rows count exactly the call that Java answers, and the neutral
/// answer is never one of the oracle's texts.
#[test]
fn counted_rows_name_the_gson_call() {
    let fixture = fixture();
    for label in COUNTED {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            label,
            "()Ljava/lang/String;",
            None,
            &[],
            &mut host,
        );
        let mut unknown = host.unknown_host_calls();
        // A counted write taints the `StringWriter` under it, so reading it back counts too.
        if label.starts_with("badNumber") {
            unknown.retain(|(call, _)| !call.starts_with("java/io/StringWriter#toString()"));
        }
        let prefix = counted_call_prefix(label);
        assert!(
            !unknown.is_empty() && unknown.iter().all(|(call, _)| call.starts_with(prefix)),
            "{label}: expected only {prefix}, got {unknown:?}"
        );
    }
}

/// A writer's `FormattingStyle` is the object its `Gson` holds. For a `Gson` the runtime did not
/// build, which object that is is not known: `getFormattingStyle` is counted.
#[test]
fn a_writer_of_a_foreign_gson_counts_get_formatting_style() {
    let fixture = fixture();
    let mut host = fixture.jar.seed_host(StdHost::new());
    let gson = Value::Ref(Some("com/google/gson/Gson#900".into()));
    let _ = fixture.jar.invoke_method_with_args(
        "demo/Probe",
        "foreignStyle",
        "(Lcom/google/gson/Gson;)Ljava/lang/String;",
        None,
        &[gson],
        &mut host,
    );
    let unknown = host.unknown_host_calls();
    assert!(
        unknown
            .iter()
            .any(|(call, _)| call
                .starts_with("com/google/gson/stream/JsonWriter#getFormattingStyle()")),
        "expected a counted getFormattingStyle, got {unknown:?}"
    );
}

/// An object the runtime spells as one fixed text is not a `String`: Java writes its fields or
/// throws, so the write is counted.
#[test]
fn objects_held_as_text_are_counted() {
    let fixture = fixture();
    for marker in [
        "charset/UTF-8",
        "charset/UTF-16LE",
        "org/apache/commons/lang3/tuple/ImmutablePair#nullPair",
        "classloader/bootstrap",
        "runtime/bootstrap",
        "file-system/default",
        "container-level-access/null",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        let _ = fixture.jar.invoke_method_with_args(
            "demo/Probe",
            "plain",
            "(Ljava/lang/Object;)Ljava/lang/String;",
            None,
            &[Value::Ref(Some(marker.into()))],
            &mut host,
        );
        let unknown = host.unknown_host_calls();
        assert!(
            !unknown.is_empty()
                && unknown
                    .iter()
                    .all(|(call, _)| call.starts_with("com/google/gson/Gson#toJson(")),
            "{marker}: {unknown:?}"
        );
    }
}

/// Two classes made each other's superclass by patching `Cycle$First`'s `super_class` (no JVM
/// loads them, so there is no answer to give): the walks over the chain end, and the call is
/// counted.
#[test]
fn a_cyclic_superclass_chain_ends() {
    const CYCLE: &str = r#"package demo;
import com.google.gson.Gson;
import java.util.ArrayList;
public class Cycle {
    static class First extends ArrayList<Object> {
        Object second() { return (Object) (Second) this; }
    }
    static class Second extends First {}
    public static String write() { return new Gson().toJson(new First()); }
}
"#;
    let mut sources: Vec<(&str, &str)> = STUBS.to_vec();
    sources.push(("demo/Cycle.java", CYCLE));
    let fixture = Fixture::build_with_patches(
        "gson-tojson-cycle",
        &sources,
        &[("demo/Cycle$First.class", extend_second)],
    );
    let mut host = fixture.jar.seed_host(StdHost::new());
    let text = fixture.jar.invoke_method_with_args(
        "demo/Cycle",
        "write",
        "()Ljava/lang/String;",
        None,
        &[],
        &mut host,
    );
    assert!(text.is_ok(), "{text:?}");
    assert!(
        host.unknown_host_calls()
            .iter()
            .any(|(call, _)| call.starts_with("com/google/gson/Gson#toJson(")),
        "{text:?}"
    );
}

/// Point `super_class` at the class file's own `Class` entry for `demo/Cycle$Second`.
fn extend_second(class: &mut [u8]) {
    let u2 = |at: usize, class: &[u8]| usize::from(u16::from_be_bytes([class[at], class[at + 1]]));
    let count = u2(8, class);
    let mut at = 10;
    let mut utf8 = vec![None; count];
    let mut classes = Vec::new();
    let mut index = 1;
    while index < count {
        let tag = class[at];
        let size = match tag {
            1 => {
                let length = u2(at + 1, class);
                utf8[index] = Some(class[at + 3..at + 3 + length].to_vec());
                3 + length
            }
            7 => {
                classes.push((index, u2(at + 1, class)));
                3
            }
            8 | 16 | 19 | 20 => 3,
            15 => 4,
            5 | 6 => 9,
            _ => 5,
        };
        at += size;
        index += if matches!(tag, 5 | 6) { 2 } else { 1 };
    }
    let (second, _) = classes
        .iter()
        .find(|(_, name)| utf8[*name].as_deref() == Some(b"demo/Cycle$Second"))
        .expect("First names Second");
    // access_flags, this_class, super_class
    class[at + 4..at + 6].copy_from_slice(&(*second as u16).to_be_bytes());
}
