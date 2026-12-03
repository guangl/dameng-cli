use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("--dameng-plugin-info") => println!(
            r#"{{"api_version":1,"id":"@test/args","name":"Args","description":"Print arguments","version":"1.0.0"}}"#
        ),
        Some("--exit-test") => return ExitCode::from(37),
        _ => {
            for arg in args {
                println!("[{arg}]");
            }
        }
    }
    ExitCode::SUCCESS
}
