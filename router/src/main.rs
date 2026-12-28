//! usque-router: router host for the upstream Usque MASQUE engine.
//!
//! The upstream engine (`usque-engine`) is used as a library, unmodified.
//! This daemon:
//!   - opens the engine's [`ControlService`] with a file-backed vault
//!     (a router has no desktop Secret Service), and
//!   - serves a small JSON-lines Unix socket protocol so the LuCI scripts
//!     (`usque-control`) can drive connect / disconnect / status / register.
//!
//! The engine's Linux data plane talks to `usque-router-agent` (a separate
//! binary in this crate) over the upstream agent protocol at
//! `/run/usque/agent.sock`. The agent owns the TUN device, the policy
//! routes and the MASQUE endpoint egress leases; it deliberately does NOT
//! touch the router's system DNS (dnsmasq keeps serving LAN clients) and
//! does NOT install the desktop nftables kill-switch guard (the plugin's
//! own fwmark rules in `usque-control` remain the enforcement).

mod vault;

use std::{path::PathBuf, sync::Arc};

use clap::Parser;
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::Mutex,
};
use tracing::{error, info, warn};
use usque_core::storage::ConfigStore;
use usque_engine::ControlService;
use usque_ipc::v1::{self, ControlRequest, control_request, control_response};
use uuid::Uuid;
use vault::FileVault;

#[derive(Debug, Parser)]
#[command(
    name = "usque-router",
    version,
    about = "Router host for the Usque MASQUE engine"
)]
struct Args {
    /// Engine configuration JSON (the upstream ConfigStore file).
    #[arg(long, default_value = "/etc/usque/engine.json")]
    config: PathBuf,
    /// JSON-lines control socket for usque-control.
    #[arg(long, default_value = "/run/usque/router.sock")]
    control_sock: PathBuf,
    /// Directory holding the file-backed credential vault.
    #[arg(long, default_value = "/etc/usque/vault")]
    vault_dir: PathBuf,
    /// Validate the configuration and exit.
    #[arg(long)]
    validate_only: bool,
}

#[derive(Debug, Deserialize)]
struct Command {
    cmd: String,
    #[serde(default)]
    profile_id: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    license_key: Option<String>,
    /// base64-encoded usque config.json for import.
    #[serde(default)]
    warp_secret_b64: Option<String>,
}

fn phase_name(phase: i32) -> &'static str {
    match phase {
        1 => "disconnected",
        2 => "preparing",
        3 => "connecting_http3",
        4 => "connecting_http2",
        5 => "connected",
        6 => "degraded",
        7 => "reconnecting",
        8 => "disconnecting",
        10 => "error",
        _ => "unknown",
    }
}

struct Daemon {
    service: Arc<ControlService>,
}

impl Daemon {
    async fn handle_command(&self, command: Command) -> Result<serde_json::Value, String> {
        match command.cmd.as_str() {
            "ping" => Ok(serde_json::json!({"ok": true})),
            "status" => {
                let response = self
                    .service
                    .handle(ControlRequest {
                        request_id: Uuid::new_v4().to_string(),
                        payload: Some(control_request::Payload::GetStatus(v1::GetStatusRequest {})),
                    })
                    .await;
                if let Some(error) = response.error {
                    return Err(format!("{}: {}", error.code, error.message));
                }
                match response.payload {
                    Some(control_response::Payload::Status(snapshot)) => {
                        let exit = snapshot.exit.unwrap_or_default();
                        let country = exit
                            .ipv4_location
                            .as_ref()
                            .map(|g| g.country.clone())
                            .filter(|c| !c.is_empty())
                            .or_else(|| exit.ipv6_location.as_ref().map(|g| g.country.clone()))
                            .unwrap_or_default();
                        Ok(serde_json::json!({
                            "ok": true,
                            "phase": snapshot.phase,
                            "phase_name": phase_name(snapshot.phase),
                            "transport": snapshot.transport,
                            "exit_ipv4": exit.ipv4,
                            "exit_ipv6": exit.ipv6,
                            "exit_country": country,
                            "reconnect_count": snapshot.reconnect_count,
                            "error": snapshot.error.map(|e| format!("{}: {}", e.code, e.message)),
                        }))
                    }
                    _ => Err("status response missing snapshot".to_string()),
                }
            }
            "connect" => {
                let profile_id = match command.profile_id {
                    Some(id) => id,
                    None => {
                        let config = self.service.config_snapshot().await;
                        match config.active_profile_id {
                            Some(id) => id.to_string(),
                            None => {
                                return Err("no active profile in engine config".to_string());
                            }
                        }
                    }
                };
                let response = self
                    .service
                    .handle(ControlRequest {
                        request_id: Uuid::new_v4().to_string(),
                        payload: Some(control_request::Payload::Connect(v1::ConnectRequest {
                            profile_id,
                            continuous: true,
                            background: false,
                        })),
                    })
                    .await;
                if let Some(error) = response.error {
                    return Err(format!("{}: {}", error.code, error.message));
                }
                Ok(serde_json::json!({"ok": true}))
            }
            "disconnect" => {
                let response = self
                    .service
                    .handle(ControlRequest {
                        request_id: Uuid::new_v4().to_string(),
                        payload: Some(control_request::Payload::Disconnect(
                            v1::DisconnectRequest {},
                        )),
                    })
                    .await;
                if let Some(error) = response.error {
                    return Err(format!("{}: {}", error.code, error.message));
                }
                Ok(serde_json::json!({"ok": true}))
            }
            "register" => {
                let config = self.service.config_snapshot().await;
                let profile_id = match config.active_profile_id {
                    Some(id) => id.to_string(),
                    None => return Err("no active profile in engine config".to_string()),
                };
                let method = match command.method.as_deref() {
                    Some("import") => v1::IdentityProvisioningMethod::ImportSecret as i32,
                    Some("register_with_license") => {
                        v1::IdentityProvisioningMethod::RegisterWithLicense as i32
                    }
                    _ => v1::IdentityProvisioningMethod::Register as i32,
                };
                let warp_secret = command
                    .warp_secret_b64
                    .as_deref()
                    .map(|b| {
                        use base64::Engine;
                        base64::engine::general_purpose::STANDARD
                            .decode(b)
                            .map_err(|e| e.to_string())
                    })
                    .transpose()?
                    .unwrap_or_default();
                let license_key = command.license_key.unwrap_or_default().into_bytes();
                let response = self
                    .service
                    .handle(ControlRequest {
                        request_id: Uuid::new_v4().to_string(),
                        payload: Some(control_request::Payload::ProvisionIdentity(
                            v1::ProvisionIdentityRequest {
                                profile_id,
                                warp_secret,
                                terms_accepted: true,
                                locale: "en".to_string(),
                                device_name: "usque-router".to_string(),
                                license_key,
                                method,
                                zero_trust: None,
                                // P-256 keys (upstream default); no P-384 option on the router.
                                use_p384: false,
                            },
                        )),
                    })
                    .await;
                if let Some(error) = response.error {
                    return Err(format!("{}: {}", error.code, error.message));
                }
                Ok(serde_json::json!({"ok": true}))
            }
            other => Err(format!("unknown command: {other}")),
        }
    }
}

