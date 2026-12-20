package demo;

import java.time.format.DateTimeFormatter;
import java.util.Locale;

/**
 * Every call a runtime answers for {@code DateTimeFormatter.ofPattern}: the printer text and the
 * exception of a pattern, the locale calls, identity. One row per line, see README.md.
 *
 * <p>The rows are produced section by section ({@link #section}) so that a runtime that copies a
 * builder on every append does not pay for the whole capture at once; {@link #rows()} is all of
 * them in order, and {@code main} prints that.
 */
public final class Probe {
    /** Every ASCII letter but the pad letter {@code p} (a runtime counts it). */
    private static final String LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnoqrstuvwxyz";

    private static final Locale[] LOCALES = {
        Locale.ROOT, Locale.US, Locale.UK, Locale.GERMANY, Locale.FRANCE, Locale.ITALY, Locale.JAPAN,
    };
    private static final String[] LOCALE_NAMES = {"ROOT", "US", "UK", "GERMANY", "FRANCE", "ITALY", "JAPAN"};

    /** Patterns of every shape in printable ASCII: literals, quotes, sections, reserved characters. */
    private static final String[] CURATED = {
        "yyyyMMdd-HHmmss", "yyyy-MM-dd_HH-mm-ss", "yyyy-MM-dd HH:mm:ss", "yyyy-MM-dd'T'HH:mm:ss.SSS",
        "yyyy-MM-dd'T'HH:mm:ss.SSSXXX", "yyyy-MM-dd'T'HH:mm:ssXXX'['VV']'", "yyyyMMddHHmmssSSS", "yyyyMMdd'T'HHmmss'Z'",
        "dd.MM.yyyy", "yyyy MM/dd", "HH:mm/ss", "yyyy.MM.dd G 'at' HH:mm:ss z", "EEE, d MMM yyyy HH:mm:ss Z",
        "EEEE, MMMM d, yyyy", "EEE, MMM d", "MMM d, yyyy", "d MMMM uuuu", "uuuu-MM-dd", "yyyy-DDD", "YYYY-'W'ww-e",
        "QQQ yyyy", "QQQQ", "yyyy 'Q'Q", "HH:mm", "HH:mm:ss", "HH:mm:ss.SSS", "hh:mm a", "h:mm a", "K:mm a", "k:mm",
        "HHmmss", "mm:ss", "ss", "SSS", "SSSSSSSSS", "n", "N", "A", "yy", "y", "yyy", "yyyy", "yyyyy", "u", "uu", "uuuu",
        "MMMM", "MMM", "MM", "M", "LLLL", "LLL", "LL", "L", "dd", "d", "D", "DDD", "E", "EEEE", "EEEEE", "e", "ee", "eee",
        "c", "ccc", "F", "w", "W", "G", "GGGG", "GGGGG", "a", "B", "BBBB", "z", "zzzz", "v", "vvvv", "V", "VV", "O", "OOOO",
        "X", "XX", "XXX", "x", "xx", "xxx", "Z", "ZZZZ", "ZZZZZ", "g", "gg",
        "", " ", "-", "--", ", ", "yyyy-MM-dd'", "'", "''", "'''", "''''", "'ab'", "'a'", "'a''b'", "'[y]'",
        "'T'", "'''T'''", "yyyy''MM", "yyyy'' 'MM", "['T'", "[", "]", "[]", "[[]]", "[[y]]", "[y]", "[y][M]", "y[ M]",
        "[yyyy-MM-dd[ HH:mm]]", "[yyyy-MM-dd'T'HH:mm:ss[.SSS]]", "yyyy[-MM[-dd]]", "[[y]", "[y]]", "{", "}", "#",
        "yyyy #", "{yyyy}", "'{'yyyy'}'", "' #'", "b", "j", "J", "ddd", "HHH", "hhh", "kkk", "KKK", "mmm", "sss", "MMMMMM",
        "MMMMMMM", "EEEEEE", "GGGGGG", "aa", "QQQQQQ", "FF", "WW", "ww", "www", "VVV", "V ", "OO", "OOO", "XXXXXX", "ZZZZZZ",
        "SSSSSSSSSS", "DDDD", "yyyy MM dd", "yyyy_MM_dd", "yyyy:MM:dd", "yyyy;MM", "yyyy+MM", "yyyy*MM",
        "yyyy(MM)", "yyyy<MM>", "yyyy=MM", "yyyy?MM", "yyyy!MM", "yyyy@MM", "yyyy$MM", "yyyy%MM", "yyyy^MM", "yyyy&MM",
        "yyyy~MM", "yyyy`MM", "yyyy|MM", "yyyy\"MM", "yyyy,MM", "yyyy.MM",
    };

