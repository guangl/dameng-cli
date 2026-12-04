use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use log::{LevelFilter, Log, Metadata, Record};

struct FileLogger(File);

impl Log for FileLogger {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        meta.target().split("::").next() == Some(env!("CARGO_CRATE_NAME"))
            && meta.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if self.enabled(record.metadata()) {
            let now = DateTime::<Utc>::from(SystemTime::now()).format("%Y-%m-%dT%H:%M:%S%.3fZ");
            let message = record.args().to_string().replace(['\r', '\n'], " ");
            let line = format!("{now} {} {} {message}\n", record.level(), record.target());
            if let Err(err) = (&self.0).write_all(line.as_bytes()) {
                let error = anyhow::Error::from(err).context("写入日志失败");
                crate::runtime::diagnostics::stderr(format_args!(
                    "{}",
                    crate::runtime::diagnostics::describe(&error)
                ));
            }
        }
    }

    fn flush(&self) {}
}

pub fn init(path: &Path, level: LevelFilter) -> Result<()> {
    if level == LevelFilter::Off {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("无法创建日志目录 {}", parent.display()))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("无法打开日志 {}", path.display()))?;
    log::set_boxed_logger(Box::new(FileLogger(file)))?;
    log::set_max_level(level);
    Ok(())
}
