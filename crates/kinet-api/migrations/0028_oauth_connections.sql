-- OAuth 2.1 grants that let MCP clients act as a user at `/mcp`.

-- One row per consent a user gave to an app, with the authorization code it was handed. Deleting it
-- ends the app's access at once. Codes and tokens are stored as SHA-256 hashes, and used ones are
-- kept so that a replay is recognized.
CREATE TABLE oauth_connections (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL,
    user_id UUID NOT NULL,
    -- URL of the client's metadata document, and the name it gave when the user consented.
    client_id TEXT NOT NULL,
    client_name TEXT NOT NULL,
    code_hash TEXT NOT NULL UNIQUE,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    -- Also when the authorization code was issued.
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- When tokens were last issued; NULL until the client redeems its authorization code.
    last_used_at TIMESTAMPTZ,
    FOREIGN KEY (tenant_id, user_id) REFERENCES users (tenant_id, id) ON DELETE CASCADE
);

CREATE INDEX idx_oauth_connections_user ON oauth_connections (user_id);

CREATE TABLE oauth_tokens (
    token_hash TEXT PRIMARY KEY,
    connection_id UUID NOT NULL REFERENCES oauth_connections (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at TIMESTAMPTZ NOT NULL,
    -- When a refresh token was exchanged for the next one.
    used_at TIMESTAMPTZ
);

CREATE INDEX idx_oauth_tokens_connection ON oauth_tokens (connection_id);
