#![cfg(unix)]
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn run(home: &Path, cwd: &Path, path: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_dm"))
        .current_dir(cwd)
        .env("DAMENG_CLI_HOME", home)
        .env("PATH", path)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

fn script(path: &Path, code: &str) {
    fs::write(path, code).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn plugin(id: &str, version: &str) -> String {
    let id = serde_json::to_string(id).unwrap();
    format!(
        "#!/bin/sh\n[ \"$1\" = --dameng-plugin-info ] || exit 9\nprintf '%s\\n' 'api_version = 1' 'id = {id}' 'name = \"sample\"' 'description = \"test\"' 'version = \"{version}\"'\n"
    )
}

#[test]
fn restore_rejects_an_installed_program_without_execute_permission() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    fs::create_dir(dir.join("@test")).unwrap();
    script(&dir.join("@test/tool"), &plugin("@test/tool", "1"));
    call(&["install", "./@test/tool"], true);
    call(&["export", "plugins.toml"], true);
    call(&["export", "--bundle", "kit"], true);
    let installed = call(&["show", "tool", "--path"], true);
    fs::set_permissions(installed.trim(), fs::Permissions::from_mode(0o600)).unwrap();
    for args in [
        &["restore", "plugins.toml"][..],
        &["restore", "plugins.toml", "--files-dir", ".", "--replace"],
        &["install", "--offline", "kit"],
    ] {
        let err = call(args, false);
        assert!(err.contains("执行权限"), "{err}");
    }
    fs::set_permissions(installed.trim(), fs::Permissions::from_mode(0o700)).unwrap();
    call(&["restore", "plugins.toml"], true);
    call(&["tool", "--dameng-plugin-info"], true);
}

#[test]
fn offline_restore_checks_all_inputs_and_runs_without_network_tools() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let no_tools = dir.join("empty-path");
    fs::create_dir(&no_tools).unwrap();
    let src = dir.join("src");
    let dst = dir.join("dst");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, &no_tools, args, ok);
    for id in ["aa", "bb"] {
        script(&dir.join(id), &plugin(&format!("@test/{id}"), "1"));
        call(&src, &["install", id], true);
    }
    call(&src, &["export", "list.toml"], true);
    call(&src, &["export", "--bundle", "kit"], true);
    call(&src, &["export", "--bundle", "kit"], false);
    fs::remove_file(dir.join("aa")).unwrap();
    fs::remove_file(dir.join("bb")).unwrap();
    assert!(call(&dst, &["restore", "list.toml"], false).contains("--files-dir"));
    let bin = dir.join("kit/plugins/@test/bb");
    let bytes = fs::read(&bin).unwrap();
    fs::write(&bin, "#!/bin/sh\nexit 99").unwrap();
    assert!(call(&dst, &["install", "--offline", "kit"], false).contains("SHA-256"));
    assert_eq!(call(&dst, &["list"], true).lines().count(), 1);
    fs::write(&bin, bytes).unwrap();
    let manifest = dir.join("kit/manifest.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        original.replace(env!("DM_TARGET"), "different-target"),
    )
    .unwrap();
    assert!(call(&dst, &["install", "--offline", "kit"], false).contains("当前平台"));
    fs::write(&manifest, original).unwrap();
    call(&dst, &["install", "--offline", "kit"], true);
    assert!(call(&dst, &["install", "--offline", "kit"], true).contains("aa 已安装"));
    assert!(dir.join("kit/dm").is_file());
    assert!(dir.join("kit/SHA256SUMS").is_file());
    let new_home = dir.join("from-list");
    call(
        &new_home,
        &["restore", "list.toml", "--files-dir", "kit/plugins"],
        true,
    );
    call(
        &new_home,
        &["restore", "list.toml", "--files-dir", "kit/plugins"],
        true,
    );
    script(&dir.join("aa"), &plugin("@test/aa", "2"));
    call(&dst, &["install", "aa", "--replace"], true);
    call(&dst, &["upgrade", "--dry-run", "@test/aa"], true);
    call(&dst, &["install", "--offline", "kit"], false);
    call(&dst, &["install", "--offline", "kit", "--replace"], true);
    let db = duckdb::Connection::open(dst.join("plugins.duckdb")).unwrap();
    assert!(
        db.query_row(
            "SELECT checked_at IS NULL AND latest IS NULL FROM plugins WHERE id='@test/aa'",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    drop(db);
    assert!(call(&dst, &["list"], true).contains("@test/aa\tfile\t1"));
}

fn archive_plugin(folder: &str, binary: &str, code: &str) -> Vec<u8> {
    let writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut archive = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_size(code.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    archive
        .append_data(&mut header, format!("{folder}/{binary}"), code.as_bytes())
        .unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

fn mirror_releases(dir: &Path) {
    // Mirror only the public endpoints used by the manager. Other requests fail.
    script(
        &dir.join("curl"),
        r#"#!/bin/sh
for url in "$@"; do :; done
case "$url" in
  https://api.github.com/repos/test/sample/releases/latest) exec /bin/cat latest ;;
  https://api.github.com/repos/test/sample/releases/tags/v1) exec /bin/cat v1 ;;
  https://api.github.com/repos/test/sample/releases/tags/v2) exec /bin/cat v2 ;;
  https://api.github.com/repos/test/sample/releases/assets/*) exec /bin/cat "${url##*/}" ;;
  *) exit 22 ;;
esac
"#,
    );
}

#[test]
fn install_hints_respect_plugin_source_and_metadata() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    let id = "@guangl/sqllog2db";
    let code = plugin(id, "1");
    let call = |args: &[&str]| run(&home, dir, dir, args, true);
    script(&dir.join("sqllog2db"), &code);
    let conflict = run(
        &home,
        dir,
        dir,
        &["install", "sqllog2db", "--tag", "v1"],
        false,
    );
    assert!(conflict.contains("本地路径") && conflict.contains("--tag"));
    let local = call(&["--home", "home", "install", "sqllog2db", "--as", "log"]);
    assert!(local.contains("dm --home 'home' show log"));
    assert!(!local.contains("--help"));
    let search = call(&["--home", "home", "search", "日志"]);
    assert!(search.contains("dm --home 'home' log --help"));
    assert!(!search.contains(" install "));
    fs::remove_file(dir.join("sqllog2db")).unwrap();

    mirror_releases(dir);
    let curl = dir.join("curl");
    let mirror = fs::read_to_string(&curl)
        .unwrap()
        .replace("test/sample", "guangl/dm-database-sqllog2db");
    script(&curl, &mirror);
    let publish = |code: &str| {
        fs::write(dir.join("10"), code).unwrap();
        let digest: String = Sha256::digest(code.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let metadata = serde_json::json!({"tag_name": "v1", "assets": [
            {"name": format!("sample-{}", env!("DM_TARGET")), "id": 10, "digest": format!("sha256:{digest}")}
        ]});
        fs::write(dir.join("latest"), metadata.to_string()).unwrap();
    };
    publish(&code);
    assert!(call(&["install", "sqllog2db", "--replace"]).contains("dm log --help"));
    fs::rename(dir.join("latest"), dir.join("v1")).unwrap();
    assert!(call(&["install", "sqllog2db", "--tag", "v1", "--replace"]).contains("dm log --help"));
    publish(&(code + "echo 'example = \"report --last 10\"'\n"));
    let declared = call(&["install", id, "--replace"]);
    assert!(declared.contains("dm log report --last 10"));
    assert!(!declared.contains("--help"));

    call(&["rename", id, "--reset"]);
    script(&dir.join("other"), &plugin("@other/sqllog2db", "1"));
    call(&["install", "other"]);
    let conflict = call(&["search", "日志"]);
    assert!(conflict.contains("重名") && conflict.contains("dm show @guangl/sqllog2db"));
    assert!(!conflict.contains("--help"));
}

fn mirror_sample_versions(dir: &Path) {
    mirror_releases(dir);
    let target = env!("DM_TARGET");
    for v in [1, 2] {
        let base = format!("sample-v{v}-{target}");
        let asset = format!("{base}.tar.gz");
        let code = plugin("@test/sample", &v.to_string());
        let bytes = archive_plugin(&base, "sample", &code);
        let id = v * 10;
        fs::write(dir.join(id.to_string()), &bytes).unwrap();
        let checksum = Command::new("shasum")
            .current_dir(dir)
            .args(["-a", "256", &id.to_string()])
            .output()
            .unwrap();
        assert!(checksum.status.success());
        let checksum = String::from_utf8(checksum.stdout).unwrap();
        let hash = checksum.split_whitespace().next().unwrap();
        fs::write(
            dir.join((id + 1).to_string()),
            format!("{hash}  {asset}\n{hash}  sample-foreign-target\n"),
        )
        .unwrap();
        let metadata = serde_json::json!({"tag_name":format!("v{v}"),"assets":[
            {"id":id,"name":asset,"digest":format!("sha256:{hash}")},{"id":id+1,"name":"SHA256SUMS"},
            {"id":id,"name":"sample-foreign-target","digest":format!("sha256:{hash}")}]});
        fs::write(dir.join(format!("v{v}")), metadata.to_string()).unwrap();
    }
}

#[test]
fn release_install_upgrade_restore_and_cross_download() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    mirror_sample_versions(dir);
    fs::copy(dir.join("v1"), dir.join("latest")).unwrap();
    let call = |h: &Path, args: &[&str], ok| run(h, dir, dir, args, ok);
    let curl = dir.join("curl");
    let mirror = fs::read_to_string(&curl).unwrap();
    script(&curl, &mirror.replace("test/sample", "test/mismatch"));
    assert!(
        call(&home, &["install", "@test/mismatch"], false)
            .contains("发布的插件 ID 为 @test/sample")
    );
    assert_eq!(call(&home, &["list"], true).lines().count(), 1);
    script(&curl, &mirror);
    call(&home, &["install", "@test/sample"], true);
    call(&home, &["export", "snapshot.toml"], true);
    call(&home, &["export", "--bundle", "kit"], true);
    assert!(call(&home, &["list"], true).contains("@test/sample\trelease\t1"));
    fs::copy(dir.join("v2"), dir.join("latest")).unwrap();
    assert!(call(&home, &["update"], true).contains("v1 → v2"));
    assert!(call(&home, &["upgrade", "--dry-run"], true).contains("v1 → v2"));
    let sums = fs::read(dir.join("21")).unwrap();
    fs::write(dir.join("21"), "").unwrap();
    call(&home, &["upgrade"], false);
    assert!(call(&home, &["list"], true).contains("@test/sample\trelease\t1"));
    fs::write(dir.join("21"), sums).unwrap();
    call(&home, &["upgrade"], true);
    assert!(call(&home, &["list"], true).contains("@test/sample\trelease\t2"));
    let clean = dir.join("new");
    call(&clean, &["restore", "snapshot.toml"], true);
    assert!(call(&clean, &["list"], true).contains("@test/sample\trelease\t1"));
    call(
        &home,
        &[
            "download",
            "--release",
            "sample",
            "--target",
            "foreign-target",
            "--output",
            "foreign",
        ],
        true,
    );
    assert_eq!(
        fs::read(dir.join("foreign")).unwrap(),
        fs::read(dir.join("20")).unwrap()
    );
    call(
        &home,
        &[
            "download",
            "--release",
            "test/sample",
            "--target",
            "missing",
            "--output",
            "missing",
        ],
        false,
    );
    assert!(!dir.join("missing").exists());
    fs::remove_file(dir.join("curl")).unwrap();
    call(&dir.join("airgap"), &["install", "--offline", "kit"], true);
}

#[test]
fn explicit_release_tag_selects_version_for_install_and_download() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    mirror_sample_versions(dir);
    fs::copy(dir.join("v2"), dir.join("latest")).unwrap();
    let call = |args: &[&str], ok| run(&home, dir, dir, args, ok);

    call(
        &["install", "--release", "test/sample", "--tag", "v1"],
        true,
    );
    assert!(call(&["show", "sample"], true).contains("release_tag = \"v1\""));
    assert!(call(&["upgrade", "-n"], true).contains("v1 → v2"));
    call(
        &[
            "download",
            "--release",
            "sample",
            "--tag",
            "v1",
            "--target",
            "foreign-target",
            "--output",
            "old",
        ],
        true,
    );
    assert_eq!(
        fs::read(dir.join("old")).unwrap(),
        fs::read(dir.join("10")).unwrap()
    );

    call(
        &["install", "@test/sample", "--tag", "v2", "--replace"],
        true,
    );
    let missing = call(
        &["install", "@test/sample", "--tag", "gone", "--replace"],
        false,
    );
    assert!(missing.contains("test/sample") && missing.contains("gone"));
    assert!(call(&["show", "sample"], true).contains("release_tag = \"v2\""));
    call(
        &[
            "download",
            "--release",
            "test/sample",
            "--tag",
            "gone",
            "--output",
            "missing",
        ],
        false,
    );
    assert!(!dir.join("missing").exists());

    for source in ["--github", "--offline"] {
        let error = call(&["install", source, "test/sample", "--tag", "v1"], false);
        assert!(error.contains(source) && error.contains("--tag"));
    }
}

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
fn old_offline_bundle_round_trips_and_upgrades_by_scoped_id() {
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir_all(dir.join("old/plugins")).unwrap();
    let code = plugin("tool", "1");
    let source = dir.join("source");
    script(&source, &code);
    script(&dir.join("old/plugins/tool"), &code);
    let manifest = format!(
        "format = 1\ntarget = '{}'\n[[plugins]]\nid = 'tool'\nversion = '1'\nsha256 = '{}'\nsource = '{}'\n",
        env!("DM_TARGET"),
        Sha256::digest(code.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
        source.display()
    );
    fs::write(dir.join("old/manifest.toml"), manifest).unwrap();
    let first = dir.join("first");
    run(&first, dir, dir, &["install", "--offline", "old"], true);
    run(&first, dir, dir, &["export", "--bundle", "new"], true);
    assert!(dir.join("new/plugins/@local/tool").is_file());
    let second = dir.join("second");
    let call = |args: &[&str], ok| run(&second, dir, dir, args, ok);
    call(&["install", "--offline", "new"], true);
    for (id, version) in [("tool", "2"), ("@local/tool", "3")] {
        script(&source, &plugin(id, version));
        call(&["update"], true);
        call(&["upgrade", "@local/tool"], true);
        assert!(call(&["show", "@local/tool"], true).contains(&format!("version = \"{version}\"")));
    }
    script(&source, &plugin("tool", "4"));
    assert!(call(&["update"], false).contains("ID"));
}

#[test]
fn arm64_gnu_can_download_a_verified_musl_only_release() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    let gnu = "aarch64-unknown-linux-gnu";
    let musl = "aarch64-unknown-linux-musl";
    let binary = "dm-database-upgrade-remind";
    let folder = format!("{binary}-v0.1.1-{musl}");
    let archive_name = format!("{folder}.tar.gz");
    let code = plugin("@guangl/dm-database-upgrade-remind", "0.1.1");
    let archive = archive_plugin(&folder, binary, &code);
    let hash = |bytes: &[u8]| -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let digest = hash(&archive);
    fs::write(dir.join("10"), &archive).unwrap();
    fs::write(dir.join("11"), format!("{digest}  {archive_name}\n")).unwrap();
    let musl_asset = serde_json::json!({"id": 10, "name": archive_name});
    let sums = serde_json::json!({"id": 11, "name": "SHA256SUMS"});
    let publish = |assets| {
        let release = serde_json::json!({"tag_name":"v0.1.1","assets":assets});
        fs::write(dir.join("latest"), release.to_string()).unwrap();
    };
    // Serve only mirrored Release assets, so the test is independent of the network.
    script(
        &dir.join("curl"),
        "#!/bin/sh\nfor url in \"$@\"; do :; done\nexec /bin/cat \"./${url##*/}\"\n",
    );
    let fetch = |target, path, ok| {
        run(
            &home,
            dir,
            dir,
            &[
                "download",
                "--release",
                "test/sample",
                "--target",
                target,
                "--output",
                path,
            ],
            ok,
        )
    };
    publish(vec![musl_asset.clone(), sums.clone()]);
    fetch(gnu, "output", true);
    assert_eq!(fs::read_to_string(dir.join("output")).unwrap(), code);
    if env!("DM_TARGET") == gnu {
        run(
            &home,
            dir,
            dir,
            &["install", "--release", "test/sample"],
            true,
        );
        assert!(
            run(&home, dir, dir, &["list"], true).contains("@guangl/dm-database-upgrade-remind")
        );
    }
    for target in ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin"] {
        assert!(fetch(target, "no-match", false).contains("没有"));
    }
    fs::write(dir.join("10"), b"damaged").unwrap();
    assert!(fetch(gnu, "damaged", false).contains("SHA256SUMS"));
    assert!(!dir.join("damaged").exists());

    fs::write(dir.join("10"), &archive).unwrap();
    let musl_asset =
        serde_json::json!({"id": 10, "name": archive_name, "digest": format!("sha256:{digest}")});
    let native = b"exact GNU binary";
    fs::write(dir.join("12"), native).unwrap();
    let gnu_asset = serde_json::json!({"id":12,"name":format!("{binary}-{gnu}"),
        "digest":format!("sha256:{}", hash(native))});
    publish(vec![musl_asset.clone(), gnu_asset.clone()]);
    fetch(gnu, "exact", true);
    assert_eq!(fs::read(dir.join("exact")).unwrap(), native);
    fs::write(dir.join("12"), b"damaged").unwrap();
    assert!(fetch(gnu, "bad-exact", false).contains("SHA-256"));
    publish(vec![
        gnu_asset.clone(),
        musl_asset.clone(),
        gnu_asset.clone(),
    ]);
    assert!(fetch(gnu, "ambiguous", false).contains("多个匹配"));
    publish(vec![musl_asset.clone(), musl_asset]);
    assert!(fetch(gnu, "ambiguous", false).contains("多个匹配"));
    publish(vec![gnu_asset]);
    assert!(fetch(musl, "reverse", false).contains("没有"));
}

