use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use super::{plugin, run, script};

#[test]
fn migrates_v2_rows_and_their_update_state() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let filename = dir.join("plugins.duckdb");
    {
        let db = duckdb::Connection::open(&filename).unwrap();
        db.execute_batch("CREATE TABLE dm_catalog_meta(schema_version UINTEGER PRIMARY KEY);
            INSERT INTO dm_catalog_meta VALUES (2);
            CREATE TABLE plugins(id VARCHAR PRIMARY KEY,api_version UINTEGER,name VARCHAR,description VARCHAR,
                version VARCHAR,origin VARCHAR,source VARCHAR,executable VARCHAR,revision VARCHAR,package VARCHAR,
                bin VARCHAR,checked_at UBIGINT,latest VARCHAR);
            INSERT INTO plugins VALUES('sample',1,'sample','test','1','github','https://github.com/test/sample.git',
                'plugin-test','prev','pkg','bin',123,'next');").unwrap();
    }
    assert!(run(dir, dir, dir, &["list"], true).contains("@test/sample\tgithub\t1"));
    let db = duckdb::Connection::open(&filename).unwrap();
    let ok: bool = db.query_row("SELECT release_tag IS NULL AND revision='prev' AND package='pkg' AND bin='bin'
        AND checked_at=123 AND latest='next' AND (SELECT schema_version FROM dm_catalog_meta)=10 FROM plugins",
        [], |r| r.get(0)).unwrap();
    assert!(ok);
}

#[test]
fn a_timed_out_probe_does_not_hide_healthy_updates() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    for name in ["slow", "healthy"] {
        script(&dir.join(name), &plugin(&format!("@test/{name}"), "1"));
        run(dir, dir, dir, &["install", name], true);
    }
    script(&dir.join("slow"), "#!/bin/sh\nexec /bin/sleep 60\n");
    script(&dir.join("healthy"), &plugin("@test/healthy", "2"));
    let out = Command::new(env!("CARGO_BIN_EXE_dm"))
        .arg("--home")
        .arg(dir)
        .arg("update")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("slow") && err.contains("超时"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("healthy  可升级 1 → 2"));
    assert!(run(dir, dir, dir, &["show", "@test/slow"], true).contains("version = \"1\""));
}

#[test]
fn missing_installed_program_reports_error_and_can_be_repaired() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "@test/demo";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("source"), &plugin(id, "1"));
    call(&["install", "source"], true);
    fs::remove_file(call(&["show", id, "--path"], true).trim()).unwrap();
    for args in [vec![id], vec!["--home", dir.to_str().unwrap(), "run", id]] {
        assert!(call(&args, false).contains("无法运行插件 @test/demo"));
    }
    assert!(call(&["show", id, "--path"], false).contains("可执行文件"));
    assert!(call(&["run", "@other/demo"], false).contains("找不到插件"));
    call(&["install", "source", "--replace"], true);
    assert!(Path::new(call(&["show", id, "--path"], true).trim()).is_file());
}

#[test]
fn pre_upgrade_timeout_releases_lock_and_keeps_installed_version() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let id = "@test/locked";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&source, &plugin(id, "1"));
    call(&["install", "source"], true);
    let original = call(&["show", id, "--path"], true);

    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), dir.join("dm")).unwrap();
    let hook = r#"if [ "$1" = --dameng-plugin-hook ]; then
    [ "$2" = pre_upgrade ] || exit 2
    if dm remove "$DM_PLUGIN_ID" 2>lock-error; then exit 3; fi
    exec /bin/sleep 120
fi"#;
    let metadata = plugin(id, "2").replace("#!/bin/sh", &format!("#!/bin/sh\n{hook}"));
    script(
        &source,
        &(metadata + "printf '%s\\n' 'hooks = [\"pre_upgrade\"]'\n"),
    );
    let error = call(&["install", "source", "--replace"], false);
    assert!(error.contains("pre_upgrade 超时"), "{error}");
    assert!(
        fs::read_to_string(dir.join("lock-error"))
            .unwrap()
            .contains("无法锁定插件 @test/locked")
    );
    assert_eq!(call(&["show", id, "--path"], true), original);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 1);

    script(&source, &plugin(id, "2"));
    call(&["install", "source", "--replace"], true);
    assert!(call(&["show", id], true).contains("version = \"2\""));
}

