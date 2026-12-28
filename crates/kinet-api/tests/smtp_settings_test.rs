use std::path::PathBuf;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kinet_api::auth::Role;
use kinet_api::config::SmtpEnvOverrides;
use kinet_api::crypto::SecretCipher;
use kinet_api::error::ApiError;
use kinet_api::notifications::smtp::{
    apply_smtp_env_overrides, get_smtp_settings, resolve_smtp_config, rotate_smtp_password_key,
    update_smtp_settings, PatchField, SmtpResolveState, SmtpSecurity, UpdateSmtpSettingsRequest,
    SMTP_SETTINGS_SINGLETON_ID,
};
use sqlx::PgPool;
use uuid::Uuid;

mod common;

fn cipher_with_keys(primary_byte: u8, fallback_bytes: &[u8]) -> SecretCipher {
    let primary = URL_SAFE_NO_PAD.encode([primary_byte; 32]);
    let fallbacks: Vec<String> = fallback_bytes
        .iter()
        .map(|b| URL_SAFE_NO_PAD.encode([*b; 32]))
        .collect();
    let unused_key_file = PathBuf::from("unused-test-secret-key");
    SecretCipher::from_config(Some(&primary), &unused_key_file, &fallbacks)
        .expect("test cipher should initialize")
}

async fn stored_password_ciphertext(pool: &PgPool) -> Option<String> {
    sqlx::query_scalar("SELECT password_ciphertext FROM smtp_settings WHERE id = $1")
        .bind(SMTP_SETTINGS_SINGLETON_ID)
        .fetch_one(pool)
        .await
        .expect("singleton row should exist")
}

async fn stored_updated_by(pool: &PgPool) -> Option<Uuid> {
    sqlx::query_scalar("SELECT updated_by FROM smtp_settings WHERE id = $1")
        .bind(SMTP_SETTINGS_SINGLETON_ID)
        .fetch_one(pool)
        .await
        .expect("singleton row should exist")
}

