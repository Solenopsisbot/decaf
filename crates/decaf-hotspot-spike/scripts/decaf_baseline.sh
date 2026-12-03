# Decaf interpreter baseline: verdict, registrations, wall time and peak RSS per jar (3 runs each).
. crates/decaf-hotspot-spike/scripts/fetch_inputs.sh
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java 2>&1 | tail -2
P=target/fast/horizon-native-java
M="python3 crates/decaf-hotspot-spike/tools/measure.py"
D=scratch/results/decaf; mkdir -p $D
for i in 1 2 3; do
  $M $D/runes-$i.json -- $P --json scratch/jars/runes-fabric-1.3.2+26.3.jar main
  $M $D/collective-$i.json -- $P --json scratch/jars/collective-26.3.0-8.88.jar main
  $M $D/bookshelf-$i.json -- $P --json scratch/jars/Bookshelf-neoforge-MC26.3-26.3.0.4.jar neoforge
  $M $D/soundphys-$i.json -- $P --json scratch/jars/sound-physics-remastered-neoforge-1.5.2+26.3.jar neoforge
  $M $D/badopt-$i.json -- $P --json scratch/jars/BadOptimizations-2.4.1-26.3-forge.jar neoforge-client
  $M $D/chatheads-$i.json -- $P --json scratch/jars/chat_heads-1.3.2-neoforge-26.3.jar neoforge-client
done 2>&1 | tee $D/measure.jsonl
