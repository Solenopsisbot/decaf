# Scanner(File) and BigInteger Java 25 capture

Run from this folder:

```sh
J=$HOME/ava/jdk/jdk-25.0.5+8/Contents/Home/bin
$J/javac -d classes demo/Probe.java oracle/Capture.java
$J/java -cp classes Capture
```

Review round 3 made the missing file relative (`definitely/missing/scanner470`, was absolute):
the runtime counts an absolute path outside its modelled roots. Recaptured on JDK 25.0.4.1.
