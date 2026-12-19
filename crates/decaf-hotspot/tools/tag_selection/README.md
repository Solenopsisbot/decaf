# Value-family selection probe

This is a disposable CLI experiment for the 26.3 server pack. It measures the first prerequisite
for original value bodies. Can Sponge Mixin prepare every target and its required
companions with exact selection? It stops both arms **before target definition**. A refusal is
intentional. Check the counters inside the refusal to distinguish an uncertain selection from
the forced measurement endpoint.

## Reproduce locally

Use the normal JDK 25 runtime jar from this tree, pinned dependency directory, 198-root
argument vector and Fabric facts. Keep the installed server jar on the local machine.
`GAME` names the inner jar containing classes directly. Never put it on the class path.
Build the probe using the ordinary runtime jar as input. It compiles four instrumented
runtime classes and a reader into a separate jar. It has no game input at build time.

```bash
unshare -rn python3 crates/decaf-hotspot/tools/tag_selection/build_probe.py \
    "$RT" "$LIBS" "$OUT/probe.jar"
```

Use a new directory for each arm and repetition. Set `BIN` to the verified release
binary and `PACK_ARGS` to the configured array, including load order and config overrides.
Keep all input paths absolute. Preserve the pinned resolver class path. Use a fresh
process for each invocation. The cwd, reports and rewrite cache must be local scratch.

```bash
family=tags  # tags, vectors or keys
for arm in control originals; do
    dir="$OUT/$arm"
    mkdir "$dir" || exit 1
    opts="-Ddecaf.rewrite.cache=$dir/rewrites -Ddecaf.probe.family=$family"
    if [[ $arm == originals ]]; then opts="$opts -Ddecaf.probe.jar=$GAME"; fi
    for phase in cold warm; do
        (cd "$dir" && unshare -rn env HOME="$dir" DECAF_JVM_PROFILE=lowmem \
            DECAF_JVM_OPTS="$opts" "$BIN" run --kind fabric \
            --cp "$OUT/probe.jar:$SHIMS:$LIB_CP" --facts "$FACTS" \
            --report-file "$dir/$phase.json" "${PACK_ARGS[@]}") > "$dir/$phase.log" 2>&1
        grep -i services "$dir/$phase.log" || true
        grep '^PROBE stop ' "$dir/$phase.log" || exit 1
    done
done
```

The only expected console match for `services` on this pack is the name of PacketFixer's
platform class. Check the JSON verdict, failure and `mixin.selection_counted` even when
the launcher exits successfully. For an independent class-load check, add
`-Xlog:class+load=info:file=classes.log:uptime:filecount=0` in a separate run.

The control retains normal filtering. The default family covers the eight tag and storage
classes. The `vectors` arm selects Vec3i, Vec3 and the BlockPos subclass. The `keys` arm
selects TagKey and its ResourceKey and Identifier components. Use a new output directory
for each family. The original-input arm supplies only the allowlisted original
classfiles to the Mixin bytecode service and admits their declarations to selection.
The service returns a clone from memory. No target is written, placed on a loader search
path, or passed to a class definer. The probe records candidates and the actual prepared
targets, including plugin vetoes. It uses the normal thread-local selection counter
comparison. Inspect `mixin.selection.configs` for every contributor, including vetoed
declarations, and check the global bucket. A count in an independent plugin can leave
the family clear. Any unresolved companion still stops the experiment. Do not use this
runtime to launch a game or interpret an early stop as an entrypoint performance result.

Check a pair from this 198-root pack with the following command. It rejects a control
that accidentally read game bytes and a refusal at a different launch stage.

```bash
python3 crates/decaf-hotspot/tools/tag_selection/check_pair.py \
    --family "$family" "$OUT/control/cold.json" "$OUT/control/cold.log" \
    "$OUT/originals/cold.json" "$OUT/originals/cold.log"
```
