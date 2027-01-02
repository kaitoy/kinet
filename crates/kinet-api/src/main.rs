use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use kinet_api::auth::jwt::JwtService;
use kinet_api::auth::{seed_user_with_role, Role};
use kinet_api::captcha::verify::ReqwestCaptchaVerifier;
use kinet_api::captcha::{apply_captcha_env_overrides, rotate_captcha_secret_key, CaptchaVerifier};
use kinet_api::config::{build_pg_connect_options, Config};
use kinet_api::crypto::SecretCipher;
use kinet_api::decision::DecisionClient;
use kinet_api::notifications::hub::NotificationHub;
use kinet_api::notifications::reset_restored_positions;
use kinet_api::notifications::smtp::{
    apply_smtp_env_overrides, rotate_smtp_password_key, EmailSender, LettreEmailSender,
};
use kinet_api::notifications::worker::{spawn_email_worker, EmailQueueWorker};
use kinet_api::oauth::{ClientMetadataFetcher, ReqwestClientMetadataFetcher};
use kinet_api::retention::spawn_retention_scheduler;
use kinet_api::tickets::suggestions::SuggestionsRateLimiter;
use kinet_api::{build_router, AppState};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Connection, PgConnection};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[derive(Debug, PartialEq, Eq)]
enum CliCommand {
    Serve,
    EmailWorker,
    Seed {
        role: Role,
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

    let connect_options =
        build_pg_connect_options(&config.database_url, config.db_statement_timeout_ms)
            .context("invalid DATABASE_URL")?;
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect_with(connect_options)
        .await
        .context("failed to connect to PostgreSQL")?;

    match command {
        CliCommand::Seed {
            role,
            email,
            name,
            password,
        } => {
            let label = role.as_str().replace('_', " ");
            run_migrations(&config.database_url).await?;
            let user_id = seed_user_with_role(&pool, &email, &name, &password, role)
                .await
                .with_context(|| format!("failed to seed {label} account"))?;
            tracing::info!(%user_id, email = %email.trim().to_lowercase(), "seeded {label} account");
            println!("Seeded {label} {user_id}");
            Ok(())
        }
        CliCommand::EmailWorker => {
            let cipher = init_secret_cipher(&config)?;
            let email_sender: Arc<dyn EmailSender> = Arc::new(LettreEmailSender);
            let worker =
                EmailQueueWorker::new(pool, config.email_worker.clone(), cipher, email_sender);
            let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
            let worker_handle = tokio::spawn(async move {
                worker.run_forever(shutdown_rx).await;
            });

            tracing::info!("kinet-api email-worker started");
            shutdown_signal().await;
            tracing::info!("kinet-api email-worker shutting down");

            let _ = shutdown_tx.send(true);
            let _ = worker_handle.await;
            Ok(())
        }
        CliCommand::Serve => {
            run_migrations(&config.database_url).await?;

            let cipher = init_secret_cipher(&config)?;
            if let Err(err) = rotate_smtp_password_key(&pool, &cipher).await {
                tracing::error!(
                    error = %err,
                    "failed to rotate stored SMTP password ciphertext to the primary encryption key"
                );
            }
            apply_smtp_env_overrides(&pool, &cipher, &config.smtp_overrides).await;
            if let Err(err) = rotate_captcha_secret_key(&pool, &cipher).await {
                tracing::error!(
                    error = %err,
                    "failed to rotate stored CAPTCHA secret ciphertext to the primary encryption key"
                );
            }
            if let Err(err) = kinet_api::auth::totp::rotate_totp_secrets(&pool, &cipher).await {
                tracing::error!(
                    error = %err,
                    "failed to rotate stored TOTP secret ciphertexts to the primary encryption key"
                );
            }
            apply_captcha_env_overrides(&pool, &cipher, &config.captcha_overrides).await;
            let email_sender: Arc<dyn EmailSender> = Arc::new(LettreEmailSender);
            let captcha_verifier: Arc<dyn CaptchaVerifier> = Arc::new(
                ReqwestCaptchaVerifier::new()
                    .context("failed to initialize CAPTCHA verification HTTP client")?,
            );

            let oauth_clients: Arc<dyn ClientMetadataFetcher> = Arc::new(
                ReqwestClientMetadataFetcher::new()
                    .context("failed to initialize OAuth client metadata HTTP client")?,
            );

            let jwt = Arc::new(init_jwt_service(&config)?);
            let decision = config
                .decision_api
                .clone()
                .map(DecisionClient::new)
                .transpose()
                .context("failed to initialize Decision API client")?
                .map(Arc::new);
            let storage = config
                .storage
                .as_ref()
                .map(kinet_api::attachments::build_object_store)
                .transpose()
                .context("failed to initialize attachment object storage")?;
            if storage.is_none() {
                tracing::warn!("STORAGE_BUCKET is not set; file attachments are disabled");
            }
            let addr: SocketAddr = format!("{}:{}", config.host, config.port)
                .parse()
                .context("invalid bind address")?;

            let archive_handle = kinet_api::tickets::spawn_archive_scheduler(
                pool.clone(),
                config.archive_after_days,
            );
            let retention_handle =
                spawn_retention_scheduler(pool.clone(), config.notification_retention_days);
            let automation_handle =
                kinet_api::automation::spawn_automation_worker(pool.clone(), Arc::clone(&config));
            let upload_gc_handle = storage.as_ref().map(|store| {
                kinet_api::attachments::gc::spawn_upload_gc_scheduler(
                    pool.clone(),
                    Arc::clone(store),
                )
            });
            let email_worker = if config.email_worker.in_process {
                Some(spawn_email_worker(
                    pool.clone(),
                    config.email_worker.clone(),
                    Arc::clone(&cipher),
                    Arc::clone(&email_sender),
                ))
            } else {
                tracing::info!(
                    "EMAIL_WORKER_IN_PROCESS=false; skipping in-process email delivery worker"
                );
                None
            };
            let upload_limiter =
                Arc::new(kinet_api::attachments::UploadConcurrencyLimiter::from_config(&config));
            let password_limiter = kinet_api::auth::password::init_global_limiter(
                config.password_hash_max_concurrent,
                Duration::from_millis(config.password_hash_acquire_timeout_ms),
            );
            let avatar_uploads = Arc::new(kinet_api::users::avatar::AvatarUploadLimiter::default());
            let suggestions_rate_limiter = Arc::new(SuggestionsRateLimiter::new(
                config.suggestions_max_per_tenant_per_minute,
            ));
            let notification_hub = Arc::new(NotificationHub::default());
            let notification_listener = notification_hub.spawn_listener(pool.clone());
            let app = build_router(AppState {
                pool,
                config,
                jwt,
                decision,
                suggestions_rate_limiter,
                storage,
                upload_limiter,
                password_limiter,
                avatar_uploads,
                cipher,
                email_sender,
                captcha_verifier,
                oauth_clients,
                notification_hub: Arc::clone(&notification_hub),
            });
            let listener = TcpListener::bind(addr)
                .await
                .with_context(|| format!("failed to bind {addr}"))?;

            tracing::info!(%addr, "kinet-api listening");

            let serve_result = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                shutdown_signal().await;
                // Otherwise the server would wait for the event streams, which never end.
                notification_hub.close();
            })
            .await
            .context("server terminated with error");

            if let Some((shutdown_tx, handle)) = email_worker {
                let _ = shutdown_tx.send(true);
                let _ = handle.await;
            }
            notification_listener.abort();
            let _ = notification_listener.await;
            archive_handle.abort();
            let _ = archive_handle.await;
            automation_handle.abort();
            let _ = automation_handle.await;
            retention_handle.abort();
            let _ = retention_handle.await;
            if let Some(handle) = upload_gc_handle {
                handle.abort();
                let _ = handle.await;
            }

            serve_result
        }
    }
}

