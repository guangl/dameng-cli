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
    let installed = call(dir, &["install", path, "--as", "logs"], true);
    assert!(installed.contains("dm logs --help"));
    assert!(call(dir, &["logs", "--help"], true).contains("sample.log"));
    for flag in ["-h", "--help"] {
        assert!(call(dir, &["run", flag], true).contains("Usage: dm run"));
        assert!(call(dir, &["run", "logs", flag], true).contains("sample.log"));
    }
    assert!(call(dir, &["logs", "-h"], true).contains("UTF-8"));
    #[cfg(unix)]
    {
        let home = "user's dm home";
        let installed = call(
            dir,
            &["--home", home, "install", path, "--as", "log-count"],
            true,
        );
        let command = installed
            .lines()
            .find_map(|line| line.strip_prefix("用法示例：dm "))
            .unwrap();
        let help = checked(
            Command::new("sh")
                .current_dir(dir)
                .env("DM_BINARY", env!("CARGO_BIN_EXE_dm"))
                .arg("-c")
                .arg(format!(r#""$DM_BINARY" {command}"#)),
        );
        assert!(help.contains("sample.log"));
    }
    assert!(call(dir, &["install", path, "--replace"], true).contains("dm logs --help"));
    call(dir, &["install", path], false);
    assert!(call(dir, &["list"], true).contains("@guangl/log-levels\tfile\t1.0"));
    assert!(call(dir, &[], true).starts_with("dm logs\t"));
    assert_eq!(
        call(dir, &["show", "logs", "--path"], true),
        call(dir, &["show", "@guangl/log-levels", "--path"], true)
    );
    assert!(call(dir, &["show", "logs", "--format", "json"], true).contains("@guangl/log-levels"));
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
    assert!(call(dir, &["upgrade", "-n"], true).contains("1 个已是最新"));
    call(dir, &["update", "@guangl/log-levels"], false);
    assert!(call(dir, &["update"], true).contains("1.0 → 2.0"));
    assert!(call(dir, &["upgrade", "-n", "@guangl/log-levels"], true).contains("1.0 → 2.0"));
    call(
        dir,
        &["upgrade", "@guangl/log-levels", "@guangl/missing-plugin"],
        false,
    );
    assert!(call(dir, &["show", "@guangl/log-levels"], true).contains("1.0"));
    let upgraded = call(dir, &["upgrade", "logs", "@guangl/log-levels"], true);
    assert_eq!(upgraded.lines().count(), 1);
    assert!(upgraded.contains("已升级"));
    assert!(call(dir, &["list"], true).contains("@guangl/log-levels\tfile\t2.0"));
    fs::write(&binary, "invalid").unwrap();
    call(dir, &["install", path, "--replace"], false);
    fs::remove_file(&binary).unwrap();
    // A fresh index survives process restarts even when the original file moves.
    assert!(call(dir, &["upgrade", "-n"], true).contains("1 个已是最新"));
    duckdb::Connection::open(dir.join("plugins.duckdb"))
        .unwrap()
        .execute(
            "UPDATE plugins SET checked_at=0 WHERE id='@guangl/log-levels'",
            [],
        )
        .unwrap();
    call(dir, &["upgrade", "-n"], false);
    call(dir, &["update"], false);
    assert!(call(dir, &["list"], true).contains("@guangl/log-levels\tfile\t2.0"));
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 2);
    call(dir, &["remove", "logs"], true);
    call(dir, &["show", "@guangl/log-levels"], false);
    assert!(
        call(dir, &["show", "@guangl/log-levels", "--path"], false).contains("找不到已安装的插件")
    );
    assert!(call(dir, &["show", "@guangl/instance", "--path"], false).contains("找不到"));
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
    git(&["init", "-q", "-b", "main"]);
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
                format!("url.{}.insteadOf", repo.display()),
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
        "refs/heads/main",
        "--package",
        "log-levels",
        "--bin",
        "log-levels",
    ]);
    checked(&mut cmd);
    let info = call(dir, &["show", "@guangl/log-levels"], true);
    assert!(info.contains(rev.trim()));
    call(dir, &["export", "pinned.toml"], true);
    let restored = dir.join("restored-home");
    let manifest = fs::read_to_string(dir.join("pinned.toml")).unwrap();
    assert!(manifest.contains(rev.trim()) && manifest.contains("package = \"log-levels\""));
    let pin = format!("@{}", rev.trim());
    let wrong = format!("@{}", "a".repeat(40));
    let inconsistent = manifest.replace(&pin, &wrong);
    assert_ne!(manifest, inconsistent);
    fs::write(dir.join("wrong.toml"), &inconsistent).unwrap();
    call(dir, &["export", "--bundle", "kit"], true);
    fs::write(dir.join("kit/manifest.toml"), &inconsistent).unwrap();
    for args in [
        &["restore", "wrong.toml"][..],
        &["install", "--offline", "kit"],
    ] {
        let error = call(dir, args, false);
        assert!(error.contains("build.revision"), "{error}");
    }
    // A hexadecimal pin can differ in case from Cargo's lowercase receipt.
    fs::write(
        dir.join("pinned.toml"),
        manifest.replace(&pin, &pin.to_ascii_uppercase()),
    )
    .unwrap();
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
    let old_manifest = manifest.replace(rev.trim(), "refs/heads/main");
    fs::write(dir.join("legacy-ref.toml"), old_manifest).unwrap();
    let clean = dir.join("after-ref-moved");
    assert!(
        call(
            dir,
            &[
                "--home",
                clean.to_str().unwrap(),
                "restore",
                "legacy-ref.toml"
            ],
            false
        )
        .contains("离线包")
    );
    checked(
        github()
            .env("CARGO_HOME", dir.join("clean-cache"))
            .env("DAMENG_CLI_HOME", &clean)
            .args(["restore", "pinned.toml"]),
    );
    assert!(call(&clean, &["log-levels", "--dameng-plugin-info"], true).contains("日志级别统计"));
    assert!(checked(github().arg("up")).contains("可升级"));
    assert!(!call(dir, &["show", "@guangl/log-levels"], true).contains("日志新版"));
    assert!(checked(github().arg("upgrade")).contains("已升级"));
    assert!(call(dir, &["show", "@guangl/log-levels"], true).contains("日志新版"));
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
    // Finish the legacy migration before timing the two concurrent probes.
    let listing = call(dir, &["list"], true);
    for id in ["vanished", "healthy", "broken"] {
        assert!(listing.contains(&format!("@test/{id}")), "{listing}");
    }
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
    let mut deadline = Instant::now() + Duration::from_secs(60);
    let mut started = false;
    loop {
        let vanished = dir.join("vanished.git.started").exists();
        let healthy = dir.join("healthy.git.started").exists();
        if vanished && healthy {
            break;
        }
        if !started && (vanished || healthy) {
            started = true;
            deadline = Instant::now() + Duration::from_secs(10);
        }
        if Instant::now() >= deadline || update.try_wait().unwrap().is_some() {
            fs::write(dir.join("resume"), "").unwrap();
            let _ = update.kill();
            let result = update.wait_with_output().unwrap();
            panic!(
                "source probes did not overlap (vanished={vanished}, healthy={healthy}): {result:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let removal = cli(dir)
        .args(["remove", "@test/vanished"])
        .output()
        .unwrap();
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
            ("@test/broken".into(), None),
            (
                "@test/healthy".into(),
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
    assert!(call(dir, &["list"], true).contains("@test/legacy\tgithub\t1.0"));
    {
        let readonly = duckdb::Config::default()
            .access_mode(duckdb::AccessMode::ReadOnly)
            .unwrap();
        let db = duckdb::Connection::open_with_flags(dir.join("plugins.duckdb"), readonly).unwrap();
        assert!(call(dir, &["show", "@test/legacy"], true).contains("legacy"));
        let metadata: (String, String, String, u64, String) = db
            .query_row(
                "SELECT revision,package,bin,checked_at,latest FROM plugins WHERE id='@test/legacy'",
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
    call(dir, &["remove", "@test/legacy"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), record);
    call(dir, &["show", "@test/legacy"], false);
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
        let stdout = cmd(&["show", "@guangl/log-levels", "--path"]);
        assert_eq!(stdout.lines().count(), 1);
        let path = std::path::PathBuf::from(stdout.trim_end());
        assert!(path.is_absolute());
        path
    };
    let original = plugin_file();
    assert_eq!(installed_path(), original);
    assert!(checked(Command::new(&original).arg("--dameng-plugin-info")).contains("1.0"));
    assert!(cmd(&["list"]).contains("@guangl/log-levels\tfile\t1.0"));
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
    assert!(original.is_file());
    let replacement = installed_path();
    assert_eq!(replacement.parent(), Some(plugins.as_path()));
    assert_ne!(original, replacement);
    assert!(checked(Command::new(&replacement).arg("--dameng-plugin-info")).contains("2.0"));
    assert!(cmd(&["show", "@guangl/log-levels"]).contains("2.0"));
    cmd(&["remove", "@guangl/log-levels"]);
    assert!(!replacement.exists());
    assert_eq!(fs::read_dir(&plugins).unwrap().count(), 0);
    assert_eq!(fs::read_to_string(other_data).unwrap(), "keep");
    assert_eq!(cmd(&["list"]).lines().count(), 1);
}

#[test]
fn search_offline_leaves_installed_list_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let search = |keywords: &[&str]| {
        let out = cli(dir)
            .env("PATH", "")
            .arg("search")
            .args(keywords)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let (all, _) = search(&[]);
    assert!(all.contains("@guangl/dm-database-upgrade-remind"));
    assert!(all.contains("dm install @guangl/sqllog2db"));
    let (matched, _) = search(&["SqL", "日志"]);
    assert!(matched.contains("dm install @guangl/sqllog2db"));
    assert!(!matched.contains("dm-database-upgrade-remind"));
    let (matched, _) = search(&["升级 参数"]);
    assert!(matched.contains("dm install @guangl/dm-database-upgrade-remind"));
    assert!(!matched.contains("sqllog2db"));
    let (missing, explanation) = search(&["升级", "日志"]);
    assert!(missing.is_empty());
    assert!(explanation.contains("dm search"));
    assert!(!dir.join("plugins.duckdb").exists());
    assert!(!all.contains("--github"));
    let first = call(dir, &[], true);
    for (purpose, id) in [
        ("SQL 日志", "@guangl/sqllog2db"),
        ("默认参数", "@guangl/dm-database-upgrade-remind"),
    ] {
        assert!(
            first
                .lines()
                .any(|line| line.contains(purpose) && line.ends_with(&format!("dm install {id}")))
        );
    }
    assert!(
        call(dir, &["help", "install"], true)
            .contains("dm install --github guangl/dm-database-sqllog2db")
    );
    let output = cli(dir).arg("list").output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        "ID\t来源\t版本\t名称\t说明\t命令\n".as_bytes()
    );
    assert!(output.stderr.is_empty());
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
        assert!(list.contains("@local/keep\tfile\t1.0"));
        call(dir, &["show", "@guangl/instance"], false);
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
    assert!(call(dir, &["show", "@guangl/instance"], true).contains("1.0.0"));
    call(dir, &["remove", "@guangl/instance"], true);
    let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT checked_at FROM plugins WHERE id='@local/keep'",
            [],
            |r| { r.get::<_, u64>(0) }
        )
        .unwrap(),
        100
    );
}

#[cfg(unix)]
#[test]
fn lifecycle_hooks_follow_catalog_commits() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let link_manager = |home: &Path| {
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), home.join("dm")).unwrap();
    };
    link_manager(dir);
    let source = dir.join("plugin");
    let set_version = |version: &str| {
        fs::write(&source, r#"#!/bin/sh
set -eu
if [ "$1" = --dameng-plugin-info ]; then
    cat <<'INFO'
api_version = 1
id = "@test/sample"
name = "sample"
description = "sample hooks"
version = "@VERSION@"
hooks = ["pre_install","post_install","pre_upgrade","post_upgrade","pre_remove","post_remove"]
[config.encoding]
description = "file encoding"
default = "UTF-8"
INFO
    exit
fi
[ "$1" = --dameng-plugin-hook ]
[ "$DM_PLUGIN_ID" = @test/sample ]
[ "$DM_PLUGIN_VERSION" = @VERSION@ ]
[ "$DM_PLUGIN_DATA_DIR" = "$DAMENG_CLI_HOME/@test/sample" ]
dm="$DAMENG_CLI_HOME/dm"
case "$2" in
    pre_install|post_remove) if "$dm" show @test/sample --path 2>/dev/null; then exit 8; fi ;;
    pre_upgrade) [ "$("$dm" show @test/sample --path)" != "$0" ] ;;
    post_install|post_upgrade|pre_remove) [ "$("$dm" show @test/sample --path)" = "$0" ] ;;
