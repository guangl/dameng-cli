pub(crate) mod checksum;
pub(crate) mod config;
pub(crate) mod diagnostics;
pub(crate) mod logging;

use anyhow::{Context, Result};

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .context("后台任务中断")?
}
