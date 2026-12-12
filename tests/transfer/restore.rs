use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{plugin, run, script};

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
    let mut invalid_tag = valid.clone();
    let release = invalid_tag["plugins"].as_array_mut().unwrap()[0]
        .as_table_mut()
        .unwrap();
    release.insert("source".into(), "https://github.com/test/good".into());
    release.insert("release_tag".into(), "..".into());
    check(&invalid_tag, "无效的 Release 标签");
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
fn restore_blocks_renaming_a_skipped_plugin_in_a_pre_install_hook() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let src = dir.join("source");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_dm"), dir.join("dm")).unwrap();
    let code = plugin("@test/new", "1").replace(
        "#!/bin/sh",
        r#"#!/bin/sh
if [ "$1" = --dameng-plugin-hook ]; then
    if [ -f enable-hook ]; then dm rename @test/kept changed || exit 1; fi
    exit 0
fi"#,
    ) + "echo 'hooks = [\"pre_install\"]'\n";
    script(&dir.join("new"), &code);
    script(&dir.join("kept"), &plugin("@test/kept", "1"));
    run(&src, dir, dir, &["install", "new"], true);
    run(
        &src,
        dir,
        dir,
        &["install", "kept", "--as", "original"],
        true,
    );
    run(&src, dir, dir, &["export", "--bundle", "kit"], true);
    fs::write(dir.join("enable-hook"), "").unwrap();
    for (home, args) in [
        ("offline", &["install", "--offline", "kit"][..]),
        ("manifest", &["restore", "kit/manifest.toml"]),
    ] {
        let call = |a: &[&str], ok| run(&dir.join(home), dir, dir, a, ok);
        call(&["install", "kept", "--as", "original"], true);
        let error = call(args, false);
        assert!(error.contains("无法锁定插件 @test/kept"), "{error}");
        assert!(call(&["show", "original"], true).contains("@test/kept"));
        call(&["show", "@test/new"], false);
        assert_eq!(fs::read_dir(dir.join(home).join("bin")).unwrap().count(), 1);
    }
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
