# Host call performance

The five answered calls took 122–604 ns each through the direct Rust host API. From a Java loop running in Decaf, they took 687–1,081 ns including bytecode dispatch, loop control, argument handling and the answer. The comparison uses main at `bbc331683` and the host changes at `47aa7cbd8`.

## Answered calls

A release process executed the same probe jar on a seeded host. Each case warmed up with 128 calls and then accumulated the answers from one million calls. The jar columns are the medians of three paired runs of the same driver. The direct columns time one million invocations on a single host in a fresh process per kind. All five cases recorded zero unknown calls. The sandbox had four vCPUs and used Temurin 25.0.5+8. Compilation and fixture creation took place outside the timed loops.

| Operation | Jar before, ns | Jar after, ns | Direct before, ns | Direct after, ns |
|---|---:|---:|---:|---:|
| Registry.containsKey | 5,708.7 | 933.4 | 1,272.6 | 227.8 |
| BlockPos.getX | 4,354.8 | 686.9 | 458.1 | 121.5 |
| IEventBus.post | 9,566.2 | 1,081.3 | 2,358.8 | 238.1 |
| Component.literal | 5,893.7 | 759.8 | 1,355.1 | 604.0 |
| List.size on a singleton list | 9,867.8 | 1,027.9 | 1,998.0 | 199.3 |

Linux `perf` sampled the original release jar fixture at 199 Hz with `cpu-clock:u` and DWARF call stacks. Across 7,212 samples, 82.0% included `invoke_method_instruction`, 20.0% included `StdHost::invoke_instance`, 15.8% included collection dispatch, 10.1% included formatting and 2.3% included call recording. These inclusive percentages overlap. In the original direct event and collection profiles, 27.0% and 29.1% of samples included client dispatch. Each external jar invocation built its interpreter context once. Each iteration in that context repeated signature dispatch and host model selection.

The constant pool already owned resolved method references. The change caches the argument count and candidate model there and checks the actual receiver, hooks and runtime state at dispatch. Plain list reads borrow their storage. The literal component handle holds its initial text, so it needs a separate state row only when mutated.

## Resident memory

The standalone regression warms 4,096 calls, measures current RSS, verifies each of the next million answers and requires growth below 8,192 KiB. The same test source compiles on all three revisions.

| Revision | RSS growth over one million identical calls, KiB |
|---|---:|
| Main, `bbc331683` | 421,876 |
| Shared call records from PR #694, `8544e0dca` | 15,716 |
| Compressed call history, `47aa7cbd8` | 0 |

The regression produced the following output on main.

```text
1M repeated BlockPos.getX host calls grew RSS by 421876 KiB
answered host-call history grew by 421876 KiB
test million_answered_calls_have_bounded_resident_growth ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.15s
```

PR #694 shares the payload while retaining one pointer per position in each of two logs. The new diagnostic log represents adjacent equal rows as one run. Its public slice accessors can still materialize every logical position. Game and census hosts count ordinary calls and retain the registrations they read back, including their original ordinals. One million alternating getX/getY calls with a different position on every call grew the counting host's RSS by 1,600 KiB. Explicit full diagnostics retain distinct operands, and posted event payloads and registrations still occupy memory when the application retains them.

The spike read the whole JVM process's high-water mark after 751,000 Java-side listener firings and another 800,000 Rust-side firings. Replaying its bare ServerLevel.getGameTime receiver in a release process gave the following RSS growth. A control on each revision rewound only the diagnostic logs every 1,024 calls. Every return was 0L and every call counted in all runs.

| Calls | Main, KiB | Main with rewinds, KiB | Fast path, KiB | Fast path with rewinds, KiB |
|---:|---:|---:|---:|---:|
| 751,000 | 322,424 | 3,116 | 2,748 | 2,556 |
| 1,551,000 | 662,992 | 3,308 | 2,812 | 2,620 |

On main, retaining the history accounts for 312 MiB after the first batch and 644 MiB over both batches. The rest of the spike's process high-water mark includes the embedded JVM and its bridge.

## Release workload harness

Values are medians of three runs. RSS is the median per-process peak. Both binaries ran with the same harness from `944903985` in an otherwise idle sandbox.

| Workload | Base, s | After, s | Time change | Base RSS, MiB | After RSS, MiB |
|---|---:|---:|---:|---:|---:|
| Hash churn | 9.579 | 9.855 | +2.9% | 94.6 | 43.4 |
| Math loop | 6.621 | 6.481 | −2.1% | 16.0 | 15.8 |
| Object graph | 35.967 | 33.602 | −6.6% | 799.0 | 267.2 |
| Strings | 1.508 | 1.454 | −3.6% | 72.6 | 16.1 |
| Streams | 5.968 | 5.683 | −4.8% | 198.5 | 26.7 |
| Exceptions | 7.331 | 5.938 | −19.0% | 902.8 | 16.1 |
| Recursion | 7.284 | 6.965 | −4.4% | 16.6 | 16.4 |

