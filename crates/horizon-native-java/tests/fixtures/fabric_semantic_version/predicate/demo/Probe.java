package demo;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Optional;
import java.util.function.Predicate;
import java.util.stream.Stream;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.Version;
import net.fabricmc.loader.api.metadata.version.VersionPredicate;

@SuppressWarnings({"rawtypes", "unchecked"})
public final class Probe {
    public static String remove(Version value) throws Exception {
        ArrayList<Version> versions = new ArrayList<>();
        versions.add(value);
        return versions.removeIf(VersionPredicate.parse("*")) && versions.isEmpty() ? "ok" : "kept";
    }

    public static String mutable() throws Exception {
        return remove(null);
    }

    public static String metadata() throws Exception {
        return remove(FabricLoader.getInstance().getModContainer("probe-fixture").orElseThrow()
                .getMetadata().getVersion());
    }

    public static String fixed() throws Exception {
        try {
            Arrays.asList((Version) null).removeIf(VersionPredicate.parse("*"));
            return "no exception";
        } catch (UnsupportedOperationException expected) {
            return "ok";
        }
    }

    public static String unrelated() {
        ArrayList<Version> versions = new ArrayList<>();
        versions.add(null);
        return !versions.removeIf(v -> v != null) && versions.size() == 1 ? "ok" : "changed";
    }

    public static String rawList() throws Exception {
        ArrayList<String> texts = new ArrayList<>();
        texts.add("22.1.7");
        return texts.removeIf((Predicate) VersionPredicate.parse("*")) ? "removed" : "kept";
    }

    public static String rawOptional() throws Exception {
        return Optional.of("22.1.7").filter((Predicate) VersionPredicate.parse("*")).isPresent()
                ? "kept" : "empty";
    }

    public static String rawStream() throws Exception {
        return Stream.of("22.1.7").filter((Predicate) VersionPredicate.parse("*")).count() == 1
                ? "kept" : "empty";
    }
}
