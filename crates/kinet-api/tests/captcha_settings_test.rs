use std::path::PathBuf;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kinet_api::auth::Role;
use kinet_api::captcha::{
    apply_captcha_env_overrides, get_captcha_settings, get_public_captcha_config,
    resolve_captcha_config, rotate_captcha_secret_key, update_captcha_settings, CaptchaProvider,
    CaptchaResolveState, RecaptchaMode, UpdateCaptchaSettingsRequest,
    CAPTCHA_SETTINGS_SINGLETON_ID,
};
use kinet_api::config::CaptchaEnvOverrides;
use kinet_api::crypto::SecretCipher;
use kinet_api::error::ApiError;
use kinet_api::notifications::smtp::PatchField;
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

async fn stored_secret_ciphertext(pool: &PgPool) -> Option<String> {
    sqlx::query_scalar("SELECT secret_key_ciphertext FROM captcha_settings WHERE id = $1")
        .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
        .fetch_one(pool)
        .await
        .expect("singleton row should exist")
}

async fn stored_updated_by(pool: &PgPool) -> Option<Uuid> {
    sqlx::query_scalar("SELECT updated_by FROM captcha_settings WHERE id = $1")
        .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
        .fetch_one(pool)
        .await
        .expect("singleton row should exist")
}

#[sqlx::test(migrations = "./migrations")]
async fn update_captcha_settings_encrypts_validates_and_guards_provider_switches(pool: PgPool) {
    let cipher = SecretCipher::for_test_ephemeral();
    let admin_id = common::create_local_user(
        &pool,
        "super@example.com",
        "Super Admin",
        "password1234",
        Role::SuperAdmin,
        true,
    )
    .await;

    let initial = get_captcha_settings(&pool)
        .await
        .expect("initial settings should load");
    assert_eq!(initial.provider, CaptchaProvider::None);
    assert_eq!(initial.site_key, None);
    assert!(!initial.secret_key_set);
    assert_eq!(initial.project_id, None);
    assert_eq!(initial.recaptcha_mode, RecaptchaMode::Checkbox);
    assert!((initial.min_score - 0.5).abs() < f64::EPSILON);
    assert_eq!(get_public_captcha_config(&pool).await.unwrap(), None);

    // Enabling Turnstile without site_key and secret_key fails.
    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Turnstile),
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect_err("enabling turnstile without keys must fail");
    assert!(matches!(err, ApiError::Validation(_)));

    // Enabling Turnstile with site_key + secret_key encrypts secret at rest.
    let turnstile = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Turnstile),
            site_key: PatchField::Value("  ts-site-1  ".to_string()),
            secret_key: PatchField::Value("ts-secret-1".to_string()),
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect("enabling turnstile should succeed");
    assert_eq!(turnstile.provider, CaptchaProvider::Turnstile);
    assert_eq!(turnstile.site_key.as_deref(), Some("ts-site-1"));
    assert!(turnstile.secret_key_set);
    assert_eq!(stored_updated_by(&pool).await, Some(admin_id));

    let ct1 = stored_secret_ciphertext(&pool)
        .await
        .expect("ciphertext must be stored");
    assert!(ct1.starts_with("v1:"));
    assert!(!ct1.contains("ts-secret-1"));
    assert_eq!(cipher.decrypt(&ct1).unwrap(), "ts-secret-1");

    let public_ts = get_public_captcha_config(&pool)
        .await
        .unwrap()
        .expect("public config must be present");
    assert_eq!(public_ts.provider, CaptchaProvider::Turnstile);
    assert_eq!(public_ts.site_key, "ts-site-1");
    assert_eq!(public_ts.recaptcha_mode, None);

    // Omitting or sending empty string secret_key preserves existing ciphertext on same provider.
    let updated_site = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            site_key: PatchField::Value("ts-site-2".to_string()),
            secret_key: PatchField::Value(String::new()),
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect("updating site_key on same provider should keep secret");
    assert_eq!(updated_site.site_key.as_deref(), Some("ts-site-2"));
    assert!(updated_site.secret_key_set);
    assert_eq!(
        stored_secret_ciphertext(&pool).await.as_deref(),
        Some(ct1.as_str())
    );

    // Review Focus #2: switching active provider without supplying a new secret_key fails.
    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Hcaptcha),
            site_key: PatchField::Value("hc-site-1".to_string()),
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect_err("switching active providers without new secret_key must fail");
    assert!(matches!(err, ApiError::Validation(_)));
    assert_eq!(
        stored_secret_ciphertext(&pool).await.as_deref(),
        Some(ct1.as_str())
    );

    // Switching to reCAPTCHA Enterprise requires project_id (validated) and new secret_key.
    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::RecaptchaEnterprise),
            site_key: PatchField::Value("rc-site-1".to_string()),
            secret_key: PatchField::Value("rc-api-key-1".to_string()),
            project_id: PatchField::Value("bad/project?id".to_string()),
            recaptcha_mode: Some(RecaptchaMode::Score),
            min_score: Some(0.6),
        },
        Some(admin_id),
    )
    .await
    .expect_err("invalid project_id must fail");
    assert!(matches!(err, ApiError::Validation(_)));

    // Out-of-range or NaN min_score must fail.
    for bad_score in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
        let err = update_captcha_settings(
            &pool,
            &cipher,
            UpdateCaptchaSettingsRequest {
                min_score: Some(bad_score),
                ..Default::default()
            },
            Some(admin_id),
        )
        .await
        .expect_err("invalid min_score must fail");
        assert!(matches!(err, ApiError::Validation(_)));
    }

    // Valid switch to reCAPTCHA Enterprise succeeds.
    let rc = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::RecaptchaEnterprise),
            site_key: PatchField::Value("rc-site-1".to_string()),
            secret_key: PatchField::Value("rc-api-key-1".to_string()),
            project_id: PatchField::Value("my-gcp-project-1".to_string()),
            recaptcha_mode: Some(RecaptchaMode::Score),
            min_score: Some(0.7),
        },
        Some(admin_id),
    )
    .await
    .expect("valid reCAPTCHA Enterprise config should succeed");
    assert_eq!(rc.provider, CaptchaProvider::RecaptchaEnterprise);
    assert_eq!(rc.project_id.as_deref(), Some("my-gcp-project-1"));
    assert_eq!(rc.recaptcha_mode, RecaptchaMode::Score);
    assert!((rc.min_score - 0.7).abs() < f64::EPSILON);

    let public_rc = get_public_captcha_config(&pool)
        .await
        .unwrap()
        .expect("public config must be present");
    assert_eq!(public_rc.recaptcha_mode, Some(RecaptchaMode::Score));

    // Changing project_id on reCAPTCHA Enterprise without re-entering secret_key fails.
    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            project_id: PatchField::Value("other-gcp-project".to_string()),
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect_err("changing project_id without new secret_key must fail");
    assert!(matches!(err, ApiError::Validation(_)));

    // Disabling allows clearing the stored secret_key.
    let disabled = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::None),
            secret_key: PatchField::Null,
            ..Default::default()
        },
        Some(admin_id),
    )
    .await
    .expect("disabling and clearing secret should succeed");
    assert_eq!(disabled.provider, CaptchaProvider::None);
    assert!(!disabled.secret_key_set);
    assert_eq!(stored_secret_ciphertext(&pool).await, None);
    assert_eq!(get_public_captcha_config(&pool).await.unwrap(), None);
}

