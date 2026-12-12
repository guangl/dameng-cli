use std::fs;

use super::{plugin, run, script};

#[test]
fn transfer_rejects_conflicting_git_revisions_before_probing_plugins() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let home = dir.join("home");
    let call = |args: &[&str], ok| run(&home, dir, dir, args, ok);
    let url = "https://github.com/example/tool.git";
    let source = format!("{url}@{}", "a".repeat(40));
    let revision = "b".repeat(40);
    let code = plugin("@test/tool", "1").replace("#!/bin/sh", "#!/bin/sh\n: > probed");
    script(&dir.join("tool"), &code);
    call(&["install", "tool"], true);
    call(&["export", "--bundle", "kit"], true);
    fs::remove_file(dir.join("probed")).unwrap();
    let path = dir.join("kit/manifest.toml");
    let mut manifest: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let entry = manifest["plugins"].as_array_mut().unwrap()[0]
        .as_table_mut()
        .unwrap();
    entry.insert("source".into(), source.clone().into());
    let mut build = toml::Table::new();
    build.insert("revision".into(), revision.clone().into());
    entry.insert("build".into(), build.into());
    fs::write(&path, toml::to_string(&manifest).unwrap()).unwrap();
    for args in [
        &["restore", "kit/manifest.toml"][..],
        &["install", "--offline", "kit"],
    ] {
        let err = run(&dir.join("copy"), dir, dir, args, false);
        assert!(err.contains("Git") && err.contains("不匹配"), "{err}");
    }
    assert!(!dir.join("probed").exists());
    {
        let db = duckdb::Connection::open(home.join("plugins.duckdb")).unwrap();
        db.execute(
            "UPDATE plugins SET origin='github', source=?, revision=?",
            [&source, &revision],
        )
        .unwrap();
    }
    for args in [&["export", "bad.toml"][..], &["export", "--bundle", "bad"]] {
        let err = call(args, false);
        assert!(err.contains("Git") && err.contains("不匹配"), "{err}");
        assert!(!dir.join(args.last().unwrap()).exists());
    }
}

#[test]
fn git_receipt_is_checked_before_running_the_metadata_command() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    script(
        &dir.join("source"),
        &plugin("@test/git", "1").replace("#!/bin/sh", "#!/bin/sh\n: > probed"),
    );
    script(
        &dir.join("cargo"),
        r#"#!/bin/sh
set -eu
while [ "$1" != --root ]; do shift; done
/bin/mkdir -p "$2/bin"
/bin/cp source "$2/bin/git"
printf '[v1]\n"git 1 (git+https://github.com/test/git.git#bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb)" = ["git"]\n' > "$2/.crates.toml"
"#,
    );
    let error = run(
        dir,
        dir,
        dir,
        &["install", "--github", "test/git", "--rev", &"a".repeat(40)],
        false,
    );
    assert!(
        error.contains("Git 提交") && error.contains("不匹配"),
        "{error}"
    );
    assert!(!dir.join("probed").exists());
}