#[test]
fn zip_release_checks_members_and_digest_before_publishing() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    mirror_releases(dir);
    let path = std::env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
    let call = |args: &[&str], ok| run(&home, dir, Path::new(&path), args, ok);

    // Rebuild the archive for each case: zip otherwise retains old members.
    let publish = |target: &str, executable: &str, members: &[&str]| {
        let base = format!("sample-v1-{target}");
        let name = format!("{base}.zip");
        let stage = tempfile::tempdir_in(dir).unwrap();
        fs::create_dir(stage.path().join(&base)).unwrap();
        let mut zip = Command::new("zip");
        zip.current_dir(stage.path()).args(["-q", &name]);
        for member in members {
            let member = member.replace("DIR", &base).replace("BIN", executable);
            fs::write(stage.path().join(&member), plugin("@test/sample", "1")).unwrap();
            zip.arg(member);
        }
        assert!(zip.status().unwrap().success());
        let bytes = fs::read(stage.path().join(&name)).unwrap();
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        fs::write(dir.join("10"), bytes).unwrap();
        let asset = serde_json::json!({"id": 10, "name": name, "digest": format!("sha256:{hash}")});
        let release = serde_json::json!({"tag_name": "v1", "assets": [asset]});
        fs::write(dir.join("latest"), release.to_string()).unwrap();
        release
    };

    let target = env!("DM_TARGET");
    let install = ["install", "--release", "test/sample", "--replace"];
    publish(target, "sample", &["DIR/BIN"]);
    call(&install, true);
    let installed_path = call(&["show", "@test/sample", "--path"], true);
    let rejected = |expected: &str| {
        assert!(call(&install, false).contains(expected), "{expected}");
        assert_eq!(
            call(&["show", "@test/sample", "--path"], true),
            installed_path
        );
        assert_eq!(
            fs::read_to_string(installed_path.trim()).unwrap(),
            plugin("@test/sample", "1")
        );
    };
    publish(target, "sample", &["README"]);
    rejected("ZIP 缺少插件程序");
    publish(target, "sample", &["BIN", "DIR/BIN"]);
    rejected("ZIP 中插件程序重复");
    let mut release = publish(target, "sample", &["BIN"]);
    fs::write(dir.join("10"), "interrupted download").unwrap();
    rejected("SHA-256 校验失败");
    release["assets"][0]["digest"] = serde_json::Value::Null;
    fs::write(dir.join("latest"), release.to_string()).unwrap();
    rejected("缺少 SHA-256 校验信息");
    let duplicate = release["assets"][0].clone();
    release["assets"].as_array_mut().unwrap().push(duplicate);
    fs::write(dir.join("latest"), release.to_string()).unwrap();
    rejected("多个匹配");

    let windows = "x86_64-pc-windows-msvc";
    publish(windows, "sample.exe", &["BIN"]);
    call(
        &[
            "download",
            "--release",
            "test/sample",
            "--target",
            windows,
            "--output",
            "sample.exe",
        ],
        true,
    );
    assert_eq!(
        fs::read_to_string(dir.join("sample.exe")).unwrap(),
        plugin("@test/sample", "1")
    );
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
fn restore_rejects_invalid_manifests_before_installing_any_entry() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("restored");
    let source = dir.join("source");
    script(&source, &plugin("@test/good", "1"));
    run(
        &dir.join("original"),
        dir,
        dir,
        &["install", "source"],
        true,
    );
    run(
        &dir.join("original"),
        dir,
        dir,
        &["export", "valid.toml"],
        true,
    );
    let valid: toml::Table =
        toml::from_str(&fs::read_to_string(dir.join("valid.toml")).unwrap()).unwrap();
    let entry = &valid["plugins"].as_array().unwrap()[0];
    let check = |manifest: &toml::Table, expected: &str| {
        fs::write(dir.join("invalid.toml"), toml::to_string(manifest).unwrap()).unwrap();
        let error = run(&home, dir, dir, &["restore", "invalid.toml"], false);
        assert!(error.contains(expected), "{error}");
        assert_eq!(run(&home, dir, dir, &["list"], true).lines().count(), 1);
    };
    let mut wrong_version = valid.clone();
    wrong_version["plugins"].as_array_mut().unwrap()[0]["version"] = "9".into();
    check(&wrong_version, "插件元数据与清单不匹配");
    let mut unknown = valid.clone();
    unknown.insert("format".into(), 99.into());
    check(&unknown, "不支持清单格式");
    for (key, value, expected) in [
        ("id", "@test/good", "重复"),
        ("sha256", "bad", "无效的 SHA-256"),
        ("source", "relative", "无效的本地文件来源"),
        ("legacy_id", "wrong", "旧插件 ID 与清单不匹配"),
    ] {
        let mut second = entry.clone();
        second["id"] = "@test/other".into();
        second
            .as_table_mut()
            .unwrap()
            .insert(key.into(), value.into());
        let mut manifest = valid.clone();
        manifest
            .get_mut("plugins")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(second);
        check(&manifest, expected);
    }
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
fn restore_keeps_local_commands_in_manifests_and_bundles() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    for owner in ["alice", "bob"] {
        let code =
            plugin(&format!("@{owner}/scan"), "1") + "echo 'example = \"--dameng-plugin-info\"'\n";
        script(&dir.join(owner), &code);
        let output = call(&source, &["install", owner], true);
        assert_eq!(
            output.contains("dm scan --dameng-plugin-info"),
            owner == "alice"
        );
    }
    call(&source, &["rename", "@bob/scan", "scan-b"], true);
    call(&source, &["export", "snapshot.toml"], true);
    call(&source, &["export", "--bundle", "kit"], true);

    for (home, args) in [
        ("manifest", vec!["restore", "snapshot.toml"]),
        ("offline", vec!["install", "--offline", "kit"]),
    ] {
        let dest = dir.join(home);
        let output = call(&dest, &args, true);
        assert!(output.contains("dm scan-b --dameng-plugin-info"));
        assert!(output.contains("dm scan --dameng-plugin-info"));
        let show = || call(&dest, &["show", "@bob/scan", "--format", "json"], true);
        assert!(show().contains("scan-b"));
        call(&dest, &["scan-b", "--dameng-plugin-info"], true);
        call(&dest, &["scan", "--dameng-plugin-info"], true);
        let binary = call(&dest, &["show", "@bob/scan", "--path"], true);
        call(&dest, &["rename", "@bob/scan", "other"], true);
        assert!(call(&dest, &args, false).contains("--replace"));
        let mut replace = args.clone();
        replace.push("--replace");
        call(&dest, &replace, true);
        assert!(show().contains("scan-b"));
        assert_eq!(binary, call(&dest, &["show", "@bob/scan", "--path"], true));
        assert!(call(&dest, &args, true).contains("已安装"));
    }
}