#[sqlx::test(migrations = "./migrations")]
async fn update_smtp_settings_encrypts_preserves_clears_and_validates(pool: PgPool) {
    let cipher = SecretCipher::for_test_ephemeral();
    let admin_id = common::create_local_user(
        &pool,
        "admin@example.com",
        "Admin User",
        "password1234",
        Role::Admin,
        true,
    )
    .await;

    let initial = get_smtp_settings(&pool, false)
        .await
        .expect("initial settings should load");
    assert!(!initial.enabled);
    assert_eq!(initial.host, None);
    assert_eq!(initial.port, 587);
    assert_eq!(initial.security, SmtpSecurity::Starttls);
    assert_eq!(initial.username, None);
    assert!(!initial.password_set);
    assert_eq!(initial.from_email, None);
    assert_eq!(initial.from_name, None);
    assert!(!initial.app_base_url_configured);

    // Enabling without required host/from_email fails.
    let err = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(true),
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect_err("enabling without host and from_email must fail");
    assert!(matches!(err, ApiError::Validation(_)));

    // Staging relay details while disabled encrypts password and keeps plaintext out of DB.
    let staged = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(false),
            host: PatchField::Value("  smtp.example.com  ".to_string()),
            port: Some(2525),
            security: Some(SmtpSecurity::Ssl),
            username: PatchField::Value("  mailer  ".to_string()),
            password: PatchField::Value("super-secret-1".to_string()),
            from_name: PatchField::Value("  kinet ITSM  ".to_string()),
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect("staging SMTP settings should succeed");
    assert!(!staged.enabled);
    assert_eq!(staged.host.as_deref(), Some("smtp.example.com"));
    assert_eq!(staged.port, 2525);
    assert_eq!(staged.security, SmtpSecurity::Ssl);
    assert_eq!(staged.username.as_deref(), Some("mailer"));
    assert!(staged.password_set);
    assert_eq!(staged.from_name.as_deref(), Some("kinet ITSM"));
    assert!(staged.app_base_url_configured);
    assert_eq!(stored_updated_by(&pool).await, Some(admin_id));

    let ct1 = stored_password_ciphertext(&pool)
        .await
        .expect("ciphertext must be stored");
    assert!(ct1.starts_with("v1:"));
    assert!(!ct1.contains("super-secret-1"));
    assert_eq!(cipher.decrypt(&ct1).unwrap(), "super-secret-1");

    // Enabling with omitted password preserves stored ciphertext.
    let enabled = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(true),
            from_email: PatchField::Value("noreply@example.com".to_string()),
            password: PatchField::Missing,
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect("enabling with existing password should succeed");
    assert!(enabled.enabled);
    assert!(enabled.password_set);
    assert_eq!(
        stored_password_ciphertext(&pool).await.as_deref(),
        Some(ct1.as_str())
    );

    // Sending empty string password preserves the exact same ciphertext.
    let kept = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            password: PatchField::Value(String::new()),
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect("empty password string must preserve stored password");
    assert!(kept.password_set);
    assert_eq!(
        stored_password_ciphertext(&pool).await.as_deref(),
        Some(ct1.as_str())
    );

    // Clearing password while enabled with username is rejected and preserves ciphertext.
    let err = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            password: PatchField::Null,
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect_err("clearing password while enabled with username must fail");
    assert!(matches!(err, ApiError::Validation(_)));
    assert_eq!(
        stored_password_ciphertext(&pool).await.as_deref(),
        Some(ct1.as_str())
    );

    // Replacing password stores new ciphertext.
    update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            password: PatchField::Value("super-secret-2".to_string()),
            ..Default::default()
        },
        Some(admin_id),
        true,
    )
    .await
    .expect("replacing password should succeed");
    let ct2 = stored_password_ciphertext(&pool)
        .await
        .expect("new ciphertext must be stored");
    assert_ne!(ct1, ct2);
    assert_eq!(cipher.decrypt(&ct2).unwrap(), "super-secret-2");

    // Disabling lets us clear password with null and clear from_name with blank string.
    let cleared = update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(false),
            password: PatchField::Null,
            from_name: PatchField::Value("   ".to_string()),
            ..Default::default()
        },
        Some(admin_id),
        false,
    )
    .await
    .expect("disabling and clearing password should succeed");
    assert!(!cleared.enabled);
    assert!(!cleared.password_set);
    assert_eq!(cleared.from_name, None);
    assert_eq!(stored_password_ciphertext(&pool).await, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn resolve_smtp_config_returns_disabled_ready_and_undecryptable(pool: PgPool) {
    let key_a = cipher_with_keys(0x11, &[]);
    let key_b = cipher_with_keys(0x22, &[]);

    assert_eq!(
        resolve_smtp_config(&pool, &key_a).await.unwrap(),
        SmtpResolveState::Disabled
    );

    // Enable without auth.
    update_smtp_settings(
        &pool,
        &key_a,
        UpdateSmtpSettingsRequest {
            enabled: Some(true),
            host: PatchField::Value("relay.example.com".to_string()),
            port: Some(25),
            security: Some(SmtpSecurity::None),
            from_email: PatchField::Value("ops@example.com".to_string()),
            ..Default::default()
        },
        None,
        false,
    )
    .await
    .unwrap();

    match resolve_smtp_config(&pool, &key_a).await.unwrap() {
        SmtpResolveState::Ready(cfg) => {
            assert_eq!(cfg.host, "relay.example.com");
            assert_eq!(cfg.port, 25);
            assert_eq!(cfg.security, SmtpSecurity::None);
            assert_eq!(cfg.username, None);
            assert_eq!(cfg.password, None);
            assert_eq!(cfg.from_email, "ops@example.com");
            assert_eq!(cfg.from_name, None);
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    // Add authenticated credentials encrypted under key_a.
    update_smtp_settings(
        &pool,
        &key_a,
        UpdateSmtpSettingsRequest {
            security: Some(SmtpSecurity::Starttls),
            port: Some(587),
            username: PatchField::Value("smtp-user".to_string()),
            password: PatchField::Value("smtp-pass".to_string()),
            from_name: PatchField::Value("kinet".to_string()),
            ..Default::default()
        },
        None,
        false,
    )
    .await
    .unwrap();

    match resolve_smtp_config(&pool, &key_a).await.unwrap() {
        SmtpResolveState::Ready(cfg) => {
            assert_eq!(cfg.username.as_deref(), Some("smtp-user"));
            assert_eq!(cfg.password.as_deref(), Some("smtp-pass"));
            assert_eq!(cfg.from_name.as_deref(), Some("kinet"));
        }
        other => panic!("expected Ready with credentials, got {other:?}"),
    }

    // Decrypting with unrelated key_b returns Undecryptable (never Err).
    assert_eq!(
        resolve_smtp_config(&pool, &key_b).await.unwrap(),
        SmtpResolveState::Undecryptable
    );

    // Corrupted enabled row missing host or password with username resolves as Disabled.
    sqlx::query("UPDATE smtp_settings SET password_ciphertext = NULL WHERE id = $1")
        .bind(SMTP_SETTINGS_SINGLETON_ID)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        resolve_smtp_config(&pool, &key_a).await.unwrap(),
        SmtpResolveState::Disabled
    );

    sqlx::query("UPDATE smtp_settings SET username = NULL, host = NULL WHERE id = $1")
        .bind(SMTP_SETTINGS_SINGLETON_ID)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        resolve_smtp_config(&pool, &key_a).await.unwrap(),
        SmtpResolveState::Disabled
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn apply_smtp_env_overrides_partially_applies_and_skips_invalid(pool: PgPool) {
    let cipher = SecretCipher::for_test_ephemeral();

    update_smtp_settings(
        &pool,
        &cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(false),
            host: PatchField::Value("db.relay.local".to_string()),
            port: Some(2525),
            security: Some(SmtpSecurity::Starttls),
            username: PatchField::Value("db-user".to_string()),
            password: PatchField::Value("db-pass".to_string()),
            from_email: PatchField::Value("db@example.com".to_string()),
            from_name: PatchField::Value("DB Sender".to_string()),
        },
        None,
        false,
    )
    .await
    .unwrap();
    let initial_ct = stored_password_ciphertext(&pool).await.unwrap();

    // No-op when nothing is set.
    let before = get_smtp_settings(&pool, false).await.unwrap();
    apply_smtp_env_overrides(&pool, &cipher, &SmtpEnvOverrides::default()).await;
    let after_noop = get_smtp_settings(&pool, false).await.unwrap();
    assert_eq!(after_noop.updated_at, before.updated_at);

    // Partial apply updates only explicitly provided non-target fields while keeping password.
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            from_email: Some("env@example.com".to_string()),
            from_name: Some("Env Sender".to_string()),
            ..Default::default()
        },
    )
    .await;
    let partial = get_smtp_settings(&pool, false).await.unwrap();
    assert!(!partial.enabled);
    assert_eq!(partial.host.as_deref(), Some("db.relay.local"));
    assert_eq!(partial.port, 2525);
    assert_eq!(partial.username.as_deref(), Some("db-user"));
    assert_eq!(partial.from_email.as_deref(), Some("env@example.com"));
    assert_eq!(partial.from_name.as_deref(), Some("Env Sender"));
    assert_eq!(
        stored_password_ciphertext(&pool).await.as_deref(),
        Some(initial_ct.as_str())
    );

    // Changing port/host via env override without supplying SMTP_PASSWORD is skipped when a password is stored (F40).
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            host: Some("attacker.relay.local".to_string()),
            port: Some("587".to_string()),
            ..Default::default()
        },
    )
    .await;
    let after_blocked_target = get_smtp_settings(&pool, false).await.unwrap();
    assert_eq!(after_blocked_target.host.as_deref(), Some("db.relay.local"));
    assert_eq!(after_blocked_target.port, 2525);
    assert_eq!(
        stored_password_ciphertext(&pool).await.as_deref(),
        Some(initial_ct.as_str())
    );

    // Invalid override leaves DB completely untouched (including valid sibling vars).
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            host: Some("should-not-apply.example.com".to_string()),
            port: Some("99999".to_string()),
            ..Default::default()
        },
    )
    .await;
    let after_bad_port = get_smtp_settings(&pool, false).await.unwrap();
    assert_eq!(after_bad_port.host.as_deref(), Some("db.relay.local"));
    assert_eq!(after_bad_port.port, 2525);

    // Invalid security/enabled/email also warn and skip cleanly.
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            enabled: Some("maybe".to_string()),
            security: Some("tls".to_string()),
            from_email: Some("invalid-email".to_string()),
            ..Default::default()
        },
    )
    .await;
    let after_bad_enums = get_smtp_settings(&pool, false).await.unwrap();
    assert!(!after_bad_enums.enabled);
    assert_eq!(after_bad_enums.security, SmtpSecurity::Starttls);
    assert_eq!(
        after_bad_enums.from_email.as_deref(),
        Some("env@example.com")
    );

    // Merged validation failure (enabling with username and no password) leaves DB untouched.
    sqlx::query("UPDATE smtp_settings SET password_ciphertext = NULL WHERE id = $1")
        .bind(SMTP_SETTINGS_SINGLETON_ID)
        .execute(&pool)
        .await
        .unwrap();
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            enabled: Some("true".to_string()),
            host: Some("merged-fail.example.com".to_string()),
            ..Default::default()
        },
    )
    .await;
    let after_merged_fail = get_smtp_settings(&pool, false).await.unwrap();
    assert!(!after_merged_fail.enabled);
    assert_eq!(after_merged_fail.host.as_deref(), Some("db.relay.local"));

    // Supplying password + enabled applies and encrypts cleanly.
    apply_smtp_env_overrides(
        &pool,
        &cipher,
        &SmtpEnvOverrides {
            enabled: Some("true".to_string()),
            password: Some("env-secret-pw".to_string()),
            ..Default::default()
        },
    )
    .await;
    let after_enable = get_smtp_settings(&pool, false).await.unwrap();
    assert!(after_enable.enabled);
    assert!(after_enable.password_set);
    let new_ct = stored_password_ciphertext(&pool).await.unwrap();
    assert_eq!(cipher.decrypt(&new_ct).unwrap(), "env-secret-pw");
}