#[test]
fn catalog_write_failure_preserves_binary_and_discards_candidate() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let id = "@test/write";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&source, &plugin(id, "1"));
    call(&["install", "source"], true);
    let original = call(&["show", id, "--path"], true);

    script(&source, &plugin("@test/reserved", "2"));
    call(&["install", "source"], true);
    // Inject a catalog constraint so the error occurs after metadata validation.
    let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
    db.execute_batch("CREATE UNIQUE INDEX test_unique_version ON plugins(version)")
        .unwrap();
    drop(db);
    script(&source, &plugin(id, "2"));
    let error = call(&["install", "--replace", "source"], false);
    assert!(error.to_lowercase().contains("constraint"), "{error}");
    assert_eq!(call(&["show", id, "--path"], true), original);
    assert_eq!(
        fs::read_to_string(original.trim()).unwrap(),
        plugin(id, "1")
    );
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 2);
}

#[test]
fn rollback_restores_previous_program_and_source_once_and_preserves_local_name() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "@test/restore";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let active_path = || std::path::PathBuf::from(call(&["show", id, "--path"], true).trim());
    let binaries = || fs::read_dir(dir.join("bin")).unwrap().count();

    script(&dir.join("original"), &plugin(id, "1"));
    call(&["install", "original"], true);
    assert!(call(&["rollback", id], false).contains("没有可回退"));
    let v1 = active_path();

    script(&dir.join("original"), &plugin(id, "2"));
    call(&["upgrade", id], true);
    let v2 = active_path();
    assert!(v1.is_file());
    script(&dir.join("replacement"), &plugin(id, "3"));
    call(&["install", "--replace", "replacement"], true);
    assert!(!v1.exists());
    assert!(v2.is_file());
    call(&["install", "--replace", "replacement"], true);
    assert_eq!(binaries(), 2);
    call(&["rename", "restore", "usable"], true);
    let v3 = active_path();
    let temporarily_missing = dir.join("saved");
    fs::rename(&v2, &temporarily_missing).unwrap();
    assert!(call(&["rollback", id], false).contains("上一版程序"));
    assert_eq!(active_path(), v3);
    fs::rename(temporarily_missing, &v2).unwrap();
    fs::remove_file(dir.join("replacement")).unwrap();
    assert!(call(&["rollback", "usable"], true).contains("3 → 2"));
    assert_eq!(fs::read_to_string(active_path()).unwrap(), plugin(id, "2"));
    assert!(!v2.exists());
    assert!(!v3.exists());
    assert!(call(&["usable", "--dameng-plugin-info"], true).contains("version = \"2\""));
    let shown: serde_json::Value =
        serde_json::from_str(&call(&["show", id, "--format", "json"], true)).unwrap();
    assert!(shown["source"].as_str().unwrap().ends_with("/original"));
    assert!(call(&["rollback", id], false).contains("没有可回退"));
    script(&dir.join("original"), &plugin(id, "4"));
    assert!(call(&["upgrade", "--dry-run", id], true).contains("2 → 4"));
    call(&["upgrade", id], true);
    assert_eq!(binaries(), 2);
    call(&["remove", id], true);
    assert_eq!(binaries(), 0);
    call(&["install", "original"], true);
    assert!(call(&["rollback", id], false).contains("没有可回退"));
}

#[test]
fn migrates_v8_with_no_rollback_until_first_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "@test/upgrade";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("plugin"), &plugin(id, "1"));
    call(&["install", "plugin"], true);
    duckdb::Connection::open(dir.join("plugins.duckdb"))
        .unwrap()
        .execute_batch("ALTER TABLE plugins DROP COLUMN declared_command; DROP TABLE previous_plugins; UPDATE dm_catalog_meta SET schema_version=8")
        .unwrap();
    assert!(call(&["rollback", id], false).contains("没有可回退"));
    script(&dir.join("plugin"), &plugin(id, "2"));
    call(&["upgrade", id], true);
    call(&["rollback", id], true);
    assert!(call(&["show", id], true).contains("version = \"1\""));
}