#[test]
fn restore_reports_alias_conflicts_before_installing_other_plugins() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let dest = dir.join("dest");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    script(&dir.join("a"), &plugin("@test/first", "1"));
    script(&dir.join("b"), &plugin("@test/second", "1"));
    script(&dir.join("c"), &plugin("@local/report", "1"));
    call(&source, &["install", "a"], true);
    call(&source, &["install", "b", "--as", "report"], true);
    call(&source, &["export", "--bundle", "kit"], true);
    call(&dest, &["install", "c"], true);
    let before = call(&dest, &["list"], true);
    let error = call(&dest, &["install", "--offline", "kit", "--replace"], false);
    for expected in ["@test/second", "@local/report", "dm rename"] {
        assert!(error.contains(expected), "{error}");
    }
    assert_eq!(before, call(&dest, &["list"], true));

    call(&source, &["rename", "@test/second", "--reset"], true);
    call(&source, &["export", "manifest.toml"], true);
    call(&dest, &["rename", "@local/report", "second"], true);
    let before = call(&dest, &["list"], true);
    let error = call(&dest, &["restore", "manifest.toml"], false);
    assert!(error.contains("@local/report") && error.contains("@test/second"));
    assert_eq!(before, call(&dest, &["list"], true));
}

#[test]
fn target_bundle_downloads_checked_assets_and_defers_metadata_until_restore() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let host = dir.join("host");
    let target = env!("DM_TARGET");
    let other = "foreign-target";
    let native = plugin("@test/sample", "9.7");
    let content = [
        (10, format!("sample-{target}"), native.as_bytes()),
        (11, format!("sample-{other}"), b"foreign plugin" as &[u8]),
        (20, format!("dm-{other}"), b"foreign manager" as &[u8]),
    ];
    let mut assets = vec![];
    for (id, name, bytes) in content {
        fs::write(dir.join(id.to_string()), bytes).unwrap();
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assets.push(serde_json::json!({"id":id,"name":name,"digest":format!("sha256:{digest}")}));
    }
    let sample = serde_json::json!({"tag_name":"v1","assets":&assets[..2]});
    let manager = serde_json::json!({"tag_name":"v0.2.2","assets":&assets[2..]});
    fs::write(dir.join("latest"), sample.to_string()).unwrap();
    fs::write(dir.join("v1"), sample.to_string()).unwrap();
    fs::write(dir.join("manager"), manager.to_string()).unwrap();
    mirror_releases(dir);
    let curl = dir.join("curl");
    let script_text = fs::read_to_string(&curl).unwrap().replace("  *) exit 22", "  */guangl/dameng-cli/releases/latest) exec /bin/cat manager ;;\n  */guangl/dameng-cli/releases/assets/20) exec /bin/cat 20 ;;\n  *) exit 22");
    script(&curl, &script_text);
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    let export = |kit: &str, platform: &str, ok| {
        call(
            &host,
            &[
                "export",
                "--bundle",
                kit,
                "--target",
                platform,
                "--plugin",
                "@test/sample",
            ],
            ok,
        )
    };
    export("native", target, true);
    let fresh = dir.join("fresh");
    let offline = || {
        run(
            &fresh,
            dir,
            &dir.join("no-tools"),
            &["install", "--offline", "native"],
            true,
        )
    };
    let manifest_path = dir.join("native/manifest.toml");
    let snapshot = fs::read_to_string(&manifest_path).unwrap();
    fs::rename(
        dir.join("native/plugins/@test/sample"),
        dir.join("native/plugins/@test/other"),
    )
    .unwrap();
    fs::write(
        &manifest_path,
        snapshot.replace("@test/sample", "@test/other"),
    )
    .unwrap();
    assert!(
        call(&fresh, &["install", "--offline", "native"], false).contains("插件元数据与清单不匹配")
    );
    assert_eq!(call(&fresh, &["list"], true).lines().count(), 1);
    fs::rename(
        dir.join("native/plugins/@test/other"),
        dir.join("native/plugins/@test/sample"),
    )
    .unwrap();
    fs::write(&manifest_path, snapshot).unwrap();
    offline();
    assert!(offline().contains("已安装"));
    let details = call(&fresh, &["show", "@test/sample"], true);
    assert!(
        details.contains("9.7")
            && details.contains("v1")
            && details.contains("https://github.com/test/sample")
    );
    assert_eq!(call(&host, &["list"], true).lines().count(), 1);
    call(&host, &["install", "@test/sample", "--as", "report"], true);
    fs::remove_file(dir.join("latest")).unwrap(); // use the installed tag
    call(
        &host,
        &[
            "export", "--bundle", "linux", "--target", other, "--plugin", "report",
        ],
        true,
    );
    assert_eq!(fs::read(dir.join("linux/dm")).unwrap(), b"foreign manager");
    assert_eq!(
        fs::read(dir.join("linux/plugins/@test/sample")).unwrap(),
        b"foreign plugin"
    );
    let manifest = fs::read_to_string(dir.join("linux/manifest.toml")).unwrap();
    for expected in [
        "foreign-target",
        "report",
        "9.7",
        "v1",
        "https://github.com/test/sample",
    ] {
        assert!(manifest.contains(expected));
    }
    assert!(call(&fresh, &["install", "--offline", "linux"], false).contains("当前平台"));
    assert!(
        Command::new("shasum")
            .current_dir(dir.join("linux"))
            .args(["-a", "256", "-c", "SHA256SUMS"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(
        dir.join("manager"),
        manager.to_string().replace("v0.2.2", "v0.2.1"),
    )
    .unwrap();
    assert!(export("old", other, false).contains("--manager"));
    assert!(!dir.join("old").exists());
    call(
        &host,
        &[
            "export",
            "--bundle",
            "custom",
            "--target",
            other,
            "--manager",
            "20",
        ],
        true,
    );
    // A musl plugin runs on ARM64 GNU, but a musl manager would reject the GNU manifest.
    let gnu = "aarch64-unknown-linux-gnu";
    if target != gnu {
        let musl = "aarch64-unknown-linux-musl";
        fs::write(dir.join("v1"), sample.to_string().replace(other, musl)).unwrap();
        fs::write(
            dir.join("manager"),
            manager.to_string().replace(other, musl),
        )
        .unwrap();
        assert!(export("wrong-manager", gnu, false).contains("--manager"));
        assert!(!dir.join("wrong-manager").exists());
        fs::write(dir.join("v1"), sample.to_string()).unwrap();
    }
    fs::write(dir.join("11"), "bad").unwrap();
    assert!(export("bad", other, false).contains("SHA-256"));
    assert!(!dir.join("bad").exists());
    assert!(export("missing", "absent", false).contains("没有 absent"));
    script(&dir.join("local"), &plugin("@test/local", "1"));
    call(&host, &["install", "local"], true);
    assert!(
        call(
            &host,
            &["export", "--bundle", "mixed", "--target", other],
            false
        )
        .contains("不是 Release 来源")
    );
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
fn restore_orders_renames_and_replacements_and_applies_pure_rename_cycles() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("original");
    let dest = dir.join("restored");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    // Replacement B must release x for rename A, and A must release orig for replacement C.
    // D and E only exchange aliases, so both must be renamed in the same transaction.
    for (file, id, old_name, new_name, replace) in [
        ("a", "@test/a", "orig", "x", false),
        ("b", "@test/b", "x", "y", true),
        ("c", "@test/c", "other", "orig", true),
        ("d", "@test/d", "one", "two", false),
        ("e", "@test/e", "two", "one", false),
    ] {
        script(&dir.join(file), &plugin(id, "1"));
        call(&dest, &["install", file, "--as", old_name], true);
        if replace {
            script(&dir.join(file), &plugin(id, "2"));
        }
        call(&source, &["install", file, "--as", new_name], true);
    }
    call(&source, &["export", "--bundle", "kit"], true);
    call(&dest, &["install", "--offline", "kit", "--replace"], true);
    for (name, id) in [
        ("x", "@test/a"),
        ("y", "@test/b"),
        ("orig", "@test/c"),
        ("two", "@test/d"),
        ("one", "@test/e"),
    ] {
        assert!(call(&dest, &[name, "--dameng-plugin-info"], true).contains(id));
    }
}

#[test]
fn offline_restore_swaps_aliases_when_replacing_binaries() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    for (file, alias) in [("aa", "two"), ("bb", "one")] {
        script(&dir.join(file), &plugin(&format!("@test/{file}"), "2"));
        call(&source, &["install", file, "--as", alias], true);
    }
    call(&source, &["export", "--bundle", "kit"], true);
    for (case, versions) in [
        ("both", ["1", "1"]),
        ("first", ["1", "2"]),
        ("last", ["2", "1"]),
    ] {
        let dest = dir.join(case);
        for ((file, alias), version) in [("aa", "one"), ("bb", "two")].into_iter().zip(versions) {
            script(&dir.join(file), &plugin(&format!("@test/{file}"), version));
            call(&dest, &["install", file, "--as", alias], true);
        }
        call(&dest, &["install", "--offline", "kit", "--replace"], true);
        for (id, alias) in [("@test/aa", "two"), ("@test/bb", "one")] {
            let info = call(&dest, &[alias, "--dameng-plugin-info"], true);
            assert!(
                info.contains(id) && info.contains("version = \"2\""),
                "{info}"
            );
        }
        call(&dest, &["install", "--offline", "kit"], true);
        for ((id, alias), version) in [("@test/aa", "two"), ("@test/bb", "one")]
            .into_iter()
            .zip(versions)
        {
            if version == "1" {
                call(&dest, &["rollback", id], true);
                let info = call(&dest, &[alias, "--dameng-plugin-info"], true);
                assert!(
                    info.contains(id) && info.contains("version = \"1\""),
                    "{info}"
                );
            }
        }
    }

    let dest = dir.join("conflict");
    for (file, alias) in [("aa", "one"), ("bb", "old-b"), ("cc", "two")] {
        script(&dir.join(file), &plugin(&format!("@test/{file}"), "1"));
        call(&dest, &["install", file, "--as", alias], true);
    }
    let err = call(&dest, &["install", "--offline", "kit", "--replace"], false);
    assert!(err.contains("@test/cc"), "{err}");
    for (file, alias) in [("aa", "one"), ("bb", "old-b"), ("cc", "two")] {
        let info = call(&dest, &[alias, "--dameng-plugin-info"], true);
        assert!(
            info.contains(&format!("@test/{file}")) && info.contains("version = \"1\""),
            "{info}"
        );
    }
}

#[test]
fn offline_restore_rechecks_a_skipped_plugin_replaced_during_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("source");
    let dest = dir.join("restored");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    let probe = plugin("@test/first", "1").replace(
        "#!/bin/sh",
        "#!/bin/sh\nif [ -f updated.db ]; then /bin/mv updated.db restored/plugins.duckdb || exit 1; fi",
    );
    script(&dir.join("first"), &probe);
    script(&dir.join("kept"), &plugin("@test/kept", "1"));
    call(&source, &["install", "first"], true);
    call(&source, &["install", "kept"], true);
    call(&source, &["export", "--bundle", "kit"], true);
    call(&dest, &["install", "kept"], true);

    // Prepare both closed catalog snapshots using real installs. Swap them
    // during the first probe so its five-second budget need not include a
    // nested DuckDB startup. The old binary still exists for rollback.
    let catalog = dest.join("plugins.duckdb");
    fs::copy(&catalog, dir.join("original.db")).unwrap();
    script(&dir.join("replacement"), &plugin("@test/kept", "2"));
    call(&dest, &["install", "--replace", "replacement"], true);
    fs::rename(&catalog, dir.join("updated.db")).unwrap();
    fs::rename(dir.join("original.db"), &catalog).unwrap();
    let error = call(&dest, &["install", "--offline", "kit"], false);
    assert!(error.contains("@test/kept 已被其他进程修改"), "{error}");
    assert!(call(&dest, &["show", "@test/first"], false).contains("找不到已安装的插件"));
    assert!(call(&dest, &["kept", "--dameng-plugin-info"], true).contains("version = \"2\""));
}

