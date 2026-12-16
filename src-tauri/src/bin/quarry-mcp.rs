//! `quarry-mcp`: Quarry's read-only MCP server for Claude Code (ADR-0034).

#[tokio::main]
async fn main() {
    // Started by the Ask panel: only a pipe to the app, which serves the tools itself (ADR-0036).
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    if let [flag, socket] = &args[..]
        && flag == "--connect"
    {
        if let Err(e) = quarry_lib::mcp::bridge(socket).await {
            eprintln!("quarry-mcp: {e}");
            std::process::exit(1);
        }
        return;
    }
    // Never the full server by accident: it takes no arguments.
    if !args.is_empty() {
        eprintln!("usage: quarry-mcp [--connect <socket>]");
        std::process::exit(2);
    }
    if let Err(e) = quarry_lib::mcp::serve().await {
        eprintln!("quarry-mcp: {e}");
        std::process::exit(1);
    }
}
