`demo/Probe.java` and its OpenJDK 25.0.5 capture `java25.txt`, regenerated with:

    J=~/coding/hj-scratch/jdk25/jdk-25.0.5+8/bin
    $J/javac --release 21 -d out demo/Probe.java && $J/java -cp out demo.Probe > java25.txt
