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
    format!(
        "#!/bin/sh\n[ \"$1\" = --dameng-plugin-info ] || exit 9\nprintf '%s\\n' 'api_version = 1' 'id = \"{id}\"' 'name = \"sample\"' 'description = \"test\"' 'version = \"{version}\"'\n"
    )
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
        script(&dir.join(id), &plugin(id, "1"));
        call(&src, &["install", id], true);
    }
    call(&src, &["export", "list.toml"], true);
    call(&src, &["export", "--bundle", "kit"], true);
    call(&src, &["export", "--bundle", "kit"], false);
    fs::remove_file(dir.join("aa")).unwrap();
    fs::remove_file(dir.join("bb")).unwrap();
    assert!(call(&dst, &["restore", "list.toml"], false).contains("--files-dir"));
    let bin = dir.join("kit/plugins/bb");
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
    script(&dir.join("aa"), &plugin("aa", "2"));
    call(&dst, &["install", "aa", "--replace"], true);
    call(&dst, &["upgrade", "--dry-run", "aa"], true);
    call(&dst, &["install", "--offline", "kit"], false);
    call(&dst, &["install", "--offline", "kit", "--replace"], true);
    let db = duckdb::Connection::open(dst.join("plugins.duckdb")).unwrap();
    assert!(
        db.query_row(
            "SELECT checked_at IS NULL AND latest IS NULL FROM plugins WHERE id='aa'",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    drop(db);
    assert!(call(&dst, &["list"], true).contains("aa\tfile\t1"));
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
fn release_install_upgrade_restore_and_cross_download() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    mirror_releases(dir);
    let target = env!("DM_TARGET");
    for v in [1, 2] {
        let base = format!("sample-v{v}-{target}");
        let asset = format!("{base}.tar.gz");
        let code = plugin("sample", &v.to_string());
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
    fs::copy(dir.join("v1"), dir.join("latest")).unwrap();
    let call = |h: &Path, args: &[&str], ok| run(h, dir, dir, args, ok);
    call(&home, &["install", "--release", "test/sample"], true);
    call(&home, &["export", "snapshot.toml"], true);
    call(&home, &["export", "--bundle", "kit"], true);
    assert!(call(&home, &["list"], true).contains("sample\trelease\t1"));
    fs::copy(dir.join("v2"), dir.join("latest")).unwrap();
    assert!(call(&home, &["update"], true).contains("v1 → v2"));
    assert!(call(&home, &["upgrade", "--dry-run"], true).contains("v1 → v2"));
    let sums = fs::read(dir.join("21")).unwrap();
    fs::write(dir.join("21"), "").unwrap();
    call(&home, &["upgrade"], false);
    assert!(call(&home, &["list"], true).contains("sample\trelease\t1"));
    fs::write(dir.join("21"), sums).unwrap();
    call(&home, &["upgrade"], true);
    assert!(call(&home, &["list"], true).contains("sample\trelease\t2"));
    let clean = dir.join("new");
    call(&clean, &["restore", "snapshot.toml"], true);
    assert!(call(&clean, &["list"], true).contains("sample\trelease\t1"));
    call(
        &home,
        &[
            "download",
            "--release",
            "test/sample",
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
    assert!(run(dir, dir, dir, &["list"], true).contains("sample\tgithub\t1"));
    let db = duckdb::Connection::open(&filename).unwrap();
    let ok: bool = db.query_row("SELECT release_tag IS NULL AND revision='prev' AND package='pkg' AND bin='bin'
        AND checked_at=123 AND latest='next' AND (SELECT schema_version FROM dm_catalog_meta)=4 FROM plugins",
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
    for id in ["dm-demo", "demo", "list"] {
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
        let (action, expected) = if id == "list" {
            (vec!["run", "list"], "list")
        } else {
            (vec!["demo"], id)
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
        let mut stderr = format!("{expected}\n--help\na b\n--home\n--\n").into_bytes();
        stderr.extend_from_slice(b"\xffx\n");
        assert_eq!(out.stderr, stderr);
    }
    let status = Command::new(env!("CARGO_BIN_EXE_dm"))
        .arg("--home")
        .arg(dir)
        .args(["demo", "signal"])
        .status()
        .unwrap();
    assert_eq!(status.signal(), Some(15));
}

#[test]
fn a_timed_out_probe_does_not_hide_healthy_updates() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    for name in ["slow", "healthy"] {
        script(&dir.join(name), &plugin(name, "1"));
        run(dir, dir, dir, &["install", name], true);
    }
    script(&dir.join("slow"), "#!/bin/sh\nexec /bin/sleep 60\n");
    script(&dir.join("healthy"), &plugin("healthy", "2"));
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
    assert!(run(dir, dir, dir, &["show", "slow"], true).contains("version = \"1\""));
}

#[test]
fn arm64_gnu_can_download_a_verified_musl_only_release() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    let gnu = "aarch64-unknown-linux-gnu";
    let musl = "aarch64-unknown-linux-musl";
    let binary = "dm-upgrade-remind";
    let folder = format!("{binary}-v0.1.1-{musl}");
    let archive_name = format!("{folder}.tar.gz");
    let code = plugin(binary, "0.1.1");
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
        assert!(run(&home, dir, dir, &["list"], true).contains(binary));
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
            fs::write(stage.path().join(&member), plugin("sample", "1")).unwrap();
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
    let installed_path = call(&["show", "sample", "--path"], true);
    let rejected = |expected: &str| {
        assert!(call(&install, false).contains(expected), "{expected}");
        assert_eq!(call(&["show", "sample", "--path"], true), installed_path);
        assert_eq!(
            fs::read_to_string(installed_path.trim()).unwrap(),
            plugin("sample", "1")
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
        plugin("sample", "1")
    );
}

#[test]
fn missing_installed_program_reports_error_and_can_be_repaired() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let id = "demo";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&dir.join("source"), &plugin(id, "1"));
    call(&["install", "source"], true);
    fs::remove_file(call(&["show", id, "--path"], true).trim()).unwrap();
    for args in [vec![id], vec!["--home", dir.to_str().unwrap(), "run", id]] {
        assert!(call(&args, false).contains("无法运行插件 demo"));
    }
    assert!(call(&["show", id, "--path"], false).contains("可执行文件"));
    assert!(call(&["run", "unknown"], false).contains("找不到插件"));
    call(&["install", "source", "--replace"], true);
    assert!(Path::new(call(&["show", id, "--path"], true).trim()).is_file());
}

#[test]
fn restore_rejects_invalid_manifests_before_installing_any_entry() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("restored");
    let source = dir.join("source");
    script(&source, &plugin("good", "1"));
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
        ("id", "good", "重复"),
        ("sha256", "bad", "无效的 SHA-256"),
        ("source", "relative", "无效的本地文件来源"),
    ] {
        let mut second = entry.clone();
        second["id"] = "other".into();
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
    let id = "locked";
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
            .contains("无法锁定插件 locked")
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
    let id = "write";
    let call = |args: &[&str], ok| run(dir, dir, dir, args, ok);
    script(&source, &plugin(id, "1"));
    call(&["install", "source"], true);
    let original = call(&["show", id, "--path"], true);

    script(&source, &plugin("reserved", "2"));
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
