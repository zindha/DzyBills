//! Explicit catalogue import/timing utility; never part of desktop startup.

use std::time::Instant;

use dzybills_storage::Database;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or(
        "usage: cargo run -p dzybills-storage --example seed_catalog --offline -- <database-path>",
    )?;
    let database = Database::connect(path).await?;
    let started = Instant::now();
    let report = database.seed_medicine_catalog().await?;
    println!(
        "version={} inserted={} skipped={} elapsed={:.3}s",
        report.version,
        report.inserted,
        report.skipped,
        started.elapsed().as_secs_f64()
    );
    println!("status={:?}", database.catalog_status().await?);
    Ok(())
}
