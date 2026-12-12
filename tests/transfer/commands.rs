use std::process::Command;

use super::{plugin, run, script};

#[test]
fn dispatch_preserves_os_arguments_stdio_and_status() {
    use std::ffi::OsString;
    use std::io::Write;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    for id in ["@alice/demo", "@bob/demo", "@alice/list"] {
        let code = plugin(id, "1").replace(
            "[ \"$1\" = --dameng-plugin-info ] || exit 9",
            &format!(
                r#"if [ "$1" != --dameng-plugin-info ]; then
[ "$1" != signal ] || kill -TERM $$
printf '%s\n' '{id}' "$@" >&2
/bin/cat
exit 37
fi"#
            ),
        );
        script(&dir.join("program"), &code);
        run(dir, dir, dir, &["install", "program"], true);
        let action = match id {
            "@alice/demo" => vec!["demo"],
            "@alice/list" => {
                assert!(run(dir, dir, dir, &["run", "list"], false).contains("内置命令"));
                assert!(run(dir, dir, dir, &[id], false).contains("dm rename"));
                run(dir, dir, dir, &["rename", id, "items"], true);
                vec!["run", "items"]
            }
            _ => {
                run(dir, dir, dir, &["rename", id, "demo-b"], true);
                vec![id]
            }
        };
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dm"));
        let arg = OsString::from_vec(vec![0xff, b'x']);
        let mut child = cmd
            .arg("--home")
            .arg(dir)
            .args(action)
            .args(["--help", "a b", "--home", "--"])
            .arg(arg)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"pipe\0in\n")
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(37));
        assert_eq!(out.stdout, b"pipe\0in\n");
        let mut stderr = format!("{id}\n--help\na b\n--home\n--\n").into_bytes();
        stderr.extend_from_slice(b"\xffx\n");
        assert_eq!(out.stderr, stderr);
    }
    let status = Command::new(env!("CARGO_BIN_EXE_dm"))
        .arg("--home")
        .arg(dir)
        .args(["@alice/demo", "signal"])
        .status()
        .unwrap();
    assert_eq!(status.signal(), Some(15));
}

#[test]
fn scoped_ids_isolate_same_name_plugins_and_reject_invalid_names() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    let call = |args: &[&str], ok| run(&home, dir, dir, args, ok);
    for invalid in [
        "demo",
        "author/demo",
        "@/demo",
        "@a/",
        "@a/../demo",
        "@../demo",
        "@a/x/y",
        "@a/Demo",
        "@a/-demo",
        "@a/x\\y",
        "@a/demo ",
        "@a/@demo",
    ] {
        script(&dir.join("candidate"), &plugin(invalid, "1"));
        assert!(call(&["install", "candidate"], false).contains("@作者名/插件名"));
    }
    assert_eq!(call(&["list"], true).lines().count(), 1);
    for id in ["@alice/demo", "@bob/demo"] {
        script(&dir.join("candidate"), &plugin(id, "1"));
        call(&["install", "candidate"], true);
        assert!(call(&["show", id], true).contains(id));
    }
    for args in [vec!["demo"], vec!["run", "demo"]] {
        let error = call(&args, false);
        assert!(error.contains("@alice/demo、@bob/demo"), "{error}");
    }
    for args in [
        vec!["show", "demo"],
        vec!["upgrade", "demo"],
        vec!["remove", "demo"],
        vec!["rollback", "demo"],
        vec!["rename", "demo", "new"],
    ] {
        assert!(call(&args, false).contains("@alice/demo、@bob/demo"));
    }
    call(&["export", "--bundle", "pair"], true);
    let restored = dir.join("copy");
    run(&restored, dir, dir, &["install", "--offline", "pair"], true);
    call(&["remove", "@alice/demo"], true);
    assert!(call(&["show", "@bob/demo"], true).contains("@bob/demo"));
    assert_eq!(run(&restored, dir, dir, &["list"], true).lines().count(), 3);
}

