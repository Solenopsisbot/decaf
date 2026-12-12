package demo;

/**
 * Java 25's {@code Math.pow} for the inputs its javadoc fixes to the bit: a zero or one exponent, a
 * zero, infinite or +-1 base or an infinite exponent, and two integers whose power a double holds
 * exactly (the javadoc's clause names integers: a base with a fraction such as 0.5 is not here).
 * One {@code label=bits} row each ({@code Double.doubleToLongBits} in hex, so a signed zero and an
 * infinity are exact). Inputs HotSpot computes with a platform stub that may differ in
 * the last bit are not here; see fixture_math_pow_specified.rs.
 */
public class Probe {
    static final double INF = Double.POSITIVE_INFINITY;
    static final double NINF = Double.NEGATIVE_INFINITY;
    static final double MAX = Double.MAX_VALUE;
    static final double MIN = Double.MIN_VALUE;

    // Pairs of base and exponent, flat.
    static final double[] PAIRS = {
        // a zero exponent
        0.0, 0.0, -0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 2.0, 0.0, Double.NaN, 0.0, INF, 0.0, NINF, 0.0, 1e300, 0.0,
        -0.0, -0.0, Double.NaN, -0.0, 7.5, -0.0,
        // an exponent of one
        -0.0, 1.0, 0.0, 1.0, 5.5, 1.0, -3.25, 1.0, INF, 1.0, NINF, 1.0, 0x0.0000000000001p-1022, 1.0, MAX, 1.0, -MAX, 1.0,
        // a zero base
        0.0, 2.0, 0.0, 3.0, 0.0, -2.0, 0.0, -3.0, 0.0, 0.5, 0.0, -0.5, 0.0, INF, 0.0, NINF, 0.0, 9007199254740992.0,
        0.0, 1e300, 0.0, -1e300, 0.0, 9007199254740991.0, 0.0, -9007199254740991.0,
        -0.0, 2.0, -0.0, 3.0, -0.0, -2.0, -0.0, -3.0, -0.0, 0.5, -0.0, -0.5, -0.0, INF, -0.0, NINF, -0.0, 9007199254740992.0,
        -0.0, 1e300, -0.0, -1e300, -0.0, 9007199254740991.0, -0.0, -9007199254740991.0, -0.0, 4.0, -0.0, -4.0,
        -0.0, 1.0e-300, -0.0, -1.0e-300, -0.0, 101.0, -0.0, -101.0,
        // an infinite base
        INF, 2.0, INF, 3.0, INF, -2.0, INF, -3.0, INF, 0.5, INF, -0.5, INF, 1e300, INF, -1e300,
        NINF, 2.0, NINF, 3.0, NINF, -2.0, NINF, -3.0, NINF, 0.5, NINF, -0.5, NINF, 1e300, NINF, -1e300,
        NINF, 9007199254740991.0, NINF, 9007199254740992.0, NINF, -9007199254740991.0, NINF, 1.5, NINF, -1.5,
        INF, INF, INF, NINF, NINF, INF, NINF, NINF,
        // an infinite exponent
        2.0, INF, 2.0, NINF, 0.5, INF, 0.5, NINF, -2.0, INF, -2.0, NINF, -0.5, INF, -0.5, NINF,
        0.0, INF, 0.0, NINF, -0.0, INF, -0.0, NINF, 1e-300, INF, 1e-300, NINF, 1e300, INF, 1e300, NINF,
        1.0000000000000002, INF, 0.9999999999999999, INF, 1.0000000000000002, NINF, 0.9999999999999999, NINF,
        // a base of one or minus one
        1.0, 2.0, 1.0, -2.0, 1.0, 1e300, 1.0, -1e300, 1.0, 3.0,
        -1.0, 3.0, -1.0, 4.0, -1.0, -3.0, -1.0, -4.0, -1.0, 9007199254740991.0, -1.0, 9007199254740992.0,
        -1.0, 1e300, -1.0, -1e300, -1.0, 9007199254740993.0, -1.0, 1.0, -1.0, 2.0,
        // an integer base that is a power of two (a base with a fraction, 0.5 or 0x1p-512, is not
        // fixed by the javadoc and is counted)
        2.0, 10.0, 2.0, -10.0, 2.0, 1023.0, 2.0, -1022.0, 2.0, -1023.0, 2.0, -1074.0, 2.0, 52.0, 2.0, 53.0, 2.0, 100.0,
        -2.0, 3.0, -2.0, 4.0, -2.0, -3.0, -2.0, -4.0, -2.0, 1023.0, -2.0, -1074.0, -2.0, 1022.0,
        4.0, 10.0, 4.0, -10.0, 4.0, 511.0, 4.0, -537.0, 8.0, 341.0, 8.0, -358.0, 16.0, 2.0, 16.0, -4.0,
        1024.0, 2.0, 1024.0, 100.0, 1024.0, -100.0, 1024.0, -107.0, 0x1p-1022, 1.0, 0x1p1023, 1.0,
        0x1p512, -2.0, 0x1p100, -10.0, 0x1p20, 50.0,
        // two integers whose power is exact
        3.0, 4.0, 3.0, 33.0, 10.0, 15.0, 10.0, 22.0, 10.0, 2.0, 10.0, 1.0, -3.0, 3.0, -3.0, 4.0, -7.0, 5.0,
        7.0, 18.0, 6.0, 20.0, 5.0, 22.0, 5.0, 3.0, 255.0, 6.0, 12345.0, 3.0, 65536.0, 3.0, 65537.0, 3.0,
        -5.0, 22.0, 2.0e10, 2.0, 1.0e15, 1.0, 1.8446744073709552e19, 1.0, 100.0, 8.0, 100.0, 7.0, 15.0, 13.0, 20.0, 12.0, 20.0, 13.0,
        -6.0, 3.0, -6.0, 20.0, -6.0, 21.0, 12.0, 14.0, 24.0, 10.0, 48.0, 9.0, 96.0, 8.0, 5.0, 0.0
    };

    static String bits(double v) {
        return Long.toHexString(Double.doubleToLongBits(v));
    }

    public static String rows() {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i + 1 < PAIRS.length; i += 2) {
            double base = PAIRS[i];
            double exponent = PAIRS[i + 1];
            out.append("pow_").append(i / 2).append('=').append(bits(Math.pow(base, exponent))).append('\n');
        }
        return out.toString();
    }

    public static void main(String[] args) {
        System.out.print(rows());
    }
}
