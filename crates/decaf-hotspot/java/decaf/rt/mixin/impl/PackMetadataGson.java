package decaf.rt.mixin.impl;

import com.google.gson.JsonObject;
import decaf.rt.fabric.PackFiles;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.Optional;

/**
 * 26.3 {@code ResourceMetadata.fromJsonStream} and its answer's {@code getSection}, for the two
 * calls in Fusion's pinned handler ({@link PackFiles}). Kept with Mixin's Gson dependency.
 */
public final class PackMetadataGson {
    private PackMetadataGson() {}

    /** {@code ResourceMetadata$2}. It stays in a local of the handler, so no mod code sees it. */
    private record Metadata(JsonObject json) {}

    /** The game's body: a parse error is its {@code JsonParseException}, which Fusion catches. */
    public static Object fromJsonStream(InputStream stream) throws IOException {
        PackFiles.checkMetadata(stream);
        try (var reader = new BufferedReader(new InputStreamReader(stream, StandardCharsets.UTF_8))) {
            return new Metadata(IMBlockerGson.parseValue(reader));
        }
    }

    /**
     * {@code getSection} of Fusion's own section type. The game asks the type for its codec only
     * when the key is there, a JSON null included. That decode has no answer.
     */
    public static Optional<?> getSection(Object metadata) {
        if (((Metadata) metadata).json().get(PackFiles.FUSION_KEY) == null) return Optional.empty();
        throw PackFiles.fusionSection();
    }
}
