package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.OpenOption;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.Base64;

/** These method bodies run in the interpreter. They make interpreter-owned arrays. */
final class VfsCalls {
    private VfsCalls() {}

    static Path writeString(Path path, String text, int flags) throws IOException {
        return Files.writeString(path, text, options(flags));
    }

    static Path writeUtf8(Path path, String text, int flags) throws IOException {
        return Files.writeString(path, text, StandardCharsets.UTF_8, options(flags));
    }

    /**
     * Fileio round 11b: {@code Files.write(path, lines, options)} for the lines {@code Models}
     * joined into {@code text}, each followed by {@code \n}. Cutting the text after each
     * {@code \n} gives lines whose writes are the same text, whatever line breaks the mod's own
     * elements held.
     */
    static Path writeLines(Path path, String text, int flags) throws IOException {
        java.util.List<String> lines = new java.util.ArrayList<>();
        int start = 0;
        while (start < text.length()) {
            int end = text.indexOf('\n', start);
            lines.add(text.substring(start, end));
            start = end + 1;
        }
        return Files.write(path, lines, options(flags));
    }

    static Path writeBytes(Path path, String base64, int flags) throws IOException {
        return Files.write(path, Base64.getDecoder().decode(base64), options(flags));
    }

    static String readBytes(Path path) throws IOException {
        return Base64.getEncoder().encodeToString(Files.readAllBytes(path));
    }

    static java.util.List<String> list(Path path) throws IOException {
        // Consuming this virtual snapshot opens no directory handle.
        // The real in-memory carrier returned to the mod handles close().
        return Files.list(path).map(entry -> entry.toString()).toList();
    }

    private static OpenOption[] options(int flags) {
        if (flags == 0) return new OpenOption[0];
        var constants = StandardOpenOption.values();
        int size = 0;
        for (int bits = flags; bits != 0; bits >>>= 1) size += bits & 1;
        OpenOption[] result = new OpenOption[size];
        int next = 0;
        for (int i = 0; i < constants.length; i++) {
            if ((flags & (1 << i)) != 0) result[next++] = constants[i];
        }
        return result;
    }
}