    /** Patterns with characters a row spells as {@code \}{@code uXXXX}: non-ASCII, control, backslash. */
    private static final String[] ODD = {
        "é", "日本語", "yyyy\\MM", "yyyy\tMM", "yyyy\nMM", "yyyy MM", "yyyy\u0000MM",
        "￿yyyy", "éè", "yyyy　MM", "'é'", "yyyy'日'MM", "[é]", "ééé",
    };

    /** Pieces the two-piece enumeration is built from. */
    private static final String[] PIECES = {
        "y", "yy", "yyyy", "M", "MMM", "dd", "E", "a", "HH", "SSS", "Y", "Z", "V", "z", "G", "e", "j", " ", "-", ".", "'",
        "''", "'T'", "'ab'", "'a", "[", "]", "{", "}", " #", "DDD", "u", "n", "xx", "w", "X",
    };
    /** Pieces the three-piece enumeration is built from. */
    private static final String[] TRIPLE_PIECES = {
        "y", "MM", "dd", "H", "S", "Y", "z", " ", "-", "'", "'T'", "'a", "[", "]", "{", " #", "Z",
    };

    /** A pattern's row text when its characters are printable ASCII. */
    private static String build(String pattern, Locale locale) {
        try {
            return "OK " + DateTimeFormatter.ofPattern(pattern, locale).toString();
        } catch (RuntimeException e) {
            return "EXC " + e.getClass().getName() + ": " + e.getMessage();
        }
    }

    /** The same for {@code ofPattern(pattern)}: the printer text does not name a locale. */
    private static String buildDefault(String pattern) {
        try {
            return "OK " + DateTimeFormatter.ofPattern(pattern).toString();
        } catch (RuntimeException e) {
            return "EXC " + e.getClass().getName() + ": " + e.getMessage();
        }
    }

    private static String describe(String pattern, Locale locale) {
        try {
            DateTimeFormatter f = DateTimeFormatter.ofPattern(pattern, locale);
            return "OK " + f.toString() + " locale=" + (f.getLocale() == locale) + "/" + f.getLocale().equals(locale)
                + " zone=" + f.getZone() + " chrono=" + f.getChronology() + " fields=" + f.getResolverFields()
                + " same=" + (f.withLocale(locale) == f);
        } catch (RuntimeException e) {
            return "EXC " + e.getClass().getName() + ": " + e.getMessage();
        }
    }

