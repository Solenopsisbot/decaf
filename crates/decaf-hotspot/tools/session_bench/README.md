# Session bench

Times the calls a mod makes most on generated shims, for `docs/hotspot/bridge.md`, "Generated
shims through the model session". `probe/SessionBench.java` is a Fabric mod whose entrypoint runs
one case and reports its nanoseconds per call through the entrypoint's failure message, because
H6 captures the console. `stubs/` is a compile-only stand-in; it is never on the run class path.

`scripts/session_bench.sh` builds one probe jar per case and runs each three times on both stub
ABIs. `docs/hotspot/bridge.md`, "Reproduce the timings", has the commands.
