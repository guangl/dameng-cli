use crate::catalog::{Catalog, is_builtin};
use crate::plugins::discovery::DIRECTORY;
use crate::runtime::config::Config;
use anyhow::Result;
use clap_complete::engine::{CompletionCandidate, PathCompleter, ValueCompleter};
use clap_complete::env::{Bash, Elvish, EnvCompleter, Fish, Powershell, Shells, Zsh};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub fn shells() -> Shells<'static> {
    Shells(&[&Bash, &Elvish, &Fish, &PowerShell7, &Zsh])
}

struct PowerShell7;

impl EnvCompleter for PowerShell7 {
    fn name(&self) -> &'static str {
        Powershell.name()
    }

    fn is(&self, name: &str) -> bool {
        Powershell.is(name)
    }

    fn write_registration(
        &self,
        _var: &str,
        _name: &str,
        _bin: &str,
        _completer: &str,
        buf: &mut dyn Write,
    ) -> io::Result<()> {
        buf.write_all(include_bytes!("completion.ps1"))
    }

    fn write_complete(
        &self,
        cmd: &mut clap::Command,
        args: Vec<OsString>,
        current_dir: Option<&Path>,
        buf: &mut dyn Write,
    ) -> io::Result<()> {
        Powershell.write_complete(cmd, args, current_dir, buf)
    }
}

// CompleteEnv passes the editable command line after its own "--".
fn completion_home() -> Option<PathBuf> {
    let mut words = std::env::args_os().skip_while(|word| word != "--").skip(2);
    let mut home = None;
    while let Some(word) = words.next() {
        if word == "--" {
            break;
        } else if word == "--home" {
            home = words.next().map(PathBuf::from);
        } else if let Some(value) = word.to_str().and_then(|s| s.strip_prefix("--home=")) {
            home = Some(PathBuf::from(value));
        }
    }
    home
}

fn plugin_candidates(for_execution: bool) -> Result<Vec<CompletionCandidate>> {
    let config = Config::for_completion(completion_home())?;
    let plugins = Catalog::for_completion(&config.data)?.list()?;
    let mut by_name = BTreeMap::new();
    for (info, _) in plugins {
        by_name
            .entry(info.command_name().to_owned())
            .or_insert_with(Vec::new)
            .push(info);
    }
    let mut candidates = Vec::new();
    for (name, plugins) in by_name {
        if for_execution && (plugins.len() > 1 || is_builtin(&name)) {
            continue;
        }
        if let [plugin] = plugins.as_slice() {
            candidates
                .push(CompletionCandidate::new(name).help(Some(plugin.description.clone().into())));
        } else {
            candidates.extend(
                plugins
                    .into_iter()
                    .map(|p| CompletionCandidate::new(p.id).help(Some(p.description.into()))),
            );
        }
    }
    Ok(candidates)
}

pub fn runnable() -> Vec<CompletionCandidate> {
    plugin_candidates(true).unwrap_or_default()
}

pub fn installed() -> Vec<CompletionCandidate> {
    plugin_candidates(false).unwrap_or_default()
}

pub fn install(current: &OsStr) -> Vec<CompletionCandidate> {
    let prefix = current.to_string_lossy();
    if current.is_empty() || prefix.starts_with('@') {
        return DIRECTORY
            .iter()
            .filter(|entry| entry.id.starts_with(prefix.as_ref()))
            .map(|entry| CompletionCandidate::new(entry.id))
            .collect();
    }
    let mut candidates = PathCompleter::any().complete(current);
    for entry in DIRECTORY {
        let name = entry.short_name();
        if name.starts_with(prefix.as_ref()) && !candidates.iter().any(|c| c.get_value() == name) {
            candidates.push(CompletionCandidate::new(name));
        }
    }
    candidates
}
