use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use tempfile::NamedTempFile;

const LEGACY_DEFAULT: &str =
    "plugin_dir = \".\"\n\n[log]\nfile = \"logs/dm-cli.log\"\nlevel = \"info\"\n";

const XDG_DEFAULT: &str = "[log]\nlevel = \"info\"\n";

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Info,
    Error,
    Off,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    plugin_dir: Option<PathBuf>,
    plugins_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    #[serde(default)]
    log: LogSettings,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LogSettings {
    file: Option<PathBuf>,
    level: Level,
}

pub struct Config {
    pub path: PathBuf,
    pub plugins: PathBuf,
    pub data: PathBuf,
    pub log_path: PathBuf,
    pub level: Level,
    log: Option<File>,
}

// A malformed file or a dangling symlink still takes precedence over the old
// location. Only a genuinely absent config selects another layout.
fn config_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // A dangling configuration-directory link hides the file itself.
            let parent = path.parent().unwrap();
            ensure!(
                !parent.is_symlink() || parent.try_exists()?,
                "配置目录链接已失效：{}",
                parent.display()
            );
            Ok(false)
        }
        Err(e) => Err(e).with_context(|| format!("无法检查 {}", path.display())),
    }
}

fn read_or_create(path: &Path, default: &str) -> Result<String> {
    if config_exists(path)? {
        ensure!(fs::metadata(path)?.is_file(), "配置路径不是普通文件");
        return Ok(fs::read_to_string(path)?);
    }
    let mut new = NamedTempFile::new_in(path.parent().unwrap())?;
    new.write_all(default.as_bytes())?;
    match new.persist_noclobber(path) {
        Ok(_) => Ok(default.to_owned()),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => Ok(fs::read_to_string(path)?),
        Err(e) => Err(e.into()),
    }
}

impl Config {
    pub fn load(explicit: Option<PathBuf>) -> Result<Self> {
        Self::from_environment(explicit, |key| env::var_os(key).map(PathBuf::from))
    }

