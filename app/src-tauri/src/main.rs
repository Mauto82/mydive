// No console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Claude starts this binary as myDive's MCP server (Settings > Model > Claude).
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        if let Err(e) = mydive_app_lib::serve_mcp() {
            eprintln!("myDive mcp: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    mydive_app_lib::run()
}
