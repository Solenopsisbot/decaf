# Gson `toJson(JsonElement)` oracle (F7)

`java25.txt` is the raw, unedited stdout of `demo.Probe.main` (one `label=value` row per `Probe` method; `\n`, `\r`
and `\t` are escaped by the probe so every row is one line), run on Java 25 with the real Gson 2.14.0 jar (the version
the game ships). Two runs were byte-identical (`cmp`).

```
$ /usr/lib/jvm/java-25-openjdk/bin/java -version
openjdk version "25.0.5.1" 2026-11-17
OpenJDK Runtime Environment (build 25.0.5.1)
OpenJDK 64-Bit Server VM (build 25.0.5.1, mixed mode, sharing)
```

Gson jar: `gson-2.14.0.jar`, SHA-256 `2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f`.

Capture, from the repository root, with `G` the jar above:

```sh
J=/usr/lib/jvm/java-25-openjdk/bin
$J/javac --release 21 -cp "$G" -d out crates/horizon-native-java/tests/fixtures/gson_tojson_element/demo/Probe.java
$J/java -cp "out:$G" demo.Probe > crates/horizon-native-java/tests/fixtures/gson_tojson_element/oracle/java25.txt
```

The Rust fixture compiles the same `Probe.java` with `javac --release 21` against signature-only copies of the Gson
API it calls and ships only `demo/`, so each Gson call reaches the runtime's model. Compiled against the real jar and
against the copies, `javap -c -p` of `demo.Probe` and its nested classes gives the same `invoke*`, `getstatic`, `new`,
`ldc` and `checkcast` instructions (5253 such instructions, identical apart from constant-pool indices).

## What the rows show

A tree (`JsonObject`, `JsonArray`, `JsonPrimitive`, `JsonNull`) given to `toJson(JsonElement)`,
`toJson(JsonElement, Appendable)` or `toJson(JsonElement, JsonWriter)` is written by `JsonElement`'s own adapter. Every
option that only reaches the adapter list or the reflective writer leaves the text byte-identical to a default `Gson`'s
(`adapterJsonObject`, `adapterJsonArray`, `adapterJsonPrimitive`, `adapterJsonElement`, `hierarchyJsonElement`,
`adapterString`, `adapterBoolean`, `adapterNumber`, `adapterFactory`, `namingStrategy`, `exclusionStrategies`,
`exclusionSerialization`, `exclusionDeserialization`, `exposeOnly`, `complexMapKeys`, `dateFormat`, `version`,
`objectToNumber`, `numberToNumber`, `innerClasses`, `modMenuStyle` = `prettyConfig`; also `longsAsStrings` and
`specialFloatsOption` = `defaultRich`). The options the writer does use change the text: `prettyRich`, `nullsRich`,
`noHtmlRich`, `prettyNullsNoHtmlRich`, `nonExecutable` (the `)]}'` prefix),
`formatTabs`, `formatCrlf`, `formatCompactSpaced`, `formatPrettyNoSpace`, `everythingAtOnce`, `jsonWriterOptions`.

Other rows: `defaultConfig`/`prettyConfig` (the shape Mod Menu writes), `defaultRich` (escapes, control characters,
U+2028/9, supplementary characters, keys that need escaping, `int`/`long`/`double`/`float`/`short`/`byte`/`char`,
nested containers, `JsonNull` members and elements), `topLevels`, `nullElement*` (a null `JsonElement` is `null`),
`nullMemberTop`, `stringWriter`, `stringBuilderAppends`, `jsonWriterCompact`, `roundTrip`, `objectDefault`.

`toJson(JsonElement, JsonWriter)` into a writer the jar opened writes with the Gson's `serializeNulls`, not the
writer's: a `JsonNull` array element is always `null` (`jsonWriterNullInArray` `[null,1,null]`, `jsonWriterNestedNulls`
`{"list":[null,[null],{"k":3}]}`), and a `JsonNull` member value drops the member's name unless the Gson serializes
nulls (`jsonWriterNullMember` `{"b":2}`, `jsonWriterNullMemberNulls` `{"a":null}`).