#[sqlx::test(migrations = "./migrations")]
async fn resolve_rotate_and_env_overrides_work_safely(pool: PgPool) {
    let key_a = cipher_with_keys(0x11, &[]);
    let key_b = cipher_with_keys(0x22, &[]);
    let rotating = cipher_with_keys(0x22, &[0x11]);

    assert_eq!(
        resolve_captcha_config(&pool, &key_a).await.unwrap(),
        CaptchaResolveState::Disabled
    );

    // Apply valid CAPTCHA_* env overrides.
    apply_captcha_env_overrides(
        &pool,
        &key_a,
        &CaptchaEnvOverrides {
            provider: Some("hcaptcha".to_string()),
            site_key: Some("hc-env-site".to_string()),
            secret_key: Some("hc-env-secret".to_string()),
            project_id: None,
            recaptcha_mode: None,
            min_score: None,
        },
    )
    .await;

    match resolve_captcha_config(&pool, &key_a).await.unwrap() {
        CaptchaResolveState::Ready(cfg) => {
            assert_eq!(cfg.provider, CaptchaProvider::Hcaptcha);
            assert_eq!(cfg.site_key, "hc-env-site");
            assert_eq!(cfg.secret_key, "hc-env-secret");
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    // Wrong key yields Undecryptable (never Err).
    assert_eq!(
        resolve_captcha_config(&pool, &key_b).await.unwrap(),
        CaptchaResolveState::Undecryptable
    );

    // Fallback rotation re-encrypts under primary key_b.
    let rotated = rotate_captcha_secret_key(&pool, &rotating)
        .await
        .expect("rotation should succeed");
    assert!(rotated);
    assert!(matches!(
        resolve_captcha_config(&pool, &key_b).await.unwrap(),
        CaptchaResolveState::Ready(_)
    ));
    assert!(!rotate_captcha_secret_key(&pool, &rotating).await.unwrap());

    // Invalid env overrides leave DB untouched.
    apply_captcha_env_overrides(
        &pool,
        &key_b,
        &CaptchaEnvOverrides {
            provider: Some("unknown_provider".to_string()),
            site_key: Some("should-not-apply".to_string()),
            ..Default::default()
        },
    )
    .await;
    let current = get_captcha_settings(&pool).await.unwrap();
    assert_eq!(current.provider, CaptchaProvider::Hcaptcha);
    assert_eq!(current.site_key.as_deref(), Some("hc-env-site"));

    // Active row missing required site_key resolves as Misconfigured (fail-closed).
    sqlx::query("UPDATE captcha_settings SET site_key = NULL WHERE id = $1")
        .bind(CAPTCHA_SETTINGS_SINGLETON_ID)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        resolve_captcha_config(&pool, &key_b).await.unwrap(),
        CaptchaResolveState::Misconfigured
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn two_step_disable_detour_cannot_reuse_secret_across_providers_or_projects(pool: PgPool) {
    let cipher = SecretCipher::for_test_ephemeral();

    // 1. Configure Turnstile with a stored secret, then disable without clearing the secret.
    update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Turnstile),
            site_key: PatchField::Value("ts-site".to_string()),
            secret_key: PatchField::Value("ts-secret".to_string()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();

    update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::None),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();

    // Re-enabling a different provider (hCaptcha) without supplying a new secret_key must fail.
    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::Hcaptcha),
            site_key: PatchField::Value("hc-site".to_string()),
            ..Default::default()
        },
        None,
    )
    .await
    .expect_err("none -> hcaptcha detour must not reuse Turnstile secret");
    assert!(matches!(err, ApiError::Validation(_)));

    // 2. Configure reCAPTCHA Enterprise for project-a, then attempt disabling while changing
    //    project_id to project-b without updating secret_key -> must fail.
    update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::RecaptchaEnterprise),
            site_key: PatchField::Value("rc-site".to_string()),
            secret_key: PatchField::Value("rc-secret".to_string()),
            project_id: PatchField::Value("project-a".to_string()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();

    let err = update_captcha_settings(
        &pool,
        &cipher,
        UpdateCaptchaSettingsRequest {
            provider: Some(CaptchaProvider::None),
            project_id: PatchField::Value("project-b".to_string()),
            ..Default::default()
        },
        None,
    )
    .await
    .expect_err("changing project_id while disabling with retained secret must fail");
    assert!(matches!(err, ApiError::Validation(_)));
}

