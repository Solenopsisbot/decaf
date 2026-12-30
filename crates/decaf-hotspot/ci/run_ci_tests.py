#!/usr/bin/env python3
"""Run crates/decaf-hotspot CI tests with strict loud-skip and known-failure allow-list enforcement.

Rules enforced:
1. Prints the explicit allow-list (crates/decaf-hotspot/ci/known-failures.txt) on every run.
2. Sets DECAF_REQUIRE_INPUTS=1 so any missing required test input fails loudly.
3. Checks `unshare -rn` and `unshare -rnm` availability:
   - If available, runs the user-namespace tests normally.
   - If unavailable on the host runner (e.g. AppArmor userns restriction), passes `--skip` for
     those exact named tests so they are NEVER reported as `passed`, prints each skipped test by
     name, and records them in $GITHUB_STEP_SUMMARY.
4. Fails the job if:
   - Any test binary fails to compile or exits without a `test result:` summary (crash/abort).
   - Any unexpected `skipped:` line appears in test output.
   - Any UNLISTED test fails (`actual_failed - allowlist`).
   - Any ALLOW-LISTED test starts PASSING or is no longer observed failing (`allowlist - actual_failed`).
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CRATE = ROOT / "crates/decaf-hotspot"
MANIFEST = CRATE / "Cargo.toml"
ALLOWLIST_PATH = Path(__file__).resolve().parent / "known-failures.txt"

# Tests that require Linux user namespaces (`unshare -rn` / `unshare -rnm`).
USERNS_TESTS = [
    ("fabric_entrypoints", "network_members_run_only_in_a_process_without_a_network"),
    ("fabric_entrypoints", "no_host_name_leaves_the_process_uncounted"),
]

# Test binaries whose tests create multiple in-process HotSpot VMs and must run single-threaded
# so the AlreadyStarted failures on base are deterministic rather than thread-schedule dependent.
SINGLE_THREAD_BINARIES = {"game_interface_lambdas"}

RUNNING_RE = re.compile(r"^\s*Running (.+?) \(")
DOCTEST_RE = re.compile(r"^\s*Doc-tests (\S+)")
TEST_LINE_RE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)\b")
RESULT_RE = re.compile(
    r"^test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out; finished in (.+)$"
)
SKIPPED_LINE_RE = re.compile(r"^skipped: .+")


def parse_allowlist(text: str) -> list[str]:
    entries: list[str] = []
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if line:
            entries.append(line)
    return entries


def suite_id_from_header(header: str) -> str:
    if header.startswith("unittests src/main.rs"):
        return "lib"
    if header.startswith("unittests src/bin/"):
        return "bin:" + Path(header.split()[1]).stem
    if header.startswith("tests/"):
        return Path(header.split()[0]).stem
    return header


def parse_cargo_output(text: str) -> dict:
    """Parse combined cargo test output (with --nocapture) into structured per-suite results."""
    suites: list[dict] = []
    cur: dict | None = None
    unexpected_skips: list[str] = []
    in_failures_list = False
    for line in text.splitlines():
        m = RUNNING_RE.match(line)
        if m:
            in_failures_list = False
            cur = {
                "suite": suite_id_from_header(m.group(1)),
                "header": m.group(1),
                "passed_tests": set(),
                "failed_tests": set(),
                "ignored_tests": set(),
                "summary_failures": set(),
                "summary": None,
            }
            suites.append(cur)
            continue
        m = DOCTEST_RE.match(line)
        if m:
            in_failures_list = False
            cur = {
                "suite": f"doctests:{m.group(1)}",
                "header": f"Doc-tests {m.group(1)}",
                "passed_tests": set(),
                "failed_tests": set(),
                "ignored_tests": set(),
                "summary_failures": set(),
                "summary": None,
            }
            suites.append(cur)
            continue
        if cur is None:
            continue
        if line == "failures:":
            in_failures_list = True
            cur["summary_failures"] = set()
            continue
        if in_failures_list:
            if line.startswith("    ") and line.strip() and not line.strip().startswith("---- "):
                cur["summary_failures"].add(line.strip())
                continue
            if line.strip() != "":
                in_failures_list = False
        if SKIPPED_LINE_RE.match(line):
            unexpected_skips.append(f"{cur['suite']}: {line}")
        m = TEST_LINE_RE.match(line)
        if m:
            tname, outcome = m.group(1), m.group(2)
            if outcome == "ok":
                cur["passed_tests"].add(tname)
            elif outcome == "FAILED":
                cur["failed_tests"].add(tname)
            elif outcome == "ignored":
                cur["ignored_tests"].add(tname)
        m = RESULT_RE.match(line)
        if m:
            in_failures_list = False
            # Always keep the latest result line for the binary; child re-execs finish before the parent.
            cur["summary"] = {
                "status": m.group(1),
                "passed": int(m.group(2)),
                "failed": int(m.group(3)),
                "ignored": int(m.group(4)),
                "filtered": int(m.group(5)),
                "time": m.group(6),
            }
            if cur["summary"]["failed"] == 0:
                cur["failed_tests"].clear()
            elif cur["summary_failures"]:
                cur["failed_tests"] = set(cur["summary_failures"])
    return {"suites": suites, "unexpected_skips": unexpected_skips}


def evaluate(
    parsed: dict,
    allowlist: list[str],
    skipped_userns: list[tuple[str, str]],
) -> tuple[bool, list[str], dict]:
    """Compare parsed run against allow-list; return (ok, errors, stats)."""
    allow_set = set(allowlist)
    errors: list[str] = []
    actual_failed: set[str] = set()
    actual_passed: set[str] = set()
    tot_passed = tot_failed = tot_ignored = 0

    if not parsed["suites"]:
        errors.append("no test suites executed (possible build failure)")

    for s in parsed["suites"]:
        if s["summary"] is None:
            errors.append(
                f"suite `{s['suite']}` ({s['header']}) produced no `test result:` line (crash/abort)"
            )
            continue
        tot_passed += s["summary"]["passed"]
        tot_failed += s["summary"]["failed"]
        tot_ignored += s["summary"]["ignored"]
        for t in s["failed_tests"]:
            actual_failed.add(f"{s['suite']}::{t}")
        for t in s["passed_tests"]:
            actual_passed.add(f"{s['suite']}::{t}")
        if len(s["failed_tests"]) != s["summary"]["failed"]:
            errors.append(
                f"suite `{s['suite']}` failed count mismatch: parsed {len(s['failed_tests'])} names vs summary {s['summary']['failed']}"
            )

    if parsed["unexpected_skips"]:
        for sk in parsed["unexpected_skips"]:
            errors.append(f"unexpected silent skip output: {sk}")

    unlisted_failures = sorted(actual_failed - allow_set)
    for uf in unlisted_failures:
        errors.append(f"UNLISTED FAILURE: {uf}")

    # Any allow-listed test that is NOT in actual_failed (e.g., started passing or was renamed/deleted)
    # must fail the job unless it was explicitly skipped due to missing userns.
    skipped_set = {f"{s}::{t}" for s, t in skipped_userns}
    stale_entries = sorted((allow_set - actual_failed) - skipped_set)
    for se in stale_entries:
        if se in actual_passed:
            errors.append(f"ALLOW-LISTED TEST NOW PASSES (remove from known-failures.txt): {se}")
        else:
            errors.append(f"STALE ALLOW-LIST ENTRY (did not fail / not found): {se}")

    stats = {
        "suites": len(parsed["suites"]),
        "passed": tot_passed,
        "failed": tot_failed,
        "ignored": tot_ignored,
        "skipped_userns": len(skipped_userns),
        "known_failures": len(actual_failed & allow_set),
        "unlisted_failures": unlisted_failures,
        "stale_entries": stale_entries,
    }
    return len(errors) == 0, errors, stats


def has_userns() -> bool:
    for flags in (["-rn", "true"], ["-rnm", "true"]):
        try:
            r = subprocess.run(["unshare", *flags], capture_output=True, timeout=10)
            if r.returncode != 0:
                return False
        except OSError:
            return False
    return True


def run_cargo(args: list[str], env: dict[str, str], log_fp) -> tuple[int, str]:
    cmd = ["cargo", "test", "--manifest-path", str(MANIFEST), "--locked", "--no-fail-fast", *args]
    print(f"+ {' '.join(cmd)}", flush=True)
    log_fp.write(f"\n=== CMD: {' '.join(cmd)} ===\n")
    log_fp.flush()
    lines: list[str] = []
    proc = subprocess.Popen(
        cmd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    assert proc.stdout is not None
    for line in proc.stdout:
        lines.append(line)
        log_fp.write(line)
        if (
            RUNNING_RE.match(line)
            or DOCTEST_RE.match(line)
            or RESULT_RE.match(line)
            or SKIPPED_LINE_RE.match(line)
        ):
            print(f"  {line.rstrip()}", flush=True)
    rc = proc.wait()
    log_fp.write(f"=== END CMD (rc={rc}) ===\n")
    log_fp.flush()
    return rc, "".join(lines)


def discover_integration_tests() -> list[str]:
    tests_dir = CRATE / "tests"
    return sorted(p.stem for p in tests_dir.glob("*.rs"))


def self_test() -> int:
    sample_ok = """
     Running unittests src/main.rs (target/debug/deps/decaf_hotspot-123)

