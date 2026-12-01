use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn cli(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dm"));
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
    assert!(call(dir, &["list"], true).contains("log-levels\tfile\t1.0"));
    // Release download clients may save binaries without execute permission.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o600)).unwrap();
    }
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
    assert!(call(dir, &["upgrade", "-n", "log-levels"], true).contains("1.0 → 2.0"));
    call(dir, &["upgrade", "log-levels", "missing-plugin"], false);
    assert!(call(dir, &["show", "log-levels"], true).contains("1.0"));
    assert!(call(dir, &["upgrade"], true).contains("已升级"));
    assert!(call(dir, &["list"], true).contains("log-levels\tfile\t2.0"));
    fs::write(&binary, "invalid").unwrap();
    call(dir, &["install", path, "--replace"], false);
    fs::remove_file(&binary).unwrap();
    // A fresh index survives process restarts even when the original file moves.
    assert!(call(dir, &["upgrade", "-n"], true).contains("已是最新版本 2.0"));
    duckdb::Connection::open(dir.join("plugins.duckdb"))
        .unwrap()
        .execute("UPDATE plugins SET checked_at=0 WHERE id='log-levels'", [])
        .unwrap();
    call(dir, &["upgrade", "-n"], false);
    call(dir, &["update"], false);
    assert!(call(dir, &["list"], true).contains("log-levels\tfile\t2.0"));
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 1);
    call(dir, &["remove", "log-levels"], true);
    call(dir, &["show", "log-levels"], false);
    assert!(call(dir, &["show", "log-levels", "--path"], false).contains("找不到已安装的插件"));
    assert!(call(dir, &["show", "instance", "--path"], false).contains("找不到"));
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
    call(dir, &["export", "pinned.toml"], true);
    let restored = dir.join("restored-home");
    let manifest = fs::read_to_string(dir.join("pinned.toml")).unwrap();
    assert!(manifest.contains(rev.trim()) && manifest.contains("package = \"log-levels\""));
    checked(
        github()
            .env("DAMENG_CLI_HOME", &restored)
            .args(["restore", "pinned.toml"]),
    );
    assert!(call(&restored, &["upgrade"], true).contains("固定提交"));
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
    let path = dir.join("off.log");
    assert!(!path.exists());
    let output = call(
        dir,
        &["config", "--path", "log", "--log-level", "debug"],
        true,
    );
    assert_eq!(
        Path::new(output.trim_end()),
        path.parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join("off.log")
    );
    let debug_log = fs::read_to_string(&path).unwrap();
    assert!(debug_log.contains("DEBUG") && debug_log.contains("config 开始"));
    assert!(debug_log.contains("config 成功 elapsed_ms="));
    call(dir, &["list"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), debug_log);

    let invalid = cli(dir)
        .args(["--log-level", "verbose", "list"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn refresh_keeps_concurrent_removal_and_successful_siblings() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut records = String::new();
    for id in ["vanished", "healthy", "broken"] {
        records.push_str(&format!(
            r#"
[custom.{id}]
source = "https://github.com/test/{id}.git"
executable = "plugin-{id}"
[custom.{id}.info]
api_version = 1
id = "{id}"
name = "{id}"
description = "fixture"
version = "1.0.0"
"#
        ));
    }
    fs::write(dir.join("catalog-v2.toml"), records).unwrap();
    let git = dir.join("git");
    fs::write(
        &git,
        r#"#!/bin/sh
case "$3" in
  */vanished.git|*/healthy.git)
    touch "${3##*/}.started"
    while [ ! -f resume ]; do sleep 0.02; done ;;
  */broken.git) exit 1 ;;
esac
echo '0123456789abcdef0123456789abcdef01234567 HEAD'
"#,
    )
    .unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o700)).unwrap();
    let mut update = cli(dir)
        .arg("update")
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dir.join("vanished.git.started").exists() || !dir.join("healthy.git.started").exists() {
        if Instant::now() >= deadline {
            fs::write(dir.join("resume"), "").unwrap();
            let _ = update.kill();
            panic!("the two source probes did not overlap");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let removal = cli(dir).args(["remove", "vanished"]).output().unwrap();
    fs::write(dir.join("resume"), "").unwrap();
    assert!(removal.status.success());
    let result = update.wait_with_output().unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("healthy"));
    let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
    let records = db
        .prepare("SELECT id, latest FROM plugins WHERE origin='github' ORDER BY id")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .unwrap()
        .collect::<duckdb::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        records,
        vec![
            ("broken".into(), None),
            (
                "healthy".into(),
                Some("0123456789abcdef0123456789abcdef01234567".into())
            )
        ]
    );
}