#[sqlx::test(migrations = "./migrations")]
async fn rejects_whitespace_only_and_non_ascii_or_control_secret_keys(pool: PgPool) {
    let cipher = SecretCipher::for_test_ephemeral();

    for bad_secret in [
        "   ",
        "\t  ",
        "secret\x00null",
        "secret\x07bell",
        "secret\x7fdel",
        "秘密鍵-non-ascii",
    ] {
        let err = update_captcha_settings(
            &pool,
            &cipher,
            UpdateCaptchaSettingsRequest {
                provider: Some(CaptchaProvider::Turnstile),
                site_key: PatchField::Value("ts-site".to_string()),
                secret_key: PatchField::Value(bad_secret.to_string()),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err(&format!("invalid secret_key {bad_secret:?} must fail"));
        assert!(matches!(err, ApiError::Validation(_)));
    }

    // Env override with non-ASCII / control secret key must be ignored without mutating DB.
    apply_captcha_env_overrides(
        &pool,
        &cipher,
        &CaptchaEnvOverrides {
            provider: Some("turnstile".to_string()),
            site_key: Some("ts-site".to_string()),
            secret_key: Some("bad\x07secret".to_string()),
            ..Default::default()
        },
    )
    .await;
    let current = get_captcha_settings(&pool).await.unwrap();
    assert_eq!(current.provider, CaptchaProvider::None);
    assert!(!current.secret_key_set);
}
