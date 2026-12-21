package decaf.rt.island;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;

/**
 * Which files of the pack the pack pass has to read at all ({@code Island.checkOutsideWrites}). The
 * pass asks two questions of every file of every mod jar: does it name a mod class the island
 * reaches ({@link Confinement}), and does it write or name state the island assumes. Almost no
 * file does either, so this looks at the raw bytes first and only the files it cannot rule out
 * are parsed.
 *
 * <p>It may keep a file that turns out to matter to neither question, never drop one that does:
 * <ul>
 *   <li>a <b>resource</b> matters only when it names a reached class, so when it contains that
 *       class's package root ({@link Confinement#roots}), in either spelling;</li>
 *   <li>a <b>class</b> matters when one of its constant pool's texts contains such a root (a class
 *       entry, a descriptor, a string) or a guard field's name, or when it writes a static of an
 *       island or guard class: a field reference with that owner, and a {@code putstatic} with
 *       that reference's index somewhere in the file;</li>
 *   <li>a class file this cannot follow is kept, for the parser to refuse.</li>
 * </ul>
 * Instances hold no state between calls: threads share one.
 */
final class PackFilter {
    private static final int PUTSTATIC = 0xb3;
    /** Texts of at least four bytes to look for, and whether some 16-bit hash of four bytes ends one (their starts are mostly {@code net/} and {@code com/}). */
    private final List<byte[]> texts = new ArrayList<>();
    private final boolean[] ends = new boolean[1 << 16];
    /** Whether a text was asked for that this cannot look for (too short, or spelt otherwise in a class file): every file is kept then. */
    private final boolean all;
    /** Internal names of the classes whose statics may not be written, in a power-of-two table. */
    private final byte[][] owners;

    PackFilter(Set<String> roots, Set<String> guardNames, Set<String> owners) {
        boolean all = false;
        for (Set<String> some : List.of(roots, guardNames)) {
            for (String text : some) {
                byte[] b = text.getBytes(StandardCharsets.UTF_8);
                if (b.length < 4 || spelledOtherwise(text)) {
                    all = true;
                    continue;
                }
                texts.add(b);
                int n = b.length;
                ends[slot((b[n - 4] & 255) << 24 | (b[n - 3] & 255) << 16 | (b[n - 2] & 255) << 8 | b[n - 1] & 255)] = true;
            }
        }
        this.owners = new byte[Integer.highestOneBit(Math.max(1, owners.size())) * 4][];
        for (String owner : owners) {
            byte[] b = owner.getBytes(StandardCharsets.UTF_8);
            if (spelledOtherwise(owner)) all = true;
            int i = hash(b, 0, b.length) & this.owners.length - 1;
            while (this.owners[i] != null) i = i + 1 & this.owners.length - 1;
            this.owners[i] = b;
        }
        this.all = all;
    }

    /** Whether a class file writes {@code text} otherwise than UTF-8 does: NUL and surrogate pairs (JVMS 4.4.7). */
    private static boolean spelledOtherwise(String text) {
        return text.chars().anyMatch(c -> c == 0 || Character.isSurrogate((char) c));
    }

    /** Whether the pass must read this file. */
    boolean keeps(String path, byte[] bytes) {
        return all || (path.endsWith(".class") ? keepsClass(bytes) : names(bytes, 0, bytes.length));
    }

    private static int slot(int four) {
        return four * 0x9E3779B1 >>> 16;
    }

    private static int hash(byte[] b, int from, int to) {
        int h = 0;
        for (int i = from; i < to; i++) h = 31 * h + b[i];
        return h ^ h >>> 15;
    }

    /** Whether one of {@link #texts} lies in {@code b[from, to)}. */
    private boolean names(byte[] b, int from, int to) {
        if (to - from < 4) return false;
        int four = (b[from] & 255) << 16 | (b[from + 1] & 255) << 8 | b[from + 2] & 255;
        for (int i = from + 3; i < to; i++) {
            four = four << 8 | b[i] & 255;
            if (!ends[slot(four)]) continue;
            for (byte[] text : texts) {
                int at = i + 1 - text.length;
                if (at >= from && java.util.Arrays.equals(b, at, i + 1, text, 0, text.length)) return true;
            }
        }
        return false;
    }

    private boolean owner(byte[] b, int from, int to) {
        for (int i = hash(b, from, to) & owners.length - 1; owners[i] != null; i = i + 1 & owners.length - 1) {
            if (java.util.Arrays.equals(b, from, to, owners[i], 0, owners[i].length)) return true;
        }
        return false;
    }

    private boolean keepsClass(byte[] b) {
        try {
            if (b.length < 10 || u2(b, 0) != 0xcafe || u2(b, 2) != 0xbabe) return true;
            int count = u2(b, 8);
            int[] at = new int[count];
            int p = 10;
            boolean fields = false;
            for (int i = 1; i < count; i++) {
                at[i] = p;
                switch (b[p]) {
                    case 1 -> { // Utf8
                        int length = u2(b, p + 1);
                        if (p + 3 + length > b.length || names(b, p + 3, p + 3 + length)) return true;
                        p += 3 + length;
                    }
                    case 5, 6 -> { // Long, Double: two entries
                        p += 9;
                        i++;
                    }
                    case 9 -> { // Fieldref
                        fields = true;
                        p += 5;
                    }
                    case 3, 4, 10, 11, 12, 17, 18 -> p += 5;
                    case 7, 8, 16, 19, 20 -> p += 3;
                    case 15 -> p += 4;
                    default -> { return true; }
                }
            }
            if (!fields) return false;
            for (int i = 1; i < count; i++) {
                if (at[i] == 0 || b[at[i]] != 9) continue;
                int name = at[u2(b, at[u2(b, at[i] + 1)] + 1)];
                if (b[name] == 1 && owner(b, name + 3, name + 3 + u2(b, name + 1)) && writes(b, p, i)) return true;
            }
            return false;
        } catch (IndexOutOfBoundsException malformed) {
            return true;
        }
    }

    /** Whether the bytes of a {@code putstatic} of field reference {@code index} occur from {@code from} on. */
    private static boolean writes(byte[] b, int from, int index) {
        byte op = (byte) PUTSTATIC, high = (byte) (index >> 8), low = (byte) index;
        for (int i = from; i + 2 < b.length; i++) if (b[i] == op && b[i + 1] == high && b[i + 2] == low) return true;
        return false;
    }

    private static int u2(byte[] b, int at) {
        return (b[at] & 255) << 8 | b[at + 1] & 255;
    }
}
