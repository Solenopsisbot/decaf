package decaf.tools;

import java.nio.file.*;
import java.util.*;
import net.fabricmc.loader.api.Version;

/** Resolve nested API candidates using the version comparator from the installed Loader. */
public final class FabricVersions {
    record Candidate(Version version, int index) {}
    public static void main(String[] args) throws Exception {
        Map<String, Candidate> winners = new LinkedHashMap<>();
        int index = 0;
        for (String line : Files.readAllLines(Path.of(args[0]))) {
            String[] fields = line.split("\\t", 2);
            String version = new String(Base64.getDecoder().decode(fields[1]), java.nio.charset.StandardCharsets.UTF_8);
            Candidate next = new Candidate(Version.parse(version), index++);
            winners.merge(fields[0], next, (a, b) -> a.version.compareTo(b.version) >= 0 ? a : b);
        }
        for (Candidate winner : winners.values()) System.out.println(winner.index);
    }
}