    /** {@code text} with every character outside printable ASCII (and the backslash) as {@code \}{@code uXXXX}. */
    private static String esc(String text) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c >= 32 && c <= 126 && c != '\\') {
                out.append(c);
            } else {
                out.append("\\u").append(Integer.toHexString(c | 0x10000).substring(1));
            }
        }
        return out.toString();
    }

    private static String buildOdd(String pattern, Locale locale) {
        try {
            return "OK " + esc(DateTimeFormatter.ofPattern(pattern, locale).toString());
        } catch (RuntimeException e) {
            return "EXC " + e.getClass().getName() + ": " + esc(String.valueOf(e.getMessage()));
        }
    }

    private static String buildOddDefault(String pattern) {
        try {
            return "OK " + esc(DateTimeFormatter.ofPattern(pattern).toString());
        } catch (RuntimeException e) {
            return "EXC " + e.getClass().getName() + ": " + esc(String.valueOf(e.getMessage()));
        }
    }

    // Sections, in order: one per letter (its 25 runs); the other locales' agreement with ROOT,
    // three blocks of letters per locale; the curated patterns in every locale and without one, in
    // blocks; the odd patterns; the misc rows; two pieces (one section per first piece); three
    // pieces (one section per first two).
    private static final int LETTER_SECTIONS = 51;
    private static final int X_SECTIONS = 6 * 3;
    private static final int P_BLOCK = 24;

    private static int pBlocks() {
        return (CURATED.length + P_BLOCK - 1) / P_BLOCK;
    }

    /** The number of sections {@link #section} answers. */
    public static int sections() {
        return LETTER_SECTIONS + X_SECTIONS + 7 * pBlocks() + pBlocks() + 1 + 1 + PIECES.length
            + TRIPLE_PIECES.length * TRIPLE_PIECES.length;
    }

    /** All rows, section by section. */
    public static String rows() {
        StringBuilder out = new StringBuilder();
        for (int s = 0; s < sections(); s++) {
            out.append(section(s));
        }
        return out.toString();
    }

    /** One part of the rows: the same text whichever way the sections are asked for. */
    public static String section(int s) {
        StringBuilder out = new StringBuilder();
        if (s < LETTER_SECTIONS) {
            // One letter repeated 1..25 times: the printer or the message.
            String letter = LETTERS.substring(s, s + 1);
            String run = "";
            for (int n = 1; n <= 25; n++) {
                run = run + letter;
                out.append("L|").append(letter).append("|").append(n).append("|")
                    .append(build(run, Locale.ROOT)).append("\n");
            }
            return out.toString();
        }
        s -= LETTER_SECTIONS;
        if (s < X_SECTIONS) {
            // The same runs in another locale: how many of 1..25 read as in ROOT, for 17 letters.
            int l = s / 3 + 1;
            int block = s % 3;
            for (int i = block * 17; i < LETTERS.length() && i < block * 17 + 17; i++) {
                String letter = LETTERS.substring(i, i + 1);
                String run = "";
                int same = 0;
                for (int n = 1; n <= 25; n++) {
                    run = run + letter;
                    if (build(run, LOCALES[l]).equals(build(run, Locale.ROOT))) {
                        same++;
                    }
                }
                out.append("X|").append(LOCALE_NAMES[l]).append("|").append(letter).append("|").append(same).append("\n");
            }
            return out.toString();
        }
        s -= X_SECTIONS;
        if (s < 7 * pBlocks()) {
            // Real and odd patterns in every locale: the printer, the locale calls.
            int l = s / pBlocks();
            int block = s % pBlocks();
            for (int i = block * P_BLOCK; i < CURATED.length && i < block * P_BLOCK + P_BLOCK; i++) {
                out.append("P|").append(LOCALE_NAMES[l]).append("|").append(CURATED[i]).append("|")
                    .append(describe(CURATED[i], LOCALES[l])).append("\n");
            }
            return out.toString();
        }
        s -= 7 * pBlocks();
        if (s < pBlocks()) {
            // ofPattern(String): the printer and the exceptions do not depend on the host's locale.
            for (int i = s * P_BLOCK; i < CURATED.length && i < s * P_BLOCK + P_BLOCK; i++) {
                out.append("D|").append(CURATED[i]).append("|").append(buildDefault(CURATED[i])).append("\n");
            }
            return out.toString();
        }
        s -= pBlocks();
        if (s == 0) {
            // Characters a row spells as escapes: in a locale, and without one.
            for (int i = 0; i < ODD.length; i++) {
                out.append("O|").append(esc(ODD[i])).append("|").append(buildOdd(ODD[i], Locale.ROOT)).append("|")
                    .append(buildOdd(ODD[i], Locale.JAPAN)).append("|").append(buildOddDefault(ODD[i])).append("\n");
            }
            return out.toString();
        }
        s -= 1;
        if (s == 0) {
            misc(out);
            return out.toString();
        }
        s -= 1;
        if (s < PIECES.length) {
            // Two pieces in every order.
            for (int j = 0; j < PIECES.length; j++) {
                String pattern = PIECES[s] + PIECES[j];
                out.append("F|").append(pattern).append("|").append(build(pattern, Locale.ROOT)).append("\n");
            }
            return out.toString();
        }
        s -= PIECES.length;
        // Three pieces in every order.
        int i = s / TRIPLE_PIECES.length;
        int j = s % TRIPLE_PIECES.length;
        for (int k = 0; k < TRIPLE_PIECES.length; k++) {
            String pattern = TRIPLE_PIECES[i] + TRIPLE_PIECES[j] + TRIPLE_PIECES[k];
            out.append("T|").append(pattern).append("|").append(build(pattern, Locale.ROOT)).append("\n");
        }
        return out.toString();
    }

    private static void misc(StringBuilder out) {
        // null arguments: the pattern is checked first, then the pattern's text, then the locale.
        out.append("N|nullPattern|").append(nullPattern(Locale.US)).append("\n");
        out.append("N|nullPatternNullLocale|").append(nullPattern(null)).append("\n");
        out.append("N|nullLocale|").append(nullLocale("yyyy")).append("\n");
        out.append("N|nullLocaleBadPattern|").append(nullLocale("ddd")).append("\n");
        out.append("N|nullLocaleBadQuote|").append(nullLocale("'")).append("\n");
        out.append("N|nullLocaleBadBracket|").append(nullLocale("]")).append("\n");
        out.append("N|nullLocaleEmpty|").append(nullLocale("")).append("\n");
        out.append("N|nullDefaultPattern|").append(nullDefault()).append("\n");
        // Identity: one object per construction, the locale given comes back as the object it was.
        Locale pt = Locale.of("pt", "BR");
        Locale ptSame = Locale.of("pt", "BR");
        Locale de = Locale.GERMAN;
        DateTimeFormatter a = DateTimeFormatter.ofPattern("yyyy", pt);
        DateTimeFormatter b = DateTimeFormatter.ofPattern("yyyy", pt);
        DateTimeFormatter c = DateTimeFormatter.ofPattern("yyyy", Locale.US);
        DateTimeFormatter d = DateTimeFormatter.ofPattern("yyyy");
        out.append("M|getLocaleIdentity|").append(a.getLocale() == pt).append(" ").append(c.getLocale() == Locale.US)
            .append(" ").append(a.getLocale().equals(ptSame)).append("\n");
        out.append("M|localeText|").append(a.getLocale()).append(" ").append(c.getLocale()).append(" ")
            .append(DateTimeFormatter.ofPattern("y", Locale.ROOT).getLocale().toString().isEmpty()).append(" ")
            .append(DateTimeFormatter.ofPattern("y", de).getLocale()).append(" ")
            .append(DateTimeFormatter.ofPattern("y", Locale.CANADA_FRENCH).getLocale()).append("\n");
        out.append("M|equals|").append(a.equals(a)).append(" ").append(a.equals(b)).append(" ").append(a.equals(c)).append(" ")
            .append(a.equals(null)).append(" ").append(a.equals("yyyy")).append(" ").append(a == a).append(" ")
            .append(a == b).append(" ").append(d.equals(d)).append(" ").append(d.equals(DateTimeFormatter.ofPattern("yyyy"))).append("\n");
        DateTimeFormatter w1 = a.withLocale(pt);
        DateTimeFormatter w2 = a.withLocale(ptSame);
        DateTimeFormatter w3 = a.withLocale(Locale.US);
        DateTimeFormatter w4 = w3.withLocale(Locale.US);
        DateTimeFormatter w5 = c.withLocale(Locale.ROOT);
        out.append("M|withLocale|").append(w1 == a).append(" ").append(w2 == a).append(" ").append(w3 == a).append(" ")
            .append(w3.getLocale() == Locale.US).append(" ").append(w4 == w3).append(" ").append(w5 == c).append(" ")
            .append(w5.getLocale().toString().isEmpty()).append(" ").append(w3).append(" ").append(w5).append(" ")
            .append(w3.equals(w3)).append(" ").append(w3.equals(c)).append(" ").append(w5.withLocale(Locale.ROOT) == w5)
            .append("\n");
        try {
            a.withLocale(null);
            out.append("M|withLocaleNull|returned\n");
        } catch (RuntimeException e) {
            out.append("M|withLocaleNull|").append(e.getClass().getName()).append(": ").append(e.getMessage()).append("\n");
        }
        out.append("M|toStringConcat|").append("[" + a + "]").append(" ").append(String.valueOf(d)).append(" ")
            .append(a.toString().equals(c.toString())).append(" ").append(a.toString().length()).append("\n");
        out.append("M|zone|").append(d.getZone() == null).append(" ").append(d.getChronology() == null).append(" ")
            .append(d.getResolverFields() == null).append(" ").append(a.getZone()).append(" ").append(c.getChronology())
            .append(" ").append(c.getResolverFields()).append("\n");
        // instanceof and getClass.
        Object o = a;
        out.append("M|class|").append(o instanceof DateTimeFormatter).append(" ").append(o.getClass().getName()).append("\n");
    }

    private static String nullPattern(Locale locale) {
        try {
            DateTimeFormatter.ofPattern(null, locale);
            return "returned";
        } catch (RuntimeException e) {
            return e.getClass().getName() + ": " + e.getMessage();
        }
    }

    private static String nullLocale(String pattern) {
        try {
            DateTimeFormatter.ofPattern(pattern, null);
            return "returned";
        } catch (RuntimeException e) {
            return e.getClass().getName() + ": " + e.getMessage();
        }
    }

    private static String nullDefault() {
        try {
            DateTimeFormatter.ofPattern(null);
            return "returned";
        } catch (RuntimeException e) {
            return e.getClass().getName() + ": " + e.getMessage();
        }
    }

    public static void main(String[] args) {
        System.out.print(rows());
    }
}