#[test]
fn install_and_restore_recheck_explicit_alias_ownership_after_preinstall_hook() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let source = dir.join("original");
    let dest = dir.join("restored");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), dir.join("dm")).unwrap();
    let code = plugin("@test/scan", "1").replace(
        "#!/bin/sh",
        r#"#!/bin/sh
if [ "$1" = --dameng-plugin-hook ]; then
    if [ -f enable-hook ]; then dm rename @local/other scan || exit 1; fi
    exit 0
fi"#,
    ) + "echo 'hooks = [\"pre_install\"]'\n";
    script(&dir.join("scan"), &code);
    script(&dir.join("other"), &plugin("@local/other", "1"));
    call(&source, &["install", "scan"], true);
    call(&source, &["export", "--bundle", "kit"], true);
    call(&dest, &["install", "other"], true);
    fs::write(dir.join("enable-hook"), "").unwrap();
    for args in [&["install", "scan"][..], &["install", "--offline", "kit"]] {
        let error = call(&dest, args, false);
        assert!(
            error.contains("@local/other") && error.contains("@test/scan"),
            "{error}"
        );
        assert!(call(&dest, &["scan", "--dameng-plugin-info"], true).contains("@local/other"));
        assert!(call(&dest, &["show", "@test/scan"], false).contains("找不到已安装的插件"));
        call(&dest, &["rename", "@local/other", "--reset"], true);
    }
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

