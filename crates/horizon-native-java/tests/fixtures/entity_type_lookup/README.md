# Entity type lookup capture

```sh
J=$HOME/ava/jdk/jdk-25.0.5+8/Contents/Home/bin
CP=$HOME/ava/minecraft-26.3-server-game.jar:$(find $HOME/ava/scratch/vanilla-values/oracle/libraries/server -name '*.jar' | paste -sd: -)
O=$HOME/ava/scratch/entity-type-lookup-classes
mkdir -p "$O"
$J/javac -cp "$CP" -d "$O" demo/Probe.java oracle/OracleMain.java
$J/java -cp "$O:$CP" oracle.OracleMain >/dev/null 2>&1
sed 's/^\[[^]]*\] \[main\/INFO\]: \[STDOUT\]: //' logs/latest.log > java25.txt
```

`java25-absent.txt` is `Probe.othermod()` on the same JDK 25 / 26.3 run:
`othermod:thing` is in no registry and its real `BuiltInRegistries.ENTITY_TYPE`
`keySet()` does not hold it, so `getOptional` is empty (`false`). Decaf's
entity type table is that complete key set (161 entries), so the row answers
exactly instead of counting (#721).
