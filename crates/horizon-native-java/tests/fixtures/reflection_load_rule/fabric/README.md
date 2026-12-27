This is the smallest Fabric 26.3 probe used for issue #651.  The source is
compiled with Java 21 against Fabric Loader 0.20.1 and sponge-mixin
0.17.5+mixin.0.8.7, then copied into a clean Fabric 26.3 server's `mods/`
directory.  The `probe.mixin` package is selected by `probe.mixins.json`, while
`probe.Target` has members whose types are `probe.mixin.MemberType` and
`probe.mixin.MemberException`.

The real server output is recorded in `../oracle/fabric26_3.txt`.  The probe
uses the twelve reflection entry points from the Rust fixture.  Fabric 26.3
reports `RuntimeException: Mixin transformation of … failed` for each call.

The original #622 probe harness was described in its progress notes but was
not present as a checked-in runnable script, so this directory records the
minimal replacement used for the oracle run.
