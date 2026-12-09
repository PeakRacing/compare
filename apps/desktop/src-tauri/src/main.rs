#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    let mut args = std::env::args_os().skip(1);
    if let Some(first) = args.next()
        && args.next().is_none()
    {
        if first == "--help" || first == "-h" {
            print!("{}", ccmp_config::DESKTOP_USAGE);
            return std::process::ExitCode::SUCCESS;
        }
        if first == "--version" {
            println!("CodeComparison {}", env!("CARGO_PKG_VERSION"));
            return std::process::ExitCode::SUCCESS;
        }
    }
    // Validate before the single-instance plugin collects or forwards argv.
    if let Err(error) = ccmp_config::build_os_launch_spec(std::env::args_os().skip(1)) {
        eprintln!("CodeComparison: {error}");
        return std::process::ExitCode::FAILURE;
    }
    codecomparison_lib::run();
    std::process::ExitCode::SUCCESS
}
