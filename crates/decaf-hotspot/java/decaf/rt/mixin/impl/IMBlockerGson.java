package decaf.rt.mixin.impl;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonObject;
import com.google.gson.JsonParseException;
import com.google.gson.JsonSyntaxException;
import com.google.gson.Strictness;
import com.google.gson.stream.JsonReader;
import decaf.rt.fabric.IMBlockerVersion;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.PluginCalls;
import java.io.IOException;
import java.io.Reader;

/** Only the two 26.3 GsonHelper sites in the pinned utility. Kept with Mixin's Gson dependency. */
public final class IMBlockerGson {
    private static final String HELPER = "net/minecraft/util/GsonHelper";

    public static JsonObject parse(Reader reader) {
        boolean success = false;
        try {
            var answer = parseValue(reader);
            success = true;
            return answer;
        } finally {
            if (success) {
                Boundary.countVersion(HELPER, "parse", "(Ljava/io/Reader;)Lcom/google/gson/JsonObject;");
                PluginCalls.exact("parse");
            } else {
                Boundary.countTrusted(HELPER, "parse", "(Ljava/io/Reader;)Lcom/google/gson/JsonObject;");
            }
        }
    }

    /** {@code GsonHelper.parse(Reader)}, uncounted. */
    static JsonObject parseValue(Reader reader) {
        // Once per call, never a parent-static Gson shared between launches.
        Gson gson;
        try {
            gson = new GsonBuilder().create();
        } catch (RuntimeException failure) {
            throw new ExceptionInInitializerError(failure);
        }
        var input = new JsonReader(reader);
        input.setStrictness(Strictness.STRICT);
        try {
            // The game reads one value, without an end-of-document check.
            var object = gson.getAdapter(JsonObject.class).read(input);
            if (object == null) throw new JsonParseException("JSON data was null or empty");
            return object;
        } catch (IOException failure) {
            throw new JsonParseException(failure);
        }
    }

    public static int getAsInt(JsonObject object, String key) throws Throwable {
        boolean success = false;
        try {
            var answer = getNumber(object, key);
            success = true;
            return answer;
        } finally {
            if (success) {
                Boundary.countVersion(HELPER, "getAsInt", "(Lcom/google/gson/JsonObject;Ljava/lang/String;)I");
                PluginCalls.exact("protocol");
            } else {
                Boundary.countTrusted(HELPER, "getAsInt", "(Lcom/google/gson/JsonObject;Ljava/lang/String;)I");
            }
        }
    }

    private static int getNumber(JsonObject object, String key) throws Throwable {
        var value = object.get(key);
        if (value == null) throw new JsonSyntaxException("Missing " + key + ", expected to find a Int");
        if (value.isJsonPrimitive() && value.getAsJsonPrimitive().isNumber()) {
            int number = value.getAsInt();
            return number;
        }
        String text = IMBlockerVersion.abbreviated(String.valueOf(value));
        String type = value.isJsonNull() ? "null (json)" : value.isJsonArray() ? "an array (" + text + ")"
                : value.isJsonObject() ? "an object (" + text + ")"
                : value.getAsJsonPrimitive().isBoolean() ? "a boolean (" + text + ")" : text;
        throw new JsonSyntaxException("Expected " + key + " to be a Int, was " + type);
    }
}
