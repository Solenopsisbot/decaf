# non_utf8_readers

Java 25 capture (`jdk-25.0.5+8`).

```sh
J=~/ava/jdk/jdk-25.0.5+8/Contents/Home/bin; rm -rf /tmp/nuclass; mkdir /tmp/nuclass; $J/javac -d /tmp/nuclass demo/Probe.java; printf '%s\n' 'import demo.Probe; public class Run { public static void main(String[]x){System.out.print(Probe.rows());}}' >/tmp/Run.java; $J/javac -cp /tmp/nuclass -d /tmp/nuclass /tmp/Run.java; $J/java -cp /tmp/nuclass Run
```

Review round 3 moved the probe's files from `/tmp/nu<case>` to `nu-<reader>-<case>` in the
working directory, one file per reader kind (several kinds leave their reader open, and a
whole-file write under an open reader is counted):
the runtime counts a path outside its modelled roots (`/horizon/game`, `config`, `mods`,
`defaultconfigs`), and every answer here is about decoding, not where the file is. The
capture names no path, so it stands as it was.

Review round 5 dropped the `lines` row: `Files.lines` is lazy in JDK 25 and is always counted now.

Review round 8 counts a FileReader / InputStreamReader over bytes that are not valid UTF-8 at
construction, so the test runs `answered()` (the capture minus those cells; the test derives
the expected text from `java25.txt`) and pins the counts with `malformedReaders()`. `rows()` is
unchanged and is still what the capture recipe above prints.

Review round 9 counts `Files.newBufferedReader(Path)` over bytes that are not valid UTF-8 at
open as well (it used to answer by recording the decode error and throwing it on the first
read), so `buffered` joins the counted kinds in `answered()` and `malformedReaders()`.