running 2 tests
test a::pass_one ... ok
test a::fail_known ... FAILED

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
"""
    parsed = parse_cargo_output(sample_ok)
    ok, errs, _ = evaluate(parsed, ["lib::a::fail_known"], [])
    assert ok and not errs, f"expected ok, got {errs}"

    # Unlisted failure must fail
    ok, errs, _ = evaluate(parsed, [], [])
    assert not ok and any("UNLISTED FAILURE: lib::a::fail_known" in e for e in errs), errs

    # Allow-listed test starting to pass must fail
    ok, errs, _ = evaluate(parsed, ["lib::a::fail_known", "lib::a::pass_one"], [])
    assert not ok and any("NOW PASSES" in e and "lib::a::pass_one" in e for e in errs), errs

    # Unexpected skip line must fail
    sample_skip = sample_ok.replace("test a::pass_one ... ok", "skipped: a::pass_one: missing\ntest a::pass_one ... ok")
    ok, errs, _ = evaluate(parse_cargo_output(sample_skip), ["lib::a::fail_known"], [])
    assert not ok and any("unexpected silent skip" in e for e in errs), errs

    # Crashed binary (no test result line) must fail
    sample_crash = "     Running tests/foo.rs (target/debug/deps/foo-1)\nrunning 1 test\nSegmentation fault\n"
    ok, errs, _ = evaluate(parse_cargo_output(sample_crash), [], [])
    assert not ok and any("no `test result:` line" in e for e in errs), errs

    print("run_ci_tests.py: self-test ok")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--allowlist", type=Path, default=ALLOWLIST_PATH)
    ap.add_argument("--test-threads", type=int, default=3)
    ap.add_argument("--log-file", type=Path, default=ROOT / "scratch/ci-hotspot-tests.log")
    ap.add_argument("--simulate-no-userns", action="store_true")
    args = ap.parse_args()

    if args.self_test:
        return self_test()

    allowlist_text = args.allowlist.read_text()
    allowlist = parse_allowlist(allowlist_text)
    print(f"=== Known-failure allow-list ({args.allowlist.relative_to(ROOT)}): {len(allowlist)} entries ===")
    for entry in allowlist:
        print(f"  - {entry}")

    userns_ok = False if args.simulate_no_userns else has_userns()
    skipped_userns: list[tuple[str, str]] = []
    if userns_ok:
        print("user namespaces (unshare -rn / -rnm): AVAILABLE")
    else:
        print("WARNING: Linux user namespaces (unshare -rn / -rnm) UNAVAILABLE on this runner.")
        skipped_userns = list(USERNS_TESTS)
        for suite, tname in skipped_userns:
            print(f"SKIPPED (no user namespaces on runner): {suite}::{tname}")

    env = os.environ.copy()
    env["DECAF_REQUIRE_INPUTS"] = "1"
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    env.setdefault("CARGO_INCREMENTAL", "0")
    env.setdefault("RUST_MIN_STACK", "8388608")
    java_home = env.get("JAVA_HOME")
    if java_home:
        lib_server = str(Path(java_home) / "lib/server")
        prev = env.get("LD_LIBRARY_PATH", "")
        env["LD_LIBRARY_PATH"] = f"{lib_server}:{prev}" if prev else lib_server

    args.log_file.parent.mkdir(parents=True, exist_ok=True)
    combined_chunks: list[str] = []
    special_bins = set(SINGLE_THREAD_BINARIES)
    if skipped_userns:
        special_bins.update(s for s, _ in skipped_userns)

    all_int = discover_integration_tests()
    normal_int = [t for t in all_int if t not in special_bins]

    with args.log_file.open("w") as log_fp:
        # 1. Library unit tests + binary unit tests + doc tests
        rc, out = run_cargo(
            ["--lib", "--bins", "--", "--nocapture", f"--test-threads={args.test_threads}"],
            env,
            log_fp,
        )
        combined_chunks.append(out)
        rc_doc, out_doc = run_cargo(["--doc"], env, log_fp)
        combined_chunks.append(out_doc)

        # 2. All standard integration test binaries
        if normal_int:
            test_flags = []
            for t in normal_int:
                test_flags.extend(["--test", t])
            rc_int, out_int = run_cargo(
                [*test_flags, "--", "--nocapture", f"--test-threads={args.test_threads}"],
                env,
                log_fp,
            )
            combined_chunks.append(out_int)

        # 3. Special integration test binaries (single-threaded or with explicit userns --skip)
        for t in sorted(special_bins):
            if t not in all_int:
                continue
            threads = 1 if t in SINGLE_THREAD_BINARIES else args.test_threads
            extra_skip: list[str] = []
            for s, tname in skipped_userns:
                if s == t:
                    extra_skip.extend(["--skip", tname])
            rc_sp, out_sp = run_cargo(
                ["--test", t, "--", "--nocapture", f"--test-threads={threads}", *extra_skip],
                env,
                log_fp,
            )
            combined_chunks.append(out_sp)

    parsed = parse_cargo_output("\n".join(combined_chunks))
    ok, errors, stats = evaluate(parsed, allowlist, skipped_userns)

    # Print crisp per-suite table
    print("\n=== crates/decaf-hotspot CI test summary ===")
    print(f"{'Suite':30s} {'Pass':>5s} {'Fail':>5s} {'Ign':>5s} {'Time':>10s}")
    for s in parsed["suites"]:
        sm = s["summary"]
        if sm is None:
            print(f"{s['suite']:30s} {'CRASH':>5s}")
        else:
            print(f"{s['suite']:30s} {sm['passed']:5d} {sm['failed']:5d} {sm['ignored']:5d} {sm['time']:>10s}")
    print("-" * 60)
    print(
        f"TOTAL suites={stats['suites']} passed={stats['passed']} failed={stats['failed']} "
        f"(known={stats['known_failures']}, unlisted={len(stats['unlisted_failures'])}) "
        f"ignored={stats['ignored']} skipped_no_userns={stats['skipped_userns']}"
    )

    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a") as sf:
            sf.write("## `crates/decaf-hotspot` test summary\n\n")
            sf.write(
                f"- Suites: {stats['suites']} | Passed: {stats['passed']} | "
                f"Failed: {stats['failed']} (known allow-listed: {stats['known_failures']}) | "
                f"Ignored: {stats['ignored']} | Skipped (no userns): {stats['skipped_userns']}\n"
            )
            if skipped_userns:
                sf.write("\n### Skipped loudly (Linux user namespaces unavailable on runner)\n")
                for suite, tname in skipped_userns:
                    sf.write(f"- `{suite}::{tname}`\n")
            sf.write(f"\n### Known failures allow-list ({len(allowlist)})\n")
            for entry in allowlist:
                sf.write(f"- `{entry}`\n")
            if errors:
                sf.write("\n### Gate errors\n")
                for e in errors:
                    sf.write(f"- {e}\n")

    if not ok:
        print("\nGATE FAILED:", file=sys.stderr)
        for e in errors:
            print(f"  * {e}", file=sys.stderr)
        print(f"Full log: {args.log_file}", file=sys.stderr)
        return 1

    print(f"GATE PASSED (all {stats['known_failures']} failures match allow-list; 0 unlisted; 0 stale).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