async fn run_migrations(database_url: &str) -> anyhow::Result<()> {
    let mut conn = PgConnection::connect(database_url)
        .await
        .context("failed to connect to PostgreSQL for migrations")?;
    sqlx::migrate!("./migrations")
        .run(&mut conn)
        .await
        .context("failed to run database migrations")?;
    // On this connection, as those of the pool have a statement timeout.
    let reset = reset_restored_positions(&mut conn)
        .await
        .context("failed to reset the positions of restored notifications")?;
    if reset > 0 {
        tracing::info!(
            reset,
            "database was restored from another cluster; its notifications are not sent to agents again"
        );
    }
    Ok(())
}

fn init_secret_cipher(config: &Config) -> anyhow::Result<Arc<SecretCipher>> {
    let cipher = SecretCipher::from_config(
        config.secret_encryption_key.as_deref(),
        &config.secret_key_file,
        &config.secret_encryption_key_fallbacks,
    )
    .context("failed to initialize secret encryption cipher")?;
    Ok(Arc::new(cipher))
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
        "email-worker" => {
            if args.len() > 2 {
                anyhow::bail!(
                    "unexpected arguments for 'email-worker'. Usage: kinet-api email-worker"
                );
            }
            Ok(CliCommand::EmailWorker)
        }
        "seed-admin" => parse_seed_args(Role::Admin, "seed-admin", &args[2..]),
        "seed-operator" => parse_seed_args(Role::Operator, "seed-operator", &args[2..]),
        "seed-super-admin" => parse_seed_args(Role::SuperAdmin, "seed-super-admin", &args[2..]),
        other => anyhow::bail!(
            "unknown subcommand '{other}'. Usage: kinet-api [email-worker | seed-admin|seed-operator|seed-super-admin --email <E> --name <N> --password <P>]"
        ),
    }
}