async fn serve_client(stream: UnixStream, daemon: Arc<Daemon>) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    loop {
        let line = match lines.next_line().await {
            Ok(Some(line)) => line,
            _ => return,
        };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Command>(&line) {
            Ok(command) => {
                let is_shutdown = command.cmd == "shutdown";
                match daemon.handle_command(command).await {
                    Ok(value) => {
                        if is_shutdown {
                            let _ = writer
                                .write_all(
                                    serde_json::to_string(&serde_json::json!({"ok": true}))
                                        .unwrap()
                                        .as_bytes(),
                                )
                                .await;
                            let _ = writer.write_all(b"\n").await;
                            std::process::exit(0);
                        }
                        value
                    }
                    Err(error) => serde_json::json!({"ok": false, "error": error}),
                }
            }
            Err(error) => {
                serde_json::json!({"ok": false, "error": format!("bad command: {error}")})
            }
        };
        let text = serde_json::to_string(&reply).unwrap_or_else(|_| "{\"ok\":false}".to_string());
        if writer.write_all(text.as_bytes()).await.is_err() {
            return;
        }
        if writer.write_all(b"\n").await.is_err() {
            return;
        }
    }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Same hardening as the upstream engine binary: the privileged agent
    // rejects processes that permit same-user ptrace injection.
    // SAFETY: PR_SET_DUMPABLE takes one integer flag and no pointers.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }

    let store = ConfigStore::new(args.config.clone());
    if args.validate_only {
        // Open the service (this writes the default config file when it
        // does not exist, so `usque-control` can patch endpoint settings
        // into it before the daemon proper starts), validate, then exit.
        let store = ControlService::desktop_store(store)?;
        let vault = Arc::new(FileVault::new(args.vault_dir.clone()));
        let service =
            ControlService::open_with_vault(store, vault as Arc<dyn usque_platform::SecretVault>)?;
        let config = service.config_snapshot().await;
        info!(
            profiles = config.profiles.len(),
            active_profile = ?config.active_profile_id,
            "engine configuration is valid"
        );
        service.shutdown().await;
        return Ok(());
    }
    let store = ControlService::desktop_store(store)?;
    let vault = Arc::new(FileVault::new(args.vault_dir.clone()));
    let service = Arc::new(ControlService::open_with_vault(
        store,
        vault as Arc<dyn usque_platform::SecretVault>,
    )?);
    let config = service.config_snapshot().await;
    info!(
        profiles = config.profiles.len(),
        active_profile = ?config.active_profile_id,
        "usque-router engine host started"
    );

    if let Some(parent) = args.control_sock.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let _ = tokio::fs::remove_file(&args.control_sock).await;
    let listener = UnixListener::bind(&args.control_sock)?;
    let daemon = Arc::new(Daemon { service });

    let mut sigterm = signal(SignalKind::terminate())?;
    let mut sigint = signal(SignalKind::interrupt())?;
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let daemon = Arc::clone(&daemon);
                        tokio::spawn(serve_client(stream, daemon));
                    }
                    Err(error) => warn!(%error, "control socket accept failed"),
                }
            }
            _ = sigterm.recv() => {
                info!("SIGTERM, shutting down");
                break;
            }
            _ = sigint.recv() => {
                info!("SIGINT, shutting down");
                break;
            }
        }
    }
    if let Err(error) = daemon.service.shutdown().await {
        warn!(%error, "engine shutdown reported an error");
    }
    Ok(())
}
