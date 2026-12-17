#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    match vpn_switcher::cli::run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(1)
        }
    }
}
