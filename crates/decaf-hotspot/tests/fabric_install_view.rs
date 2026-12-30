//! `--fabric-install-view` (docs/hotspot/fabric.md, "Install view"): what a declared game folder
//! proves about `Class-Path` links to nothing. The probe (`java/decaf/rt/fixtures/
//! InstallProbe.java`) compares each case with a stock `URLClassLoader` over the game folder.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn text(out: &Output) -> String {
    [&out.stdout, &out.stderr]
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .concat()
}

#[test]
fn a_declared_game_folder_proves_absent_links() {
    let java = Path::new(env!("CARGO_MANIFEST_DIR")).join("java");
    let work = tempfile::tempdir().unwrap();
    let classes = work.path().join("classes");
    let javac = Command::new("javac")
        .args(["--release", "25", "-nowarn", "-sourcepath"])
        .arg(&java)
        .arg("-d")
        .arg(&classes)
        .arg(java.join("decaf/rt/fixtures/InstallProbe.java"))
        .arg(java.join("decaf/rt/AbstractSecureClassLoader.java"))
        .output()
        .expect("javac");
    assert!(javac.status.success(), "{}", text(&javac));
    let probe = |args: &[&str], mode: &[&str], expect: &str| {
        let out = Command::new("java")
            .args(args)
            .arg("-cp")
            .arg(&classes)
            .arg("decaf.rt.InstallProbe")
            .arg(work.path().join("cases"))
            .args(mode)
            .output()
            .expect("java");
        assert!(
            out.status.success() && text(&out).contains(expect),
            "{}",
            text(&out)
        );
    };
    probe(&[], &[], "install probe: 75 cases");
    probe(
        &["-Ddecaf.loader.index=off"],
        &["index-off"],
        "index off refused",
    );
}

#[test]
fn the_script_lists_a_game_folder() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/fabric_install_view.py");
    let list = |game: &Path| {
        let mut python = Command::new("python3");
        python
            .args(["-I", "-B"])
            .arg(&script)
            .arg(game)
            .output()
            .expect("python3")
    };
    let game = tempfile::tempdir().unwrap();
    let at = |path: &str| -> PathBuf {
        let path = game.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    };
    std::fs::create_dir(game.path().join("config")).unwrap();
    let out = list(game.path());
    assert!(
        !out.status.success() && out.stdout.is_empty(),
        "{}",
        text(&out)
    );
    for path in [
        "config/a.jar",
        "options.txt",
        "mods/b c.jar",
        "mods/a.jar",
        "mods/old/a.jar",
    ] {
        std::fs::write(at(path), "abc").unwrap();
    }
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let mods =
        format!("dir mods\nfile {abc} mods/a.jar\nfile {abc} mods/b c.jar\nopaque mods/old\n");
    let expect =
        format!("decaf-fabric-install 1\ndir .\nopaque config\n{mods}opaque options.txt\n");
    assert_eq!(text(&list(game.path())), expect);
    std::fs::write(at(".fabric/processedMods/n.jar"), "abc").unwrap();
    std::fs::write(at(".fabric/remappedJars/x"), "").unwrap();
    let expect = format!(
        "decaf-fabric-install 1\ndir .\ndir .fabric\ndir .fabric/processedMods\n\
         file {abc} .fabric/processedMods/n.jar\nopaque .fabric/remappedJars\n\
         opaque config\n{mods}opaque options.txt\n"
    );
    assert_eq!(text(&list(game.path())), expect);
    // Only when asked: the names in `config`, and nothing about what they are.
    let list_config = |game: &Path| {
        Command::new("python3")
            .args(["-I", "-B"])
            .arg(&script)
            .arg("--list-config")
            .arg(game)
            .output()
            .expect("python3")
    };
    std::fs::write(at("config/sub/b.json"), "abc").unwrap();
    std::os::unix::fs::symlink("nowhere", at("config/link")).unwrap();
    let listed = "dir config\nopaque config/a.jar\nopaque config/link\nopaque config/sub\n";
    assert_eq!(
        text(&list_config(game.path())),
        expect.replace("opaque config\n", listed)
    );
    assert_eq!(text(&list(game.path())), expect, "the default list");
    // A link to a folder, a file or nothing at `config` is not a listed folder.
    let config = game.path().join("config");
    std::fs::rename(&config, game.path().join("elsewhere")).unwrap();
    for case in ["nothing", "link", "file"] {
        match case {
            "link" => std::os::unix::fs::symlink("elsewhere", &config).unwrap(),
            "file" => std::fs::write(&config, "").unwrap(),
            _ => {}
        }
        let out = list_config(game.path());
        assert!(
            !out.status.success() && out.stdout.is_empty(),
            "{case}: {}",
            text(&out)
        );
        let _ = std::fs::remove_file(&config);
    }
    std::fs::write(at("mods/a\nfile b"), "").unwrap();
    let out = list(game.path());
    assert!(
        !out.status.success() && out.stdout.is_empty(),
        "{}",
        text(&out)
    );
}
