# Survey Decaf's verdict on NeoForge jars (server and client role) to pick the prototype's NeoForge jar.
. crates/decaf-hotspot-spike/scripts/fetch_inputs.sh
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-spike/nfjars.tgz" | tar xz -C scratch
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java 2>&1 | tail -1
D=scratch/results/nfsurvey; mkdir -p $D
for j in scratch/nfjars/*.jar; do b=$(basename $j .jar)
  for k in neoforge neoforge-client; do timeout 60 target/fast/horizon-native-java --json $j $k > $D/$b.$k.json 2>/dev/null
  python3 -c "
import json,sys
try: d=json.load(open('$D/$b.$k.json'))
except Exception as e: print('$b $k BAD'); sys.exit()
print('$b','$k',d.get('verdict',d.get('status')),'unk',d.get('unknown_host_call_count'),'regs',len(d.get('registrations',[])),'calls',d.get('host_calls'))"
  done; done
