package demo;

import java.math.RoundingMode;
import java.text.NumberFormat;
import java.text.ParseException;
import java.util.Locale;

/**
 * Java 25's {@code NumberFormat.getInstance/getNumberInstance/getIntegerInstance/
 * getPercentInstance(Locale)}: what {@code format(long)}, {@code format(double)},
 * {@code format(Object)} and {@code parse(String)} answer for the root, US, UK, German, French,
 * Italian and Japanese locales, across the digit, grouping and rounding setters. One
 * {@code label=value} row each, non-ASCII characters as {@code \\uXXXX}. Inputs the runtime counts
 * instead of answering are not in rows(); see fixture_number_format_locale.rs. The rows of section 7, printed
 * after rows(), are the calls a runtime counts or answers with Java's own row.
 */
public class Probe {
    static final Locale[] LOCALES = {
        Locale.ROOT, Locale.US, Locale.UK, Locale.GERMANY, Locale.FRANCE, Locale.ITALY, Locale.JAPAN,
        Locale.ENGLISH, Locale.GERMAN, Locale.FRENCH, Locale.ITALIAN, Locale.JAPANESE
    };
    static final String[] LOCALE_NAMES = {
        "root", "us", "uk", "de", "fr", "it", "jp", "en", "german", "french", "italian", "japanese"
    };

