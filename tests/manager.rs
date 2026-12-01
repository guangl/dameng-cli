use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dameng_cli"));
    cmd.current_dir(dir).env("DAMENG_CLI_HOME", dir);
    cmd
}

fn call(dir: &Path, args: &[&str], success: bool) -> String {
    let Output {
        status,
        stdout,
        stderr,
    } = cli(dir).args(args).output().unwrap();
    assert_eq!(
        status.success(),
        success,
        "{args:?}: {}",
        String::from_utf8_lossy(&stderr)
    );
    String::from_utf8(if success { stdout } else { stderr }).unwrap()
}

#[test]
fn concurrent_writers_keep_every_change() {
    let dir = tempfile::tempdir().unwrap();
    let ids = ["instance", "sessions", "tablespaces", "user-tables"];
    let writers: Vec<_> = ids
        .iter()
        .map(|id| cli(dir.path()).args(["disable", id]).spawn().unwrap())
        .collect();
    for mut writer in writers {
        assert!(writer.wait().unwrap().success());
    }
    let list = call(dir.path(), &["list"], true);
    for id in ids {
        assert!(list.contains(&format!("{id}\t内置\t停用")));
    }
}

fn checked(cmd: &mut Command) -> String {
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn example() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/log-levels")
}

#[test]
fn install_binary_and_manage_lifecycle() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let binary = dir.join(format!("sample{}", std::env::consts::EXE_SUFFIX));
    checked(
        Command::new("rustc")
            .env("CARGO_PKG_VERSION", "1.0")
            .arg(example().join("src/main.rs"))
            .arg("-o")
            .arg(&binary),
    );
    let path = binary.to_str().unwrap();
    call(dir, &["install", path], true);
    call(dir, &["install", path], false);
    assert!(call(dir, &["list"], true).contains("log-levels\t自定义\t启用\t1.0"));
    fs::write(dir.join("dm test.log"), "[ERROR] a\n[WARN] b\n[ERROR] c").unwrap();
    assert_eq!(
        call(dir, &["run", "log-levels", "--", "dm test.log"], true),
        "ERROR\t2\nWARN\t1\n"
    );
    call(dir, &["disable", "log-levels"], true);
    checked(
        Command::new("rustc")
            .env("CARGO_PKG_VERSION", "2.0")
            .arg(example().join("src/main.rs"))
            .arg("-o")
            .arg(&binary),
    );
    call(dir, &["install", path, "--replace"], true);
    assert!(call(dir, &["list"], true).contains("log-levels\t自定义\t停用\t2.0"));
    assert!(call(dir, &["run", "log-levels"], false).contains("已停用"));
    fs::write(&binary, "invalid").unwrap();
    call(dir, &["install", path, "--replace"], false);
    fs::remove_file(&binary).unwrap();
    call(dir, &["enable", "log-levels"], true);
    call(dir, &["run", "log-levels", "--", "dm test.log"], true);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 1);
    call(dir, &["remove", "log-levels"], true);
    call(dir, &["show", "log-levels"], false);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 0);
}

#[test]
fn github_build_installs_pinned_rust_source() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let repo = dir.join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    for file in ["Cargo.toml", "Cargo.lock", "src/main.rs"] {
        fs::copy(example().join(file), repo.join(file)).unwrap();
    }
    let git = |args: &[&str]| checked(Command::new("git").current_dir(&repo).args(args));
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "example",
    ]);
    let rev = git(&["rev-parse", "HEAD"]);
    // Route exactly this test repository to a local Git checkout, then run real Cargo.
    let mut cmd = cli(dir);
    cmd.env("GIT_CONFIG_COUNT", "1")
        .env(
            "GIT_CONFIG_KEY_0",
            format!("url.file://{}.insteadOf", repo.display()),
        )
        .env(
            "GIT_CONFIG_VALUE_0",
            "https://github.com/test/log-levels.git",
        )
        .env("CARGO_HOME", dir.join("cargo-cache"))
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .env("CARGO_NET_OFFLINE", "false")
        .args([
            "install",
            "--github",
            "test/log-levels",
            "--rev",
            rev.trim(),
            "--package",
            "log-levels",
            "--bin",
            "log-levels",
        ]);
    checked(&mut cmd);
    let info = call(dir, &["show", "log-levels"], true);
    assert!(info.contains(rev.trim()));
    fs::write(dir.join("test.log"), "[WARN] example").unwrap();
    assert_eq!(
        call(dir, &["run", "log-levels", "--", "test.log"], true),
        "ERROR\t0\nWARN\t1\n"
    );
}

#[test]
fn builtin_state_survives_upgrade() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let legacy = "disabled = ['sessions']\n[custom.old]\nsql = 'select 1'\n";
    fs::write(dir.join("catalog.toml"), legacy).unwrap();
    assert!(call(dir, &["list"], true).contains("sessions\t内置\t停用"));
    call(dir, &["enable", "sessions"], true);
    assert!(call(dir, &["sql", "sessions"], true).contains("FROM V$SESSIONS"));
    assert_eq!(
        fs::read_to_string(dir.join("catalog.toml")).unwrap(),
        legacy
    );
}