#[test]
fn v9_migration_preserves_declared_commands_for_dispatch_and_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str]| run(dir, dir, dir, args, true);
    let id = "@test/tool";
    for (version, command) in [("1", "old-name"), ("2", "new-name")] {
        script(
            &dir.join("program"),
            &format!("{}echo 'command = \"{command}\"'\n", plugin(id, version)),
        );
        call(&["install", "--replace", "program"]);
    }
    let path = dir.join("plugins.duckdb");
    let downgrade = duckdb::Connection::open(&path).unwrap();
    downgrade
        .execute_batch(
            "ALTER TABLE plugins DROP COLUMN declared_command;
             ALTER TABLE previous_plugins DROP COLUMN declared_command;
             UPDATE dm_catalog_meta SET schema_version=9",
        )
        .unwrap();
    drop(downgrade);
    assert!(call(&["new-name", "--dameng-plugin-info"]).contains("version = \"2\""));
    let db = duckdb::Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row("SELECT declared_command FROM previous_plugins", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
        "old-name"
    );
    drop(db);
    call(&["rollback", "new-name"]);
    assert!(call(&["old-name", "--dameng-plugin-info"]).contains("version = \"1\""));
}

#[test]
fn rollback_rejects_an_upgrade_prepared_for_an_earlier_activation() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "@test/reentrant";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), dir.join("dm")).unwrap();
    script(&dir.join("git"), "#!/bin/sh\nexec /bin/cat revision\n");
    script(
        &dir.join("cargo"),
        r#"#!/bin/sh
set -eu
while [ "$1" != --root ]; do shift; done
out="$2/bin"
# The upgrade already selected the old activation. Replace and roll it back
# before returning the new build, outside the plugin metadata probe timeout.
if [ -f simulate-rollback ]; then
    dm install intermediate --replace
    dm rollback @test/reentrant
fi
/bin/mkdir -p "$out"
/bin/cp source "$out/reentrant"
read -r sha ref < revision
printf '[v1]\n"reentrant 1.0.0 (git+https://github.com/test/reentrant.git#%s)" = ["reentrant"]\n' "$sha" > "$2/.crates.toml"
"#,
    );
    fs::write(dir.join("revision"), format!("{}\tHEAD\n", "1".repeat(40))).unwrap();
    script(&dir.join("source"), &plugin(id, "1"));
    call(&["install", "--github", "test/reentrant"], true);
    fs::write(dir.join("revision"), format!("{}\tHEAD\n", "3".repeat(40))).unwrap();
    script(&dir.join("source"), &plugin(id, "3"));
    script(&dir.join("intermediate"), &plugin(id, "2"));
    call(&["update"], true);
    fs::write(dir.join("simulate-rollback"), "").unwrap();
    let error = call(&["upgrade", id], false);
    assert!(error.contains("已被其他进程修改"), "{error}");
    let active = call(&["show", id], true);
    assert!(active.contains("version = \"1\""), "{active}");
}

#[test]
fn preview_lists_updates_and_errors_but_groups_unaffected_plugins() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for short in ["current", "ahead", "upgradeable", "missing"] {
        script(&dir.join(short), &plugin(&format!("@test/{short}"), "2"));
        run(dir, dir, dir, &["install", short], true);
    }
    script(&dir.join("ahead"), &plugin("@test/ahead", "1"));
    script(&dir.join("upgradeable"), &plugin("@test/upgradeable", "3"));
    fs::remove_file(dir.join("missing")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_dm"))
        .env("DAMENG_CLI_HOME", dir)
        .args(["upgrade", "-n"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let preview = String::from_utf8(out.stdout).unwrap();
    assert!(preview.contains("@test/upgradeable  可升级 2 → 3"));
    assert!(preview.contains("1 个已是最新，1 个高于来源版本"));
    assert!(!preview.contains("@test/current"));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("@test/missing")
    );
    assert!(run(dir, dir, dir, &["upgrade", "-n", "current"], true).contains("已是最新版本 2"));
}

#[test]
fn rollback_keeps_the_active_version_if_the_backup_lost_execute_permission() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("tool"), &plugin("@test/tool", "1"));
    call(&["install", "tool"], true);
    let backup = call(&["show", "tool", "--path"], true);
    script(&dir.join("tool"), &plugin("@test/tool", "2"));
    call(&["upgrade", "tool"], true);
    fs::set_permissions(backup.trim(), fs::Permissions::from_mode(0o600)).unwrap();
    assert!(call(&["rollback", "tool"], false).contains("执行权限"));
    assert!(call(&["tool", "--dameng-plugin-info"], true).contains("version = \"2\""));
    fs::set_permissions(backup.trim(), fs::Permissions::from_mode(0o700)).unwrap();
    call(&["rollback", "tool"], true);
    assert!(call(&["tool", "--dameng-plugin-info"], true).contains("version = \"1\""));
}