#[test]
fn restore_protects_retained_plugins_during_hooks() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let dst = dir.join("dst");
    let src = dir.join("src");
    let call = |home: &Path, args: &[&str], ok| run(home, dir, dir, args, ok);
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), dir.join("dm")).unwrap();
    script(&dir.join("kept"), &plugin("@test/kept", "1"));
    for home in [&src, &dst] {
        call(home, &["install", "kept", "--as", "alias"], true);
    }
    let code = plugin("@test/new", "1").replace(
        "#!/bin/sh",
        r#"#!/bin/sh
if [ "$1" = --dameng-plugin-hook ]; then
    if [ -f enabled ]; then exec dm remove @test/kept; fi
    exit 0
fi"#,
    ) + "echo 'hooks = [\"pre_install\"]'\n";
    script(&dir.join("new"), &code);
    call(&src, &["install", "new"], true);
    call(&src, &["export", "--bundle", "kit"], true);
    fs::write(dir.join("enabled"), "").unwrap();
    let args = ["install", "--offline", "kit"];
    let err = call(&dst, &args, false);
    assert!(err.contains("无法锁定插件 @test/kept"), "{err}");
    assert!(call(&dst, &["show", "alias"], true).contains("@test/kept"));
    call(&dst, &["show", "@test/new"], false);
    fs::remove_file(dir.join("enabled")).unwrap();
    call(&dst, &args, true);
    call(&dst, &["remove", "alias"], true);
}

