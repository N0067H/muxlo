use anyhow::Result;

use muxlod::server;

fn main() -> Result<()> {
    server::serve()
}
