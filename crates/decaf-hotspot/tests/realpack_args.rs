//! `scripts/realpack.py` `--no-load-late` and client `c2me-client-uncapvd` assembly (Tests B4 #5).
use std::path::Path;
use std::process::Command;

#[test]
fn realpack_no_load_late_and_client_flags() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/realpack.py");
    let check = r#"
import importlib.util, sys
spec = importlib.util.spec_from_file_location("realpack", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

# Server with load-late (default)
srv_late = mod.build_launch_flags(client=False, load_late=True)
assert "--fabric-load-late" in srv_late, srv_late
idx = srv_late.index("--fabric-load-late")
assert "c2me-client-uncapvd" not in srv_late[idx + 1], srv_late
assert "--fabric-production-client" not in srv_late, srv_late
assert "--fabric-config" in srv_late, srv_late

# Client with load-late appends c2me-client-uncapvd and --fabric-production-client
cli_late = mod.build_launch_flags(client=True, load_late=True)
idx = cli_late.index("--fabric-load-late")
assert cli_late[idx + 1].endswith(",c2me-client-uncapvd"), cli_late
assert "--fabric-production-client" in cli_late, cli_late

# Server with --no-load-late omits --fabric-load-late, keeps configs
srv_def = mod.build_launch_flags(client=False, load_late=False)
assert "--fabric-load-late" not in srv_def, srv_def
assert "--fabric-production-client" not in srv_def, srv_def
assert srv_def.count("--fabric-config") == 2, srv_def

# Client with --no-load-late omits --fabric-load-late (and c2me-client-uncapvd), keeps client flag
cli_def = mod.build_launch_flags(client=True, load_late=False)
assert "--fabric-load-late" not in cli_def, cli_def
assert not any("c2me-client-uncapvd" in a for a in cli_def), cli_def
assert "--fabric-production-client" in cli_def, cli_def
assert cli_def.count("--fabric-config") == 2, cli_def
print("realpack flags ok")
"#;
    let out = Command::new("python3")
        .args(["-c", check])
        .arg(&script)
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
        "realpack flags ok"
    );

    // End-to-end CLI parse: `--no-load-late` is accepted by argparse and reaches jar pin check.
    let tmp = tempfile::tempdir().unwrap();
    let cli = Command::new("python3")
        .arg(&script)
        .args(["fabric-198-args", "--dir"])
        .arg(tmp.path())
        .args(["--client", "--no-load-late"])
        .output()
        .unwrap();
    assert!(!cli.status.success(), "empty dir must fail jar pin check");
    let stderr = String::from_utf8_lossy(&cli.stderr);
    assert!(
        stderr.contains("missing or changed input"),
        "expected missing-input exit (not argparse error), got: {stderr}"
    );
}