#[sqlx::test(migrations = "./migrations")]
async fn rotate_smtp_password_key_reencrypts_fallback_ciphertext(pool: PgPool) {
    let old_cipher = cipher_with_keys(0x10, &[]);
    let new_only_cipher = cipher_with_keys(0x20, &[]);
    let rotating_cipher = cipher_with_keys(0x20, &[0x10]);

    // No ciphertext stored -> no rotation.
    assert!(!rotate_smtp_password_key(&pool, &rotating_cipher)
        .await
        .unwrap());

    update_smtp_settings(
        &pool,
        &old_cipher,
        UpdateSmtpSettingsRequest {
            enabled: Some(false),
            username: PatchField::Value("mailer".to_string()),
            password: PatchField::Value("rotate-me".to_string()),
            ..Default::default()
        },
        None,
        false,
    )
    .await
    .unwrap();
    let old_ct = stored_password_ciphertext(&pool).await.unwrap();
    assert!(new_only_cipher.decrypt(&old_ct).is_err());

    // Without fallbacks configured, rotation returns Ok(false) early.
    assert!(!rotate_smtp_password_key(&pool, &new_only_cipher)
        .await
        .unwrap());

    // With fallback configured, rotation re-encrypts under the primary key.
    assert!(rotate_smtp_password_key(&pool, &rotating_cipher)
        .await
        .unwrap());
    let rotated_ct = stored_password_ciphertext(&pool).await.unwrap();
    assert_ne!(rotated_ct, old_ct);
    assert_eq!(new_only_cipher.decrypt(&rotated_ct).unwrap(), "rotate-me");

    // Subsequent call is a no-op.
    assert!(!rotate_smtp_password_key(&pool, &rotating_cipher)
        .await
        .unwrap());

    // Unrelated key + unrelated fallback returns Err.
    let wrong_cipher = cipher_with_keys(0x30, &[0x40]);
    assert!(rotate_smtp_password_key(&pool, &wrong_cipher)
        .await
        .is_err());
}
