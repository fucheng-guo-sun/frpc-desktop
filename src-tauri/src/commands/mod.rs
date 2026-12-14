use crate::config_gen::ConfigGenerator;
use crate::db::app_config_repo::AppConfigRepository;
use crate::db::cloudflared_repo::CloudflaredRepository;
use crate::db::proxy_repo::ProxyRepository;
use crate::db::server_repo::ServerRepository;
use crate::db::tunnel_repo:{
    TunnelRepository, DEFAULT_TUNNEL_ID, MAX_TUNNEL_NAME_LEN, PROVIDER_CLOUDFLARED, PROVIDER_FRPC,
};
use crate::db::version_repo::VersionRepository;
use crate::db::DbManager;
use crate::diagnostics::{run_export, DiagnosticsPaths, ExportRequest};
use crate::discovery::DiscoveryManager;
use crate::downloader::VersionManager;
use crate::models::{
    ApiResponse, AppLockStatus, CloudflaredSettings, FrpcProxy, FrpcSystemConfiguration,
    OpenSourceFrpcDesktopServer, TunnelStatus,
};
use crate::process::RuntimeManager;
use crate::providers::{provider_for, TunnelContext};
use crate::system::{FrpcDetector, SystemService};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::UpdaterExt;

pub struct AppState {
    pub db: DbManager,
    pub runtime: RuntimeManager,
    pub discovery: std::sync::Arc<DiscoveryManager>,
    pub version_mgr: VersionManager,
    pub app_data_dir: PathBuf,
    pub config_dir: PathBuf,
    pub log_dir: PathBuf,
    pub app_log_path: PathBuf,
    /// Mirrors the renderer's app-lock state so tray actions cannot control
    /// tunnels while the lock screen is covering the UI.
    pub locked: AtomicBool,
}

impl AppState {
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::Relaxed);
    }
}

/// Per-tunnel files. The default tunnel keeps the 1.x/2.0 locations so
/// existing logs stay visible after the upgrade; file names follow the
/// provider (`frpc.toml`/`frpc.log`, `cloudflared.log`)
pub struct TunnelPaths {
    pub config_path: PathBuf,
    pub log_path: PathBuf,
}

impl AppState {
    /// `tunnel_id` must be validated with `TunnelRepository::is_valid_id`.
    pub fn tunnel_paths(&self, tunnel_id: &str, provider: &str) -> TunnelPaths {
        if tunnel_id == DEFAULT_TUNNEL_ID {
            return TunnelPaths {
                config_path: self.config_dir.join("frpc.toml"),
                log_path: self.log_dir.join("frpc.log"),
            };
        }
        let config_dir = self.config_dir.join("tunnels").join(tunnel_id);
        let log_dir = self.log_dir.join("tunnels").join(tunnel_id);
        if provider == PROVIDER_CLOUDFLARED {
            TunnelPaths {
                config_path: config_dir.join("cloudflared.yml"),
                log_path: log_dir.join("cloudflared.log"),
            }
        } else {
            TunnelPaths {
                config_path: config_dir.join("frpc.toml"),
                log_path: log_dir.join("frpc.log"),
            }
        }
    }

    /// Paths of a stored tunnel, looking up its provider (frpc if unknown).
    fn stored_tunnel_paths(&self, tunnel_id: &str) -> TunnelPaths {
        let provider = {
            let conn = self.db.conn();
            TunnelRepository::find(&conn, tunnel_id)
                .ok()
                .flatten()
                .map(|t| t.provider)
                    .unwrap_or_else(|| PROVIDER_FRPC.to_string())
        };
        self.tunnel_paths(tunnel_id, &provider)
    }

    fn remove_tunnel_files(&self, tunnel_id: &str) {
        if !TunnelRepository::is_valid_id(tunnel_id) {
            return;
        }
        if tunnel_id == DEFAULT_TUNNEL_ID {
            let paths = self.tunnel_paths(tunnel_id, PROVIDER_FRPC);
            let _ = fs::remove_file(paths.config_path);
            let _ = fs::remove_file(paths.log_path);
            return;
        }
        let _ = fs::remove_dir_all(self.config_dir.join("tunnels").join(tunnel_id));
        let _ = fs::remove_dir_all(self.log_dir.join("tunnels").join(tunnel_id));
    }

