use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

use crate::runtime::blocking;

pub fn sha256(path: &Path) -> Result<String> {
    let mut input = File::open(path).with_context(|| format!("读取 {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

pub async fn hash_file(path: &Path) -> Result<String> {
    let path = path.to_owned();
    blocking(move || sha256(&path)).await
}

pub async fn verify(path: &Path, expected: &str) -> Result<()> {
    ensure!(
        hash_file(path).await?.eq_ignore_ascii_case(expected),
        "{} 的 SHA-256 校验失败",
        path.display()
    );
    Ok(())
}
