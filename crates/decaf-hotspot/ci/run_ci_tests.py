#!/usr/bin/env python3
"""Run crates/decaf-hotspot CI tests with positive proof for every expected test target.

Positive-proof invariants enforced (cannot exit 0 unless ALL hold):
1. Builds the expected target list from `cargo metadata --no-deps --format-version 1`
   (lib, every bin with test=true, every integration test target including tests/*/main.rs,
   and lib doctests).
2. Compiles all test targets via `cargo test --locked --all-targets --no-run --message-format=json`:
   - Must exit 0 and emit `build-finished` with `success: true`.
   - Every expected compiled test binary must appear in compiler artifacts with an executable
     path that exists and is executable on disk.
3. Enumerates tests in each compiled binary via `<exe> --list --format=terse`, verifying exact
   test counts and checking that any `--skip` name is present and has no substring collision.
4. Executes every compiled test binary directly in its own process group (with per-binary timeout)
   and executes doc-tests via `cargo test --locked --doc` (with timeout):
   - Captures stdout and stderr separately and reads the exact OS process exit status (`rc`).
   - Tracks `running N tests` / `test result:` nesting depth so nested child `current_exe()`
     summaries (depth 2->1) are strictly separated from the parent's own final summary (depth 1->0).
   - Requires for every expected target: it ran, did not time out, did not die on a signal,
     exited 0 (iff status == `ok` and failed == 0) or 101 (iff status == `FAILED` and failed > 0),
     printed its own final parent `test result:` line closing depth to 0 with no trailing stdout
     garbage, agreed with `--list` test count and expected `filtered` count, and produced no
     unexpected `skipped:` lines (on stderr or interleaved in stdout).
5. Enforces exact equality between observed failures and `crates/decaf-hotspot/ci/known-failures.txt`:
   - Any unlisted failure (`actual_failed - allowlist`) fails the job.
   - Any allow-listed test that passes or disappears (`allowlist - actual_failed`) fails the job.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import re
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import time
import uuid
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

# Every pipe the runner reads is decoded this way. Strict decoding would raise inside a reader
# thread on the first byte that is not UTF-8 and silently drop the rest of that stream.
TEXT_PIPES = {"encoding": "utf-8", "errors": "replace"}

RUNNING_TESTS_RE = re.compile(r"^running (\d+) tests?$")
DOCTEST_RE = re.compile(r"^\s*Doc-tests (\S+)")
TEST_LINE_RE = re.compile(r"^test (.+?) \.\.\. (ok|FAILED|ignored)\b")
RESULT_PREFIX_RE = re.compile(r"^test result:")
RESULT_RE = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; (\d+) filtered out; finished in (.+)$"
)
# Catches standalone `skipped: ...` on stderr/stdout AND interleaved `test foo ... skipped: ...`.
SKIPPED_LINE_RE = re.compile(r"(?:^|\.\.\.\s+)skipped:\s+.+")
LIST_TEST_RE = re.compile(r"^(.+): test$")
LIST_BENCH_RE = re.compile(r"^(.+): benchmark$")


@dataclasses.dataclass
class ExpectedTargets:
    package_id: str
    binaries: dict[str, dict]  # suite_id -> {"kind": str, "name": str}
    doctests: list[str]  # e.g. ["doctests:decaf_hotspot"]


@dataclasses.dataclass
class BinaryRunResult:
    suite: str
    returncode: int | None
    stdout: str
    stderr: str
    timed_out: bool = False
    timeout_secs: int = 0
    listed_tests: set[str] | None = None
    expected_skips: list[str] = dataclasses.field(default_factory=list)
    is_doctest: bool = False
    elapsed_secs: float = 0.0
    # Set when the runner could not read the whole of stdout or stderr. The captured text is then
    # incomplete, so nothing parsed from it can be trusted and the suite fails.
    capture_errors: list[str] = dataclasses.field(default_factory=list)


def cargo_base_cmd(toolchain: str | None) -> list[str]:
    if toolchain:
        return ["cargo", f"+{toolchain}"]
    return ["cargo"]


def parse_allowlist(text: str) -> list[str]:
    entries: list[str] = []
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if line:
            entries.append(line)
    return entries


def suite_id_from_cargo_target(target: dict) -> str | None:
    kinds = target.get("kind", [])
    name = target.get("name", "")
    if "lib" in kinds:
        return "lib"
    if "bin" in kinds:
        return f"bin:{name}"
    if "test" in kinds:
        return name
    return None


def parse_metadata_targets(meta: dict, package_name: str = "decaf-hotspot") -> tuple[ExpectedTargets | None, list[str]]:
    errors: list[str] = []
    packages = meta.get("packages", [])
    pkg = next((p for p in packages if p.get("name") == package_name), None)
    if pkg is None:
        return None, [f"cargo metadata did not contain package `{package_name}`"]

    binaries: dict[str, dict] = {}
    doctests: list[str] = []

    def add_binary(suite: str, kind: str, name: str) -> None:
        # Two targets must never share one suite id: the second would replace the first and one
        # binary would then never run (an integration test file named `lib.rs` against the `[lib]`
        # target is the known case).
        if suite in binaries:
            prev = binaries[suite]
            errors.append(
                f"two targets map to suite id `{suite}`: {prev['kind']} target `{prev['name']}` "
                f"and {kind} target `{name}`; rename one of them"
            )
            return
        binaries[suite] = {"kind": kind, "name": name}

    for t in pkg.get("targets", []):
        kinds = t.get("kind", [])
        name = t.get("name", "")
        if "lib" in kinds:
            if t.get("test", True):
                add_binary("lib", "lib", name)
            if t.get("doctest", True):
                doctest_suite = f"doctests:{name.replace('-', '_')}"
                if doctest_suite in doctests:
                    errors.append(f"two targets map to suite id `{doctest_suite}`")
                else:
                    doctests.append(doctest_suite)
        elif "bin" in kinds:
            if t.get("test", True):
                add_binary(f"bin:{name}", "bin", name)
        elif "test" in kinds:
            add_binary(name, "test", name)

    if errors:
        return None, errors
    if not binaries:
        errors.append(f"package `{package_name}` has no test binaries in cargo metadata")
        return None, errors
    return ExpectedTargets(package_id=pkg["id"], binaries=binaries, doctests=doctests), errors


def parse_build_json(
    stdout_text: str,
    stderr_text: str,
    returncode: int,
    expected: ExpectedTargets,
    *,
    check_fs: bool = True,
) -> tuple[dict[str, str], list[str]]:
    """Parse `cargo test --all-targets --no-run --message-format=json` and verify completeness."""
    errors: list[str] = []
    built: dict[str, str] = {}
    compiler_errors: list[str] = []
    build_finished_seen = False
    build_finished_ok = False

    for raw in stdout_text.splitlines():
        line = raw.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            errors.append(f"non-JSON line in cargo --message-format=json output: {line[:120]!r}")
            continue
        if not isinstance(msg, dict):
            errors.append(f"unexpected JSON entry type in cargo build output: {type(msg).__name__}")
            continue

        reason = msg.get("reason")
        if reason == "compiler-message":
            inner = msg.get("message") or {}
            if inner.get("level") == "error":
                target = msg.get("target") or {}
                suite = suite_id_from_cargo_target(target) or target.get("name") or "unknown-target"
                rendered = (inner.get("rendered") or inner.get("message") or "").splitlines()
                headline = rendered[0] if rendered else "compiler error"
                compiler_errors.append(f"compile error in `{suite}`: {headline}")
        elif reason == "compiler-artifact":
            if msg.get("package_id") != expected.package_id:
                continue
            profile = msg.get("profile") or {}
            if not profile.get("test", False):
                continue
            target = msg.get("target") or {}
            suite = suite_id_from_cargo_target(target)
            if suite is None:
                continue
            exe = msg.get("executable")
            if not isinstance(exe, str) or not exe:
                errors.append(f"compiled artifact for suite `{suite}` had no executable path")
                continue
            if suite in built and built[suite] != exe:
                errors.append(
                    f"two compiled test binaries map to suite id `{suite}`: {built[suite]} and {exe}"
                )
                continue
            built[suite] = exe
        elif reason == "build-finished":
            build_finished_seen = True
            build_finished_ok = bool(msg.get("success", False))

    if compiler_errors:
        errors.extend(compiler_errors)
    if returncode != 0:
        tail = [ln.strip() for ln in stderr_text.splitlines() if ln.strip()][-3:]
        detail = f" ({' | '.join(tail)})" if tail else ""
        errors.append(f"cargo test --no-run compile failed with rc={returncode}{detail}")
    if not build_finished_seen:
        errors.append("cargo test --no-run did not emit a `build-finished` JSON record")
    elif not build_finished_ok:
        errors.append("cargo test --no-run emitted `build-finished` with success=false")

    for suite in sorted(expected.binaries):
        if suite not in built:
            errors.append(f"missing compiled test binary for expected suite `{suite}`")
        elif check_fs:
            exe = built[suite]
            if not (os.path.isfile(exe) and os.access(exe, os.X_OK)):
                errors.append(f"compiled test binary for suite `{suite}` is missing or not executable: {exe}")

    return built, errors


def parse_list_output(suite: str, stdout_text: str, returncode: int) -> tuple[set[str] | None, list[str]]:
    if returncode != 0:
        return None, [f"suite `{suite}` `--list --format=terse` failed with rc={returncode}"]
    tests: set[str] = set()
    for raw in stdout_text.splitlines():
        line = raw.strip()
        if not line:
            continue
        m = LIST_TEST_RE.match(line)
        if m:
            tests.add(m.group(1))
            continue
        if LIST_BENCH_RE.match(line):
            continue
        return None, [f"suite `{suite}` `--list --format=terse` produced unknown line: {line!r}"]
    if not tests and not suite.startswith("bin:"):
        # A library or integration test binary with no tests at all is what a wrong `cfg` leaves
        # behind: it would run, print `0 passed` and look green. Only a `[[bin]]` target's own
        # unit-test binary may be empty.
        return None, [f"suite `{suite}` lists no tests; only a `bin:` suite may be empty"]
    return tests, []


def validate_skips_for_suite(suite: str, listed_tests: set[str], expected_skips: list[str]) -> list[str]:
    errors: list[str] = []
    for skip_name in expected_skips:
        if skip_name not in listed_tests:
            errors.append(f"suite `{suite}` skip target `{skip_name}` not found in `--list` output")
            continue
        # NB1: libtest `--skip` is a substring filter, so prove it matches no other test.
        collisions = sorted(t for t in listed_tests if t != skip_name and skip_name in t)
        if collisions:
            errors.append(
                f"suite `{suite}` `--skip {skip_name}` would also substring-match other test(s): {collisions}"
            )
    return errors


def _format_signal(rc: int) -> str:
    sig_num = -rc
    try:
        return f"signal {sig_num} ({signal.Signals(sig_num).name})"
    except ValueError:
        return f"signal {sig_num}"


def parse_suite_run(run: BinaryRunResult) -> dict:
    """Strictly parse and validate one binary or doctest run. Pure function for self-tests."""
    suite = run.suite
    errors: list[str] = []
    unexpected_skips: list[str] = []

    for capture_error in run.capture_errors:
        errors.append(f"suite `{suite}` output was not captured in full: {capture_error}")

    if run.timed_out:
        errors.append(f"suite `{suite}` timed out after {run.timeout_secs}s")
        return {
            "suite": suite,
            "summary": None,
            "failed_tests": set(),
            "passed_tests": set(),
            "ignored_tests": set(),
            "errors": errors,
            "unexpected_skips": unexpected_skips,
            "returncode": run.returncode,
            "timed_out": True,
        }

    if run.returncode is None:
        errors.append(f"suite `{suite}` process exit status was not read")
    elif run.returncode < 0:
        errors.append(f"suite `{suite}` terminated abnormally by {_format_signal(run.returncode)}")
    elif run.returncode not in (0, 101):
        errors.append(f"suite `{suite}` exited with unexpected status {run.returncode} (expected 0 or 101)")

    # NB2: Check both stdout and stderr for standalone or interleaved `skipped:` lines.
    for stream_name, text in (("stdout", run.stdout), ("stderr", run.stderr)):
        for line in text.splitlines():
            if SKIPPED_LINE_RE.search(line):
                unexpected_skips.append(f"{suite} ({stream_name}): {line.strip()}")

    if run.is_doctest:
        crate_name = suite.split(":", 1)[1] if ":" in suite else suite
        doctest_header_seen = False
        for text in (run.stderr, run.stdout):
            for line in text.splitlines():
                m = DOCTEST_RE.match(line)
                if m and m.group(1) == crate_name:
                    doctest_header_seen = True
                    break
            if doctest_header_seen:
                break
        if not doctest_header_seen:
            errors.append(f"suite `{suite}` did not emit expected `Doc-tests {crate_name}` header")

    depth = 0
    seen_parent_start = False
    parent_running_count: int | None = None
    parent_summary: dict | None = None
    child_summaries: list[dict] = []
    trailing_lines: list[str] = []
    unknown_result_lines: list[str] = []
    in_failures_list = False
    parent_failures_section: set[str] = set()
    observed_passed: set[str] = set()
    observed_failed: set[str] = set()
    observed_ignored: set[str] = set()

    for raw_line in run.stdout.splitlines():
        line = raw_line.rstrip("\r")
        if parent_summary is not None:
            if line.strip():
                trailing_lines.append(line)
            continue

        m = RUNNING_TESTS_RE.match(line)
        if m:
            depth += 1
            in_failures_list = False
            if depth == 1:
                seen_parent_start = True
                parent_running_count = int(m.group(1))
            continue

        if RESULT_PREFIX_RE.match(line):
            m = RESULT_RE.match(line)
            if not m:
                unknown_result_lines.append(line)
                continue
            if depth == 0:
                errors.append(
                    f"suite `{suite}` emitted `test result:` with no matching `running N tests` header (unknown output format)"
                )
                continue
            depth -= 1
            in_failures_list = False
            summary_obj = {
                "status": m.group(1),
                "passed": int(m.group(2)),
                "failed": int(m.group(3)),
                "ignored": int(m.group(4)),
                "measured": int(m.group(5)),
                "filtered": int(m.group(6)),
                "time": m.group(7),
            }
            if depth == 0:
                parent_summary = summary_obj
            else:
                child_summaries.append(summary_obj)
            continue

        if depth == 1:
            if line == "failures:":
                in_failures_list = True
                parent_failures_section = set()
                continue
            if in_failures_list:
                if line.startswith("    ") and line.strip() and not line.strip().startswith("---- "):
                    parent_failures_section.add(line.strip())
                    continue
                if line.strip() != "":
                    in_failures_list = False

        if depth >= 1:
            m = TEST_LINE_RE.match(line)
            if m:
                tname, outcome = m.group(1), m.group(2)
                if outcome == "ok":
                    observed_passed.add(tname)
                elif outcome == "FAILED":
                    observed_failed.add(tname)
                elif outcome == "ignored":
                    observed_ignored.add(tname)

    if unknown_result_lines:
        errors.append(
            f"suite `{suite}` emitted unrecognized `test result:` format: {unknown_result_lines[0]!r}"
        )

    if not seen_parent_start:
        errors.append(f"suite `{suite}` emitted no `running N tests` header (crash or unknown output format)")
    elif parent_summary is None or depth != 0:
        if child_summaries:
            errors.append(
                f"suite `{suite}` parent process emitted no final `test result:` summary "
                f"(saw {len(child_summaries)} nested child summary line(s); unclosed depth={depth}, rc={run.returncode})"
            )
        else:
            errors.append(
                f"suite `{suite}` emitted no `test result:` summary (unclosed depth={depth}, rc={run.returncode})"
            )

    if trailing_lines:
        errors.append(
            f"suite `{suite}` emitted unexpected stdout after parent `test result:` summary: {trailing_lines[0]!r}"
        )

    failed_tests: set[str] = set()
    passed_tests: set[str] = set(observed_passed)
    ignored_tests: set[str] = set(observed_ignored)

    if parent_summary is not None:
        status = parent_summary["status"]
        n_passed = parent_summary["passed"]
        n_failed = parent_summary["failed"]
        n_ignored = parent_summary["ignored"]
        n_filtered = parent_summary["filtered"]

        if status == "ok":
            if n_failed != 0:
                errors.append(f"suite `{suite}` summary status `ok` disagrees with failed={n_failed}")
            if run.returncode is not None and run.returncode != 0:
                errors.append(
                    f"suite `{suite}` summary status `ok` disagrees with process exit code {run.returncode}"
                )
        elif status == "FAILED":
            if n_failed == 0:
                errors.append(f"suite `{suite}` summary status `FAILED` disagrees with failed=0")
            if run.returncode is not None and run.returncode != 101:
                errors.append(
                    f"suite `{suite}` summary status `FAILED` disagrees with process exit code {run.returncode}"
                )

        counted_run = n_passed + n_failed + n_ignored
        if parent_running_count is not None and counted_run != parent_running_count:
            errors.append(
                f"suite `{suite}` header `running {parent_running_count}` disagrees with summary "
                f"passed+failed+ignored={counted_run}"
            )

        if n_filtered != len(run.expected_skips):
            errors.append(
                f"suite `{suite}` filtered out count ({n_filtered}) != expected skips ({len(run.expected_skips)})"
            )

        if run.listed_tests is not None:
            total_accounted = counted_run + n_filtered
            if total_accounted != len(run.listed_tests):
                errors.append(
                    f"suite `{suite}` summary total ({total_accounted}) disagrees with `--list` count ({len(run.listed_tests)})"
                )

        if n_failed > 0:
            failed_tests = set(parent_failures_section)
            if len(failed_tests) != n_failed:
                errors.append(
                    f"suite `{suite}` failed count mismatch: parsed {len(failed_tests)} names in `failures:` "
                    f"vs summary failed={n_failed}"
                )
            if run.listed_tests is not None:
                unknown_names = sorted(failed_tests - run.listed_tests)
                if unknown_names:
                    errors.append(
                        f"suite `{suite}` reported failed test name(s) not in `--list`: {unknown_names}"
                    )
        else:
            failed_tests = set()

        # In sequential mode (`--test-threads=1` or 1-test binary with child re-exec), libtest
        # may split `test foo ... ` and `ok` across child lines, so also infer passed names from
        # `--list` minus failed/ignored/skipped when the summary itself is verified.
        if run.listed_tests is not None and n_failed == 0 and n_ignored == 0 and n_filtered == 0:
            passed_tests.update(run.listed_tests)

    return {
        "suite": suite,
        "summary": parent_summary,
        "failed_tests": failed_tests,
        "passed_tests": passed_tests,
        "ignored_tests": ignored_tests,
        "errors": errors,
        "unexpected_skips": unexpected_skips,
        "returncode": run.returncode,
        "timed_out": run.timed_out,
    }


def evaluate_runs(
    expected_suites: list[str],
    runs: list[BinaryRunResult],
    allowlist: list[str],
    skipped_userns: list[tuple[str, str]],
) -> tuple[bool, list[str], dict, list[dict]]:
    """Validate completeness across all expected suites and exact allow-list equality."""
    errors: list[str] = []
    parsed_suites: list[dict] = []
    seen_suites: set[str] = set()

    if not expected_suites:
        errors.append("no expected test suites were discovered")

    for run in runs:
        if run.suite in seen_suites:
            errors.append(f"duplicate execution result for suite `{run.suite}`")
        seen_suites.add(run.suite)
        ps = parse_suite_run(run)
        parsed_suites.append(ps)
        errors.extend(ps["errors"])
        for sk in ps["unexpected_skips"]:
            errors.append(f"unexpected silent skip output: {sk}")

    expected_set = set(expected_suites)
    for missing in sorted(expected_set - seen_suites):
        errors.append(f"expected suite `{missing}` did not run (missing result)")
    for extra in sorted(seen_suites - expected_set):
        errors.append(f"unexpected suite `{extra}` ran that was not in expected targets")

    allow_set = set(allowlist)
    actual_failed: set[str] = set()
    actual_passed: set[str] = set()
    tot_passed = tot_failed = tot_ignored = 0

    for ps in parsed_suites:
        sm = ps["summary"]
        if sm is not None:
            tot_passed += sm["passed"]
            tot_failed += sm["failed"]
            tot_ignored += sm["ignored"]
        for t in ps["failed_tests"]:
            actual_failed.add(f"{ps['suite']}::{t}")
        for t in ps["passed_tests"]:
            actual_passed.add(f"{ps['suite']}::{t}")

    unlisted_failures = sorted(actual_failed - allow_set)
    for uf in unlisted_failures:
        errors.append(f"UNLISTED FAILURE: {uf}")

    skipped_set = {f"{s}::{t}" for s, t in skipped_userns}
    stale_entries = sorted((allow_set - actual_failed) - skipped_set)
    for se in stale_entries:
        if se in actual_passed:
            errors.append(f"ALLOW-LISTED TEST NOW PASSES (remove from known-failures.txt): {se}")
        else:
            errors.append(f"STALE ALLOW-LIST ENTRY (did not fail / not found): {se}")

    stats = {
        "expected_suites": len(expected_suites),
        "suites": len(parsed_suites),
        "passed": tot_passed,
        "failed": tot_failed,
        "ignored": tot_ignored,
        "skipped_userns": len(skipped_userns),
        "known_failures": len(actual_failed & allow_set),
        "unlisted_failures": unlisted_failures,
        "stale_entries": stale_entries,
    }
    return len(errors) == 0, errors, stats, parsed_suites


def has_userns() -> bool:
    for flags in (["-rn", "true"], ["-rnm", "true"]):
        try:
            r = subprocess.run(["unshare", *flags], capture_output=True, timeout=10)
            if r.returncode != 0:
                return False
        except OSError:
            return False
    return True


def _run_process_captured(
    cmd: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    timeout_secs: int,
    log_fp,
    echo_prefix: str,
) -> tuple[int | None, str, str, bool, float, list[str]]:
    """Run a subprocess in its own process group, capturing stdout and stderr separately.

    The last element of the result lists every way the capture itself went wrong (a reader thread
    that raised, or one that had not reached end of stream when the process was done). Output is
    decoded as UTF-8 with replacement: a byte that is not UTF-8 must not end the read.
    """
    t0 = time.monotonic()
    log_lock = threading.Lock()
    with log_lock:
        log_fp.write(f"\n=== CMD: {' '.join(cmd)} ===\n")
        log_fp.flush()

    proc = subprocess.Popen(
        cmd,
        cwd=str(cwd),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        **TEXT_PIPES,
        start_new_session=True,
    )
    assert proc.stdout is not None and proc.stderr is not None

    out_lines: list[str] = []
    err_lines: list[str] = []
    capture_errors: list[str] = []

    def pump(stream, bucket: list[str], tag: str) -> None:
        try:
            for line in stream:
                bucket.append(line)
                with log_lock:
                    log_fp.write(line)
                if (
                    RESULT_PREFIX_RE.match(line)
                    or DOCTEST_RE.match(line)
                    or SKIPPED_LINE_RE.search(line)
                ):
                    print(f"  [{echo_prefix} {tag}] {line.rstrip()}", flush=True)
        except Exception as exc:  # noqa: BLE001 - any failure here means lost output
            with log_lock:
                capture_errors.append(f"reading std{tag} failed: {type(exc).__name__}: {exc}")
        finally:
            stream.close()

    t_out = threading.Thread(target=pump, args=(proc.stdout, out_lines, "out"), daemon=True)
    t_err = threading.Thread(target=pump, args=(proc.stderr, err_lines, "err"), daemon=True)
    t_out.start()
    t_err.start()

    timed_out = False
    try:
        rc = proc.wait(timeout=timeout_secs)
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            pass
        rc = None

    t_out.join(timeout=10)
    t_err.join(timeout=10)
    if t_out.is_alive() or t_err.is_alive():
        # The process is gone but something it started still holds a pipe. Everything the process
        # itself wrote has been read; end its process group so the readers reach end of stream.
        with log_lock:
            log_fp.write("=== NOTE: a pipe stayed open after the process ended; ending its process group ===\n")
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass
        t_out.join(timeout=10)
        t_err.join(timeout=10)
    elapsed = time.monotonic() - t0
    with log_lock:
        for thread, tag in ((t_out, "out"), (t_err, "err")):
            if thread.is_alive():
                capture_errors.append(f"std{tag} never reached end of stream")
        log_fp.write(f"=== END CMD (rc={rc}, timed_out={timed_out}, elapsed={elapsed:.2f}s) ===\n")
        for capture_error in capture_errors:
            log_fp.write(f"=== CAPTURE ERROR: {capture_error} ===\n")
        log_fp.flush()
        out_text, err_text, capture_errors_now = "".join(out_lines), "".join(err_lines), list(capture_errors)
    return rc, out_text, err_text, timed_out, elapsed, capture_errors_now


def discover_and_build(
    cargo_cmd: list[str],
    manifest: Path,
    env: dict[str, str],
    log_fp,
) -> tuple[ExpectedTargets | None, dict[str, str], list[str]]:
    meta_cmd = [*cargo_cmd, "metadata", "--manifest-path", str(manifest), "--locked", "--no-deps", "--format-version", "1"]
    print(f"+ {' '.join(meta_cmd)}", flush=True)
    meta_res = subprocess.run(meta_cmd, env=env, capture_output=True, timeout=120, **TEXT_PIPES)
    log_fp.write(f"\n=== CMD: {' '.join(meta_cmd)} (rc={meta_res.returncode}) ===\n")
    if meta_res.stderr:
        log_fp.write(meta_res.stderr)
    log_fp.flush()
    if meta_res.returncode != 0:
        return None, {}, [f"cargo metadata failed (rc={meta_res.returncode}): {meta_res.stderr.strip()}"]
    try:
        meta = json.loads(meta_res.stdout)
    except json.JSONDecodeError as exc:
        return None, {}, [f"cargo metadata returned invalid JSON: {exc}"]

    expected, meta_errors = parse_metadata_targets(meta)
    if meta_errors or expected is None:
        return None, {}, meta_errors

    build_cmd = [
        *cargo_cmd,
        "test",
        "--manifest-path",
        str(manifest),
        "--locked",
        "--all-targets",
        "--no-run",
        "--message-format=json",
    ]
    print(f"+ {' '.join(build_cmd)}", flush=True)
    log_fp.write(f"\n=== CMD: {' '.join(build_cmd)} ===\n")
    log_fp.flush()
    proc = subprocess.Popen(
        build_cmd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        **TEXT_PIPES,
        start_new_session=True,
    )
    assert proc.stdout is not None and proc.stderr is not None
    out_lines: list[str] = []
    err_lines: list[str] = []
    capture_errors: list[str] = []

    def pump_build_err() -> None:
        try:
            for line in proc.stderr:
                err_lines.append(line)
                log_fp.write(line)
                s = line.strip()
                if s.startswith(("Compiling ", "Finished ", "error")):
                    print(f"  {s}", flush=True)
        except Exception as exc:  # noqa: BLE001 - any failure here means lost output
            capture_errors.append(f"reading the build's stderr failed: {type(exc).__name__}: {exc}")
        finally:
            proc.stderr.close()

    t_err = threading.Thread(target=pump_build_err, daemon=True)
    t_err.start()
    for line in proc.stdout:
        out_lines.append(line)
    proc.stdout.close()
    rc = proc.wait()
    t_err.join(timeout=10)
    if t_err.is_alive():
        capture_errors.append("the build's stderr was still open 10s after cargo ended")
    log_fp.write(f"=== END BUILD (rc={rc}) ===\n")
    log_fp.flush()

    built, build_errors = parse_build_json("".join(out_lines), "".join(list(err_lines)), rc, expected, check_fs=True)
    build_errors.extend(f"cargo test --no-run output was not captured in full: {e}" for e in capture_errors)
    return expected, built, build_errors


def run_test_binary(
    suite: str,
    exe: str,
    *,
    cwd: Path,
    env: dict[str, str],
    threads: int,
    expected_skips: list[str],
    timeout_secs: int,
    log_fp,
) -> tuple[BinaryRunResult, list[str]]:
    pre_errors: list[str] = []
    # Enumerate tests first via --list --format=terse
    try:
        list_res = subprocess.run(
            [exe, "--list", "--format=terse"],
            cwd=str(cwd),
            env=env,
            capture_output=True,
            timeout=30,
            **TEXT_PIPES,
        )
        listed_tests, list_errors = parse_list_output(suite, list_res.stdout, list_res.returncode)
    except subprocess.TimeoutExpired:
        listed_tests, list_errors = None, [f"suite `{suite}` `--list --format=terse` timed out"]
    except OSError as exc:
        listed_tests, list_errors = None, [f"suite `{suite}` failed to execute `--list`: {exc}"]

    pre_errors.extend(list_errors)
    if listed_tests is not None and expected_skips:
        pre_errors.extend(validate_skips_for_suite(suite, listed_tests, expected_skips))

    cmd = [exe, "--nocapture", f"--test-threads={threads}"]
    for skip_name in expected_skips:
        cmd.extend(["--skip", skip_name])

    bin_env = env.copy()
    bin_env["CARGO_MANIFEST_DIR"] = str(cwd)
    bin_env["DECAF_CI_PARENT_RUN_ID"] = str(uuid.uuid4())
    print(f"+ [{suite}] {' '.join(cmd)}", flush=True)
    rc, out, err, timed_out, elapsed, capture_errors = _run_process_captured(
        cmd,
        cwd=cwd,
        env=bin_env,
        timeout_secs=timeout_secs,
        log_fp=log_fp,
        echo_prefix=suite,
    )
    return (
        BinaryRunResult(
            suite=suite,
            returncode=rc,
            stdout=out,
            stderr=err,
            timed_out=timed_out,
            timeout_secs=timeout_secs,
            listed_tests=listed_tests,
            expected_skips=list(expected_skips),
            is_doctest=False,
            elapsed_secs=elapsed,
            capture_errors=capture_errors,
        ),
        pre_errors,
    )


def run_doctests(
    suite: str,
    cargo_cmd: list[str],
    manifest: Path,
    *,
    cwd: Path,
    env: dict[str, str],
    timeout_secs: int,
    log_fp,
) -> BinaryRunResult:
    cmd = [*cargo_cmd, "test", "--manifest-path", str(manifest), "--locked", "--doc"]
    print(f"+ [{suite}] {' '.join(cmd)}", flush=True)
    rc, out, err, timed_out, elapsed, capture_errors = _run_process_captured(
        cmd,
        cwd=cwd,
        env=env,
        timeout_secs=timeout_secs,
        log_fp=log_fp,
        echo_prefix=suite,
    )
    return BinaryRunResult(
        suite=suite,
        returncode=rc,
        stdout=out,
        stderr=err,
        timed_out=timed_out,
        timeout_secs=timeout_secs,
        listed_tests=None,
        expected_skips=[],
        is_doctest=True,
        elapsed_secs=elapsed,
        capture_errors=capture_errors,
    )


def ordered_binary_suites(binaries: dict[str, dict]) -> list[str]:
    libs = [s for s in sorted(binaries) if s == "lib"]
    bins = [s for s in sorted(binaries) if s.startswith("bin:")]
    tests = [s for s in sorted(binaries) if s != "lib" and not s.startswith("bin:")]
    return libs + bins + tests


# ---------------------------------------------------------------------------
# Self-tests (plain Python, no cargo required)
# ---------------------------------------------------------------------------

def _make_fake_exe(path: Path, body: str) -> Path:
    path.write_text("#!/usr/bin/env python3\n" + body)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


def self_test() -> int:
    print("=== Running run_ci_tests.py self-tests (plain Python, no cargo) ===", flush=True)
    cases_passed: list[str] = []

    def check(name: str, cond: bool, detail: str = "") -> None:
        if not cond:
            raise AssertionError(f"self-test FAILED [{name}]: {detail}")
        cases_passed.append(name)
        print(f"  PASS: {name}", flush=True)

    # 1. Pure parser / evaluator tests on recorded outputs
    expected = ExpectedTargets(
        package_id="decaf-hotspot 0.0.0",
        binaries={
            "lib": {"kind": "lib", "name": "decaf_hotspot"},
            "bin:decaf-hotspot": {"kind": "bin", "name": "decaf-hotspot"},
            "facts_mutation": {"kind": "test", "name": "facts_mutation"},
            "threads_pool_survivor": {"kind": "test", "name": "threads_pool_survivor"},
        },
        doctests=["doctests:decaf_hotspot"],
    )

    # 1a. Compile failure in --no-run JSON
    compile_err_json = "\n".join([
        json.dumps({
            "reason": "compiler-message",
            "package_id": "decaf-hotspot 0.0.0",
            "target": {"kind": ["test"], "name": "facts_mutation"},
            "message": {"level": "error", "message": "expected `;`", "rendered": "error: expected `;`"},
        }),
        json.dumps({"reason": "build-finished", "success": False}),
    ])
    _, b_errs = parse_build_json(compile_err_json, "error: could not compile `decaf-hotspot`", 101, expected, check_fs=False)
    check(
        "compile_failure_in_build_json",
        bool(b_errs) and any("facts_mutation" in e for e in b_errs),
        str(b_errs),
    )

    # 1b. Missing binary in --no-run JSON (even if cargo exited 0 and build-finished=true)
    missing_bin_json = "\n".join([
        json.dumps({
            "reason": "compiler-artifact",
            "package_id": "decaf-hotspot 0.0.0",
            "profile": {"test": True},
            "target": {"kind": ["lib"], "name": "decaf_hotspot"},
            "executable": "/fake/lib",
        }),
        json.dumps({
            "reason": "compiler-artifact",
            "package_id": "decaf-hotspot 0.0.0",
            "profile": {"test": True},
            "target": {"kind": ["bin"], "name": "decaf-hotspot"},
            "executable": "/fake/bin",
        }),
        json.dumps({
            "reason": "compiler-artifact",
            "package_id": "decaf-hotspot 0.0.0",
            "profile": {"test": True},
            "target": {"kind": ["test"], "name": "threads_pool_survivor"},
            "executable": "/fake/threads_pool_survivor",
        }),
        json.dumps({"reason": "build-finished", "success": True}),
    ])
    _, b_errs = parse_build_json(missing_bin_json, "", 0, expected, check_fs=False)
    check(
        "missing_binary_in_build_json",
        bool(b_errs) and any("facts_mutation" in e for e in b_errs),
        str(b_errs),
    )

    # 1c. Happy path including valid nested child current_exe() output + known failure + doctest
    valid_nested_stdout = (
        "\nrunning 1 test\n"
        "test pool_survivor ... \n"
        "running 1 test\n"
        "test pool_survivor ... ok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.12s\n\n"
        "ok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.23s\n"
    )
    lib_known_fail_stdout = (
        "\nrunning 2 tests\n"
        "test a::pass_one ... ok\n"
        "test a::fail_known ... FAILED\n\n"
        "failures:\n\n"
        "---- a::fail_known stdout ----\n"
        "assertion failed\n\n"
        "failures:\n"
        "    a::fail_known\n\n"
        "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s\n"
    )
    bin_zero_stdout = (
        "\nrunning 0 tests\n\n"
        "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
    )
    doctest_stdout = (
        "\nrunning 1 test\n"
        "test crates/decaf-hotspot/src/vm.rs - vm::Vm (line 14) - compile fail ... ok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.04s\n"
    )
    happy_runs = [
        BinaryRunResult("lib", 101, lib_known_fail_stdout, "", listed_tests={"a::pass_one", "a::fail_known"}),
        BinaryRunResult("bin:decaf-hotspot", 0, bin_zero_stdout, "", listed_tests=set()),
        BinaryRunResult("threads_pool_survivor", 0, valid_nested_stdout, "", listed_tests={"pool_survivor"}),
        BinaryRunResult("doctests:decaf_hotspot", 0, doctest_stdout, "   Doc-tests decaf_hotspot\n", is_doctest=True),
    ]
    ok, errs, stats, _ = evaluate_runs(
        ["lib", "bin:decaf-hotspot", "threads_pool_survivor", "doctests:decaf_hotspot"],
        happy_runs,
        ["lib::a::fail_known"],
        [],
    )
    check("happy_path_with_nested_child_and_known_failure", ok and not errs and stats["passed"] == 3, str(errs))

    # 1d. Missing expected suite at evaluation time
    ok, errs, _, _ = evaluate_runs(
        ["lib", "bin:decaf-hotspot", "facts_mutation", "threads_pool_survivor", "doctests:decaf_hotspot"],
        happy_runs,
        ["lib::a::fail_known"],
        [],
    )
    check("missing_expected_suite_fails", not ok and any("facts_mutation" in e for e in errs), str(errs))

    # 1e. Crash / signal with no summary (SIGSEGV)
    crash_run = BinaryRunResult("facts_mutation", -signal.SIGSEGV, "\nrunning 1 test\n", "Segmentation fault\n", listed_tests={"t1"})
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [crash_run], [], [])
    check(
        "crash_signal_no_summary",
        not ok and any("facts_mutation" in e and "SIGSEGV" in e for e in errs),
        str(errs),
    )

    # 1f. B2: Parent crashes (SIGSEGV) AFTER child current_exe() printed `test result: ok.`
    child_ok_then_parent_crash = (
        "\nrunning 1 test\n"
        "test pool_survivor ... \n"
        "running 1 test\n"
        "test pool_survivor ... ok\n\n"
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.12s\n\n"
    )
    b2_sigsegv = BinaryRunResult("threads_pool_survivor", -signal.SIGSEGV, child_ok_then_parent_crash, "", listed_tests={"pool_survivor"})
    ok, errs, _, _ = evaluate_runs(["threads_pool_survivor"], [b2_sigsegv], [], [])
    check(
        "parent_crash_after_child_ok_sigsegv",
        not ok
        and any("threads_pool_survivor" in e and "nested child summary" in e for e in errs)
        and any("threads_pool_survivor" in e and "SIGSEGV" in e for e in errs),
        str(errs),
    )

    # 1g. B2: Even if parent somehow exited 0 after only child printed `test result: ok.`
    b2_rc0 = BinaryRunResult("threads_pool_survivor", 0, child_ok_then_parent_crash, "", listed_tests={"pool_survivor"})
    ok, errs, _, _ = evaluate_runs(["threads_pool_survivor"], [b2_rc0], [], [])
    check(
        "parent_missing_summary_after_child_ok_even_rc0",
        not ok and any("threads_pool_survivor" in e and "nested child summary" in e for e in errs),
        str(errs),
    )

    # 1h. Timeout
    timeout_run = BinaryRunResult("threads_timing", None, "\nrunning 1 test\n", "", timed_out=True, timeout_secs=30, listed_tests={"t1"})
    ok, errs, _, _ = evaluate_runs(["threads_timing"], [timeout_run], [], [])
    check("timeout_fails_naming_binary", not ok and any("threads_timing" in e and "timed out" in e for e in errs), str(errs))

    # 1i. Output with no summary (rc=0)
    no_summary_run = BinaryRunResult("facts_mutation", 0, "\nrunning 1 test\ntest t1 ... ok\n", "", listed_tests={"t1"})
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [no_summary_run], [], [])
    check("no_summary_even_rc0", not ok and any("facts_mutation" in e and "no `test result:` summary" in e for e in errs), str(errs))

    # 1j. Unknown output format (mangled summary, missing running header, trailing stdout)
    bad_fmt_1 = BinaryRunResult("facts_mutation", 0, "\nrunning 1 test\ntest result: WEIRD 1 pass\n", "", listed_tests={"t1"})
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [bad_fmt_1], [], [])
    check("unknown_output_format_mangled_result", not ok and any("facts_mutation" in e and "unrecognized `test result:`" in e for e in errs), str(errs))

    bad_fmt_2 = BinaryRunResult("facts_mutation", 0, "hello world\n", "", listed_tests={"t1"})
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [bad_fmt_2], [], [])
    check("unknown_output_format_no_header", not ok and any("facts_mutation" in e and "no `running N tests`" in e for e in errs), str(errs))

    bad_fmt_3 = BinaryRunResult(
        "facts_mutation",
        0,
        "\nrunning 1 test\ntest t1 ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\nTRAILING GARBAGE\n",
        "",
        listed_tests={"t1"},
    )
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [bad_fmt_3], [], [])
    check("trailing_stdout_after_summary", not ok and any("facts_mutation" in e and "unexpected stdout after" in e for e in errs), str(errs))

    # 1k. Status vs exit code disagreement
    rc_mismatch = BinaryRunResult(
        "facts_mutation",
        101,
        "\nrunning 1 test\ntest t1 ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
        "",
        listed_tests={"t1"},
    )
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [rc_mismatch], [], [])
    check("status_ok_disagrees_with_rc_101", not ok and any("facts_mutation" in e and "disagrees with process exit code 101" in e for e in errs), str(errs))

    # 1l. Unlisted failure & allow-listed test starting to pass
    ok, errs, _, _ = evaluate_runs(["lib"], [happy_runs[0]], [], [])
    check("unlisted_failure_rejected", not ok and any("UNLISTED FAILURE: lib::a::fail_known" in e for e in errs), str(errs))

    ok, errs, _, _ = evaluate_runs(["lib"], [happy_runs[0]], ["lib::a::fail_known", "lib::a::pass_one"], [])
    check("known_failure_now_passes_rejected", not ok and any("NOW PASSES" in e and "lib::a::pass_one" in e for e in errs), str(errs))

    # 1m. NB1: filtered count mismatch & skip substring collision
    bad_filtered = BinaryRunResult(
        "fabric_entrypoints",
        0,
        "\nrunning 1 test\ntest keep ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.01s\n",
        "",
        listed_tests={"keep", "skip_a", "skip_b"},
        expected_skips=["skip_a"],
    )
    ok, errs, _, _ = evaluate_runs(["fabric_entrypoints"], [bad_filtered], [], [("fabric_entrypoints", "skip_a")])
    check("nb1_filtered_count_mismatch", not ok and any("fabric_entrypoints" in e and "filtered out count" in e for e in errs), str(errs))

    coll_errs = validate_skips_for_suite("fabric_entrypoints", {"foo", "foo_extra"}, ["foo"])
    check("nb1_skip_substring_collision", bool(coll_errs) and any("foo_extra" in e for e in coll_errs), str(coll_errs))

    # 1n. NB2: interleaved `skipped:` on stdout AND standalone on stderr
    interleaved_skip = BinaryRunResult(
        "facts_mutation",
        0,
        "\nrunning 1 test\ntest bar ... skipped: bar: missing\ntest bar ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
        "",
        listed_tests={"bar"},
    )
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [interleaved_skip], [], [])
    check("nb2_interleaved_skipped_line_caught", not ok and any("unexpected silent skip" in e and "facts_mutation" in e for e in errs), str(errs))

    # 1r. A library or integration test binary that lists no tests is an error; a `bin:` suite may be empty
    listed, list_errs = parse_list_output("facts_mutation", "\n", 0)
    check("empty_integration_suite_is_an_error", listed is None and any("lists no tests" in e for e in list_errs), str(list_errs))
    listed, list_errs = parse_list_output("lib", "", 0)
    check("empty_lib_suite_is_an_error", listed is None and any("lists no tests" in e for e in list_errs), str(list_errs))
    listed, list_errs = parse_list_output("bin:decaf-hotspot", "", 0)
    check("empty_bin_suite_is_allowed", listed == set() and not list_errs, str(list_errs))

    # 1p. Two targets with one suite id (an integration test file named `lib.rs`) must be an error
    dup_meta = {
        "packages": [{
            "id": "decaf-hotspot 0.0.0",
            "name": "decaf-hotspot",
            "targets": [
                {"name": "decaf_hotspot", "kind": ["lib"], "test": True, "doctest": True},
                {"name": "lib", "kind": ["test"], "test": True},
            ],
        }]
    }
    dup_expected, dup_errors = parse_metadata_targets(dup_meta)
    check(
        "duplicate_suite_id_in_metadata_is_an_error",
        dup_expected is None and any("two targets map to suite id `lib`" in e for e in dup_errors),
        str(dup_errors),
    )
    dup_build_json = "\n".join([
        json.dumps({"reason": "compiler-artifact", "package_id": "decaf-hotspot 0.0.0", "profile": {"test": True},
                    "target": {"kind": ["lib"], "name": "decaf_hotspot"}, "executable": "/x/lib-1"}),
        json.dumps({"reason": "compiler-artifact", "package_id": "decaf-hotspot 0.0.0", "profile": {"test": True},
                    "target": {"kind": ["lib"], "name": "other"}, "executable": "/x/lib-2"}),
        json.dumps({"reason": "build-finished", "success": True}),
    ])
    _, dup_build_errors = parse_build_json(dup_build_json, "", 0, expected, check_fs=False)
    check(
        "duplicate_suite_id_in_build_json_is_an_error",
        any("two compiled test binaries map to suite id `lib`" in e for e in dup_build_errors),
        str(dup_build_errors),
    )

    # 1q. A run whose output was not captured in full fails even when what was captured looks green
    lost_output_run = BinaryRunResult(
        "facts_mutation",
        0,
        "\nrunning 1 test\ntest t1 ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
        "",
        listed_tests={"t1"},
        capture_errors=["reading stderr failed: UnicodeDecodeError: test"],
    )
    ok, errs, _, _ = evaluate_runs(["facts_mutation"], [lost_output_run], [], [])
    check(
        "lost_output_fails_a_green_looking_run",
        not ok and any("output was not captured in full" in e and "facts_mutation" in e for e in errs),
        str(errs),
    )

    # 1o. Subprocess end-to-end tests with fake cargo & fake test binaries (NO cargo)
    with tempfile.TemporaryDirectory(prefix="decaf-ci-selftest-") as td:
        td_path = Path(td)
        fake_bin_dir = td_path / "bin"
        fake_bin_dir.mkdir()
        allowlist_file = td_path / "known-failures.txt"
        allowlist_file.write_text("# empty\n")

        def run_cli_scenario(scenario_name: str, fake_test_body: str, build_mode: str = "ok") -> subprocess.CompletedProcess:
            sc_dir = td_path / scenario_name
            sc_dir.mkdir()
            fake_exe = _make_fake_exe(sc_dir / "fake_suite_bin", fake_test_body)
            fake_cargo = _make_fake_exe(
                sc_dir / "cargo",
                f"""
