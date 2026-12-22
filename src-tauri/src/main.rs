// The console window is only useful in debug builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--mcp-bridge") {
        std::process::exit(flowaxis_lib::run_bridge(&args));
    }
    flowaxis_lib::run();
}