#[test]
fn publication_checks_the_staged_program_after_pre_upgrade() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("tool"), &plugin("@test/tool", "1"));
    call(&["install", "tool"], true);
    let original = call(&["show", "tool", "--path"], true);
    let code = plugin("@test/tool", "2").replace(
        "#!/bin/sh",
        r#"#!/bin/sh
if [ "$1" = --dameng-plugin-hook ]; then
    /bin/chmod 600 "$0"
    exit
fi"#,
    ) + "echo 'hooks = [\"pre_upgrade\"]'\n";
    script(&dir.join("tool"), &code);
    assert!(call(&["upgrade", "tool"], false).contains("执行权限"));
    assert_eq!(call(&["show", "tool", "--path"], true), original);
    assert_eq!(fs::read_dir(dir.join("bin")).unwrap().count(), 1);
}

#[test]
fn explicit_aliases_survive_install_reset_upgrade_and_rollback_conflicts() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("owner"), &plugin("@test/owner", "1"));
    let tool = dir.join("candidate");
    script(&tool, &plugin("@test/tool", "1"));
    call(&["install", "owner", "--as", "tool"], true);
    let err = call(&["install", "candidate"], false);
    assert!(
        err.contains("@test/owner") && err.contains("@test/tool"),
        "{err}"
    );
    call(&["install", "candidate", "--as", "other"], true);
    call(&["rename", "other", "--reset"], false);
    assert!(call(&["other", "--dameng-plugin-info"], true).contains("@test/tool"));
    call(&["export", "--bundle", "kit"], true);
    run(
        &dir.join("dest"),
        dir,
        dir,
        &["install", "--offline", "kit"],
        true,
    );

    call(&["rename", "@test/owner", "--reset"], true);
    call(&["rename", "other", "--reset"], true);
    script(
        &tool,
        &(plugin("@test/tool", "2") + "echo 'command = \"scan\"'\n"),
    );
    call(&["rename", "owner", "scan"], true);
    call(&["upgrade", "@test/tool"], false);
    call(&["install", "candidate", "--replace"], false);
    assert!(call(&["tool", "--dameng-plugin-info"], true).contains("version = \"1\""));
    call(&["rename", "@test/owner", "--reset"], true);
    call(&["upgrade", "@test/tool"], true);
    call(&["rename", "owner", "tool"], true);
    call(&["rollback", "@test/tool"], false);
    assert!(call(&["scan", "--dameng-plugin-info"], true).contains("version = \"2\""));
    call(&["rename", "@test/owner", "--reset"], true);
    call(&["rollback", "@test/tool"], true);
    assert!(call(&["tool", "--dameng-plugin-info"], true).contains("version = \"1\""));
}

#[test]
fn legacy_alias_collision_blocks_export_until_renamed() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    for file in ["owner", "tool"] {
        script(&dir.join(file), &plugin(&format!("@test/{file}"), "1"));
        call(&["install", file], true);
    }
    duckdb::Connection::open(dir.join("plugins.duckdb"))
        .unwrap()
        .execute_batch("UPDATE plugins SET local_command='tool' WHERE id='@test/owner'")
        .unwrap();
    for args in [
        &["export", "plugins.toml"][..],
        &["export", "--bundle", "kit"],
    ] {
        assert!(call(args, false).contains("dm rename"));
        assert!(!dir.join(args.last().unwrap()).exists());
    }
    call(&["rename", "@test/owner", "fixed"], true);
    call(&["export", "--bundle", "kit"], true);
}