import json, sys
args = sys.argv[1:]
if "metadata" in args:
    print(json.dumps({{
        "packages": [{{
            "id": "decaf-hotspot 0.0.0",
            "name": "decaf-hotspot",
            "targets": [
                {{"name": "decaf_hotspot", "kind": ["lib"], "test": True, "doctest": True}},
                {{"name": "fake_suite", "kind": ["test"], "test": True}},
            ],
        }}]
    }}))
    sys.exit(0)
if "--no-run" in args:
    mode = {build_mode!r}
    if mode == "compile_error":
        print(json.dumps({{
            "reason": "compiler-message",
            "package_id": "decaf-hotspot 0.0.0",
            "target": {{"kind": ["test"], "name": "fake_suite"}},
            "message": {{"level": "error", "rendered": "error[E0425]: cannot find value `broken`"}},
        }}))
        print(json.dumps({{"reason": "build-finished", "success": False}}))
        sys.exit(101)
    print(json.dumps({{
        "reason": "compiler-artifact",
        "package_id": "decaf-hotspot 0.0.0",
        "profile": {{"test": True}},
        "target": {{"kind": ["lib"], "name": "decaf_hotspot"}},
        "executable": {str(fake_exe)!r},
    }}))
    if mode != "missing_bin":
        print(json.dumps({{
            "reason": "compiler-artifact",
            "package_id": "decaf-hotspot 0.0.0",
            "profile": {{"test": True}},
            "target": {{"kind": ["test"], "name": "fake_suite"}},
            "executable": {str(fake_exe)!r},
        }}))
    print(json.dumps({{"reason": "build-finished", "success": True}}))
    sys.exit(0)
