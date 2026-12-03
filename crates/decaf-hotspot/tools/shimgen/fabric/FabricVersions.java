package decaf.tools;

import java.nio.file.*;
import java.util.*;
import net.fabricmc.loader.api.Version;

/** Resolve nested API candidates using the version comparator from the installed Loader. */
public final class FabricVersions {
    record Candidate(Version version, String path) {}
    public static void main(String[] args) throws Exception {
        Map<String, Candidate> winners = new LinkedHashMap<>();
        for (String line : Files.readAllLines(Path.of(args[0]))) {
            String[] fields = line.split("\\t", 3);
            Candidate next = new Candidate(Version.parse(fields[1]), fields[2]);
            winners.merge(fields[0], next, (a, b) -> a.version.compareTo(b.version) >= 0 ? a : b);
        }
        for (var pair : winners.entrySet())
            System.out.println(pair.getKey() + "\t" + pair.getValue().path);
    }
}
