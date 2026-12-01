use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dm-cli"));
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
    assert!(call(dir, &["list"], true).contains("log-levels\t自定义\t1.0"));
    assert!(call(dir, &["update"], true).contains("已是最新"));
    checked(
        Command::new("rustc")
            .env("CARGO_PKG_VERSION", "2.0")
            .arg(example().join("src/main.rs"))
            .arg("-o")
            .arg(&binary),
    );
    // The prior update indexed 1.0. A dry run uses that snapshot until update refreshes it.
    assert!(call(dir, &["upgrade", "-n"], true).contains("已是最新版本 1.0"));
    call(dir, &["update", "log-levels"], false);
    assert!(call(dir, &["update"], true).contains("1.0 → 2.0"));
    assert!(call(dir, &["upgrade", "-n", "log-levels", "instance"], true).contains("1.0 → 2.0"));
    call(dir, &["upgrade", "log-levels", "missing-plugin"], false);
    assert!(call(dir, &["show", "log-levels"], true).contains("1.0"));
    assert!(call(dir, &["upgrade"], true).contains("已升级"));
    assert!(call(dir, &["list"], true).contains("log-levels\t自定义\t2.0"));
    fs::write(&binary, "invalid").unwrap();
    call(dir, &["install", path, "--replace"], false);
    fs::remove_file(&binary).unwrap();
    // A fresh index survives process restarts even when the original file moves.
    assert!(call(dir, &["upgrade", "-n"], true).contains("已是最新版本 2.0"));
    let catalog_path = dir.join("catalog-v2.toml");
    let mut catalog: toml::Table = fs::read_to_string(&catalog_path).unwrap().parse().unwrap();
    catalog["custom"]["log-levels"]["index"]["checked_at"] = 0.into();
    fs::write(catalog_path, toml::to_string(&catalog).unwrap()).unwrap();
    call(dir, &["upgrade", "-n"], false);
    call(dir, &["update"], false);
    assert!(call(dir, &["list"], true).contains("log-levels\t自定义\t2.0"));
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 1);
    call(dir, &["remove", "log-levels"], true);
    call(dir, &["show", "log-levels"], false);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 0);
}

#[test]
fn github_upgrades_tracking_install_and_respects_pins() {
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
    let github = || {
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
            .env("CARGO_NET_OFFLINE", "false");
        cmd
    };
    let mut cmd = github();
    cmd.args([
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
    assert!(call(dir, &["upgrade"], true).contains("固定提交"));
    checked(github().args([
        "install",
        "--github",
        "test/log-levels",
        "--package",
        "log-levels",
        "--bin",
        "log-levels",
        "--replace",
    ]));
    assert!(checked(github().arg("update")).contains("已是最新提交"));
    let code = repo.join("src/main.rs");
    fs::write(
        &code,
        fs::read_to_string(&code)
            .unwrap()
            .replace("日志级别统计", "日志新版"),
    )
    .unwrap();
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qam",
        "second",
    ]);
    assert!(checked(github().arg("up")).contains("可升级"));
    assert!(!call(dir, &["show", "log-levels"], true).contains("日志新版"));
    assert!(checked(github().arg("upgrade")).contains("已升级"));
    assert!(call(dir, &["show", "log-levels"], true).contains("日志新版"));
    assert!(checked(github().arg("upgrade")).contains("已是最新提交"));
}

#[test]
fn config_controls_storage_and_logging() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let output = call(dir, &["config"], true);
    assert!(output.contains("config.toml") && output.contains("dm-cli.log"));
    let log = fs::read_to_string(dir.join("logs/dm-cli.log")).unwrap();
    assert!(log.contains("config 成功"));
    let file = dir.join("config.toml");
    fs::write(
        &file,
        "plugin_dir = 'store'\n[log]\nfile = 'custom.log'\nlevel = 'error'\n",
    )
    .unwrap();
    fs::create_dir(dir.join("store")).unwrap();
    fs::write(
        dir.join("store/catalog-v2.toml"),
        "disabled = ['instance']\n[custom]\n",
    )
    .unwrap();
    assert!(!call(dir, &["list"], true).contains("停用"));
    assert!(
        fs::read_to_string(dir.join("custom.log"))
            .unwrap()
            .is_empty()
    );
    call(dir, &["remove", "missing"], false);
    assert!(
        fs::read_to_string(dir.join("custom.log"))
            .unwrap()
            .contains("missing")
    );
    for old in ["enable", "disable"] {
        call(dir, &[old, "instance"], false);
    }
    fs::write(
        &file,
        "plugin_dir='.'\n[log]\nfile='off.log'\nlevel='off'\n",
    )
    .unwrap();
    call(dir, &["list"], true);
    assert!(!dir.join("off.log").exists());
}