#[test]
fn git_bundle_validates_pins_and_compares_hashes_by_value() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let dst = dir.join("dst");
    let src = dir.join("src");
    script(&dir.join("tool"), &plugin("@test/tool", "1"));
    run(&src, dir, dir, &["install", "tool"], true);
    run(&src, dir, dir, &["export", "--bundle", "kit"], true);
    let path = dir.join("kit/manifest.toml");
    let base = fs::read_to_string(&path).unwrap();
    let restore = |pin: &str, revision: Option<&str>, ok| {
        let mut manifest: toml::Table = toml::from_str(&base).unwrap();
        let entry = manifest["plugins"][0].as_table_mut().unwrap();
        entry.insert(
            "source".into(),
            format!("https://github.com/Test/Tool.git@{pin}").into(),
        );
        if let Some(rev) = revision {
            entry.insert(
                "build".into(),
                toml::Value::try_from(serde_json::json!({"revision":rev})).unwrap(),
            );
        }
        fs::write(&path, toml::to_string(&manifest).unwrap()).unwrap();
        run(&dst, dir, dir, &["install", "--offline", "kit"], ok)
    };
    for rev in [None, Some("")] {
        assert!(restore("", rev, false).contains("固定提交不能为空"));
    }
    assert!(restore("refs/tags/V1", Some("refs/tags/v1"), false).contains("不一致"));
    let sha = "ab".repeat(20);
    let upper = sha.to_ascii_uppercase();
    restore(&sha, Some(&sha), true);
    assert!(restore(&upper, Some(&upper), true).contains("已安装"));
    assert!(restore(&sha, Some(&upper), true).contains("已安装"));
    let info = run(&dst, dir, dir, &["show", "tool"], true);
    assert!(info.contains(&format!("Test/Tool.git@{sha}")));
    run(&dst, dir, dir, &["remove", "tool"], true);
    restore("refs/tags/V1", None, true);
    assert!(run(&dst, dir, dir, &["upgrade", "-n", "tool"], true).contains("refs/tags/V1"));
}