#[test]
fn every_dispatch_rejects_collisions_even_with_an_old_preference() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let alice = "@alice/tool";
    let bob = "@bob/scanner";
    for id in [alice, bob] {
        let code = plugin(id, "1").replace(
            "[ \"$1\" = --dameng-plugin-info ] || exit 9",
            "if [ \"$1\" != --dameng-plugin-info ]; then echo ran >> launched; exit 0; fi",
        );
        script(
            &dir.join("candidate"),
            &format!("{code}echo 'command = \"scan\"'\n"),
        );
        call(&["install", "candidate"], true);
    }
    {
        let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
        db.execute_batch("ALTER TABLE plugins DROP COLUMN declared_command; DROP TABLE previous_plugins; CREATE TABLE command_preferences(command VARCHAR PRIMARY KEY, plugin_id VARCHAR NOT NULL);
            INSERT INTO command_preferences VALUES ('scan','@alice/tool'); UPDATE dm_catalog_meta SET schema_version=7").unwrap();
    }
    for _ in 0..2 {
        for args in [
            vec!["scan"],
            vec!["run", "scan"],
            vec![alice],
            vec!["run", bob],
        ] {
            let error = call(&args, false);
            assert!(
                error.contains(alice) && error.contains(bob) && error.contains("dm rename"),
                "{error}"
            );
        }
    }
    assert!(!dir.join("launched").exists());
    assert!(!call(&["--help"], true).contains("prefer"));
    call(&["prefer", "scan", alice], false);
    call(&["rename", bob, "scan-b"], true);
    assert!(call(&["scan", "--dameng-plugin-info"], true).contains(alice));
    assert!(call(&["run", "scan-b", "--dameng-plugin-info"], true).contains(bob));
    call(&["rename", bob, "--reset"], true);
    assert!(call(&["scan"], false).contains("dm rename"));
    assert!(!dir.join("launched").exists());
}

#[test]
fn local_renames_survive_upgrades_and_resolve_collisions() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let alice = "@alice/tool";
    let bob = "@bob/other";
    let write_plugin = |file: &str, id: &str, version: &str, command: &str| {
        script(
            &dir.join(file),
            &format!("{}echo 'command = \"{command}\"'\n", plugin(id, version)),
        );
    };
    write_plugin("alice", alice, "1", "scan");
    write_plugin("bob", bob, "1", "scan");
    call(&["install", "alice"], true);
    // Reopen a v6 catalog with an existing preference.
    {
        let db = duckdb::Connection::open(dir.join("plugins.duckdb")).unwrap();
        db.execute_batch("ALTER TABLE plugins DROP COLUMN declared_command; ALTER TABLE plugins DROP COLUMN local_command; DROP TABLE previous_plugins; CREATE TABLE command_preferences(command VARCHAR PRIMARY KEY, plugin_id VARCHAR NOT NULL); INSERT INTO command_preferences VALUES ('scan','@alice/tool'); UPDATE dm_catalog_meta SET schema_version=6").unwrap();
    }
    assert!(call(&["scan", "--dameng-plugin-info"], true).contains(alice));
    for name in ["scan", "help", "up", "install", "../bad"] {
        call(&["install", "bob", "--as", name], false);
        call(&["show", bob], false);
    }
    call(&["install", "bob", "--as", "scan-b"], true);
    assert!(call(&["scan-b", "--dameng-plugin-info"], true).contains(bob));
    assert!(call(&["scan", "--dameng-plugin-info"], true).contains(alice));
    call(&["rename", alice, "scan-b"], false);
    call(&["rename", alice, "scan-a"], true);
    assert!(call(&["scan"], false).contains("找不到插件"));
    assert!(call(&["list"], true).contains("\tscan-a\n"));
    assert!(call(&["run", "scan-a", "--dameng-plugin-info"], true).contains(alice));
    assert!(call(&["run", bob, "--dameng-plugin-info"], true).contains(bob));
    write_plugin("bob", bob, "2", "index");
    call(&["update"], true);
    call(&["upgrade", bob], true);
    let shown: serde_json::Value =
        serde_json::from_str(&call(&["show", bob, "--format", "json"], true)).unwrap();
    assert_eq!(shown["command"], "index");
    assert_eq!(shown["local_command"], "scan-b");
    assert!(call(&["scan-b", "--dameng-plugin-info"], true).contains("version = \"2\""));
    call(&["rename", bob, "--reset"], true);
    call(&["scan-b"], false);
    assert!(call(&["index", "--dameng-plugin-info"], true).contains(bob));
    call(&["remove", alice], true);
    call(&["install", "alice"], true);
    call(&["scan-a"], false);
}

