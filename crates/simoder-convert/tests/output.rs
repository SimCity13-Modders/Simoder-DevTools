//! The report writer never touches a SimCity installation.

use std::fs;
use std::path::{Path, PathBuf};

use simoder_convert::{OutputError, is_inside_game_install, write_report_file};

/// A temp tree with a fake install (`game/SimCity.exe`) and an unrelated `out/` directory.
struct Tree {
    _root: tempfile::TempDir,
    game: PathBuf,
    out: PathBuf,
}

fn tree() -> Tree {
    let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let game = root.path().join("game");
    let out = root.path().join("out");
    fs::create_dir_all(game.join("SimCityData")).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::write(game.join("SimCity.exe"), b"original executable").unwrap();
    Tree {
        _root: root,
        game,
        out,
    }
}

fn exe(t: &Tree) -> Vec<u8> {
    fs::read(t.game.join("SimCity.exe")).unwrap()
}

#[test]
fn writes_outside_an_install() {
    let t = tree();
    let path = t.out.join("report.json");
    assert!(!is_inside_game_install(&path).unwrap());
    write_report_file(&path, b"{}").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    // No temp file is left behind.
    assert_eq!(fs::read_dir(&t.out).unwrap().count(), 1);
}

#[test]
fn refuses_nested_paths_inside_an_install() {
    let t = tree();
    let path = t.game.join("SimCityData").join("report.json");
    assert!(is_inside_game_install(&path).unwrap());
    assert!(matches!(
        write_report_file(&path, b"{}"),
        Err(OutputError::InsideGameInstall(_))
    ));
    assert!(!path.exists());
}

#[test]
fn refuses_dot_dot_traversal_into_an_install() {
    let t = tree();
    let path = t.out.join("..").join("game").join("report.json");
    assert!(is_inside_game_install(&path).unwrap());
    assert!(write_report_file(&path, b"{}").is_err());
}

#[test]
fn recognizes_the_install_layout_with_a_simcity_subfolder() {
    let t = tree();
    let parent = t.game.parent().unwrap().join("Games");
    fs::create_dir_all(parent.join("SimCity")).unwrap();
    fs::write(parent.join("SimCity").join("SimCity.exe"), b"x").unwrap();
    assert!(is_inside_game_install(&parent.join("report.json")).unwrap());
}

#[test]
fn a_hardlink_to_the_game_binary_is_replaced_not_written_through() {
    let t = tree();
    let link = t.out.join("report.json");
    fs::hard_link(t.game.join("SimCity.exe"), &link).unwrap();
    write_report_file(&link, b"{}").unwrap();
    assert_eq!(fs::read(&link).unwrap(), b"{}");
    assert_eq!(exe(&t), b"original executable");
}

/// Creates a file symlink, or returns `None` where the OS refuses (Windows without the symlink
/// privilege or developer mode).
fn symlink_file(target: &Path, link: &Path) -> Option<()> {
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    made.ok()
}

/// Links directory `link` to `target`: a junction on Windows, which needs no privilege, and a
/// symlink elsewhere.
fn dir_link(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("run mklink");
        assert!(status.success(), "mklink /J failed");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("create directory symlink");
}

#[test]
fn a_file_symlink_into_an_install_is_refused() {
    let t = tree();
    let link = t.out.join("report.json");
    if symlink_file(&t.game.join("SimCity.exe"), &link).is_none() {
        // CI sets this so the case cannot silently pass without running.
        assert!(
            std::env::var_os("SIMODER_REQUIRE_SYMLINKS").is_none(),
            "SIMODER_REQUIRE_SYMLINKS is set but this runner cannot create symlinks"
        );
        eprintln!("SKIPPED a_file_symlink_into_an_install_is_refused: no symlink privilege");
        return;
    }
    assert!(is_inside_game_install(&link).unwrap());
    assert!(write_report_file(&link, b"{}").is_err());
    assert_eq!(exe(&t), b"original executable");
}

#[test]
fn a_directory_link_into_an_install_is_refused() {
    let t = tree();
    let link = t.out.join("data");
    dir_link(&t.game.join("SimCityData"), &link);
    let path = link.join("report.json");
    assert!(is_inside_game_install(&path).unwrap());
    assert!(write_report_file(&path, b"{}").is_err());
    assert!(!t.game.join("SimCityData").join("report.json").exists());
}

#[test]
fn links_planted_at_a_guessable_temp_name_are_not_written_through() {
    let t = tree();
    let path = t.out.join("report.json");
    // The previous writer used `.<name>.<pid>.tmp`; plant a link to the game binary there.
    let planted = t
        .out
        .join(format!(".report.json.{}.tmp", std::process::id()));
    fs::hard_link(t.game.join("SimCity.exe"), &planted).unwrap();
    write_report_file(&path, b"{}").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    assert_eq!(exe(&t), b"original executable");
    // Only the report and the planted link remain: the random temp file was renamed away.
    assert_eq!(fs::read_dir(&t.out).unwrap().count(), 2);
}

#[test]
fn a_missing_parent_directory_is_an_error() {
    let t = tree();
    let path = t.out.join("missing").join("report.json");
    assert!(matches!(
        write_report_file(&path, b"{}"),
        Err(OutputError::Io { .. })
    ));
}