fn parse_seed_args(role: Role, subcommand: &str, args: &[String]) -> anyhow::Result<CliCommand> {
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
                    let val = args.get(i).context("missing value for --email")?.clone();
                    email = Some(val);
                }
                "--name" => {
                    i += 1;
                    let val = args.get(i).context("missing value for --name")?.clone();
                    name = Some(val);
                }
                "--password" => {
                    i += 1;
                    let val = args.get(i).context("missing value for --password")?.clone();
                    password = Some(val);
                }
                other => {
                    anyhow::bail!(
                        "unexpected argument '{other}'. Usage: kinet-api {subcommand} --email <E> --name <N> --password <P>"
                    );
                }
            }
        }
        i += 1;
    }

    Ok(CliCommand::Seed {
        role,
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
            CliCommand::Seed {
                role: Role::Operator,
                email: "ops@example.com".into(),
                name: "Ops Lead".into(),
                password: "secret".into(),
            }
        );

        let seeded_admin = parse_cli_args(&[
            "kinet-api".into(),
            "seed-admin".into(),
            "--email".into(),
            "admin@example.com".into(),
            "--name".into(),
            "Admin".into(),
            "--password=secret".into(),
        ])
        .unwrap();
        assert_eq!(
            seeded_admin,
            CliCommand::Seed {
                role: Role::Admin,
                email: "admin@example.com".into(),
                name: "Admin".into(),
                password: "secret".into(),
            }
        );

        assert!(parse_cli_args(&[
            "kinet-api".into(),
            "seed-operator".into(),
            "--email".into(),
            "a@b.c".into()
        ])
        .is_err());
        assert!(parse_cli_args(&["kinet-api".into(), "unknown".into()]).is_err());
    }

    #[test]
    fn parses_email_worker_cli_subcommand() {
        let cmd = parse_cli_args(&["kinet-api".into(), "email-worker".into()]).unwrap();
        assert_eq!(cmd, CliCommand::EmailWorker);
        assert!(parse_cli_args(&[
            "kinet-api".into(),
            "email-worker".into(),
            "--unexpected".into(),
        ])
        .is_err());
    }
}
