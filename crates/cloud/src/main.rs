use anyhow::{Context, Result};
use dzybills_cloud::{CloudStore, serve};
use dzybills_domain::{DeviceCredentials, SyncScope};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<()> {
    let database =
        std::env::var("DZY_CLOUD_DB").unwrap_or_else(|_| "dzybills-cloud.sqlite".to_owned());
    let store = CloudStore::connect(&database)
        .await
        .context("failed to open reference cloud database")?;
    match std::env::args().nth(1).as_deref().unwrap_or("serve") {
        "provision" => {
            let credentials = DeviceCredentials {
                device_id: required("DZY_CLOUD_DEVICE_ID")?,
                secret: required("DZY_CLOUD_DEVICE_SECRET")?,
                scope: SyncScope {
                    tenant_id: required("DZY_CLOUD_TENANT_ID")?,
                    branch_id: required("DZY_CLOUD_BRANCH_ID")?,
                    terminal_id: required("DZY_CLOUD_TERMINAL_ID")?,
                },
            };
            store
                .provision_device(&credentials)
                .await
                .context("failed to provision cloud device")?;
            println!("Device provisioned.");
            Ok(())
        }
        "serve" => {
            let address =
                std::env::var("DZY_CLOUD_BIND").unwrap_or_else(|_| "127.0.0.1:8787".to_owned());
            let listener = TcpListener::bind(&address)
                .await
                .context("failed to bind cloud listener")?;
            println!(
                "DzyBills reference cloud listening on {}",
                listener.local_addr()?
            );
            serve(listener, store, async {
                if tokio::signal::ctrl_c().await.is_err() {
                    eprintln!("cloud shutdown signal unavailable");
                }
            })
            .await
            .context("cloud server failed")
        }
        _ => anyhow::bail!("usage: dzybills-cloud [serve|provision]"),
    }
}

fn required(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("set {name} before provisioning"))
}
