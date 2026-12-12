# `Math.pow` where the javadoc fixes the result

`java25.txt` is the output of a real JDK 25 run (OpenJDK 25.0.5.1), captured from this folder:
```
javac -d out demo/Probe.java && java -cp out demo.Probe > java25.txt
```
Each row is `pow_<n>=<bits>`: the result's `Double.doubleToLongBits` in hex for the n-th (base, exponent)
pair of the probe. The pairs are the ones the `Math.pow` javadoc decides to the bit (an exponent of
0 or 1, a zero, infinite or +-1 base, an infinite exponent, two integers whose power a double holds
exactly: the javadoc's clause names integers, so a base with a fraction such as 0.5 is not in the
probe). Other inputs are computed by a platform stub on x86-64 that may differ from fdlibm in the
last bit, so `fixture_math_pow_specified.rs` checks that they are counted there.
