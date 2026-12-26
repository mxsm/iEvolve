use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some("--version".as_ref()) && args.next().is_none() {
        println!("ievolve {}", env!("CARGO_PKG_VERSION"));
        ExitCode::SUCCESS
    } else {
        eprintln!("Usage: ievolve --version");
        ExitCode::from(2)
    }
}