#[test]
fn foreign_file_manifest_uses_only_the_explicit_files_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    fs::create_dir_all(dir.join("files/@test")).unwrap();
    script(&dir.join("files/@test/tool"), &plugin("@test/tool", "1"));
    fs::write(
        dir.join("foreign.toml"),
        format!(
            r#"format = 2
target = "x86_64-pc-windows-msvc"
[[plugins]]
id = "@test/tool"
version = "1"
source = 'C:\plugins\tool.exe'
sha256 = "{}"
"#,
            "0".repeat(64)
        ),
    )
    .unwrap();
    assert!(call(&["restore", "foreign.toml"], false).contains("无效的本地文件来源"));
    let args = ["restore", "foreign.toml", "--files-dir", "files"];
    call(&args, true);
    assert!(call(&args, true).contains("已安装"));
    assert!(call(&["show", "tool"], true).contains("files/@test/tool"));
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

#[test]
fn failed_release_downloads_never_publish_partial_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    let download = |tag: &str| {
        call(
            &[
                "download",
                "--release",
                "@test/sample",
                "--tag",
                tag,
                "--output",
                "out",
            ],
            false,
        )
    };
    assert!(download("..").contains("无效的 Release 标签"));
    script(&dir.join("sample"), &plugin("@test/sample", "1"));
    call(&["install", "sample"], true);
    script(
        &dir.join("curl"),
        r#"#!/bin/sh
for url in "$@"; do :; done
case "$url" in
  */test/sample/releases/tags/v1%2Fbeta) exec /bin/cat release ;;
  */test/sample/releases/assets/1) echo partial; echo failed-write >&2; exit 23 ;;
  *) exit 22 ;;
esac
"#,
    );
    let release = |tag: &str| {
        let data = serde_json::json!({"tag_name": tag,"assets":[{"name":format!("sample-{}",env!("DM_TARGET")),"id":1,"digest":"sha256:abc"}]});
        fs::write(dir.join("release"), data.to_string()).unwrap();
    };
    release("v1");
    assert!(download("v1/beta").contains("Release 标签不匹配"));
    release("v1/beta");
    let error = download("v1/beta");
    assert!(
        error.contains("failed-write") && error.contains("DM-CURL"),
        "{error}"
    );
    assert!(!dir.join("out").exists());
    assert!(call(&["install", "./absent"], false).contains("无法打开本地文件"));
}
