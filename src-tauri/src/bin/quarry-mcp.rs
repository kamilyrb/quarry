//! `quarry-mcp`: Quarry's read-only MCP server for Claude Code (ADR-0034).

#[tokio::main]
async fn main() {
    // Started by the Ask panel: only a pipe to the app, which serves the tools itself (ADR-0036).
    #[cfg(unix)]
    if let [_, flag, socket] = &std::env::args().collect::<Vec<_>>()[..]
        && flag == "--connect"
    {
        if let Err(e) = quarry_lib::mcp::bridge(socket).await {
            eprintln!("quarry-mcp: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(e) = quarry_lib::mcp::serve().await {
        eprintln!("quarry-mcp: {e}");
        std::process::exit(1);
    }
}