`toJson(JsonElement, JsonWriter)` also sets the Gson's `htmlSafe`, `serializeNulls` and strictness on the writer for the whole
call and puts the writer's own back afterwards (also when the call throws). So a name the writer was holding is escaped
with the Gson's `htmlSafe` (`jsonWriterHtmlName`, `jsonWriterHtmlNameDefault`, `jsonWriterNoHtmlGson`), and the writer's
own options are back after the call (`jsonWriterRestoresOptions`, `jsonWriterLegacyAfterCall`). The strictness of the call
is the Gson's when the builder set one (`setLenient`, `setStrictness`), and otherwise the writer's with `LEGACY_STRICT`
read as `LENIENT`: a second top-level value is written (`jsonWriterTwoTopLevel`, `jsonWriterTwoTopLevelDefault`) unless the
call is `STRICT` or `LEGACY_STRICT` (`jsonWriterStrictWriterTwo`, `jsonWriterStrictGsonTwo`, `jsonWriterLegacyGsonTwo`), and a
non-finite number is written only when the call is `LENIENT` (`jsonWriterLenientGsonNaN`,
`jsonWriterLenientStrictnessInfinity`, `jsonWriterDefaultNaN`).

`Gson.newJsonWriter(Writer)` opens a writer with the Gson's own options, not the options of a fresh `JsonWriter`
(rows `newWriter*`, the matrix of upstream #746): its strictness is the one the builder set (`setStrictness`,
`setLenient`; the last call wins: `newWriterStrictThenLenient`, `newWriterLenientThenStrict`; `newBuilder()` keeps it:
`newWriterNewBuilderStrict`) and `LEGACY_STRICT` when it set none (`newWriterNone`, `newWriterNewGson`), so a
non-finite number or a second top-level value written straight into it follows that strictness (`newWriterNan*`,
`newWriterDirectTwoRoots*`). With `generateNonExecutableJson()` the `)]}'` line is written to the `Writer` when the
writer is opened, before anything else and once per call (`newWriterNonExec`, `nonExecFactoryEmpty`,
`nonExecFactoryTwice`, `nonExecFactoryTreePrefilled`), and `toJson(JsonElement, JsonWriter)` does not write it again, whatever
the Gson writing the tree is (`nonExecFactoryTree`, `nonExecFactoryTreeWrittenByNonExec`, `nonExecFactoryTreeWriterOnly`),
with or without pretty printing (`nonExecFactoryTreePretty`, `nonExecFactoryTreePrettyAdapter`, `nonExecFactoryManual`).
A tree a second Gson writes into such a writer then runs with that Gson's strictness, or the writer's own when the Gson
has none and the writer is not `LEGACY_STRICT`: `twoRoots*` (opening strictness unset, `LENIENT`, `STRICT`, `LEGACY_STRICT`,
`setLenient()`; written by a Gson with and without an adapter, and by a `STRICT` or `LENIENT` one), `nanTree*`,
`reviewStrictFactoryTwoRoots` (`1`, then `IllegalStateException`, still `STRICT`).

The typed overloads (`toJson(Object, Type, JsonWriter)`, `toJson(Object, Type, Appendable)`, `toJson(Object, Type)`) pick
the adapter of the declared type, not the tree adapter: `String.class` throws `ClassCastException` for any tree
(`typedNaNString`, `typedNumberString`, `typedConfigString`, `typedAppendable*String`, `typedStringNumberString`), whereas
`JsonElement.class`, `JsonPrimitive.class`, `JsonObject.class` and `Object.class` write it (`typedNaNElement`,
`typedConfigObject`, `typedNaNObject`, ...). The runtime does not choose that adapter, so it counts every typed write of a
tree and every typed write to a `JsonWriter` (`typed*`).

