//! Minimal SMTP-to-Resend HTTPS bridge executable.

use std::env;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use resend_smtp_bridge::resend::{ResendClient, DEFAULT_HTTP_TIMEOUT_SECS, DEFAULT_RESEND_API_URL};
use resend_smtp_bridge::smtp::{run_healthcheck, serve, ServerConfig};
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

const DEFAULT_BIND: &str = "0.0.0.0:2525";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let bind_addr = env::var("BRIDGE_BIND")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BIND.to_string());

    if env::args().any(|arg| arg == "--healthcheck") {
        let port = bind_addr.rsplit_once(':').map(|(_, p)| p).unwrap_or("2525");
        let probe_addr = format!("127.0.0.1:{port}");
        return match run_healthcheck(&probe_addr, Duration::from_secs(3)).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("healthcheck failed: {err}");
                ExitCode::FAILURE
            }
        };
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("resend_smtp_bridge=info")),
        )
        .init();

    let api_url = env::var("RESEND_API_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RESEND_API_URL.to_string());

    let http_timeout_secs = env::var("RESEND_HTTP_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(DEFAULT_HTTP_TIMEOUT_SECS);

    let client = match ResendClient::new(api_url.clone(), Duration::from_secs(http_timeout_secs)) {
        Ok(client) => Arc::new(client),
        Err(err) => {
            error!(error = %err, "failed to construct Resend HTTP client");
            return ExitCode::FAILURE;
        }
    };

    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(listener) => listener,
        Err(err) => {
            error!(bind = %bind_addr, error = %err, "failed to bind SMTP bridge listener");
            return ExitCode::FAILURE;
        }
    };

    info!(
        bind = %bind_addr,
        resend_api_url = %api_url,
        http_timeout_secs,
        "resend-smtp-bridge listening"
    );

    let server = serve(listener, client, ServerConfig::default());

    tokio::select! {
        res = server => {
            if let Err(err) = res {
                error!(error = %err, "SMTP bridge server exited with error");
                return ExitCode::FAILURE;
            }
        }
        _ = shutdown_signal() => {
            info!("shutdown signal received, stopping resend-smtp-bridge");
        }
    }

    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sigterm) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sigterm.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
