The exact rows in `java25.txt` were captured with Temurin 25.0.5+8 against
the real Minecraft 26.3 jar and FML loader 12.0.12, including their runtime
dependencies. EquipmentSlot and FMLPaths sources here are javac signatures
only; neither class is included in the fixture's executable jar. The Java
oracle used the real classes, rather than these signatures.

From the repository root, with JDK 25 tools on PATH and the real jars supplied:

```sh
mkdir -p scratch/enum-review-oracle/classes
javac --release 21 -classpath "$MC263_JAR:$FML_LOADER_JAR:$MC_LIBRARIES_CP" \
  -d scratch/enum-review-oracle/classes \
  crates/horizon-native-java/tests/fixtures/enum_universe_review/demo/Probe.java \
  crates/horizon-native-java/tests/fixtures/enum_universe_review/Main.java \
  crates/horizon-native-java/tests/fixtures/enum_universe_review/net/minecraft/client/ParticleStatus.java
java -cp "scratch/enum-review-oracle/classes:$MC263_JAR:$FML_LOADER_JAR:$MC_LIBRARIES_CP" Main
```

Only the obsolete ParticleStatus owner needs a compile signature in the oracle
command. `Main` never runs its method: that separate counted case checks that
a class 26.3 does not have is never given a complete universe.
The unknown-key and partial-universe cases are also explicitly counted, with
each subsequent size read required to count. They have no golden answer row.

`enum-audit.tsv` records all 50 Minecraft enums reachable through the runtime's
`values()` models. Each was inspected independently with
`javap -p -v -classpath "$MC263_JAR" 'fully.qualified.Enum$Name'`, selecting
fields with `ACC_ENUM` and comparing names and declaration order. The captured
boundary in `enum_universes_263.rs` has 49 verified universes. Its inventory is
checked against the model before an exact universe is used.

The Minecraft jar SHA-256 was
`4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d`.
The server jar was also checked (SHA-256
`a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6`).
EquipmentSlot was the only present class with different constants: 6 modelled
versus 8 real; BODY and SADDLE are now modelled. The old client/ParticleStatus
class is absent. Its real 26.3 owner is server/level/ParticleStatus, with 3
constants, so the historical owner is excluded from the completeness boundary.
The `values()` model named the historical owner until wave 1220; it now names the
real one, whose three constants were checked the same way. The boundary does not
list the real owner, so `EnumSet` and `EnumMap` universes over it stay counted.

FMLPaths was separately inspected from loader-12.0.12.jar. Its real order is
GAMEDIR, JIJ_CACHEDIR, MODSDIR, CONFIGDIR, FMLCONFIG. The host supplies only
GAMEDIR, MODSDIR and CONFIGDIR. Sparse maps over those known keys remain exact,
using the captured relative order; this does not make its universe complete.

The initial three regression tests were run against unchanged runtime
29224b3d9 before the fix with:

```sh
env -u RUST_MIN_STACK cargo test --locked -p horizon-native-java \
  --test fixture_enum_universe_review -- --nocapture
```

The sandbox command exited 101. Selected actual failure output (the Java text
comes from the real-jar capture):

```text
slotAll: Java="8", native=Ok(Ref(Some("6"))), counted=[]
slotComplement: Java="7", native=Ok(Ref(Some("5"))), counted=[]
slotRange: Java="3", native=Ok(Ref(Some("0"))), counted=[("java/util/EnumSet#range(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;", 1), ("java/util/EnumSet#size()I", 1), ("net/minecraft/world/entity/EquipmentSlot#SADDLELnet/minecraft/world/entity/EquipmentSlot;", 1)]
fmlSingle: Java="{MODSDIR=1}|1|1", native=Ok(Ref(Some("null|null|0"))), counted=[("java/util/EnumMap#<init>(Ljava/lang/Class;)V", 1), ("java/util/EnumMap#get(Ljava/lang/Object;)Ljava/lang/Object;", 1), ("java/util/EnumMap#put(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;", 1), ("java/util/EnumMap#size()I", 1), ("java/util/EnumMap#toString()Ljava/lang/String;", 1)]
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.25s
```

The remaining original failures covered EquipmentSlot map ordering/addAll,
both FML map copy constructors and the counted constructor in the unknown-key
case. Later additions cover putAll ordering, the excluded historical owner and
partial-universe allOf/complementOf/range accounting.