    static String esc(String s) {
        StringBuilder b = new StringBuilder();
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '\\') {
                b.append("\\\\");
            } else if (c < 32 || c > 126) {
                String h = Integer.toHexString(c);
                b.append("\\u");
                for (int k = h.length(); k < 4; k++) b.append('0');
                b.append(h);
            } else {
                b.append(c);
            }
        }
        return b.toString();
    }

    static String exc(Throwable e) {
        return "EXC " + e.getClass().getName() + ": " + e.getMessage();
    }

    static NumberFormat make(int kind, Locale locale) {
        switch (kind) {
            case 0: return NumberFormat.getInstance(locale);
            case 1: return NumberFormat.getNumberInstance(locale);
            case 2: return NumberFormat.getIntegerInstance(locale);
            default: return NumberFormat.getPercentInstance(locale);
        }
    }

    static RoundingMode mode(String name) {
        switch (name) {
            case "UP": return RoundingMode.UP;
            case "DOWN": return RoundingMode.DOWN;
            case "CEILING": return RoundingMode.CEILING;
            case "FLOOR": return RoundingMode.FLOOR;
            case "HALF_UP": return RoundingMode.HALF_UP;
            case "HALF_DOWN": return RoundingMode.HALF_DOWN;
            case "HALF_EVEN": return RoundingMode.HALF_EVEN;
            default: return RoundingMode.UNNECESSARY;
        }
    }

    /** One setter per text: M/m max/min fraction digits, I/i max/min integer digits, G grouping, P parse-integer-only, R rounding mode. */
    static void apply(NumberFormat f, String[] ops) {
        for (String op : ops) {
            String arg = op.substring(1);
            switch (op.charAt(0)) {
                case 'M': f.setMaximumFractionDigits(Integer.parseInt(arg)); break;
                case 'm': f.setMinimumFractionDigits(Integer.parseInt(arg)); break;
                case 'I': f.setMaximumIntegerDigits(Integer.parseInt(arg)); break;
                case 'i': f.setMinimumIntegerDigits(Integer.parseInt(arg)); break;
                case 'G': f.setGroupingUsed(arg.equals("1")); break;
                case 'P': f.setParseIntegerOnly(arg.equals("1")); break;
                default: f.setRoundingMode(mode(arg)); break;
            }
        }
    }

    static void line(StringBuilder out, String label, String value) {
        out.append(label).append('=').append(esc(value)).append('\n');
    }

    static String fmt(NumberFormat f, double v) {
        try {
            return f.format(v);
        } catch (RuntimeException e) {
            return exc(e);
        }
    }

    static String fmt(NumberFormat f, long v) {
        try {
            return f.format(v);
        } catch (RuntimeException e) {
            return exc(e);
        }
    }

    static String fmtObject(NumberFormat f, Object o) {
        try {
            return f.format(o);
        } catch (RuntimeException e) {
            return exc(e);
        }
    }

    static String parse(NumberFormat f, String s) {
        try {
            Number n = f.parse(s);
            if (n instanceof Long) return "Long:" + n;
            return "Double:" + Long.toHexString(Double.doubleToLongBits(n.doubleValue()));
        } catch (ParseException e) {
            return exc(e);
        }
    }

    // Section 1: every factory x locale x value, default settings.
    static final double[] BASIC_D = {
        1234567.891, -1234567.891, 0.1234, 0.0, -0.0, 0.5, 1.5, 2.5, 1e13, Double.NaN,
        Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, 0.0015, 100.0
    };
    static final long[] BASIC_L = {0L, -1L, 999L, 1000L, 1234567L, -1234567L, Long.MAX_VALUE, Long.MIN_VALUE};

    static void factories(StringBuilder out) {
        for (int l = 0; l < 7; l++) {
            for (int k = 0; k < 4; k++) {
                NumberFormat f = make(k, LOCALES[l]);
                String prefix = "k" + k + "_" + LOCALE_NAMES[l] + "_";
                for (int i = 0; i < BASIC_D.length; i++) line(out, prefix + "d" + i, fmt(f, BASIC_D[i]));
                for (int i = 0; i < BASIC_L.length; i++) line(out, prefix + "l" + i, fmt(f, BASIC_L[i]));
            }
        }
        for (int l = 7; l < 12; l++) {
            for (int k = 0; k < 4; k += 3) {
                NumberFormat f = make(k, LOCALES[l]);
                String prefix = "k" + k + "_" + LOCALE_NAMES[l] + "_";
                for (int i = 0; i < 6; i++) line(out, prefix + "d" + i, fmt(f, BASIC_D[i]));
                line(out, prefix + "l4", fmt(f, 1234567L));
            }
        }
    }

    // Section 2: the setters, in the order given.
    static final String[][] CONFIGS = {
        {"M0"}, {"M1"}, {"M2"}, {"M5"}, {"M10"}, {"M-1"}, {"M100"}, {"m1"}, {"m2"}, {"m5"}, {"m-1"},
        {"m3", "M1"}, {"M1", "m3"}, {"G0"}, {"G0", "m2"}, {"i0"}, {"i3"}, {"i5"}, {"i-1"}, {"I1"}, {"I2"},
        {"I0"}, {"M0", "RM"}, {"M0", "RUP"}, {"M0", "RDOWN"}, {"M0", "RCEILING"}, {"M0", "RFLOOR"},
        {"M0", "RHALF_UP"}, {"M0", "RHALF_DOWN"}, {"M0", "RHALF_EVEN"}, {"M0", "RUNNECESSARY"},
        {"M2", "RUP"}, {"M2", "RDOWN"}, {"M2", "RCEILING"}, {"M2", "RFLOOR"}, {"M2", "RHALF_UP"},
        {"M2", "RHALF_DOWN"}, {"M2", "RHALF_EVEN"}, {"M2", "RUNNECESSARY"}, {"M3", "RUP", "i0", "I2"},
        {"M1", "G0", "i4"}
    };
    static final double[] SETTING_D = {
        1234567.891, 1.005, 1.015, 1.135, 2.5, 3.5, -1.5, 0.0001, 0.0009, 0.125, 12345.6789, -0.0, 999.9995
    };

    static void settings(StringBuilder out) {
        int[] kinds = {0, 0, 2, 3};
        int[] locales = {1, 3, 1, 1};
        for (int c = 0; c < CONFIGS.length; c++) {
            String[] ops = CONFIGS[c];
            for (int j = 0; j < kinds.length; j++) {
                String prefix = "cfg" + c + "_k" + kinds[j] + "_" + LOCALE_NAMES[locales[j]] + "_";
                NumberFormat f = make(kinds[j], LOCALES[locales[j]]);
                if (ops[ops.length - 1].equals("RM")) {
                    apply(f, new String[] {ops[0]});
                } else {
                    apply(f, ops);
                }
                for (int i = 0; i < SETTING_D.length; i++) line(out, prefix + "d" + i, fmt(f, SETTING_D[i]));
                line(out, prefix + "l", fmt(f, 1234567L));
            }
        }
    }

    // Section 2b: counts past what DecimalFormat formats with (340 fraction digits, 309 integer digits):
    // the getters keep them, the text does not.
    static final String[][] BIG_CONFIGS = {
        {"M340"}, {"M341"}, {"M1000"}, {"M2147483647"}, {"m340"}, {"m341"}, {"m2147483647"}, {"I309"}, {"I310"},
        {"I2147483647"}, {"i309"}, {"i310"}, {"i400"}, {"i2147483647"}, {"M2147483647", "m5"}, {"m400", "M10"},
        {"M5", "m400"}, {"M2147483647", "RHALF_EVEN"}, {"M2147483647", "G0"}
    };
    // A double below 2^-23 is not here: a runtime counts it once the format keeps its shortest digits (section 7).
    static final double[] BIG_D = {1234.5678, 0.1, 1.0e-6, -2.5, 1.0e13};

    static void big(StringBuilder out) {
        int[] kinds = {0, 2, 3};
        int[] locales = {1, 3, 4};
        for (int c = 0; c < BIG_CONFIGS.length; c++) {
            for (int j = 0; j < kinds.length; j++) {
                String prefix = "big" + c + "_k" + kinds[j] + "_" + LOCALE_NAMES[locales[j]] + "_";
                NumberFormat f = make(kinds[j], LOCALES[locales[j]]);
                apply(f, BIG_CONFIGS[c]);
                line(out, prefix + "get", f.getMaximumFractionDigits() + "," + f.getMinimumFractionDigits() + ","
                    + f.getMaximumIntegerDigits() + "," + f.getMinimumIntegerDigits());
                for (int i = 0; i < BIG_D.length; i++) line(out, prefix + "d" + i, fmt(f, BIG_D[i]));
                line(out, prefix + "l", fmt(f, 12345L));
            }
        }
    }

    // Section 3: parse.
    static final String[] PARSE_INPUTS = {
        "1234567", "1,234,567", "1,234,567.891", "-1,234,567.891", "+1234", " 1234", "1234 ", "1234abc", "",
        "abc", "-", ".5", "5.", "1..2", "1,23,4", "0.0015", "9223372036854775807", "9223372036854775808",
        "-9223372036854775808", "-9223372036854775809", "99999999999999999999999999", "12345678901234567890.5",
        "1.5e3", "1.234.567,891", "1.234.567", "1234567,891", "-1.234,5", "1,234,567.891", "12%", "12.5%", "0%",
        "-12%", "1,234%", "12 %", "12 %", "12,5 %", "1 234 567,891", "NaN", "∞",
        "-∞", "∞%", "∞ %", "Infinity", "-Infinity", "0001234.500", "0001234,500",
        "12,34,567", "100000000000.0", "$1234", "(1234)", "1 234", "1234,", ",1234", "-0", "-0.0", "-0%",
        "9223372036854775800", "-0,0", "000", "0.000", "00.1", "1,5", "1,.5", "5,5.5", "x1", "NaNx", "N",
        "--1", "-+1", "- 1", "1-", "%", "%5"
    };

    /**
     * The integer instance reads only integers; where its first decimal separator stands first or after a
     * non-digit, the runtime counts the call instead of answering, so the probe leaves those inputs out.
     */
    static boolean integerOnlyUnread(String s, char decimal) {
        int at = s.indexOf(decimal);
        return at == 0 || (at > 0 && (s.charAt(at - 1) < '0' || s.charAt(at - 1) > '9'));
    }

    static void parsing(StringBuilder out) {
        int[] kinds = {0, 2, 3, 0, 0, 3, 3, 2};
        int[] locales = {1, 1, 1, 3, 4, 3, 4, 5};
        for (int j = 0; j < kinds.length; j++) {
            NumberFormat f = make(kinds[j], LOCALES[locales[j]]);
            for (int i = 0; i < PARSE_INPUTS.length; i++) {
                if (kinds[j] == 2 && integerOnlyUnread(PARSE_INPUTS[i], locales[j] == 5 ? ',' : '.')) continue;
                String label = "parse_k" + kinds[j] + "_" + LOCALE_NAMES[locales[j]] + "_" + i;
                line(out, label, parse(f, PARSE_INPUTS[i]));
            }
        }
        NumberFormat f = make(0, Locale.US);
        f.setParseIntegerOnly(true);
        String[] integerOnly = {"1,234.9", "1234", "5.5", "5.", "12abc", "-5.5", "1.2.3", "5,5.5"};
        for (int i = 0; i < integerOnly.length; i++) line(out, "pintonly_" + i, parse(f, integerOnly[i]));
        NumberFormat g = make(0, Locale.US);
        g.setGroupingUsed(false);
        String[] ungrouped = {"1,234", "12,3", ",5", "1234,5", "1.5,5"};
        for (int i = 0; i < ungrouped.length; i++) line(out, "nogroup_" + i, parse(g, ungrouped[i]));
    }

    // Section 4: format(Object) and what it throws.
    static void objects(StringBuilder out) {
        Object[] values = {
            Integer.valueOf(1234567), Long.valueOf(1234567L), Double.valueOf(1234567.891), Float.valueOf(1.5f),
            Float.valueOf(1234567.891f), Short.valueOf((short) 12345), Byte.valueOf((byte) 100),
            Double.valueOf(-0.0), Float.valueOf(Float.NaN), Float.valueOf(Float.POSITIVE_INFINITY),
            Integer.valueOf(-2147483648), Double.valueOf(0.1234), "1234", null, Boolean.TRUE, Character.valueOf('x')
        };
        int[] kinds = {0, 3, 2};
        int[] locales = {1, 3, 4};
        for (int j = 0; j < kinds.length; j++) {
            NumberFormat f = make(kinds[j], LOCALES[locales[j]]);
            for (int i = 0; i < values.length; i++) {
                line(out, "obj_k" + kinds[j] + "_" + LOCALE_NAMES[locales[j]] + "_" + i, fmtObject(f, values[i]));
            }
        }
    }

    // Section 5: the object itself.
    static void identity(StringBuilder out) {
        for (int k = 0; k < 4; k++) {
            for (int l = 1; l < 6; l += 2) {
                NumberFormat f = make(k, LOCALES[l]);
                String p = "id_k" + k + "_" + LOCALE_NAMES[l] + "_";
                line(out, p + "class", f.getClass().getName());
                line(out, p + "maxfrac", "" + f.getMaximumFractionDigits());
                line(out, p + "minfrac", "" + f.getMinimumFractionDigits());
                line(out, p + "maxint", "" + f.getMaximumIntegerDigits());
                line(out, p + "minint", "" + f.getMinimumIntegerDigits());
                line(out, p + "grouping", "" + f.isGroupingUsed());
                line(out, p + "pint", "" + f.isParseIntegerOnly());
                line(out, p + "rounding", "" + f.getRoundingMode());
                line(out, p + "instanceof", "" + (f instanceof java.text.DecimalFormat) + (f instanceof java.text.Format)
                    + (f instanceof Cloneable) + (f instanceof Comparable));
            }
        }
        NumberFormat a = NumberFormat.getInstance(Locale.US);
        NumberFormat b = NumberFormat.getInstance(Locale.US);
        line(out, "id_same", "" + (a == a) + (a == b) + a.equals(a) + a.equals(null) + a.equals("x"));
        a.setMaximumFractionDigits(1);
        line(out, "id_separate_settings", a.format(1.25) + "|" + b.format(1.25));
        NumberFormat c = NumberFormat.getInstance(new Locale("de", "DE"));
        line(out, "id_new_locale", c.format(1234.5));
        NumberFormat d = NumberFormat.getPercentInstance(Locale.of("fr", "FR"));
        line(out, "id_locale_of", d.format(0.5));
        NumberFormat e = NumberFormat.getInstance(Locale.forLanguageTag("it-IT"));
        line(out, "id_for_language_tag", e.format(1234.5));
        NumberFormat g = NumberFormat.getInstance(Locale.US);
        g.setMaximumFractionDigits(2);
        g.setMinimumFractionDigits(2);
        g.setGroupingUsed(false);
        g.setRoundingMode(RoundingMode.DOWN);
        line(out, "id_after_setters", g.getMaximumFractionDigits() + "," + g.getMinimumFractionDigits() + ","
            + g.isGroupingUsed() + "," + g.getRoundingMode() + "," + g.format(1234.5678));
    }

    // Section 6: a table of doubles under a few settings.
    static final double[] SWEEP = {
        0x0.0p+0,
        0x1.0000000000000p-1,
        0x1.8000000000000p+0,
        0x1.4000000000000p+1,
        0x1.c000000000000p+1,
        0x1.999999999999ap-5,
        0x1.47ae147ae147bp-8,
        0x1.0624dd2f1a9fcp-11,
        0x1.a36e2eb1c432dp-15,
        0x1.0147ae147ae14p+0,
        0x1.03d70a3d70a3dp+0,
        0x1.0666666666666p+0,
        0x1.228f5c28f5c29p+0,
        0x1.251eb851eb852p+0,
        0x1.5666666666666p+1,
        0x1.0000000000000p-3,
        0x1.8000000000000p-2,
        0x1.0a66666666666p+3,
        0x1.3333333333334p-2,
        0x1.2d687e4189375p+20,
        0x1.f3ffef9db22d1p+9,
        0x1.893095ca01407p-10,
        0x1.8ae147ae147aep+3,
        0x1.9000000000000p+6,
        0x1.4f8b588e368f1p-17,
        0x1.312d000000000p+23,
        0x1.a36e2eb1c432cp-14,
        0x1.d6f34547e6b75p+26,
        0x1.1666666666666p+2,
        0x1.23d70a3d70a3dp-2,
        0x0.0000000000001p-1022,
        0x1.0000000000000p-1022,
        0x1.2309ce5400000p+43,
        0x1.cbe991a14587ep+36,
        0x1.a4d3ef0000000p+28,
        0x1.9c0462843c61cp-7,
        0x1.786f3c41acdebp-24,
        0x1.589694868d73ep-14,
        0x1.fbd0000000000p+17,
        0x1.3180d72e974acp+12,
        0x1.a305532617c1cp-5,
        0x1.7ebc408d8ec96p-1,
        0x1.168136a0fbce1p+18,
        0x1.514b28b022722p+6,
        0x1.71044f1a1986cp-5,
        0x1.25b3c32de799dp+9,
        0x1.7c00000000000p+6,
        0x1.cf7ead82f924ep-9,
        0x1.a8f5c28f5c28fp-2,
        0x1.63d70a3d70a3dp-1,
        0x1.6a7ef9db22d0ep-4,
        0x1.9d20000000000p+9,
        0x1.27f7ced916873p+2,
        0x1.51a8f5c28f5c3p+5,
        0x1.82d3000000000p+15,
        0x1.79f999999999ap+9,
        0x1.ce9ccb7d41744p-3,
        0x1.5182a9930be0ep-8,
        0x1.d8dbc00000000p+16,
        0x1.52b1000000000p+10,
        0x1.4be4200000000p+17,
        0x1.55ffa00000000p+13,
        0x1.d8ed200000000p+16,
        0x1.c419000000000p+5,
        0x1.eb93c00000000p+8,
        0x1.1fe7800000000p+15
    };
    static final String[][] SWEEP_CONFIGS = {
        {}, {"M0"}, {"M2"}, {"m2"}, {"M1", "RHALF_UP"}, {"M2", "RDOWN"}, {"M0", "RCEILING"}, {"M3", "RFLOOR"},
        {"G0"}, {"M2", "RHALF_DOWN"}, {"M4", "RUP"}, {"M1", "RUNNECESSARY"}
    };

    static void sweep(StringBuilder out) {
        for (int c = 0; c < SWEEP_CONFIGS.length; c++) {
            NumberFormat f = NumberFormat.getInstance(Locale.US);
            apply(f, SWEEP_CONFIGS[c]);
            NumberFormat p = NumberFormat.getPercentInstance(Locale.FRANCE);
            apply(p, SWEEP_CONFIGS[c]);
            for (int i = 0; i < SWEEP.length; i++) {
                double v = SWEEP[i];
                line(out, "sweep" + c + "_" + i, fmt(f, v) + " | " + fmt(p, v));
            }
        }
    }

    // Section 7: doubles below 2^-23 and subnormals. There DecimalFormat does not always print the digits
    // Double.toString does once the format keeps fraction digits as far as the shortest ones reach (2^-24
    // is 0.000000059604644775390625, not ...39063, and UNNECESSARY throws at 23 fraction digits and does not
    // at 24). A runtime counts those calls and answers the rest, so these rows are not part of rows(): they
    // are printed after it, one row per call of tinyRow(i), and fixture_number_format_locale.rs runs each
    // row on its own and checks that it is either counted or Java's row to the byte.
    static final String[] TINY_NAMES = {
        "p23", "p24", "p25", "p31", "p44", "p113", "d3p30", "min", "min2", "min20", "sub16e322", "e8", "e30"
    };
    static final double[] TINY_VALUES = {
        0x1p-23, 0x1p-24, 0x1p-25, 0x1p-31, 0x1p-44, 0x1p-113, 0x3p-30, Double.MIN_VALUE,
        2 * Double.MIN_VALUE, 20 * Double.MIN_VALUE, 1.6E-322, 1.0e-8, 1.0e-30
    };
    static final int[] TINY_FRACTIONS = {0, 3, 22, 23, 24, 25, 322, 323, 324, 340};
    static final String[] TINY_MODES = {"HALF_EVEN", "DOWN", "UNNECESSARY"};
    // The percent rows: (value, fraction digits) over the same modes; the percent product is an IEEE one.
    static final int[] TINY_PERCENT_VALUES = {3, 4, 8};
    static final int[] TINY_PERCENT_FRACTIONS = {24, 340};

    static int tinyPlainCount() {
        return TINY_VALUES.length * TINY_FRACTIONS.length * TINY_MODES.length;
    }

    public static int tinyCount() {
        return tinyPlainCount() + TINY_PERCENT_VALUES.length * TINY_PERCENT_FRACTIONS.length * TINY_MODES.length;
    }

    public static String tinyRow(int i) {
        StringBuilder out = new StringBuilder();
        boolean percent = i >= tinyPlainCount();
        int k = percent ? i - tinyPlainCount() : i;
        int fractions = percent ? TINY_PERCENT_FRACTIONS.length : TINY_FRACTIONS.length;
        int mode = k % TINY_MODES.length;
        int fraction = (k / TINY_MODES.length) % fractions;
        int value = k / (TINY_MODES.length * fractions);
        if (percent) value = TINY_PERCENT_VALUES[value];
        NumberFormat f = percent ? NumberFormat.getPercentInstance(Locale.FRANCE) : NumberFormat.getInstance(Locale.US);
        f.setMaximumFractionDigits(percent ? TINY_PERCENT_FRACTIONS[fraction] : TINY_FRACTIONS[fraction]);
        f.setRoundingMode(mode(TINY_MODES[mode]));
        String label = (percent ? "tinyp_" : "tiny_") + TINY_NAMES[value] + "_"
            + (percent ? TINY_PERCENT_FRACTIONS[fraction] : TINY_FRACTIONS[fraction]) + "_" + TINY_MODES[mode];
        line(out, label, fmt(f, TINY_VALUES[value]));
        return out.toString();
    }

    static void tiny(StringBuilder out) {
        for (int i = 0; i < tinyCount(); i++) out.append(tinyRow(i));
    }

    public static String rows() {
        StringBuilder out = new StringBuilder();
        factories(out);
        settings(out);
        big(out);
        parsing(out);
        objects(out);
        identity(out);
        sweep(out);
        return out.toString();
    }

    public static void main(String[] args) {
        StringBuilder out = new StringBuilder();
        tiny(out);
        System.out.print(rows());
        System.out.print(out);
    }
}