#[test]
fn migrates_legacy_catalog_atomically_and_only_once() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let path = dir.join("catalog-v2.toml");
    let record = r#"
[custom.legacy]
source = "https://github.com/test/repo.git"
executable = "plugin-legacy"
[custom.legacy.info]
id = "legacy"
api_version = 1
name = "插件"
description = "已安装插件"
version = "1.0"
[custom.legacy.build]
revision = "prior-commit"
package = "pkg"
bin = "tool"
[custom.legacy.index]
checked_at = 1700000000
latest = "new-commit"
"#;
    fs::write(&path, record.replace("plugin-legacy", "../outside")).unwrap();
    call(dir, &["list"], false);
    fs::write(&path, record).unwrap();
    assert!(call(dir, &["list"], true).contains("legacy\tgithub\t1.0"));
    {
        let readonly = duckdb::Config::default()
            .access_mode(duckdb::AccessMode::ReadOnly)
            .unwrap();
        let db = duckdb::Connection::open_with_flags(dir.join("plugins.duckdb"), readonly).unwrap();
        assert!(call(dir, &["show", "legacy"], true).contains("legacy"));
        let metadata: (String, String, String, u64, String) = db
            .query_row(
                "SELECT revision,package,bin,checked_at,latest FROM plugins WHERE id='legacy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(
            metadata,
            (
                "prior-commit".into(),
                "pkg".into(),
                "tool".into(),
                1700000000,
                "new-commit".into()
            )
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM plugins", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    call(dir, &["remove", "legacy"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), record);
    call(dir, &["show", "legacy"], false);
}

#[test]
fn xdg_paths_and_plugin_lifecycle_use_separate_storage() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let config_home = root.join("config");
    let data_home = root.join("data");
    let state_home = root.join("state");
    let cmd = |args: &[&str]| {
        checked(
            Command::new(env!("CARGO_BIN_EXE_dm"))
                .current_dir(&root)
                .env_remove("DAMENG_CLI_HOME")
                .env("HOME", &root)
                .env("USERPROFILE", &root)
                .env("XDG_CONFIG_HOME", &config_home)
                .env("XDG_DATA_HOME", &data_home)
                .env("XDG_STATE_HOME", &state_home)
                .args(args),
        )
    };
    let location = |key| {
        let output = cmd(&["config", "--path", key]);
        assert_eq!(output.lines().count(), 1);
        std::path::PathBuf::from(output.trim_end())
    };
    let config = location("config");
    let data = location("data");
    let plugins = location("plugins");
    let log = location("log");
    assert_eq!(config, config_home.join("dm-cli/config.toml"));
    assert_eq!(data, data_home.join("dm-cli/data"));
    assert_eq!(plugins, data_home.join("dm-cli/plugins"));
    assert_eq!(log, state_home.join("dm-cli/dm-cli.log"));
    assert!(config.is_file() && log.is_file());
    let displayed = cmd(&["config"]);
    for path in [&config, &data, &plugins, &log, &data.join("plugins.duckdb")] {
        assert!(
            displayed.contains(path.to_string_lossy().as_ref()),
            "{displayed}"
        );
    }

    let binary = root.join(format!("sample{}", std::env::consts::EXE_SUFFIX));
    let compile = |version: &str| {
        checked(
            Command::new("rustc")
                .env("CARGO_PKG_VERSION", version)
                .arg(example().join("src/main.rs"))
                .arg("-o")
                .arg(&binary),
        );
    };
    compile("1.0");
    cmd(&["install", binary.to_str().unwrap()]);
    let plugin_file = || {
        let files = fs::read_dir(&plugins)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(files[0].is_file());
        files.into_iter().next().unwrap()
    };
    let installed_path = || {
        let stdout = cmd(&["show", "log-levels", "--path"]);
        assert_eq!(stdout.lines().count(), 1);
        let path = std::path::PathBuf::from(stdout.trim_end());
        assert!(path.is_absolute());
        path
    };
    let original = plugin_file();
    assert_eq!(installed_path(), original);
    assert!(checked(Command::new(&original).arg("--dameng-plugin-info")).contains("1.0"));
    assert!(cmd(&["list"]).contains("log-levels\tfile\t1.0"));
    assert!(data.join("plugins.duckdb").is_file());
    assert!(data.join("catalog.lock").is_file());
    assert!(!plugins.join("plugins.duckdb").exists());
    let other_data = data.join("user-data.txt");
    fs::write(&other_data, "keep").unwrap();
    compile("2.0");
    assert!(cmd(&["update"]).contains("1.0 → 2.0"));
    assert!(cmd(&["upgrade", "--dry-run"]).contains("1.0 → 2.0"));
    assert!(original.exists());
    assert!(cmd(&["upgrade"]).contains("已升级"));
    assert!(!original.exists());
    let replacement = plugin_file();
    assert_eq!(installed_path(), replacement);
    assert!(checked(Command::new(&replacement).arg("--dameng-plugin-info")).contains("2.0"));
    assert!(cmd(&["show", "log-levels"]).contains("2.0"));
    cmd(&["remove", "log-levels"]);
    assert!(!replacement.exists());
    assert_eq!(fs::read_dir(&plugins).unwrap().count(), 0);
    assert_eq!(fs::read_to_string(other_data).unwrap(), "keep");
    assert_eq!(cmd(&["list"]).lines().count(), 1);
}