if "--doc" in args:
    sys.stderr.write("   Doc-tests decaf_hotspot\\n")
    sys.stdout.write("\\nrunning 1 test\\ntest src/vm.rs - doc ... ok\\n\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\\n")
    sys.exit(0)
sys.exit(2)
""",
            )
            env = os.environ.copy()
            env["PATH"] = f"{sc_dir}:{env.get('PATH', '')}"
            return subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).resolve()),
                    "--allowlist",
                    str(allowlist_file),
                    "--log-file",
                    str(sc_dir / "run.log"),
                    "--binary-timeout",
                    "2",
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=30,
            )

        happy_bin_body = """
import sys
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
print("\\nrunning 1 test")
print("test only_test ... \\nrunning 1 test\\ntest only_test ... ok\\n\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\\n\\nok")
print("\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s")
"""
        r = run_cli_scenario("e2e_happy", happy_bin_body)
        check("e2e_cli_happy_exits_0", r.returncode == 0, f"rc={r.returncode}\n{r.stdout}\n{r.stderr}")

        r = run_cli_scenario("e2e_compile_err", happy_bin_body, build_mode="compile_error")
        check(
            "e2e_cli_compile_error_exits_nonzero",
            r.returncode != 0 and "fake_suite" in (r.stdout + r.stderr),
            f"rc={r.returncode}\n{r.stderr}",
        )

        r = run_cli_scenario("e2e_missing_bin", happy_bin_body, build_mode="missing_bin")
        check(
            "e2e_cli_missing_binary_exits_nonzero",
            r.returncode != 0 and "fake_suite" in (r.stdout + r.stderr),
            f"rc={r.returncode}\n{r.stderr}",
        )

        crash_after_child_body = """
