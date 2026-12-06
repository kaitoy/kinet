use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context;
use kinet_api::auth::jwt::JwtService;
use kinet_api::auth::seed_operator;
use kinet_api::config::Config;
use kinet_api::{build_router, AppState};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[derive(Debug, PartialEq, Eq)]
enum CliCommand {
    Serve,
    SeedOperator {
        email: String,
        name: String,
        password: String,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("kinet_api=info,tower_http=info")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    let command = parse_cli_args(&args)?;

    let config = Arc::new(Config::from_env().context("failed to load configuration")?);

    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect(&config.database_url)
        .await
        .context("failed to connect to PostgreSQL")?;

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .context("failed to run database migrations")?;

    match command {
        CliCommand::SeedOperator {
            email,
            name,
            password,
        } => {
            let user_id = seed_operator(&pool, &email, &name, &password)
                .await
                .context("failed to seed operator account")?;
            tracing::info!(%user_id, email = %email.trim().to_lowercase(), "seeded operator account");
            println!("Seeded operator {user_id}");
            Ok(())
        }
        CliCommand::Serve => {
            let jwt = Arc::new(init_jwt_service(&config)?);
            let addr: SocketAddr = format!("{}:{}", config.host, config.port)
                .parse()
                .context("invalid bind address")?;

            let archive_handle = kinet_api::tickets::spawn_archive_scheduler(
                pool.clone(),
                config.archive_after_days,
            );
            let app = build_router(AppState { pool, config, jwt });
            let listener = TcpListener::bind(addr)
                .await
                .with_context(|| format!("failed to bind {addr}"))?;

            tracing::info!(%addr, "kinet-api listening");

            let serve_result = axum::serve(listener, app)
                .with_graceful_shutdown(shutdown_signal())
                .await
                .context("server terminated with error");

            archive_handle.abort();
            let _ = archive_handle.await;

            serve_result
        }
    }
}

fn init_jwt_service(config: &Config) -> anyhow::Result<JwtService> {
    if let Some(private_pem) = &config.jwt_private_key_pem {
        let kid = JwtService::kid_for_private_pem(private_pem)?;
        let svc = JwtService::from_pem(
            private_pem,
            &kid,
            config.jwt_issuer.clone(),
            config.jwt_access_ttl_secs,
            config.jwt_secondary_public_key_pem.as_deref(),
        )?;
        if let Some(public_pem) = &config.jwt_public_key_pem {
            svc.validate_public_pem_matches(public_pem)?;
        }
        Ok(svc)
    } else {
        tracing::warn!(
            "JWT_PRIVATE_KEY_PEM is not set; generating ephemeral RS256 keypair for development"
        );
        JwtService::generate_ephemeral(config.jwt_issuer.clone(), config.jwt_access_ttl_secs)
    }
}

fn parse_cli_args(args: &[String]) -> anyhow::Result<CliCommand> {
    if args.len() <= 1 {
        return Ok(CliCommand::Serve);
    }

    match args[1].as_str() {
        "seed-operator" => parse_seed_operator_args(&args[2..]),
        other => anyhow::bail!(
            "unknown subcommand '{other}'. Usage: kinet-api [seed-operator --email <E> --name <N> --password <P>]"
        ),
    }
}

fn parse_seed_operator_args(args: &[String]) -> anyhow::Result<CliCommand> {
    let mut email: Option<String> = None;
    let mut name: Option<String> = None;
    let mut password: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--email=") {
            email = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--name=") {
            name = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--password=") {
            password = Some(val.to_string());
        } else {
            match arg {
                "--email" => {
                    i += 1;
                    let val = args
                        .get(i)
                        .context("missing value for --email")?
                        .clone();
                    email = Some(val);
                }
                "--name" => {
                    i += 1;
                    let val = args
                        .get(i)
                        .context("missing value for --name")?
                        .clone();
                    name = Some(val);
                }
                "--password" => {
                    i += 1;
                    let val = args
                        .get(i)
                        .context("missing value for --password")?
                        .clone();
                    password = Some(val);
                }
                other => {
                    anyhow::bail!(
                        "unexpected argument '{other}'. Usage: kinet-api seed-operator --email <E> --name <N> --password <P>"
                    );
                }
            }
        }
        i += 1;
    }

    Ok(CliCommand::SeedOperator {
        email: email.context("missing required --email argument")?,
        name: name.context("missing required --name argument")?,
        password: password.context("missing required --password argument")?,
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = ?err, "failed to install Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(err) => {
                tracing::warn!(error = ?err, "failed to install SIGTERM handler");
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_serve_and_seed_operator_cli_args() {
        let serve = parse_cli_args(&["kinet-api".into()]).unwrap();
        assert_eq!(serve, CliCommand::Serve);

        let seeded = parse_cli_args(&[
            "kinet-api".into(),
            "seed-operator".into(),
            "--email".into(),
            "ops@example.com".into(),
            "--name".into(),
            "Ops Lead".into(),
            "--password=secret".into(),
        ])
        .unwrap();
        assert_eq!(
            seeded,
            CliCommand::SeedOperator {
                email: "ops@example.com".into(),
                name: "Ops Lead".into(),
                password: "secret".into(),
            }
        );

        assert!(parse_cli_args(&["kinet-api".into(), "seed-operator".into(), "--email".into(), "a@b.c".into()]).is_err());
        assert!(parse_cli_args(&["kinet-api".into(), "unknown".into()]).is_err());
    }
}
