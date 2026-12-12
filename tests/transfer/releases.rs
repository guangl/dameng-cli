use std::fs;
use std::path::Path;
use std::process::Command;

use super::{plugin, run, script};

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