esac
printf '%s %s %s\n' "$2" "$DM_PLUGIN_VERSION" "${DM_PLUGIN_PREVIOUS_VERSION:-none}" >> "$DAMENG_CLI_HOME/events"
[ ! -f "$DAMENG_CLI_HOME/fail-$2" ]
"#.replace("@VERSION@", version)).unwrap();
    };
    let events = || fs::read_to_string(dir.join("events")).unwrap();
    let fail = |hook: &str| dir.join(format!("fail-{hook}"));

    set_version("1");
    fs::write(fail("pre_install"), "").unwrap();
    call(dir, &["install", "plugin"], false);
    call(dir, &["show", "@test/sample"], false);
    fs::remove_file(fail("pre_install")).unwrap();
    call(dir, &["install", "plugin"], true);
    let shown: toml::Table = toml::from_str(&call(dir, &["show", "@test/sample"], true)).unwrap();
    assert_eq!(
        shown["config"]["encoding"]["default"].as_str(),
        Some("UTF-8")
    );
    assert!(shown["source"].is_str());
    call(dir, &["install", "plugin"], false);
    set_version("2");
    call(dir, &["update"], true);
    call(dir, &["upgrade", "--dry-run"], true);
    assert_eq!(
        events(),
        "pre_install 1 none\npre_install 1 none\npost_install 1 none\n"
    );
    fs::write(fail("pre_upgrade"), "").unwrap();
    call(dir, &["install", "--replace", "plugin"], false);
    assert!(call(dir, &["list"], true).contains("sample\tfile\t1"));
    fs::remove_file(fail("pre_upgrade")).unwrap();
    fs::write(fail("post_upgrade"), "").unwrap();
    let post_error = call(dir, &["upgrade"], false);
    assert!(post_error.contains("2 已安装"));
    assert!(post_error.contains("dm rollback @test/sample"));
    assert!(call(dir, &["list"], true).contains("sample\tfile\t2"));
    assert!(events().ends_with("pre_upgrade 2 1\npre_upgrade 2 1\npost_upgrade 2 1\n"));

    call(dir, &["export", "--bundle", "kit"], true);
    let airgap = dir.join("airgap");
    fs::create_dir(&airgap).unwrap();
    link_manager(&airgap);
    let kit = dir.join("kit");
    for _ in 0..2 {
        call(
            &airgap,
            &["install", "--offline", kit.to_str().unwrap()],
            true,
        );
    }
    assert_eq!(
        fs::read_to_string(airgap.join("events")).unwrap(),
        "pre_install 2 none\npost_install 2 none\n"
    );

    fs::write(fail("pre_remove"), "").unwrap();
    call(dir, &["remove", "@test/sample"], false);
    call(dir, &["show", "@test/sample", "--path"], true);
    fs::remove_file(fail("pre_remove")).unwrap();
    fs::write(fail("post_remove"), "").unwrap();
    assert!(call(dir, &["remove", "@test/sample"], false).contains("已移除"));
    call(dir, &["show", "@test/sample"], false);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 0);
    assert!(events().ends_with("pre_remove 2 none\npre_remove 2 none\npost_remove 2 none\n"));
}

