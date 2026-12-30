CREATE TABLE captcha_settings (
    id UUID PRIMARY KEY CHECK (id = '00000000-0000-0000-0000-000000000001'),
    provider TEXT NOT NULL DEFAULT 'none' CHECK (
        provider IN ('none', 'turnstile', 'hcaptcha', 'recaptcha_enterprise')
    ),
    site_key TEXT,
    secret_key_ciphertext TEXT,
    project_id TEXT,
    recaptcha_mode TEXT NOT NULL DEFAULT 'checkbox' CHECK (
        recaptcha_mode IN ('checkbox', 'score')
    ),
    min_score DOUBLE PRECISION NOT NULL DEFAULT 0.5 CHECK (
        min_score >= 0.0 AND min_score <= 1.0
    ),
    updated_by UUID REFERENCES users(id) ON DELETE SET NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO captcha_settings (id)
VALUES ('00000000-0000-0000-0000-000000000001')
ON CONFLICT (id) DO NOTHING;