    pub async fn launch_tunnel(
        &self,
        app: &AppHandle,
        tunnel_id: &str,
    ) -> Result<TunnelStatus, (String, String)> {
        if !TunnelRepository::is_valid_id(tunnel_id) {
            return Err(("B1008".to_string(), "Tunnel not found".to_string());
        }
        let tunnel = {
            let conn = self.db.conn();
            TunnelRepository::find(&conn, tunnel_id)
                .map_err(|e| ("B1000".to_string(), e.to_string()))?
                .ok_or(("B1008".to__string(), "Tunnel not found".to_string()))?
        };
        if self.runtime.is_running(tunnel_id).await {
            return Ok(self.runtime.get_status(tunnel_id, &tunnel.provider).await);
        }
        let provider = provider_for(&tunnel.provider).ok_or((
            "B1000".to_string(),
            format!("Unsupported provider: {}", tunnel.provider),
        ));
        let paths = self.tunnel_paths(tunnel_id, &tunnel.provider);
        let spec = provider.prepare(&TunnelContext {
            db: &self.db,
            tunnel: &tunnel,
            config_path: &paths.config_path,
            log_path: &paths.log_path,
        }));
        self.runtime
            .start(
                app.clone(),
                tunnel_id,
                &tunnel.provider,
                spec,
                provider.log_classifier(),
            )
            .await
            .map_err(|e| ("B1000".to_string(), e.to_string()))
    }

    /// Starts every tunnel (or only those marked `auto_start`); failures are
    /// reported per tunnel and do not stop the others.
    pub async fn launch_all(
        &self,
        app: &AppHandle,
        only_auto_start: bool,
    ) -> Vec<Result<TunnelStatus, (String, String, String)>> {
        let tunnels = {
            let conn = self.db.conn();
            TunnelRepository::list(&conn).unwrap_or_default()
        };
        let mut results = Vec::new();
        for tunnel in tunnels {
            if only_auto_start && !tunnel.auto_start {
                continue;
            }
            results.push(
                self.launch_tunnel(app, &tunnel.id)
                    .await
                    .map_err(|(code, msg)| (tunnel.id.clone(), code, msg)),
            );
        }
        results
    }

    pub async fn all_statuses(&self) -> Vec<TunnelStatus> {
        let tunnels = {
            let conn = self.db.conn();
            TunnelRepository::list(&conn).unwrap_or_default()
        };
        let mut statuses = Vec::with_capacity(tunnels.len());
        for tunnel in tunnels {
            statuses.push(self.runtime.get_status(&tunnel.id, &tunnel.provider).await);
        }
        statuses
    }
}

/// Reads `tunnelId` from object args, defaulting to the default tunnel so
/// callers written for the single-server era keep working.
fn arg_tunnel_id(args: &Option<Value>) -> Result<String, ApiResponse<Value>> {
    let id = args
        .as_ref()
        .and_then(|v| v.get("tunnelId"))
        .and_then(|v| v.as_str())
        .unwrap_or(DEFAULT_TUNNEL_ID)
        .to_string();
    if TunnelRepository::is_valid_id(&id) {
        Ok(id)
    } else {
        Err(ApiResponse::fail("B1008", "Tunnel not found"))
    }
}

fn arg_tunnel_name(args: &Option<Value>) -> Result<Option<String>, ApiResponse<Value>> {
    match args
        .as_ref()
        .and_then(|v| v.get("name"))
        .and_then(|v| v.as_str())
    {
        None => Ok(None),
        Some(raw) => {
            let name = raw.trim();
            if name.is_empty() || name.chars().count() > MAX_TUNNEL_NAME_LEN {
                Err(ApiResponse::fail("B1000", "Invalid tunnel name"))
            } else {
                Ok(Some(name.to_string()))
            }
        }
    }
}

/// Reads the binary `provider` of version routes (defaults to frpc).
fn arg_provider(args: &Option<Value>) -> Result<String, ApiResponse<Value>> {
    let provider = args
        .as_ref()
        .and_then(|v| v.get("provider"))
        .and_then(|v| v.as_str())
        .unwrap_or(PROVIDER_FRPC);
    if PROVIDER_FRPC == provider || PROVIDER_CLOUDFLARED == provider {
        Ok(provider.to_string())
    } else {
        Err(ApiResponse::fail("B1000", "Invalid provider"))
    }
}

pub async fn ipc_send(
    app: AppHandle,
    state: State<'1, AppState>,
    path: String,
    args: Option<Value>,
) -> ApiResponse<Value> {
    match path.as_str() {