#[cfg(unix)]
#[test]
fn json_plugin_metadata_round_trips_through_show() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let info = serde_json::json!({
        "api_version": 1, "id": "@test/sample", "version": "1.0",
        "name": "示例", "description": "format test",
        "example": "report --last 10",
        "hooks": ["pre_remove"],
        "config": {"enabled": {"description": "开关", "default": true}}
    });
    let script = dir.join("plugin");
    fs::write(&script, format!("#!/bin/sh\n[ \"$#\" = 1 ] && [ \"$1\" = --dameng-plugin-info ] || exit 9\nprintf '%s\\n' '{info}'\n")).unwrap();
    call(dir, &["install", "plugin"], true);
    let result = call(dir, &["show", "@test/sample", "--format", "json"], true);
    let mut actual: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert!(actual.as_object_mut().unwrap().remove("source").is_some());
    assert_eq!(actual, info);
    let toml: toml::Table = toml::from_str(&call(
        dir,
        &["show", "@test/sample", "--format", "toml"],
        true,
    ))
    .unwrap();
    assert_eq!(toml["config"]["enabled"]["default"].as_bool(), Some(true));
    let malformed = info
        .to_string()
        .replace("report --last 10", r"report\n--last 10");
    fs::write(
        &script,
        format!("#!/bin/sh\nprintf '%s\\n' '{malformed}'\n"),
    )
    .unwrap();
    assert!(call(dir, &["install", "plugin", "--replace"], false).contains("非空单行参数文本"));
    call(dir, &["show", "@test/sample", "--format", "csv"], false);
    call(
        dir,
        &["show", "@test/sample", "--path", "--format", "json"],
        false,
    );
}

