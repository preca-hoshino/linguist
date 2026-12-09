//! Thin CLI process entrypoint; startup and server assembly live in `bootstrap`.

/// Parses CLI options, dispatches the selected command, and propagates startup errors.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    linguist::bootstrap::run().await
}
