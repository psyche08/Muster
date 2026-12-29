//! Read-only live DoH check, including on a host with poisoned system DNS.
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let name = std::env::args()
        .nth(1)
        .or_else(|| std::env::var("MUSTER_RELAY_HOST").ok())
        .ok_or("supply a host or set MUSTER_RELAY_HOST")?;
    let started = std::time::Instant::now();
    let addresses = muster_net::doh::resolve(&name, 9443).await?;
    println!(
        "DoH {name}: {addresses:?} ({} ms)",
        started.elapsed().as_millis()
    );
    Ok(())
}
