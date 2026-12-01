use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use tempfile::NamedTempFile;

const DEFAULT: &str = "plugin_dir = \".\"\n\n[log]\nfile = \"logs/dm-cli.log\"\nlevel = \"info\"\n";

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Error,
    Off,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    plugin_dir: PathBuf,
    log: LogSettings,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LogSettings {
    file: PathBuf,
    level: Level,
}

pub struct Config {
    pub path: PathBuf,
    pub plugins: PathBuf,
    pub log_path: PathBuf,
    pub level: Level,
    log: Option<File>,
}

impl Config {
    pub fn load(home: &Path) -> Result<Self> {
        fs::create_dir_all(home)?;
        let home = fs::canonicalize(home)?;
        let path = home.join("config.toml");
        let content = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let mut new = NamedTempFile::new_in(&home)?;
                new.write_all(DEFAULT.as_bytes())?;
                match new.persist_noclobber(&path) {
                    Ok(_) => DEFAULT.to_owned(),
                    Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                        fs::read_to_string(&path)?
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) => return Err(e.into()),
        };
        let settings: Settings =
            toml::from_str(&content).with_context(|| format!("无法解析 {}", path.display()))?;
        ensure!(
            !settings.plugin_dir.as_os_str().is_empty()
                && !settings.log.file.as_os_str().is_empty(),
            "插件目录和日志路径不能为空"
        );
        let plugins = home.join(settings.plugin_dir);
        let log_path = home.join(settings.log.file);
        let log = if settings.log.level == Level::Off {
            None
        } else {
            if let Some(parent) = log_path.parent() {
                fs::create_dir_all(parent)?;
            }
            Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&log_path)
                    .with_context(|| format!("无法打开日志 {}", log_path.display()))?,
            )
        };
        Ok(Self {
            path,
            plugins,
            log_path,
            level: settings.log.level,
            log,
        })
    }

    pub fn record(&self, level: Level, message: &str) {
        let Some(mut file) = self.log.as_ref() else {
            return;
        };
        if self.level == Level::Error && level == Level::Info {
            return;
        }
        let now = DateTime::<Utc>::from(SystemTime::now()).format("%Y-%m-%dT%H:%M:%SZ");
        let line = format!("{now} {level:?} {}\n", message.replace(['\r', '\n'], " "));
        if let Err(e) = file.write_all(line.as_bytes()) {
            eprintln!("写入日志失败：{e}");
        }
    }
}
