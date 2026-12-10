use std::{env, process::ExitCode};

const HELP: &str = "\
Trand — cross-platform file transfer

Usage: trand [OPTIONS]

Options:
  -h, --help       Show help
  -V, --version    Show version";

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let option = args.next();

    match (option.as_deref(), args.next()) {
        (None, None) => println!("{HELP}"),
        (Some(flag), None) if flag == "--help" || flag == "-h" => println!("{HELP}"),
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            println!("trand {}", env!("CARGO_PKG_VERSION"));
        }
        _ => {
            eprintln!("Error: unsupported arguments. Run `trand --help` for usage.");
            return ExitCode::from(2);
        }
    }

    ExitCode::SUCCESS
}