#[cfg(unix)]
#[test]
fn v4_migration_preserves_existing_hook_data() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("bin")).unwrap();
    fs::create_dir(dir.join("tool")).unwrap();
    fs::write(dir.join("tool/state"), "existing").unwrap();
    let bin = dir.join("bin/plugin-test");
    fs::write(
        &bin,
        r#"#!/bin/sh
set -eu
[ "$2" = pre_remove ]
[ "$DM_PLUGIN_ID" = @local/tool ]
[ "$(cat "$DM_PLUGIN_DATA_DIR/state")" = existing ]
"#,
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    {
        let conn = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
        conn.execute_batch("CREATE TABLE dm_catalog_meta(schema_version UINTEGER PRIMARY KEY);
            INSERT INTO dm_catalog_meta VALUES (4);
            CREATE TABLE plugins (id VARCHAR PRIMARY KEY, api_version UINTEGER, name VARCHAR,
                description VARCHAR, version VARCHAR, origin VARCHAR, source VARCHAR, executable VARCHAR,
                release_tag VARCHAR, capabilities VARCHAR, revision VARCHAR, package VARCHAR, bin VARCHAR,
                checked_at UBIGINT, latest VARCHAR);
            INSERT INTO plugins VALUES ('tool',1,'Tool','test','1','file','/old/source','plugin-test',
                NULL,'hooks = [\"pre_remove\"]',NULL,NULL,NULL,100,'1');").unwrap();
    }
    let json = call(dir, &["show", "@local/tool", "--format", "json"], true);
    let info: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(info["id"], "@local/tool");
    call(dir, &["remove", "@local/tool"], true);
    assert!(dir.join("tool/state").is_file());
}

#[test]
fn newer_catalog_version_is_reported_and_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    call(dir, &["list"], true);
    let file = dir.join("plugins.duckdb");
    let version = u32::MAX;
    duckdb::Connection::open(&file)
        .unwrap()
        .execute("UPDATE dm_catalog_meta SET schema_version=?", [version])
        .unwrap();
    let error = call(dir, &["list"], false);
    assert!(
        error.contains(&format!("不支持插件数据库结构版本 {version}")),
        "{error}"
    );
    let saved: u32 = duckdb::Connection::open(&file)
        .unwrap()
        .query_row("SELECT schema_version FROM dm_catalog_meta", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(saved, version);
}

#[test]
fn system_error_keeps_operation_and_os_reason_in_stderr_and_log() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let output = cli(dir).args(["restore", "absent.toml"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    let log = fs::read_to_string(dir.join("logs/dm-cli.log")).unwrap();
    for text in [&stderr, &log] {
        assert_eq!(text.matches("[DM-IO-MISSING]").count(), 1);
        assert!(text.contains("读取清单 absent.toml") && text.contains("os error 2"));
    }

    let output = cli(dir)
        .args(["--log-level", "off", "restore", "absent.toml"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("[DM-IO-MISSING]"));
    assert_eq!(
        fs::read_to_string(dir.join("logs/dm-cli.log")).unwrap(),
        log
    );
}