#[test]
fn declared_command_is_independent_of_install_id() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "@test/log-tools";
    let source = dir.join("binary");
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let metadata = |command: &str| {
        format!(
            "{}printf '%s\\n' 'command = \"{command}\"'\n",
            plugin(id, "1")
        )
    };
    script(&source, &metadata("two words"));
    assert!(call(&["install", "binary"], false).contains("无效的插件命令名"));
    script(&source, &metadata("sqllog"));
    call(&["install", "binary"], true);
    assert!(call(&["list"], true).contains("\tsqllog\n"));
    assert!(call(&["sqllog", "--dameng-plugin-info"], true).contains(id));
    assert!(call(&["run", "sqllog", "--dameng-plugin-info"], true).contains(id));
    assert!(call(&["log-tools"], false).contains("找不到插件"));
    script(&source, &metadata("log-count"));
    call(&["install", "binary", "--replace"], true);
    assert!(call(&["sqllog"], false).contains("找不到插件"));
    assert!(call(&["log-count", "--dameng-plugin-info"], true).contains(id));
}

#[test]
fn completion_uses_active_home_and_never_changes_the_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("plugins home");
    let other = dir.join("unused");
    let complete = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_dm"))
            .env("DM_COMPLETE", "zsh")
            .env("DAMENG_CLI_HOME", &other)
            .env("_CLAP_COMPLETE_INDEX", args.len().to_string())
            .args(["--", "dm"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(complete(&["install", "@guangl/sq"]).contains("@guangl/sqllog2db"));
    assert!(complete(&["install", "sq"]).contains("sqllog2db"));
    assert!(complete(&["remove", "sq"]).is_empty());
    assert!(!other.exists());
    script(&dir.join("candidate"), &plugin("@test/sql", "1"));
    run(
        &home,
        dir,
        dir,
        &["install", "candidate", "--as", "sql-check"],
        true,
    );
    let path = home.to_str().unwrap();
    for args in [
        vec!["--home", path, "sql"],
        vec!["remove", "--home", path, "sql"],
    ] {
        assert!(complete(&args).contains("sql-check"));
    }
    run(&home, dir, dir, &["rename", "sql-check", "--reset"], true);
    assert!(!complete(&["--home", path, "rollback", "sql"]).contains("sql-check"));
    assert!(!other.exists());
}

#[test]
fn explicit_commands_survive_conflicting_defaults_and_rollback() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let program = |version, name| {
        script(
            &dir.join("tool"),
            &(plugin("@test/tool", version) + &format!("echo 'command = \"{name}\"'\n")),
        );
    };
    program("1", "report");
    call(&["install", "tool"], true);
    program("2", "index");
    call(&["upgrade", "report"], true);
    script(&dir.join("other"), &plugin("@test/other", "1"));
    call(&["install", "other", "--as", "report"], true);
    let conflict = |args: &[&str]| {
        let error = call(args, false);
        assert!(
            error.contains("@test/other") && error.contains("@test/tool"),
            "{error}"
        );
        assert!(call(&["report", "--dameng-plugin-info"], true).contains("@test/other"));
    };
    conflict(&["rollback", "index"]);
    program("3", "report");
    call(&["update"], true);
    conflict(&["upgrade", "index"]);
    conflict(&["install", "tool", "--replace"]);
    call(&["rename", "index", "safe"], true);
    call(&["rollback", "safe"], true);
    conflict(&["rename", "safe", "--reset"]);
    call(&["remove", "@test/other"], true);
    call(&["rename", "safe", "--reset"], true);
    assert!(call(&["report", "--dameng-plugin-info"], true).contains("@test/tool"));
}

#[test]
fn powershell_completion_distinguishes_management_from_execution() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("plugin home");
    let complete = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_dm"))
            .env("DM_COMPLETE", "powershell")
            .env("DAMENG_CLI_HOME", dir.join("unused"))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(complete(&[]).contains("Register-ArgumentCompleter"));
    assert!(complete(&["--", "dm", "ins"]).contains("install"));
    for author in ["alice", "bob", "carol"] {
        script(
            &dir.join("candidate"),
            &plugin(&format!("@{author}/scan"), "1"),
        );
        run(&home, dir, dir, &["install", "candidate"], true);
    }
    let option = format!("--home={}", home.display());
    let manage = complete(&["--", "dm", &option, "remove", "@"]);
    let overview = run(&home, dir, dir, &[], true);
    for author in ["alice", "bob", "carol"] {
        let id = format!("@{author}/scan");
        assert!(manage.contains(&id), "{manage}");
        assert!(overview.contains(&id) && overview.contains("重名"));
    }
    assert!(!complete(&["--", "dm", &option, "run", "sc"]).contains("scan"));
    assert!(!dir.join("unused").exists());
}
