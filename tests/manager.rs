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
fn customize_update_and_remove() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let definition = call(dir, &["show", "sessions"], true);
    fs::write(dir.join("custom.toml"), &definition).unwrap();
    call(dir, &["install", "custom.toml"], false);
    let custom = definition.replace("id = \"sessions\"", "id = \"custom\"");
    fs::write(dir.join("custom.toml"), &custom).unwrap();
    call(dir, &["install", "custom.toml"], true);
    assert!(call(dir, &[], true).contains("custom\t自定义\t启用"));
    call(dir, &["install", "custom.toml"], false);
    call(dir, &["disable", "custom"], true);
    fs::write(
        dir.join("custom.toml"),
        custom.replace("SESSION_COUNT", "TOTAL"),
    )
    .unwrap();
    call(dir, &["install", "--replace", "custom.toml"], true);
    assert!(call(dir, &["sql", "custom"], false).contains("已停用"));
    assert!(call(dir, &["run", "custom", "--login", "TEST"], false).contains("已停用"));
    call(dir, &["enable", "custom"], true);
    assert!(call(dir, &["sql", "custom"], true).contains("COUNT(*) AS TOTAL"));
    fs::write(dir.join("custom.toml"), "unknown = true").unwrap();
    call(dir, &["install", "--replace", "custom.toml"], false);
    assert!(call(dir, &["sql", "custom"], true).contains("COUNT(*) AS TOTAL"));
    call(dir, &["remove", "custom"], true);
    call(dir, &["show", "custom"], false);
    call(dir, &["remove", "sessions"], false);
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

#[cfg(unix)]
#[test]
fn disql_receives_script_and_failure_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let client = dir.path().join("disql");
    fs::write(&client, "#!/bin/sh\n[ \"$1\" = '-L' ] && [ \"$2\" = 'REPORT@demo' ] && [ \"$3\" = '@plugin.sql' ] || exit 8\ncat plugin.sql\nexit \"$MOCK_STATUS\"\n").unwrap();
    fs::set_permissions(&client, fs::Permissions::from_mode(0o700)).unwrap();
    let mut cmd = cli(dir.path());
    cmd.env("PATH", format!("{}:/bin", dir.path().display()))
        .args(["run", "instance", "--login", "REPORT@demo"]);
    let output = cmd.env("MOCK_STATUS", "0").output().unwrap();
    assert!(output.status.success());
    let body = String::from_utf8(output.stdout).unwrap();
    assert!(body.starts_with("WHENEVER SQLERROR EXIT 1 ROLLBACK\n"));
    assert!(body.contains("FROM V$INSTANCE;"));
    assert!(body.ends_with("EXIT SUCCESS\n"));
    assert!(
        !cmd.env("MOCK_STATUS", "1")
            .output()
            .unwrap()
            .status
            .success()
    );
}