import os, signal, sys
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
print("\\nrunning 1 test", flush=True)
print("test only_test ... \\nrunning 1 test\\ntest only_test ... ok\\n\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\\n", flush=True)
os.kill(os.getpid(), signal.SIGSEGV)
"""
        r = run_cli_scenario("e2e_crash_after_child_ok", crash_after_child_body)
        check(
            "e2e_cli_crash_after_child_ok_exits_nonzero",
            r.returncode == 1 and "suite `fake_suite` terminated abnormally by" in (r.stdout + r.stderr),
            f"rc={r.returncode}\n{r.stdout}\n{r.stderr}",
        )

        timeout_body = """
import sys, time
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
print("\\nrunning 1 test", flush=True)
time.sleep(10)
"""
        r = run_cli_scenario("e2e_timeout", timeout_body)
        check(
            "e2e_cli_timeout_exits_nonzero",
            r.returncode != 0 and "fake_suite" in (r.stdout + r.stderr) and "timed out" in (r.stdout + r.stderr),
            f"rc={r.returncode}\n{r.stderr}",
        )

        unknown_fmt_body = """
import sys
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
print("\\nrunning 1 test")
print("test result: UNKNOWN FORMAT 999")
"""
        r = run_cli_scenario("e2e_unknown_fmt", unknown_fmt_body)
        check(
            "e2e_cli_unknown_format_exits_nonzero",
            r.returncode == 1 and "suite `fake_suite`" in (r.stdout + r.stderr) and "Traceback" not in r.stderr,
            f"rc={r.returncode}\n{r.stdout}\n{r.stderr}",
        )

        # A byte that is not UTF-8 must not end the read of a stream: the `skipped:` line after it
        # has to be seen (this input exited 0 before the pipes were decoded with replacement).
        bad_bytes_then_skip_body = """
