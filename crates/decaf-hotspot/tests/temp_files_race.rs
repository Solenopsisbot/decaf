//! `TempFiles.noteCreation`: atomic `before > skips` worker-attribution path (Tests B4 #4).
use decaf_hotspot::threads_test_support as rt;
use std::process::Command;

const PROBE: &str = r#"package decaf.rt.sandbox;

import java.lang.reflect.Field;
import java.util.Set;

public final class TempFilesRaceProbe {
    private static Field field(String name) throws Exception {
        Field f = TempFiles.class.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    @SuppressWarnings("unchecked")
    private static Set<String> set(String name) throws Exception {
        return (Set<String>) field(name).get(null);
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void main(String[] args) throws Exception {
        Field skips = field("skips");
        Field threadSkips = field("threadSkips");
        Set<String> fresh = set("FRESH");
        Set<String> lost = set("LOST");

        // Positive case: worker increments skips between look() and Boundary.countValue().
        // `before = 7 > skips = 5` must move FRESH -> LOST and advance threadSkips by (7 - 5) = 2.
        fresh.clear();
        lost.clear();
        fresh.add("/tmp/a.tmp");
        skips.setLong(null, 5L);
        threadSkips.setLong(null, 2L);
        TempFiles.noteCreation(7L);
        check(fresh.isEmpty(), "FRESH must clear after intervening worker count");
        check(lost.contains("/tmp/a.tmp"), "FRESH path must move into LOST");
        check(threadSkips.getLong(null) == 4L, "threadSkips must advance by before - skips (got " + threadSkips.getLong(null) + ")");
        check(skips.getLong(null) == 8L, "skips must be before + 1 (got " + skips.getLong(null) + ")");

        // Normal uncontended next creation (before == skips == 8): preserves LOST and threadSkips.
        fresh.add("/tmp/b.tmp");
        TempFiles.noteCreation(8L);
        check(fresh.contains("/tmp/b.tmp"), "uncontended creation keeps FRESH");
        check(lost.contains("/tmp/a.tmp"), "uncontended creation keeps LOST");
        check(threadSkips.getLong(null) == 4L, "uncontended creation keeps threadSkips");
        check(skips.getLong(null) == 9L, "skips advances to 9");

        // Negative twin 1: session reset / lower count (before < skips) clears BOTH LOST and FRESH.
        TempFiles.noteCreation(2L);
        check(fresh.isEmpty(), "before < skips clears FRESH");
        check(lost.isEmpty(), "before < skips clears LOST");
        check(threadSkips.getLong(null) == 4L, "before < skips does not attribute to threadSkips");
        check(skips.getLong(null) == 3L, "skips resets to before + 1");

        // Negative twin 2: no active session (before < 0) clears BOTH LOST and FRESH.
        fresh.add("/tmp/c.tmp");
        lost.add("/tmp/d.tmp");
        TempFiles.noteCreation(-1L);
        check(fresh.isEmpty() && lost.isEmpty(), "before < 0 clears FRESH and LOST");

        System.out.println("temp files race checked");
    }
}
"#;

#[test]
fn temp_files_attributes_intervening_worker_counts_in_create() {
    let tmp = tempfile::tempdir().unwrap();
    let classes = rt::compile_runtime_with_probe(
        tmp.path(),
        "decaf/rt/sandbox/TempFilesRaceProbe.java",
        PROBE,
    );
    let out = Command::new("java")
        .args(["-cp"])
        .arg(&classes)
        .arg("decaf.rt.sandbox.TempFilesRaceProbe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "temp files race checked"
    );
}