The complete census JSON matched for all seven workloads. Hash churn reported `ran-hollow` and the same 17,600 unknown calls. Each other workload reported `ran-clean` and zero unknown calls.

## On main after merge train #707

The branch was rebased onto main at `8000a5e4b`, which added the counted-placeholder refusals (#705), the iteration-guard generations (#693) and the shared call records (#694). The same jar and direct loops ran against that main and against the rebased branch: each side was built from its own tree with one shared driver source. Each value is the median of three paired runs of one million calls after 128 warm-up calls in a release build on a four-vCPU agentbox sandbox. Every run recorded zero unknown calls. The SDK branch's test suite was running in a different sandbox during the runs, so absolute values are noisier than in the tables above. Compare the columns with each other, not with the earlier tables.

| Operation | Jar, main, ns | Jar, branch, ns | Direct, main, ns | Direct, branch, ns |
|---|---:|---:|---:|---:|
| Registry.containsKey | 9,717.0 | 1,760.9 | 1,345.4 | 491.2 |
| BlockPos.getX | 7,475.4 | 1,356.7 | 318.6 | 279.4 |
| IEventBus.post | 17,931.9 | 1,914.0 | 3,533.9 | 535.3 |
| Component.literal | 9,670.0 | 1,391.4 | — | — |
| List.size on a singleton list | 21,695.2 | 1,746.0 | 3,334.8 | 495.5 |

`Component.literal` is an interpreter model, so it has no direct host call to time. On this base, `fixture_host_call_rss` grew RSS by 15,716 KiB over one million calls on main and by 0 KiB on the branch.

## On main after pack memory #717

The branch was rebased again onto main at `1f027e78d`, which added the reachable taint (#718) and the shared jar bytes and interned pool text (#717). The cached member still lives in the per-class pool-ref cache, which is built once per class, so a call borrows its route and adds no allocation. The same driver and method as the previous section ran against that main and the rebased branch: medians of three paired runs of one million calls after 128 warm-up calls, release, four vCPUs, zero unknown calls in every run. The branch's own test suite ran in a separate sandbox at the same time.

| Operation | Jar, main, ns | Jar, branch, ns | Direct, main, ns | Direct, branch, ns |
|---|---:|---:|---:|---:|
| Registry.containsKey | 4,788.5 | 1,005.5 | 678.7 | 254.0 |
| BlockPos.getX | 3,539.2 | 759.5 | 159.7 | 135.5 |
| IEventBus.post | 7,728.9 | 1,160.5 | 1,757.8 | 268.4 |
| Component.literal | 5,522.2 | 851.2 | — | — |
| List.size on a singleton list | 8,462.5 | 1,028.8 | 1,701.2 | 223.9 |

`fixture_host_call_rss` grew RSS by 15,716 KiB over one million calls on main (the test fails there) and by 0 KiB on the branch.

## Reproduce

Run these commands in the Decaf development agentbox with the JDK on PATH. The fixture builds its jar on demand and times the Java calls in-process.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
unset RUST_MIN_STACK
env -u RUST_MIN_STACK cargo test --locked --release -p horizon-native-java \
  --test fixture_host_call_rss -- --nocapture
env -u RUST_MIN_STACK cargo test --locked --release -p horizon-native-java \
  --test fixture_host_call_fastpath -- --nocapture
env -u RUST_MIN_STACK cargo test --locked --release -p horizon-native-java \
  --test fixture_host_call_fastpath -- --ignored --exact measure_jar_host_calls --nocapture
env -u RUST_MIN_STACK cargo build --locked --release -p horizon-native-java
python3 tools/bench/run_perf_baseline.py --repetitions 3 \
  --decaf-bin target/release/horizon-native-java
```

## Verification

The full Rust integration run passed 1,400 tests across 424 integration binaries, with 12 ignored and zero failed. The library passed 764 tests with six ignored, and the CLI unit binary passed all 11. CI's additional pinned Guava, Fabric Loader and Gson run passed all 23 tests. Existing integration fixtures and their expected answers were unchanged.

Vendoring matched all 342 runtime files. Both format checks and Clippy passed. Python discovery ran 357 tests with four skips. The fast-profile real-mod corpus and fixture checks ran 27 tests with one skip. Both Python runs completed with zero failures.
