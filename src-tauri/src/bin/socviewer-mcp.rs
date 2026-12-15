//! `socviewer-mcp`: SocViewer's read-only MCP server for Claude Code (ADR-0031).

#[tokio::main]
async fn main() {
    if let Err(e) = socviewer_lib::mcp::serve().await {
        eprintln!("socviewer-mcp: {e}");
        std::process::exit(1);
    }
}
