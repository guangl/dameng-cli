use std::env;
use std::fs::File;
use std::io::{BufRead, BufReader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let first = args.next().ok_or("用法：log-levels <达梦日志文件>")?;
    if first == "--dameng-plugin-info" {
        println!(
            r#"api_version = 1
id = "@guangl/log-levels"
name = "日志级别统计"
description = "按行统计含 ERROR 或 WARN 级别标记的日志"
example = "--help"
version = "{}""#,
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.next().is_some() {
        return Err("只接受一个日志文件".into());
    }
    if first == "--help" || first == "-h" {
        println!(
            "按行统计 UTF-8 日志中的 ERROR 和 WARN 标记。\n用法：在命令后指定一个达梦日志文件，例如 sample.log。"
        );
        return Ok(());
    }
    let mut errors = 0u64;
    let mut warnings = 0u64;
    for line in BufReader::new(File::open(first)?).lines() {
        let line = line?;
        let tokens = line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        for token in tokens {
            if token.eq_ignore_ascii_case("ERROR") {
                errors += 1;
                break;
            }
            if token.eq_ignore_ascii_case("WARN") || token.eq_ignore_ascii_case("WARNING") {
                warnings += 1;
                break;
            }
        }
    }
    println!("ERROR\t{errors}\nWARN\t{warnings}");
    Ok(())
}