#[test]
fn empty_catalog_and_v1_migration_keep_only_installed_plugins() {
    let temp = tempfile::tempdir().unwrap();
    let fresh = temp.path().join("fresh");
    fs::create_dir(&fresh).unwrap();
    assert_eq!(call(&fresh, &["list"], true).lines().count(), 1);

    let dir = temp.path();
    {
        let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
        db.execute_batch(include_str!("fixtures/catalog-v1.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO dm_catalog_meta VALUES (1, '0.1.0');
            INSERT INTO plugins (id,api_version,name,description,version,origin)
            VALUES ('instance',1,'instance','old','0.1','builtin'),
                   ('sessions',1,'sessions','old','0.1','builtin'),
                   ('tablespaces',1,'tablespaces','old','0.1','builtin'),
                   ('user-tables',1,'tables','old','0.1','builtin');
            INSERT INTO plugins (id,api_version,name,description,version,origin,source,executable,checked_at,latest)
            VALUES ('keep',1,'keep','installed','1.0','file','/some/source','plugin-existing',100,'1.0');").unwrap();
    }
    for _ in 0..2 {
        let list = call(dir, &["list"], true);
        assert_eq!(list.lines().count(), 2);
        assert!(list.contains("keep\tfile\t1.0"));
        call(dir, &["show", "instance"], false);
    }
    let bin = dir.join(format!("instance{}", std::env::consts::EXE_SUFFIX));
    let source = dir.join("plugin.rs");
    fs::write(
        &source,
        fs::read_to_string(example().join("src/main.rs"))
            .unwrap()
            .replace("log-levels", "instance"),
    )
    .unwrap();
    checked(
        Command::new("rustc")
            .env("CARGO_PKG_VERSION", "1.0.0")
            .arg(source)
            .arg("-o")
            .arg(&bin),
    );
    call(dir, &["install", bin.to_str().unwrap()], true);
    assert!(call(dir, &["show", "instance"], true).contains("1.0.0"));
    call(dir, &["remove", "instance"], true);
    let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
    assert_eq!(
        db.query_row("SELECT checked_at FROM plugins WHERE id='keep'", [], |r| {
            r.get::<_, u64>(0)
        })
        .unwrap(),
        100
    );
}