import sys
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
sys.stderr.buffer.write(b"\\xff\\nskipped: only_test: missing input\\n")
sys.stderr.flush()
print("\\nrunning 1 test\\ntest only_test ... ok\\n\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s")
"""
        r = run_cli_scenario("e2e_bad_bytes_then_skip", bad_bytes_then_skip_body)
        check(
            "e2e_cli_non_utf8_before_skipped_line_exits_nonzero",
            r.returncode == 1 and "unexpected silent skip" in (r.stdout + r.stderr),
            f"rc={r.returncode}\n{r.stdout}\n{r.stderr}",
        )

        # ... and a passing binary that prints such bytes on both streams stays green.
        bad_bytes_passing_body = """
import sys
if "--list" in sys.argv:
    print("only_test: test")
    sys.exit(0)
sys.stderr.buffer.write(b"note \\xff\\xfe\\n")
sys.stderr.flush()
sys.stdout.buffer.write(b"\\nrunning 1 test\\nbytes \\xc3\\x28 \\xff\\ntest only_test ... ok\\n")
sys.stdout.flush()
sys.stderr.buffer.write(b"more \\xff\\n")
sys.stderr.flush()
print("\\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s")
"""
        r = run_cli_scenario("e2e_bad_bytes_passing", bad_bytes_passing_body)
        check("e2e_cli_non_utf8_in_passing_output_exits_0", r.returncode == 0, f"rc={r.returncode}\n{r.stdout}\n{r.stderr}")

    print(f"run_ci_tests.py: all {len(cases_passed)} self-tests PASSED", flush=True)
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--allowlist", type=Path, default=ALLOWLIST_PATH)
    ap.add_argument("--test-threads", type=int, default=3)
    ap.add_argument("--binary-timeout", type=int, default=1800)
    ap.add_argument("--doctest-timeout", type=int, default=300)
    ap.add_argument("--cargo-toolchain", type=str, default=None)
    ap.add_argument("--log-file", type=Path, default=ROOT / "scratch/ci-hotspot-tests.log")
    ap.add_argument("--simulate-no-userns", action="store_true")
    args = ap.parse_args()

    if args.self_test:
        return self_test()

    allowlist_text = args.allowlist.read_text()
    allowlist = parse_allowlist(allowlist_text)
    try:
        rel_allowlist = args.allowlist.resolve().relative_to(ROOT)
    except ValueError:
        rel_allowlist = args.allowlist
    print(f"=== Known-failure allow-list ({rel_allowlist}): {len(allowlist)} entries ===", flush=True)
    for entry in allowlist:
        print(f"  - {entry}", flush=True)

    userns_ok = False if args.simulate_no_userns else has_userns()
    skipped_userns: list[tuple[str, str]] = []
    if userns_ok:
        print("user namespaces (unshare -rn / -rnm): AVAILABLE", flush=True)
    else:
        print("WARNING: Linux user namespaces (unshare -rn / -rnm) UNAVAILABLE on this runner.", flush=True)
        skipped_userns = list(USERNS_TESTS)
        for suite, tname in skipped_userns:
            print(f"SKIPPED (no user namespaces on runner): {suite}::{tname}", flush=True)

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
    cargo_cmd = cargo_base_cmd(args.cargo_toolchain)

    runs: list[BinaryRunResult] = []
    all_pre_errors: list[str] = []

    with args.log_file.open("w") as log_fp:
        expected, built, build_errors = discover_and_build(cargo_cmd, MANIFEST, env, log_fp)
        if build_errors or expected is None:
            print("\nGATE FAILED (build / target discovery):", file=sys.stderr)
            for e in build_errors:
                print(f"  * {e}", file=sys.stderr)
            print(f"Full log: {args.log_file}", file=sys.stderr)
            return 1

        binary_order = ordered_binary_suites(expected.binaries)
        expected_suites = [*binary_order, *expected.doctests]
        print(
            f"=== Built and verified {len(binary_order)} test binaries + {len(expected.doctests)} doctest target(s) ===",
            flush=True,
        )

        # 1. Execute every compiled test binary directly with its own process exit status & timeout.
        for suite in binary_order:
            exe = built[suite]
            threads = 1 if suite in SINGLE_THREAD_BINARIES else args.test_threads
            skips_for_suite = [tname for s, tname in skipped_userns if s == suite]
            run_res, pre_errs = run_test_binary(
                suite,
                exe,
                cwd=CRATE,
                env=env,
                threads=threads,
                expected_skips=skips_for_suite,
                timeout_secs=args.binary_timeout,
                log_fp=log_fp,
            )
            all_pre_errors.extend(pre_errs)
            runs.append(run_res)

        # 2. Execute doc-tests.
        for doc_suite in expected.doctests:
            doc_res = run_doctests(
                doc_suite,
                cargo_cmd,
                MANIFEST,
                cwd=CRATE,
                env=env,
                timeout_secs=args.doctest_timeout,
                log_fp=log_fp,
            )
            runs.append(doc_res)

    ok, eval_errors, stats, parsed_suites = evaluate_runs(expected_suites, runs, allowlist, skipped_userns)
    errors = [*all_pre_errors, *eval_errors]
    ok = len(errors) == 0

    print("\n=== crates/decaf-hotspot CI test summary ===", flush=True)
    print(f"{'Suite':30s} {'RC':>4s} {'Pass':>5s} {'Fail':>5s} {'Ign':>5s} {'Filt':>5s} {'Time':>10s}", flush=True)
    for ps in parsed_suites:
        sm = ps["summary"]
        rc_str = "TO" if ps["timed_out"] else str(ps["returncode"])
        if sm is None:
            print(f"{ps['suite']:30s} {rc_str:>4s} {'ERR':>5s}", flush=True)
        else:
            print(
                f"{ps['suite']:30s} {rc_str:>4s} {sm['passed']:5d} {sm['failed']:5d} "
                f"{sm['ignored']:5d} {sm['filtered']:5d} {sm['time']:>10s}",
                flush=True,
            )
    print("-" * 72, flush=True)
    print(
        f"TOTAL suites={stats['suites']}/{stats['expected_suites']} passed={stats['passed']} "
        f"failed={stats['failed']} (known={stats['known_failures']}, unlisted={len(stats['unlisted_failures'])}) "
        f"ignored={stats['ignored']} skipped_no_userns={stats['skipped_userns']}",
        flush=True,
    )

    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with open(summary_path, "a") as sf:
            sf.write("## `crates/decaf-hotspot` test summary\n\n")
            sf.write(
                f"- Suites: {stats['suites']}/{stats['expected_suites']} | Passed: {stats['passed']} | "
                f"Failed: {stats['failed']} (known allow-listed: {stats['known_failures']}) | "
                f"Ignored: {stats['ignored']} | Skipped (no userns): {stats['skipped_userns']}\n"
            )
            sf.write(
                f"- `DECAF_FETCH_MOJANG_LIBS`: `{os.environ.get('DECAF_FETCH_MOJANG_LIBS', '0')}`\n"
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

    print(
        f"GATE PASSED (all {stats['suites']}/{stats['expected_suites']} expected suites verified; "
        f"all {stats['known_failures']} failures match allow-list; 0 unlisted; 0 stale).",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