Rows the runtime keeps counting: `nanDefault` (`NaN`) and `infinityInArray` (`[1,Infinity]`) (a default `Gson` writes
them, a strict one throws; the runtime does not record the writer's strictness), and `objectWithAdapter`
(`toJson(Object)` of a tree with an adapter registered: same text as the default, but a different overload), and
`jsonWriterStrictGsonNaN`, `jsonWriterLegacyGsonNaN`, `jsonWriterStrictWriterNaN` (a non-finite number written with a call that
is not `LENIENT`: Java throws `IllegalArgumentException`, leaving whatever it had already written in the writer; the runtime counts it),
and `nanTreeStrictPlain`, `nanTreeUnsetStrictAdapter`, `nanTreeLenientStrictAdapter`, `nanTreeStrictStrictAdapter` and
`reviewStrictFactoryNaN` (the same, for a writer `newJsonWriter` opened), and every `typed*` row.
`objectToNumber`, `numberToNumber` and `everythingAtOnce` hand the builder a `ToNumberPolicy` constant the runtime
does not model, so `setObjectToNumberStrategy`/`setNumberToNumberStrategy` is counted and the row stops there (their
Java text above stays the oracle's; the runtime gives none).

`attack*` (40 reviewer rows): all match Java 25 except the counted ones listed above (`attackObjectNaNStrict`, `attackAppendableNaNStrict`, `attackAppendableNaNLenient`, `attackTypedNullStringWriter`, `attackTypedNullElementAppendable`, `attackTypedJsonNullStringAppendable`, `attackTypedStringBadTypeAppendable`, `attackTypedStringBadTypeString`, `attackNullElementToJsonWriter`).

`factoryStyle*`: the writer `newJsonWriter` opens holds the very `FormattingStyle` object its `Gson` does
(`setFormattingStyle`'s argument, `COMPACT` for a new `Gson`, `PRETTY` under `setPrettyPrinting`, the same one for every
writer of a `Gson` and of its `newBuilder` copy). `foreignStyle` is no row: the test hands it a `Gson` the runtime did
not build, whose style object is not known, and `getFormattingStyle` on its writer is counted.

`marker*`, `typedMarker*`: a `StringBuilder` or a `Stream` given to `toJson`. The runtime holds them as a marker that is
never Java's text, so it counts them (`markerSlashStrings`, ordinary strings spelled like markers, is answered).

`nums*`, `typedCountNums*`: a class extending `ArrayList<Number>`, so Gson writes each element with the `Number`
adapter (`7`), not the reflective one of its class (`{"n":1}`): counted, also nested in a list, in a field, or through a
generic superclass. Answered: `typedOkNums*` (declared as the raw `List`/`Collection`, the elements are `Object`),
`numsBoxes`, `wordsStrings` (boxes and strings keep their own adapters), `objsSeven`, `openSeven` (the type argument is
`Object` or an unbound variable) and `basesSubElements` (both adapters reflective).

`unclosed*`: a writer whose `close` threw `Incomplete document` over a `StringWriter` is as it was: it holds the pending
name, `toJson(JsonNull.INSTANCE, writer)` drops it (or writes it with `null` under `serializeNulls`) and writing goes on.
`writerNullNumber`: `value((Number) null)` is `nullValue()`.

`badNumber*`: a number Gson rejects after it has written a name or an element. `JsonWriter.value` is answered (the name,
then the exception); `toJson` into a `JsonWriter` or an `Appendable` is counted unless nothing was written before.

`decl*`, `excl*`, `adapt*`: Gson writes `null` for an anonymous or local class that is not static (not for a collection
or map), keeps a declared type's adapter for a `null` and over a reflective runtime one when it is not reflective (a
local class's, a `@JsonAdapter`'s, `Number`'s), and runs a `@JsonAdapter` of a class, an enum or a field. The runtime
answers `null` for an excluded value and counts what a `@JsonAdapter` or such a declared type would write. A
`@JsonAdapter` that only deserializes changes nothing on the way out. `markerCharset`: a `Charset`, counted.
`tree*`, `gen*`, `wild*`, `param*`: `toJsonTree` of program collections and arrays; fields whose type variables a
generic superclass or parameterised type binds; wildcards and parameterised types, under which Gson keeps the declared
adapter whatever the value's class is (only the declared class's fields, `{}` for an interface). An array field's
component comes from the declared type, an `Object`'s array from its own class, and each element is asked for its
runtime class. An unbound variable is `Object` whatever its bound.
`ok*`: ordinary fields, records, self-referencing generics, arrays in a tree and a parameterised collection interface,
which stay answered.

`mapSub*`, `listSubIterator`: a program class that extends a map, named or anonymous (`new HashMap<>() {{ put(…); }}`),
is written as a map, in its own order; one that overrides the `entrySet` or `iterator` Gson reads is counted.
`mapKey*`: a map key is named by `String.valueOf`, so an enum constant by its `toString` and not by its
`@SerializedName`, and a record or `UUID` by its text. `uuid*`, `builderTree`, `charsetTree`, `lazyFieldTree`: a JDK or
Gson object the model cannot write is counted in `toJsonTree` as in `toJson`. `stringFieldTree`: strings spelled like
such an object are strings.