    fn from_environment(
        explicit: Option<PathBuf>,
        env_path: impl Fn(&str) -> Option<PathBuf>,
    ) -> Result<Self> {
        let home = || {
            let home = env_path("HOME").filter(|path| path.is_absolute());
            #[cfg(windows)]
            let home = home.or_else(|| env_path("USERPROFILE").filter(|path| path.is_absolute()));
            home
        };
        let xdg = |key, fallback| {
            env_path(key)
                .filter(|path| path.is_absolute())
                .or_else(|| home().map(|path| path.join(fallback)))
                .with_context(|| format!("请设置 {key} 或通过 --home 指定管理目录"))
        };
        let legacy_home = explicit.or_else(|| env_path("DAMENG_CLI_HOME"));
        let (directory, legacy) = if let Some(directory) = legacy_home {
            ensure!(!directory.as_os_str().is_empty(), "插件管理目录不能为空");
            (directory, true)
        } else {
            let config = xdg("XDG_CONFIG_HOME", ".config")?;
            let current = config.join("dm-cli");
            let old = config.join("dameng_cli");
            if !config_exists(&current.join("config.toml"))?
                && config_exists(&old.join("config.toml"))?
            {
                (old, true)
            } else {
                (current, false)
            }
        };
        fs::create_dir_all(&directory)
            .with_context(|| format!("无法创建 {}", directory.display()))?;
        let directory = fs::canonicalize(directory)?;
        let path = directory.join("config.toml");
        let default = if legacy { LEGACY_DEFAULT } else { XDG_DEFAULT };
        let content = read_or_create(&path, default)
            .with_context(|| format!("无法读取 {}", path.display()))?;
        let settings: Settings =
            toml::from_str(&content).with_context(|| format!("无法解析 {}", path.display()))?;
        let resolve = |value: PathBuf| -> Result<PathBuf> {
            ensure!(
                !value.as_os_str().is_empty(),
                "插件、数据目录和日志路径不能为空"
            );
            Ok(if value == Path::new(".") {
                directory.clone()
            } else {
                directory.join(value)
            })
        };
        let old_root = settings
            .plugin_dir
            .map(resolve)
            .transpose()?
            .or_else(|| legacy.then(|| directory.clone()));
        let data_path = |name| -> Result<PathBuf> {
            Ok(xdg("XDG_DATA_HOME", ".local/share")?
                .join("dm-cli")
                .join(name))
        };
        let plugins = match settings.plugins_dir {
            Some(value) => resolve(value)?,
            None => match &old_root {
                Some(root) => root.join("bin"),
                None => data_path("plugins")?,
            },
        };
        let data = match settings.data_dir {
            Some(value) => resolve(value)?,
            None => match old_root {
                Some(root) => root,
                None => data_path("data")?,
            },
        };
        let log_path = match settings.log.file {
            Some(value) => resolve(value)?,
            None if legacy => directory.join("logs/dm-cli.log"),
            None => xdg("XDG_STATE_HOME", ".local/state")?.join("dm-cli/dm-cli.log"),
        };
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
            data,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn load(explicit: Option<PathBuf>, vars: &[(&str, &Path)]) -> Result<Config> {
        Config::from_environment(explicit, |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, path)| path.to_path_buf())
        })
    }

    #[test]
    fn uses_independent_xdg_roots_without_home() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let (config, data, state) = (root.join("cfg"), root.join("data"), root.join("state"));
        let vars = [
            ("XDG_CONFIG_HOME", config.as_path()),
            ("XDG_DATA_HOME", &data),
            ("XDG_STATE_HOME", &state),
        ];
        let manager = load(None, &vars).unwrap();
        assert_eq!(manager.path, config.join("dm-cli/config.toml"));
        assert_eq!(manager.plugins, data.join("dm-cli/plugins"));
        assert_eq!(manager.data, data.join("dm-cli/data"));
        assert_eq!(manager.log_path, state.join("dm-cli/dm-cli.log"));
        assert!(manager.log_path.is_file());
    }

    #[test]
    fn partial_modern_settings_resolve_only_configured_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let vars = [
            ("HOME", root.as_path()),
            ("XDG_CONFIG_HOME", Path::new("")),
            ("XDG_DATA_HOME", Path::new("relative")),
            ("XDG_STATE_HOME", Path::new("relative")),
        ];
        let first = load(None, &vars).unwrap();
        let configdir = root.join(".config/dm-cli");
        assert_eq!(first.path, configdir.join("config.toml"));
        assert_eq!(first.data, root.join(".local/share/dm-cli/data"));
        assert_eq!(first.log_path, root.join(".local/state/dm-cli/dm-cli.log"));
        fs::write(&first.path, "").unwrap();
        assert_eq!(load(None, &vars).unwrap().level, Level::Info);
        fs::write(
            &first.path,
            "plugins_dir='custom/plugins'\n[log]\nlevel='off'\n",
        )
        .unwrap();
        let second = load(None, &vars).unwrap();
        assert_eq!(second.plugins, configdir.join("custom/plugins"));
        assert_eq!(second.data, first.data);
        assert!(second.log.is_none());
        fs::write(&first.path, "data_dir='db'\n[log]\nfile='custom.log'\n").unwrap();
        let third = load(None, &vars).unwrap();
        assert_eq!(third.plugins, first.plugins);
        assert_eq!(third.data, configdir.join("db"));
        assert_eq!(third.log_path, configdir.join("custom.log"));
    }

    #[test]
    fn old_home_and_plugin_dir_preserve_storage_and_binary_subdirectory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let env_home = root.join("environment");
        let vars = [("DAMENG_CLI_HOME", env_home.as_path())];
        let manager = load(None, &vars).unwrap();
        assert_eq!(manager.plugins, env_home.join("bin"));
        assert_eq!(manager.data, env_home);
        assert_eq!(manager.log_path, env_home.join("logs/dm-cli.log"));
        fs::write(&manager.path, "plugin_dir='store'\n").unwrap();
        let custom = load(None, &vars).unwrap();
        assert_eq!(custom.plugins, env_home.join("store/bin"));
        assert_eq!(custom.data, env_home.join("store"));
        let explicit = load(Some(root.clone()), &vars).unwrap();
        assert_eq!(explicit.data, root);
        assert_eq!(explicit.plugins, root.join("bin"));
        assert!(load(None, &[("DAMENG_CLI_HOME", Path::new(""))]).is_err());
    }

    #[test]
    fn legacy_fallback_only_applies_if_modern_config_is_absent() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let vars = [("HOME", root.as_path())];
        let old_dir = root.join(".config/dameng_cli");
        let modern_dir = root.join(".config/dm-cli");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join("config.toml"), LEGACY_DEFAULT).unwrap();
        let old = load(None, &vars).unwrap();
        assert_eq!(old.plugins, old_dir.join("bin"));
        assert_eq!(old.data, old_dir);
        assert!(!modern_dir.exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("absent-directory", &modern_dir).unwrap();
            assert!(load(None, &vars).is_err());
            fs::remove_file(&modern_dir).unwrap();
        }
        fs::create_dir_all(&modern_dir).unwrap();
        let modern_file = modern_dir.join("config.toml");
        fs::write(&modern_file, "broken = [").unwrap();
        assert!(load(None, &vars).is_err());
        #[cfg(unix)]
        {
            fs::remove_file(&modern_file).unwrap();
            std::os::unix::fs::symlink("does-not-exist", &modern_file).unwrap();
            assert!(load(None, &vars).is_err());
            fs::remove_file(&modern_file).unwrap();
        }
        fs::write(&modern_file, "[log]\nlevel='off'\n").unwrap();
        assert_eq!(load(None, &vars).unwrap().path, modern_file);
    }

    #[cfg(windows)]
    #[test]
    fn windows_uses_userprofile_for_missing_home() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let manager = load(None, &[("USERPROFILE", &root)]).unwrap();
        assert_eq!(manager.path, root.join(".config/dm-cli/config.toml"));
    }
}
