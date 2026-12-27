package probe;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.google.gson.JsonPrimitive;
import com.google.gson.JsonSyntaxException;
import com.mojang.serialization.Codec;
import com.mojang.serialization.Dynamic;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.Map;
import java.util.Optional;
import net.minecraft.util.GsonHelper;

/**
 * GsonHelper's reads of a mod's own Gson tree. Every expectation in all() also holds on JDK 25
 * against the real 26.3 jar, Gson 2.14.0 and DFU 10.0.21 (run main). Pack and Condition have the
 * shape of Cristel Lib's BuiltInPackData and ICondition, the JSON that of Towns and Towers.
 */
public class JsonReads {
    interface Condition {}
    record Loaded(String modid) implements Condition {}
    record Pack(String name, Optional<Condition> condition) {}

    static final Codec<Loaded> LOADED = RecordCodecBuilder.create(i -> i.group(
            Codec.STRING.fieldOf("modid").forGetter(Loaded::modid)).apply(i, Loaded::new));
    static final Map<String, Codec<Loaded>> CONDITIONS = Map.of("mod_loaded", LOADED);
    static final Codec<Condition> CONDITION = Codec.PASSTHROUGH.xmap(
            read -> condition((JsonObject) read.convert(JsonOps.INSTANCE).getValue()),
            write -> { throw new AssertionError("write"); });
    static final Codec<Pack> PACK = RecordCodecBuilder.create(i -> i.group(
            Codec.STRING.fieldOf("display_name").forGetter(Pack::name),
            CONDITION.optionalFieldOf("condition").forGetter(Pack::condition)).apply(i, Pack::new));

    static Condition condition(JsonObject json) {
        String type = GsonHelper.getAsString(json, "type");
        json.remove("type");
        return CONDITIONS.get(type).decode(JsonOps.INSTANCE, json).getOrThrow().getFirst();
    }

    static JsonObject tree(String json) { return JsonParser.parseString(json).getAsJsonObject(); }

    static void check(boolean ok, String what) { if (!ok) throw new AssertionError(what); }

    static void fails(Runnable read, String expected) {
        try {
            read.run();
        } catch (JsonSyntaxException e) {
            check(expected.equals(e.getMessage()) && e.getCause() == null, expected + " != " + e.getMessage());
            return;
        }
        throw new AssertionError("no failure: " + expected);
    }

    static void string(String value, String was) {
        fails(() -> GsonHelper.getAsString(tree("{'type':" + value + "}"), "type"),
                "Expected type to be a string, was " + was);
    }

    static void all() {
        Pack pack = PACK.decode(JsonOps.INSTANCE, JsonParser.parseString("""
                {"location": "t_and_t:resources/t_and_t_waystones_patch",
                 "display_name": "T&T Waystone Patch Pack",
                 "condition": {"type": "mod_loaded", "modid": "waystones"}}""")).getOrThrow().getFirst();
        check(pack.condition().orElseThrow().equals(new Loaded("waystones")), "pack " + pack);

        // The tree's own objects, unchanged.
        String text = new String("minecraft:village_plains");
        JsonObject entry = new JsonObject();
        entry.addProperty("structure", text);
        check(GsonHelper.getAsString(entry, "structure") == text && entry.size() == 1, "string");
        // Any primitive is a string here, as Gson writes it.
        JsonObject numbers = tree("{'a':1.50,'b':true,'c':'','d':1e400}");
        check(GsonHelper.getAsString(numbers, "a").equals("1.50"), "number");
        check(GsonHelper.getAsString(numbers, "b").equals("true"), "boolean");
        check(GsonHelper.getAsString(numbers, "c").isEmpty(), "empty");
        check(GsonHelper.getAsString(numbers, "d").equals("1e400"), "large");

        JsonObject set = tree("""
                {"structures": [{"structure": "a:b", "weight": 1}],
                 "placement": {"salt": 7, "spacing": 48, "separation": 24}}""");
        JsonObject placement = GsonHelper.getAsJsonObject(set, "placement");
        check(placement == set.get("placement") && placement.get("salt").getAsInt() == 7, "object");
        check(GsonHelper.getAsJsonArray(set, "structures") == set.get("structures"), "array");
        for (JsonElement e : GsonHelper.getAsJsonArray(set, "structures")) {
            check(GsonHelper.getAsString(e.getAsJsonObject(), "structure").equals("a:b"), "entry");
        }
        JsonElement same = set;
        check(GsonHelper.convertToJsonObject(same, "x") == set, "convert");

        fails(() -> GsonHelper.getAsString(set, "type"), "Missing type, expected to find a string");
        fails(() -> GsonHelper.getAsString(set, null), "Missing null, expected to find a string");
        fails(() -> GsonHelper.getAsJsonObject(set, "Placement"), "Missing Placement, expected to find a JsonObject");
        fails(() -> GsonHelper.getAsJsonArray(set, "sets"), "Missing sets, expected to find a JsonArray");
        string("null", "null (json)");
        string("[]", "an array ([])");
        string("['a','b','c']", "an array ([\"a\"...c\"])");
        string("{}", "an object ({})");
        string("{'modid':'waystones'}", "an object ({\"mo...s\"})");
        fails(() -> GsonHelper.getAsJsonObject(set, "structures"),
                "Expected structures to be a JsonObject, was an array ([{\"s...1}])");
        fails(() -> GsonHelper.getAsJsonArray(set, "placement"),
                "Expected placement to be a JsonArray, was an object ({\"sa...24})");
        fails(() -> GsonHelper.getAsJsonArray(numbers, "a"), "Expected a to be a JsonArray, was a number (1.50)");
        fails(() -> GsonHelper.getAsJsonObject(numbers, "b"), "Expected b to be a JsonObject, was a boolean (true)");
        fails(() -> GsonHelper.getAsJsonObject(numbers, "c"), "Expected c to be a JsonObject, was \"\"");
        fails(() -> GsonHelper.convertToJsonObject(new JsonPrimitive("minecraft:x"), "p"),
                "Expected p to be a JsonObject, was \"min...:x\"");
        // The failure leaves a DFU decode as itself.
        fails(() -> PACK.decode(JsonOps.INSTANCE, tree("{'display_name':'x','condition':{'modid':'y'}}")),
                "Missing type, expected to find a string");
    }

    public void onInitialize() {
        all();
    }

    public static void main(String[] args) {
        all();
        System.out.println("ok");
    }
}
