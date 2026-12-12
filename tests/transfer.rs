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

#[path = "transfer/commands.rs"]
mod commands;
#[path = "transfer/git.rs"]
mod git;
#[path = "transfer/lifecycle.rs"]
mod lifecycle;
#[path = "transfer/releases.rs"]
mod releases;
#[path = "transfer/restore.rs"]
mod restore;
